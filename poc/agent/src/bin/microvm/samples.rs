//! Public, disposable input. The host also checks the guest console for leaks.
pub const FIRST: &str = "917346";
pub const NEXT: &str = "628953";

pub fn clean(bytes: &[u8]) -> bool {
    [FIRST, NEXT].iter().all(|sample| {
        !bytes
            .windows(sample.len())
            .any(|window| window == sample.as_bytes())
    })
}
