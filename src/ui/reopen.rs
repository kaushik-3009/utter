//! macOS bits that winit and Slint don't cover, done through the Objective-C runtime:
//!
//! - Show the window again when the Dock icon is clicked (or Utter is opened
//!   again from Finder/Spotlight) after its window was closed. winit doesn't
//!   report AppKit's "reopen" event, so this adds
//!   `applicationShouldHandleReopen:hasVisibleWindows:` to winit's delegate.
//! - Mark the menu-bar icon as a template image, so macOS draws it in the
//!   menu bar's own colour (Slint doesn't offer that).

use std::cell::RefCell;
use std::ffi::{c_char, c_void};

type Id = *mut c_void;
type Sel = *const c_void;

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn object_getClass(obj: Id) -> Id;
    fn object_getClassName(obj: Id) -> *const c_char;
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

type Send0 = unsafe extern "C" fn(Id, Sel) -> Id;

fn sel(name: &std::ffi::CStr) -> Sel {
    unsafe { sel_registerName(name.as_ptr()) }
}

fn send0() -> Send0 {
    unsafe { std::mem::transmute(objc_msgSend as *const c_void) }
}

/// The NSArray's items.
unsafe fn items(array: Id) -> Vec<Id> {
    if array.is_null() {
        return Vec::new();
    }
    unsafe {
        let send_idx: unsafe extern "C" fn(Id, Sel, usize) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        let count = send0()(array, sel(c"count")) as usize;
        (0..count)
            .map(|i| send_idx(array, sel(c"objectAtIndex:"), i))
            .collect()
    }
}

unsafe fn class_name(obj: Id) -> String {
    unsafe {
        std::ffi::CStr::from_ptr(object_getClassName(obj))
            .to_string_lossy()
            .into_owned()
    }
}

/// Marks the image of every status-bar button under `view` as a template.
unsafe fn template_buttons(view: Id, done: &mut usize) {
    unsafe {
        let send_bool: unsafe extern "C" fn(Id, Sel, bool) =
            std::mem::transmute(objc_msgSend as *const c_void);
        let responds: unsafe extern "C" fn(Id, Sel, Sel) -> bool =
            std::mem::transmute(objc_msgSend as *const c_void);
        if class_name(view).contains("StatusBarButton")
            && responds(view, sel(c"respondsToSelector:"), sel(c"image"))
        {
            let image = send0()(view, sel(c"image"));
            if !image.is_null() {
                send_bool(image, sel(c"setTemplate:"), true);
                send_bool(view, sel(c"setNeedsDisplay:"), true);
                *done += 1;
            }
        }
        for sub in items(send0()(view, sel(c"subviews"))) {
            template_buttons(sub, done);
        }
    }
}

/// Marks Utter's menu-bar icon as a template image. Call on the UI thread
/// after the tray icon exists.
pub fn template_tray_icons() {
    let mut done = 0;
    unsafe {
        let ns_app = send0()(
            objc_getClass(c"NSApplication".as_ptr()),
            sel(c"sharedApplication"),
        );
        if ns_app.is_null() {
            return;
        }
        for window in items(send0()(ns_app, sel(c"windows"))) {
            if !class_name(window).contains("StatusBarWindow") {
                continue;
            }
            let view = send0()(window, sel(c"contentView"));
            if !view.is_null() {
                template_buttons(view, &mut done);
            }
        }
    }
    if done == 0 {
        crate::output::warn("Couldn't find the menu-bar icon to make it a template.".to_string());
    }
}
