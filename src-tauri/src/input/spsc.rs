use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[repr(align(64))]
struct CacheLinePadded(AtomicUsize);

/// Wait-free, zero-allocation, single-producer single-consumer (SPSC) ring buffer.
/// Producer `tail` and consumer `head` live on separate 64-byte cache lines to eliminate false sharing.
pub struct SpscRing<T: Copy, const N: usize> {
    tail: CacheLinePadded,
    head: CacheLinePadded,
    has_producer: AtomicBool,
    has_consumer: AtomicBool,
    slots: [UnsafeCell<MaybeUninit<T>>; N],
}

#[allow(unsafe_code)]
// SAFETY: SPSC protocol guarantees only `SpscProducer` writes `slots[tail]` before releasing `tail`,
// and only `SpscConsumer` reads `slots[head]` after acquiring `tail`. `T` is `Copy + Send`.
unsafe impl<T: Copy + Send, const N: usize> Send for SpscRing<T, N> {}

#[allow(unsafe_code)]
// SAFETY: Concurrent access is enforced at compile time via non-Clone `SpscProducer` and `SpscConsumer`.
unsafe impl<T: Copy + Send, const N: usize> Sync for SpscRing<T, N> {}

/// Exclusive write half of [`SpscRing`]. Deliberately `!Clone` so only one producer can exist.
pub struct SpscProducer<T: Copy + Send, const N: usize> {
    ring: Arc<SpscRing<T, N>>,
}

/// Exclusive read half of [`SpscRing`]. Deliberately `!Clone` so only one consumer can exist.
pub struct SpscConsumer<T: Copy + Send, const N: usize> {
    ring: Arc<SpscRing<T, N>>,
}

impl<T: Copy + Send, const N: usize> SpscRing<T, N> {
    #[must_use]
    pub const fn new() -> Self {
        const {
            assert!(N >= 2, "SpscRing capacity must be at least 2");
            assert!(N.is_power_of_two(), "SpscRing capacity must be power of 2");
        }
        Self {
            tail: CacheLinePadded(AtomicUsize::new(0)),
            head: CacheLinePadded(AtomicUsize::new(0)),
            has_producer: AtomicBool::new(false),
            has_consumer: AtomicBool::new(false),
            slots: [const { UnsafeCell::new(MaybeUninit::uninit()) }; N],
        }
    }

    /// Splits the ring into unique `!Clone` producer and consumer handles.
    ///
    /// # Panics
    /// Panics if called more than once on the same ring instance.
    #[must_use]
    pub fn split(self: Arc<Self>) -> (SpscProducer<T, N>, SpscConsumer<T, N>) {
        let p_taken = self.has_producer.swap(true, Ordering::AcqRel);
        let c_taken = self.has_consumer.swap(true, Ordering::AcqRel);
        assert!(
            !p_taken && !c_taken,
            "SpscRing::split() called more than once"
        );
        (
            SpscProducer {
                ring: Arc::clone(&self),
            },
            SpscConsumer { ring: self },
        )
    }

    #[inline]
    fn push_inner(&self, value: T) -> bool {
        let tail = self.tail.0.load(Ordering::Relaxed);
        let head = self.head.0.load(Ordering::Acquire);
        if tail.wrapping_sub(head) >= N {
            return false;
        }
        let idx = tail & (N - 1);
        #[allow(unsafe_code)]
        unsafe {
            (*self.slots[idx].get()).write(value);
        }
        self.tail.0.store(tail.wrapping_add(1), Ordering::Release);
        true
    }

    #[inline]
    fn pop_inner(&self) -> Option<T> {
        let head = self.head.0.load(Ordering::Relaxed);
        let tail = self.tail.0.load(Ordering::Acquire);
        if head == tail {
            return None;
        }
        let idx = head & (N - 1);
        #[allow(unsafe_code)]
        let value = unsafe { (*self.slots[idx].get()).assume_init_read() };
        self.head.0.store(head.wrapping_add(1), Ordering::Release);
        Some(value)
    }
}

impl<T: Copy + Send, const N: usize> SpscProducer<T, N> {
    #[inline]
    pub fn push(&mut self, value: T) -> bool {
        self.ring.push_inner(value)
    }
}

impl<T: Copy + Send, const N: usize> SpscConsumer<T, N> {
    #[inline]
    pub fn pop(&mut self) -> Option<T> {
        self.ring.pop_inner()
    }
}

