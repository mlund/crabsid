// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! A world in memory.

use retro_catalog::Host;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::poll_fn;
use std::io;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

/// A server, and what was kept from it.
#[derive(Default)]
pub struct Fake {
    server: RefCell<HashMap<String, Vec<u8>>>,
    kept: RefCell<HashMap<String, Vec<u8>>>,
    downloads: Cell<usize>,
    /// Whether each step first makes the caller wait, as a browser does.
    pub is_slow: Cell<bool>,
    /// Whether nothing more can be kept.
    pub has_full_disk: Cell<bool>,
}

impl Fake {
    pub fn with(self, address: &str, bytes: impl AsRef<[u8]>) -> Self {
        self.serve(address, bytes);
        self
    }

    pub fn serve(&self, address: &str, bytes: impl AsRef<[u8]>) {
        let bytes = bytes.as_ref().to_vec();
        self.server.borrow_mut().insert(address.into(), bytes);
    }

    pub fn remove(&self, address: &str) {
        self.server.borrow_mut().remove(address);
    }

    pub fn go_offline(&self) {
        self.server.borrow_mut().clear();
    }

    /// How many downloads were tried since the last call.
    pub fn downloads(&self) -> usize {
        self.downloads.take()
    }

    async fn wait(&self) {
        let mut is_ready = !self.is_slow.get();
        poll_fn(|_| match std::mem::replace(&mut is_ready, true) {
            true => Poll::Ready(()),
            false => Poll::Pending,
        })
        .await;
    }
}

impl Host for &Fake {
    async fn download(&self, address: &str) -> io::Result<Vec<u8>> {
        self.downloads.set(self.downloads.get() + 1);
        // As the server had it when asked, however long it takes to arrive.
        let bytes = self.server.borrow().get(address).cloned();
        self.wait().await;
        bytes.ok_or_else(|| io::Error::other("offline"))
    }

    async fn kept(&self, address: &str) -> Option<Vec<u8>> {
        // Read when asked and delivered later, as by a browser's storage.
        let bytes = self.kept.borrow().get(address).cloned();
        self.wait().await;
        bytes
    }

    async fn keep(&self, address: &str, bytes: &[u8]) {
        self.wait().await;
        if !self.has_full_disk.get() {
            self.kept.borrow_mut().insert(address.into(), bytes.into());
        }
    }
}

/// The result of `future`, which must not have to wait.
pub fn now<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("had to wait"),
    }
}

/// How far a caller lets `future` come: to its `waits`-th wait, where it gives up.
/// Says whether that was before the end.
pub fn abandon<T>(future: impl Future<Output = T>, waits: usize) -> bool {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    (0..waits).all(|_| future.as_mut().poll(&mut context).is_pending())
}
