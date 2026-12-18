//! Cross-thread wake-up for a sleeping desk.
//!
//! The desktop host sleeps between frames when nothing on the desk asks for one. Data or bubbles pushed from
//! another thread (a GPIO reader, a sensor loop) must still show up promptly, so anything shared across
//! threads can hold a `Waker` and call `wake()`. Wakes coalesce: only the first call after a frame reaches
//! the host; the desk clears the flag when it draws, so a 1 kHz producer costs one wake per frame, not 1000.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

type WakeFn = Box<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct Inner {
    pending: AtomicBool,
    hook: Mutex<Option<WakeFn>>,
}

/// Cloneable, thread-safe handle that asks the host for a frame. Get one from `Desk::waker()`.
#[derive(Clone, Default)]
pub struct Waker {
    inner: Arc<Inner>,
}

impl Waker {
    /// Ask for a frame soon. Cheap and safe to call from any thread, as often as you like.
    pub fn wake(&self) {
        if !self.inner.pending.swap(true, Ordering::AcqRel) {
            if let Ok(hook) = self.inner.hook.lock() {
                if let Some(f) = hook.as_ref() {
                    f();
                }
            }
        }
    }

    /// Hosts install how a wake reaches their event loop (e.g. a winit `EventLoopProxy`).
    pub fn set_hook(&self, f: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut hook) = self.inner.hook.lock() {
            *hook = Some(Box::new(f));
        }
    }

    /// Called by the desk when it draws: the next `wake()` reaches the host again.
    pub(crate) fn clear(&self) {
        self.inner.pending.store(false, Ordering::Release);
    }

    /// True if a wake arrived since the last frame (hosts may use it instead of a hook).
    pub fn is_pending(&self) -> bool {
        self.inner.pending.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn wakes_coalesce_until_the_desk_draws() {
        let w = Waker::default();
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        w.set_hook(move || {
            h.fetch_add(1, Ordering::SeqCst);
        });
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let w = w.clone();
                std::thread::spawn(move || {
                    for _ in 0..1000 {
                        w.wake();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(hits.load(Ordering::SeqCst), 1, "8000 wakes, one frame request");
        w.clear();
        w.wake();
        assert_eq!(hits.load(Ordering::SeqCst), 2);
    }
}
