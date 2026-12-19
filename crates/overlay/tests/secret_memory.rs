#![cfg(feature = "rune-ui")]
use keyveil_overlay::{Event, OverlayState, Scene};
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

fn fixture() -> String {
    assert!(TARGET.load(SeqCst).is_null());
    // Initialize capacity including bytes beyond the final string length.
    let mut text = String::from_utf8(vec![b'Q'; 128]).unwrap();
    text.truncate(64);
    LENGTH.store(128, SeqCst);
    OBSERVED.store(false, SeqCst);
    ZEROED.store(false, SeqCst);
    TARGET.store(text.as_mut_ptr(), SeqCst);
    text
}

fn observed(zeroed: bool) {
    assert!(OBSERVED.load(SeqCst), "allocation must have been released");
    assert_eq!(ZEROED.load(SeqCst), zeroed);
}

#[test]
fn secret_allocations_are_wiped_before_return_to_the_allocator() {
    // Negative control proves the observer can distinguish ordinary String destruction.
    drop(fixture());
    observed(false);

    let secret = rune::SecretInput::new(fixture());
    drop(secret);
    observed(true);

    for event in [Event::Close, Event::Escape, Event::ToggleCollapse] {
        let mut state = OverlayState::new(Scene::Secret);
        state.focused = true;
        state.secret = rune::SecretInput::new(fixture());
        state.event(event);
        assert!(state.secret.is_empty());
        drop(state);
        observed(true);
    }

    let mut state = OverlayState::new(Scene::Secret);
    state.secret = rune::SecretInput::new(fixture());
    state.submit_credential();
    assert!(state.secret.is_empty());
    assert!(!OBSERVED.load(SeqCst), "submission transfers ownership");
    let answer = state.take_answer().expect("submitted answer");
    drop(state);
    assert!(!OBSERVED.load(SeqCst), "answer owns the allocation");
    drop(answer);
    observed(true);

    let mut input = rune::SecretInput::new(fixture());
    input.replace("replacement-only");
    observed(true);
    observe_render_copy();
}

fn observe_render_copy() {
    let input = rune::SecretInput::new("render-only-dummy".repeat(8));
    let element = rune::secret_input(&input, rune::TextStyle::new(14., 400.));
    let edit = &element.cold.get().unwrap().input.as_ref().unwrap().edit;
    input.expose_secret(|original| {
        assert_eq!(edit.text, original);
        assert_ne!(edit.text.as_ptr(), original.as_ptr());
    });
    assert!(edit.is_secure());
    LENGTH.store(edit.text.len(), SeqCst);
    OBSERVED.store(false, SeqCst);
    ZEROED.store(false, SeqCst);
    TARGET.store(edit.text.as_ptr().cast_mut(), SeqCst);
    drop(element);
    observed(true);
    assert!(!input.is_empty());
}
