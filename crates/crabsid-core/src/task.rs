// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Slow work that nobody waits for.

use std::io;
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::{panic, thread};

/// Tells the threads of tasks from others.
const THREAD: &str = "task";

/// Work going on elsewhere. Dropping it forgets the result, but the work goes on
/// to its end, as a download may still be of use to the cache.
pub struct Task<T>(Receiver<io::Result<T>>);

impl<T: Send + 'static> Task<T> {
    pub fn start(work: impl FnOnce() -> io::Result<T> + Send + 'static) -> Self {
        // With room for the result, so that the thread never waits for us.
        let (done, result) = sync_channel(1);
        let failed = done.clone();
        if let Err(why) = spawn(move || drop(done.send(work()))) {
            let _ = failed.send(Err(why));
        }
        Self(result)
    }

    /// The result, or the task again if it is not done. Never waits.
    pub fn poll(self) -> Result<io::Result<T>, Self> {
        match self.0.try_recv() {
            Ok(result) => Ok(result),
            Err(TryRecvError::Empty) => Err(self),
            Err(TryRecvError::Disconnected) => Ok(Err(io::Error::other("crashed while loading"))),
        }
    }
}

/// The result of the task in `slot` once it is done, which leaves the slot empty.
pub fn take_done<T: Send + 'static>(slot: &mut Option<Task<T>>) -> Option<io::Result<T>> {
    match slot.take()?.poll() {
        Ok(result) => Some(result),
        Err(task) => {
            *slot = Some(task);
            None
        }
    }
}

/// Starts a thread whose crashes are left to whoever waits for it.
pub fn spawn(work: impl FnOnce() + Send + 'static) -> io::Result<()> {
    let thread = thread::Builder::new().name(THREAD.into());
    thread.spawn(work).map(drop)
}

/// Leaves crashes in tasks to whoever polls them. Reporting them here as well would
/// also close the interface. Other crashes still need that, as they end the program.
pub fn keep_crashes_quiet() {
    let report = panic::take_hook();
    panic::set_hook(Box::new(move |why| {
        if thread::current().name() != Some(THREAD) {
            report(why);
        }
    }));
}
