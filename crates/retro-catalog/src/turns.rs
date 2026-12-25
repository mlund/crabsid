// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Taking turns without blocking, which browsers do not allow.

use std::future::poll_fn;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::task::{Poll, Waker};

/// Lets one caller at a time do something that takes a while.
#[derive(Default)]
pub struct Turns(Mutex<State>);

#[derive(Default)]
struct State {
    is_taken: bool,
    waiting: Vec<Waker>,
}

/// Lasts until dropped, so that one who gives up holds up nobody.
pub struct Turn<'a>(&'a Turns);

impl Turns {
    /// Waits for whoever is at it to finish.
    pub async fn take(&self) -> Turn<'_> {
        poll_fn(|context| {
            let mut state = self.state();
            if state.is_taken {
                let waker = context.waker();
                if !state.waiting.iter().any(|it| it.will_wake(waker)) {
                    state.waiting.push(waker.clone());
                }
                return Poll::Pending;
            }
            state.is_taken = true;
            Poll::Ready(())
        })
        .await;
        Turn(self)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state();
        state.is_taken = false;
        let waiting = std::mem::take(&mut state.waiting);
        // Whoever wakes may look at once.
        drop(state);
        // All of them, as some may have given up.
        waiting.into_iter().for_each(Waker::wake);
    }
}
