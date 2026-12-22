//! Work that would freeze the window, done on another thread; the window picks the result up
//! when it is there.

use std::sync::{Arc, Mutex};

use wingmode_core::{Error, Result};

pub struct Pending<T>(Arc<Mutex<Option<T>>>);

impl<T: Send + 'static> Pending<T> {
    /// Runs `work` on its own thread and wakes the window when it is done.
    pub fn run(ctx: &egui::Context, work: impl FnOnce() -> T + Send + 'static) -> Self {
        let slot = Arc::new(Mutex::new(None));
        let (put, ctx) = (slot.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = work();
            *put.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
            ctx.request_repaint();
        });
        Self(slot)
    }

    /// The result, once.
    pub fn take(&self) -> Option<T> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

impl<T: Send + 'static> Pending<Result<T>> {
    /// The same for something that waits for the network.
    pub fn ask<F: Future<Output = Result<T>>>(
        ctx: &egui::Context,
        work: impl FnOnce() -> F + Send + 'static,
    ) -> Self {
        Self::run(ctx, move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| Error::Other(e.to_string()))
                .and_then(|rt| rt.block_on(work()))
        })
    }
}
