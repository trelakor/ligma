//! Memory asked of Windows again for a moment where it has none left to give.
//! Rust ends the whole app at the first time it's told no, though Windows
//! grows its page file when it runs out, and what took it all, often another
//! app, may let go of it as soon. What isn't given then is written down (see
//! `report::out_of_memory`), as nothing else says what Ligma ended of

use std::alloc::{GlobalAlloc, Layout, System};
use std::time::Duration;

/// How often it's asked again, and how long after each time
const AGAIN: usize = 20;
const WAIT: Duration = Duration::from_millis(50);

/// More than this at once isn't likely to come of waiting
const MOST: usize = 256 << 20;

#[cfg_attr(test, allow(dead_code))]
pub struct Patient<A = System>(pub A);

fn till_given(size: usize, mut ask: impl FnMut() -> *mut u8) -> *mut u8 {
    let mut given = ask();
    let mut asked = 0;
    while given.is_null() && size <= MOST && asked < AGAIN {
        std::thread::sleep(WAIT);
        given = ask();
        asked += 1;
    }
    #[cfg(windows)]
    if given.is_null() {
        crate::report::out_of_memory(size);
    }
    given
}

unsafe impl<A: GlobalAlloc> GlobalAlloc for Patient<A> {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        till_given(layout.size(), || self.0.alloc(layout))
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        till_given(layout.size(), || self.0.alloc_zeroed(layout))
    }

    // What's there is kept while it can't be grown
    unsafe fn realloc(&self, old: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        till_given(size, || self.0.realloc(old, layout, size))
    }

    unsafe fn dealloc(&self, old: *mut u8, layout: Layout) {
        self.0.dealloc(old, layout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Has nothing to give the first times it's asked
    struct Out(AtomicUsize);

    impl Out {
        fn none(&self) -> bool {
            self.0.load(Ordering::SeqCst) > 0 && self.0.fetch_sub(1, Ordering::SeqCst) > 0
        }
    }

    unsafe impl GlobalAlloc for Out {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            if self.none() { std::ptr::null_mut() } else { System.alloc(layout) }
        }

        unsafe fn realloc(&self, old: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            if self.none() { std::ptr::null_mut() } else { System.realloc(old, layout, size) }
        }

        unsafe fn dealloc(&self, old: *mut u8, layout: Layout) {
            System.dealloc(old, layout)
        }
    }

    #[test]
    fn asks_again_while_there_is_none() {
        let memory = Patient(Out(AtomicUsize::new(3)));
        let layout = Layout::array::<u8>(64).unwrap();
        unsafe {
            let given = memory.alloc(layout);
            assert!(!given.is_null());
            given.write_bytes(7, 64);
            memory.0 .0.store(2, Ordering::SeqCst);
            let grown = memory.realloc(given, layout, 128);
            assert!(!grown.is_null());
            assert!((0..64).all(|at| *grown.add(at) == 7));
            memory.dealloc(grown, Layout::array::<u8>(128).unwrap());
            memory.0 .0.store(1, Ordering::SeqCst);
            let zeroed = memory.alloc_zeroed(layout);
            assert!((0..64).all(|at| *zeroed.add(at) == 0));
            memory.dealloc(zeroed, layout);
        }
    }

    /// Nor for good, as with something that asks for more than there'll be
    #[test]
    fn gives_up() {
        let memory = Patient(Out(AtomicUsize::new(usize::MAX)));
        assert!(unsafe { memory.alloc(Layout::new::<u64>()) }.is_null());
        memory.0 .0.store(usize::MAX, Ordering::SeqCst);
        assert!(unsafe { memory.alloc(Layout::array::<u8>(MOST + 1).unwrap()) }.is_null());
        assert_eq!(usize::MAX - memory.0 .0.load(Ordering::SeqCst), 1, "asked again for more than would come");
    }
}
