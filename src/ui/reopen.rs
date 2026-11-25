//! macOS: show the window again when the Dock icon is clicked (or Utter is
//! opened again from Finder/Spotlight) after its window was closed.
//!
//! winit doesn't report AppKit's "reopen" event, so this adds
//! `applicationShouldHandleReopen:hasVisibleWindows:` to winit's application
//! delegate through the Objective-C runtime.

use std::cell::RefCell;
use std::ffi::{c_char, c_void};

type Id = *mut c_void;
type Sel = *const c_void;

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn object_getClass(obj: Id) -> Id;
    fn class_replaceMethod(
        cls: Id,
        name: Sel,
        imp: *const c_void,
        types: *const c_char,
    ) -> *const c_void;
    fn objc_msgSend();
}

thread_local! {
    static ON_REOPEN: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

extern "C" fn should_handle_reopen(_this: Id, _sel: Sel, _app: Id, _visible: bool) -> bool {
    // Run it after AppKit returns, from Slint's own event loop.
    let _ = slint::invoke_from_event_loop(|| {
        ON_REOPEN.with(|f| {
            if let Some(f) = f.borrow().as_ref() {
                f();
            }
        })
    });
    true
}

/// Calls `on_reopen` on the UI thread whenever macOS asks Utter to reopen.
/// Call after the first window exists (winit has set up its delegate by then).
pub fn install(on_reopen: impl Fn() + 'static) {
    ON_REOPEN.with(|f| *f.borrow_mut() = Some(Box::new(on_reopen)));
    unsafe {
        let send0: unsafe extern "C" fn(Id, Sel) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        let ns_app = send0(
            objc_getClass(c"NSApplication".as_ptr()),
            sel_registerName(c"sharedApplication".as_ptr()),
        );
        if ns_app.is_null() {
            return;
        }
        let delegate = send0(ns_app, sel_registerName(c"delegate".as_ptr()));
        if delegate.is_null() {
            crate::output::warn(
                "Can't reopen the window from the Dock: no app delegate yet.".to_string(),
            );
            return;
        }
        let types = if cfg!(target_arch = "aarch64") {
            c"B@:@B"
        } else {
            c"c@:@c"
        };
        class_replaceMethod(
            object_getClass(delegate),
            sel_registerName(c"applicationShouldHandleReopen:hasVisibleWindows:".as_ptr()),
            should_handle_reopen as *const c_void,
            types.as_ptr(),
        );
    }
}
