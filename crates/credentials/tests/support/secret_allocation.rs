use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering::SeqCst},
};

struct ObservedAllocator;
static TARGET: AtomicPtr<u8> = AtomicPtr::new(std::ptr::null_mut());
static LENGTH: AtomicUsize = AtomicUsize::new(0);
static OBSERVED: AtomicBool = AtomicBool::new(false);
static ZEROED: AtomicBool = AtomicBool::new(false);

// No allocation or formatting is allowed inside these callbacks.
unsafe impl GlobalAlloc for ObservedAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if TARGET
            .compare_exchange(ptr, std::ptr::null_mut(), SeqCst, SeqCst)
            .is_ok()
        {
            let length = LENGTH.load(SeqCst);
            // The fixture initialized every observed byte before handing ownership to Rune.
            // This callback still owns the live allocation. It reads before System.dealloc.
            let mut zeroed = length <= layout.size();
            if zeroed {
                for offset in 0..length {
                    zeroed &= unsafe { ptr.add(offset).read_volatile() } == 0;
                }
            }
            ZEROED.store(zeroed, SeqCst);
            OBSERVED.store(true, SeqCst);
        }
        unsafe { System.dealloc(ptr, layout) }
    }
}
#[global_allocator]
static ALLOCATOR: ObservedAllocator = ObservedAllocator;

pub fn fixture() -> String {
    // Initialize capacity including bytes beyond the final string length.
    let mut text = String::from_utf8(vec![b'Q'; 128]).unwrap();
    track(text.as_bytes());
    text.truncate(64);
    text
}

pub fn observed(zeroed: bool) {
    assert!(OBSERVED.load(SeqCst), "allocation must have been released");
    assert_eq!(ZEROED.load(SeqCst), zeroed);
}

pub fn pending() -> bool {
    !OBSERVED.load(SeqCst)
}

/// Observe only the initialized slice. The test retains the allocation
/// without resizing it until the element is dropped.
pub fn track(bytes: &[u8]) {
    assert!(TARGET.load(SeqCst).is_null());
    LENGTH.store(bytes.len(), SeqCst);
    OBSERVED.store(false, SeqCst);
    ZEROED.store(false, SeqCst);
    TARGET.store(bytes.as_ptr().cast_mut(), SeqCst);
}
