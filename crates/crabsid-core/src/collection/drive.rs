// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Reading from drives that may never answer, such as a network drive whose server
//! is gone. No system call has a time limit, so another thread has to make them.

use super::PATIENCE;
use crate::task;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

/// How much to read before showing that the drive still answers.
const CHUNK: u64 = 1 << 20;

/// Where some files are. While it does not answer, asking again fails at once: a
/// folder has thousands of files to wait for.
#[derive(Default)]
pub struct Drive {
    /// Alive for as long as the work that was given up is stuck.
    stuck: Mutex<Weak<()>>,
}

/// Shows that work goes on, however long it takes.
pub struct Pulse<'a>(pub(super) &'a dyn Fn() -> io::Result<()>);

enum Sign<T> {
    Alive,
    Done(io::Result<T>),
}

impl Pulse<'_> {
    /// To call after each step.
    ///
    /// # Errors
    /// If nobody waits any more, so that the work can end.
    pub fn beat(&self) -> io::Result<()> {
        (self.0)()
    }
}

impl Drive {
    /// The contents of a file.
    pub fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let path = path.to_path_buf();
        self.ask(PATIENCE, move |pulse| read(&path, pulse))
    }

    /// The result of `work`, unless a single step of it takes longer than `patience`.
    pub fn ask<T: Send + 'static>(
        &self,
        patience: Duration,
        work: impl FnOnce(&Pulse) -> io::Result<T> + Send + 'static,
    ) -> io::Result<T> {
        if self.stuck().strong_count() > 0 {
            return Err(no_answer());
        }
        let (signs, seen) = channel();
        let at_work = Arc::new(());
        let is_at_work = Arc::downgrade(&at_work);
        task::spawn(move || {
            run(&signs, work);
            drop(at_work);
        })?;
        loop {
            match seen.recv_timeout(patience) {
                Ok(Sign::Alive) => {}
                Ok(Sign::Done(result)) => return result,
                Err(RecvTimeoutError::Timeout) => {
                    *self.stuck() = is_at_work;
                    return Err(no_answer());
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::other("crashed while reading"));
                }
            }
        }
    }

    fn stuck(&self) -> MutexGuard<'_, Weak<()>> {
        self.stuck.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn run<T>(signs: &Sender<Sign<T>>, work: impl FnOnce(&Pulse) -> io::Result<T>) {
    let beat = || {
        let sent = signs.send(Sign::Alive);
        sent.map_err(|_| io::ErrorKind::BrokenPipe.into())
    };
    let result = work(&Pulse(&beat));
    // Nobody may be there any more.
    let _ = signs.send(Sign::Done(result));
}

fn no_answer() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "the drive does not answer")
}

fn read(path: &Path, pulse: &Pulse) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len().min(CHUNK);
    // One more, to see the end without growing.
    let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or(0) + 1);
    while file.by_ref().take(CHUNK).read_to_end(&mut bytes)? > 0 {
        pulse.beat()?;
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collection::testing::{DEADLINE, TempFolder, wait_until};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::sleep;
    use std::time::Instant;

    const SHORT: Duration = Duration::from_millis(100);

    /// Work that is stuck until the sender goes.
    fn stuck() -> (Sender<()>, impl FnOnce(&Pulse) -> io::Result<()>) {
        let (release, wait) = channel();
        let work = move |_: &Pulse| {
            let _ = wait.recv();
            Ok(())
        };
        (release, work)
    }

    fn is_answered(drive: &Drive) -> bool {
        drive.ask(DEADLINE, |_| Ok(())).is_ok()
    }

    // Invariant: a drive that does not answer is given up, and only once.
    #[test]
    fn stuck_drive_is_given_up_until_it_answers() {
        let drive = Drive::default();
        let (release, work) = stuck();
        let why = drive.ask(SHORT, work).unwrap_err();
        assert_eq!(why.kind(), io::ErrorKind::TimedOut);
        let start = Instant::now();
        assert!(!is_answered(&drive));
        assert!(start.elapsed() < SHORT);
        assert!(is_answered(&Drive::default()), "others are not affected");
        drop(release);
        wait_until(|| is_answered(&drive));
    }

    #[test]
    fn slow_work_may_take_its_time() {
        let work = |pulse: &Pulse| {
            for _ in 0..8 {
                sleep(SHORT / 5);
                pulse.beat()?;
            }
            Ok("done")
        };
        assert_eq!(Drive::default().ask(SHORT, work).unwrap(), "done");
    }

    #[test]
    fn given_up_work_ends_with_its_next_step() {
        let has_ended = Arc::new(AtomicBool::new(false));
        let ended = Arc::clone(&has_ended);
        let work = move |pulse: &Pulse| {
            sleep(SHORT * 2);
            ended.store(pulse.beat().is_err(), Ordering::SeqCst);
            Ok(())
        };
        assert!(Drive::default().ask(SHORT, work).is_err());
        wait_until(|| has_ended.load(Ordering::SeqCst));
    }

    // Invariant: work that broke down never passes for a result.
    #[test]
    fn crash_is_an_error() {
        let result = Drive::default().ask(DEADLINE, |_| -> io::Result<()> { panic!("on purpose") });
        assert!(result.is_err());
    }

    // A real one: nobody ever writes to this pipe.
    #[cfg(unix)]
    #[test]
    fn file_that_never_opens_is_given_up() {
        let folder = TempFolder::new();
        let path = folder.path().join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&path).status();
        assert!(made.unwrap().success());
        let pipe = path.clone();
        let result = Drive::default().ask(SHORT, move |pulse| read(&pipe, pulse));
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
        // Lets the thread end.
        drop(File::options().write(true).open(path));
    }

    #[test]
    fn files_come_whole() {
        let folder = TempFolder::new();
        let size = usize::try_from(CHUNK).unwrap();
        for size in [0, 1, size, 2 * size + 1] {
            let bytes: Vec<_> = (0..=u8::MAX).cycle().take(size).collect();
            folder.write("file", &bytes);
            assert!(Drive::default().read(&folder.path().join("file")).unwrap() == bytes);
        }
        assert!(Drive::default().read(folder.path()).is_err());
    }
}
