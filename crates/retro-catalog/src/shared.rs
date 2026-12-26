// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! State that is read while the next one is made.

use std::sync::{PoisonError, RwLock};

/// Locked only to look at or to swap, and never while waiting.
#[derive(Default)]
pub struct Shared<T>(RwLock<T>);

impl<T: Clone> Shared<T> {
    /// As it is now, for as long as the caller likes.
    pub fn get(&self) -> T {
        let state = self.0.read().unwrap_or_else(PoisonError::into_inner);
        state.clone()
    }

    /// Readers see all of `change` or nothing. Only for whoever has the turn, as
    /// changes made at the same time would be lost.
    pub fn update(&self, change: impl FnOnce(&mut T)) {
        let mut state = self.get();
        change(&mut state);
        let mut place = self.0.write().unwrap_or_else(PoisonError::into_inner);
        let old = std::mem::replace(&mut *place, state);
        // Freeing the old one takes a while, and nobody should wait for it.
        drop(place);
        drop(old);
    }
}
