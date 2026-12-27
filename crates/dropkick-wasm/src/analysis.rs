//! Analysis has its own lifetime, independent of the VFS and assembly results.
use dropkick_analysis::{request::run, Project};

use std::cell::RefCell;

thread_local! {
    static PROJECT: RefCell<Project> = RefCell::default();
    static RESULT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// # Safety
/// The request must be a readable allocation of len bytes in guest memory.
/// The response is owned by this instance until its next analysis request.
#[no_mangle]
pub unsafe extern "C" fn dk_analysis(ptr: *const u8, len: usize) -> *const u8 {
    let request = serde_json::from_slice(super::guest_slice(ptr, len));
    let bytes = request.and_then(|req| PROJECT.with(|p| run(&mut p.borrow_mut(), req)));
    RESULT.with(|r| {
        let mut result = r.borrow_mut();
        *result = bytes.unwrap_or_default();
        result.as_ptr()
    })
}

#[no_mangle]
pub extern "C" fn dk_analysis_len() -> usize {
    RESULT.with(|r| r.borrow().len())
}