impl<T: Copy + Send, const N: usize> Default for SpscRing<T, N> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(target_os = "windows")]
mod signal_impl {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Threading::{
        CreateEventW, INFINITE, SetEvent, WaitForSingleObject,
    };

    /// Auto-reset Win32 event object so the consumer sleeps at 0.00% CPU when idle.
    pub struct WakeSignal {
        handle: HANDLE,
    }

    #[allow(unsafe_code)]
    // SAFETY: Win32 Event HANDLEs are kernel objects safe to signal from any thread.
    unsafe impl Send for WakeSignal {}
    #[allow(unsafe_code)]
    unsafe impl Sync for WakeSignal {}

    impl WakeSignal {
        #[must_use]
        pub fn new() -> Self {
            #[allow(unsafe_code)]
            let handle = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
            Self { handle }
        }

        #[inline]
        pub fn notify(&self) {
            if !self.handle.is_null() {
                #[allow(unsafe_code)]
                unsafe {
                    let _ = SetEvent(self.handle);
                }
            }
        }

        pub fn wait_timeout(&self, timeout_ms: Option<u32>) {
            if self.handle.is_null() {
                std::thread::sleep(std::time::Duration::from_millis(u64::from(
                    timeout_ms.unwrap_or(10),
                )));
            } else {
                let wait_ms = timeout_ms.unwrap_or(INFINITE);
                #[allow(unsafe_code)]
                unsafe {
                    let _ = WaitForSingleObject(self.handle, wait_ms);
                }
            }
        }
    }

    impl Drop for WakeSignal {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                #[allow(unsafe_code)]
                unsafe {
                    let _ = CloseHandle(self.handle);
                }
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod signal_impl {
    use std::sync::{Condvar, Mutex};
    use std::time::Duration;

    pub struct WakeSignal {
        lock: Mutex<bool>,
        cv: Condvar,
    }

    impl WakeSignal {
        #[must_use]
        pub fn new() -> Self {
            Self {
                lock: Mutex::new(false),
                cv: Condvar::new(),
            }
        }

        pub fn notify(&self) {
            if let Ok(mut pending) = self.lock.lock() {
                *pending = true;
                self.cv.notify_one();
            }
        }

        pub fn wait_timeout(&self, timeout_ms: Option<u32>) {
            let Ok(mut pending) = self.lock.lock() else {
                return;
            };
            while !*pending {
                match timeout_ms {
                    Some(ms) => {
                        let (guard, res) = self
                            .cv
                            .wait_timeout(pending, Duration::from_millis(u64::from(ms)))
                            .unwrap_or_else(|e| e.into_inner());
                        pending = guard;
                        if res.timed_out() {
                            return;
                        }
                    }
                    None => {
                        pending = self.cv.wait(pending).unwrap_or_else(|e| e.into_inner());
                    }
                }
            }
            *pending = false;
        }
    }
}

pub use signal_impl::WakeSignal;

impl Default for WakeSignal {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::thread;

    use super::*;

    #[test]
    fn spsc_ring_preserves_exact_order_and_backpressure() {
        let (mut tx, mut rx) = Arc::new(SpscRing::<u64, 4>::new()).split();
        assert!(tx.push(10));
        assert!(tx.push(20));
        assert!(tx.push(30));
        assert!(tx.push(40));
        assert!(!tx.push(50));

        assert_eq!(rx.pop(), Some(10));
        assert_eq!(rx.pop(), Some(20));
        assert!(tx.push(50));
        assert_eq!(rx.pop(), Some(30));
        assert_eq!(rx.pop(), Some(40));
        assert_eq!(rx.pop(), Some(50));
        assert_eq!(rx.pop(), None);
    }

    #[test]
    fn spsc_ring_100k_multithread_stress_zero_loss() {
        const TOTAL: usize = 100_000;
        let (mut tx, mut rx) = Arc::new(SpscRing::<usize, 1024>::new()).split();

        let t = thread::spawn(move || {
            for i in 0..TOTAL {
                while !tx.push(i) {
                    std::hint::spin_loop();
                }
            }
        });

        let mut expected = 0usize;
        while expected < TOTAL {
            if let Some(val) = rx.pop() {
                assert_eq!(val, expected);
                expected += 1;
            } else {
                std::hint::spin_loop();
            }
        }
        t.join().expect("producer thread join");
    }
}
