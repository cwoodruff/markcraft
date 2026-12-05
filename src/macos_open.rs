//! macOS: receive the files Finder asks MarkCraft to open.
//!
//! When you double-click a Markdown file (or drop one on the Dock icon), macOS
//! doesn't pass it on the command line; it sends the running app an "open
//! documents" message, which AppKit hands to the app delegate's
//! `application:openURLs:`. winit's delegate doesn't have that method, so we
//! add it just before launching finishes (when AppKit decides where to deliver
//! the files) and queue the paths for the editor to open.

use eframe::egui;
use objc2::runtime::{AnyClass, AnyObject, ClassBuilder, NSObject, Sel};
use objc2::{ClassType, class, msg_send, sel};
use std::ffi::{CStr, c_char};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

static PENDING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static CTX: OnceLock<egui::Context> = OnceLock::new();

/// Testing aid: with MW_LOG=/path/file, appends a line to that file.
pub fn debug_log(msg: &str) {
    if let Some(p) = std::env::var_os("MW_LOG") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(f, "{msg}");
        }
    }
}

/// Files waiting to be opened.
pub fn take() -> Vec<PathBuf> {
    std::mem::take(&mut *PENDING.lock().unwrap())
}

/// Lets the queue wake the window when a file arrives.
pub fn set_context(ctx: egui::Context) {
    let _ = CTX.set(ctx);
}

/// `application:openURLs:` added to the app delegate.
extern "C-unwind" fn open_urls(_this: &AnyObject, _cmd: Sel, _app: *mut AnyObject, urls: *mut AnyObject) {
    debug_log("application:openURLs: called");
    if urls.is_null() {
        return;
    }
    let mut got = Vec::new();
    unsafe {
        let n: usize = msg_send![urls, count];
        for i in 0..n {
            let url: *mut AnyObject = msg_send![urls, objectAtIndex: i];
            if url.is_null() {
                continue;
            }
            let path: *mut AnyObject = msg_send![url, path];
            if path.is_null() {
                continue;
            }
            let s: *const c_char = msg_send![path, UTF8String];
            if !s.is_null() {
                got.push(PathBuf::from(CStr::from_ptr(s).to_string_lossy().into_owned()));
            }
        }
    }
    PENDING.lock().unwrap().extend(got);
    // Show MarkCraft (even if hidden with Cmd+H) and bring it to the front.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, unhide: std::ptr::null_mut::<AnyObject>()];
        let _: () = msg_send![app, activateIgnoringOtherApps: true];
    }
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint();
    }
}

/// Runs when the app is about to finish launching: the delegate exists, and
/// AppKit hasn't delivered the files yet.
extern "C-unwind" fn will_finish_launching(_this: *mut AnyObject, _cmd: Sel, _note: *mut AnyObject) {
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let delegate: *mut AnyObject = msg_send![app, delegate];
        if delegate.is_null() {
            return;
        }
        let cls: *const AnyClass = msg_send![delegate, class];
        let imp: objc2::runtime::Imp = std::mem::transmute(
            open_urls as extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject, *mut AnyObject),
        );
        objc2::ffi::class_addMethod(cls as *mut AnyClass, sel!(application:openURLs:), imp, c"v@:@@".as_ptr());
    }
}

/// Call once from `main`, before the window opens.
pub fn install() {
    let Some(mut builder) = ClassBuilder::new(c"MarkCraftLaunchObserver", NSObject::class()) else { return };
    unsafe {
        builder.add_method(
            sel!(willFinishLaunching:),
            will_finish_launching as extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject),
        );
    }
    let cls = builder.register();
    unsafe {
        let observer: *mut AnyObject = msg_send![cls, new];
        let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
        let name: *mut AnyObject =
            msg_send![class!(NSString), stringWithUTF8String: c"NSApplicationWillFinishLaunchingNotification".as_ptr()];
        let _: () = msg_send![
            center,
            addObserver: observer,
            selector: sel!(willFinishLaunching:),
            name: name,
            object: std::ptr::null_mut::<AnyObject>()
        ];
    }
}

/// The app's bundle identifier when running as an installed .app, else None.
pub fn bundle_id() -> Option<String> {
    unsafe {
        let bundle: *mut AnyObject = msg_send![class!(NSBundle), mainBundle];
        let id: *mut AnyObject = msg_send![bundle, bundleIdentifier];
        if id.is_null() {
            return None;
        }
        let s: *const c_char = msg_send![id, UTF8String];
        (!s.is_null()).then(|| CStr::from_ptr(s).to_string_lossy().into_owned())
    }
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithCString(alloc: *const std::ffi::c_void, s: *const c_char, encoding: u32) -> *const std::ffi::c_void;
    fn CFRelease(cf: *const std::ffi::c_void);
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn LSSetDefaultRoleHandlerForContentType(
        content_type: *const std::ffi::c_void,
        role: u32,
        handler_bundle_id: *const std::ffi::c_void,
    ) -> i32;
}

/// Makes MarkCraft the app that opens Markdown files. Needs the installed .app.
pub fn make_default() -> Result<(), String> {
    let id = bundle_id().ok_or("Install MarkCraft from its disk image (into Applications) and open it from there first.")?;
    const UTF8: u32 = 0x0800_0100;
    const ALL_ROLES: u32 = 0xFFFF_FFFF;
    let id_c = std::ffi::CString::new(id).map_err(|e| e.to_string())?;
    let mut failures = Vec::new();
    for uti in ["net.daringfireball.markdown", "public.markdown"] {
        let uti_c = std::ffi::CString::new(uti).unwrap();
        unsafe {
            let cf_uti = CFStringCreateWithCString(std::ptr::null(), uti_c.as_ptr(), UTF8);
            let cf_id = CFStringCreateWithCString(std::ptr::null(), id_c.as_ptr(), UTF8);
            let status = LSSetDefaultRoleHandlerForContentType(cf_uti, ALL_ROLES, cf_id);
            CFRelease(cf_uti);
            CFRelease(cf_id);
            if status != 0 {
                failures.push(format!("{uti}: {status}"));
            }
        }
    }
    // One of the two type names is enough.
    if failures.len() == 2 { Err(format!("macOS refused ({})", failures.join(", "))) } else { Ok(()) }
}
