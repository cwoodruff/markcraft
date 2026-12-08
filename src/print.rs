//! File ▸ Print (⌘P).
//!
//! Like Typora (`-[TyWindowController(Export) printOperationWithSettings:error:]`
//! at 0x10007571c), printing goes through the system's own print dialog. The
//! document is laid out as pages first (the same layout as Export as PDF, on
//! the paper the print settings name, with Typora's print margins) and the
//! dialog prints those pages. Typora prints only with a light theme ("dark
//! theme is not yet supported for printing … Print with default theme"), and
//! so does this: the pages are always black on white.
//!
//! On macOS the dialog is AppKit's (`NSPrintOperation`, from PDFKit's
//! `printOperationForPrintInfo:scalingMode:autoRotate:`). Elsewhere the pages
//! open in the PDF viewer, to print from there.

use crate::pdf_export::{self, Page};
use std::path::{Path, PathBuf};

/// The paper the print settings name, in millimetres (A4 when unknown, as in
/// Typora: `a.paper || "A4"`).
pub fn paper_mm() -> (f64, f64) {
    #[cfg(target_os = "macos")]
    if let Some((w, h)) = mac::paper_points() {
        // Points to millimetres (Typora converts with A4's 595 pt = 210 mm).
        return (w * 210.0 / 595.0, h * 210.0 / 595.0);
    }
    (210.0, 297.0)
}

/// Lays the document out as pages for printing; returns the PDF and its page.
pub fn prepare(md: &str, title: &str, base: Option<&Path>) -> Result<(PathBuf, Page), String> {
    let (w, h) = paper_mm();
    let page = Page::for_print(w, h);
    let dir = std::env::temp_dir().join("MarkCraft-print");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let safe: String = title.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' }).collect();
    let path = dir.join(format!("{}.pdf", if safe.trim().is_empty() { "Untitled" } else { safe.trim() }));
    pdf_export::write_page(md, title, base, &path, page)?;
    Ok((path, page))
}

/// Prints the document: shows the print dialog (macOS) or opens the pages
/// in the PDF viewer. Returns a short note for the window, if any.
pub fn print(md: &str, title: &str, base: Option<&Path>) -> Result<Option<String>, String> {
    let (path, _) = prepare(md, title, base)?;
    #[cfg(target_os = "macos")]
    {
        let r = mac::run_print_dialog(&path, title);
        let _ = std::fs::remove_file(&path);
        r.map(|_| None)
    }
    #[cfg(not(target_os = "macos"))]
    {
        open_in_viewer(&path)?;
        Ok(Some("Opened in your PDF viewer: print from there".into()))
    }
}

#[cfg(not(target_os = "macos"))]
fn open_in_viewer(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("cmd").args(["/C", "start", ""]).arg(path).spawn();
    #[cfg(not(target_os = "windows"))]
    let r = std::process::Command::new("xdg-open").arg(path).spawn();
    r.map(|_| ()).map_err(|e| format!("Couldn't open the PDF viewer: {e}"))
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::encode::{Encode, Encoding};
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2::{class, msg_send};
    use std::ffi::CString;
    use std::path::Path;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSSize {
        width: f64,
        height: f64,
    }

    unsafe impl Encode for NSSize {
        const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
    }

    /// PDFKit's "shrink pages that don't fit" (kPDFPrintPageScaleDownToFit).
    const SCALE_DOWN_TO_FIT: isize = 2;

    fn ns_string(s: &str) -> *mut AnyObject {
        let c = CString::new(s.replace('\0', "")).unwrap_or_default();
        unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
    }

    /// PDFKit's document class (loading the framework if it isn't yet).
    fn pdf_document_class() -> Option<&'static AnyClass> {
        if let Some(c) = AnyClass::get(c"PDFDocument") {
            return Some(c);
        }
        unsafe {
            let bundle: *mut AnyObject =
                msg_send![class!(NSBundle), bundleWithPath: ns_string("/System/Library/Frameworks/PDFKit.framework")];
            if !bundle.is_null() {
                let _: Bool = msg_send![bundle, load];
            }
        }
        AnyClass::get(c"PDFDocument")
    }

    /// The paper size of the print settings, in points.
    pub fn paper_points() -> Option<(f64, f64)> {
        unsafe {
            let info: *mut AnyObject = msg_send![class!(NSPrintInfo), sharedPrintInfo];
            if info.is_null() {
                return None;
            }
            let size: NSSize = msg_send![info, paperSize];
            (size.width > 72.0 && size.height > 72.0).then_some((size.width, size.height))
        }
    }

    /// Opens a PDF as a PDFKit document; returns it with its page count.
    fn open_pdf(path: &Path) -> Result<(*mut AnyObject, usize), String> {
        let cls = pdf_document_class().ok_or("PDFKit isn't available.")?;
        unsafe {
            let url: *mut AnyObject = msg_send![class!(NSURL), fileURLWithPath: ns_string(&path.to_string_lossy())];
            let doc: *mut AnyObject = msg_send![cls, alloc];
            let doc: *mut AnyObject = msg_send![doc, initWithURL: url];
            if doc.is_null() {
                return Err("The pages to print couldn't be made.".into());
            }
            let pages: usize = msg_send![doc, pageCount];
            Ok((doc, pages))
        }
    }

    /// The page count of the print job for `path` (testing aid; no dialog).
    pub fn page_count(path: &Path) -> Result<usize, String> {
        let (doc, pages) = open_pdf(path)?;
        unsafe {
            let info: *mut AnyObject = msg_send![class!(NSPrintInfo), sharedPrintInfo];
            let op: *mut AnyObject = msg_send![doc, printOperationForPrintInfo: info, scalingMode: SCALE_DOWN_TO_FIT, autoRotate: Bool::YES];
            let _: () = msg_send![doc, release];
            if op.is_null() {
                return Err("No print job could be made.".into());
            }
        }
        Ok(pages)
    }

    /// Shows the print dialog for the PDF at `path` and prints what the person chooses.
    pub fn run_print_dialog(path: &Path, title: &str) -> Result<(), String> {
        let (doc, _) = open_pdf(path)?;
        unsafe {
            let info: *mut AnyObject = msg_send![class!(NSPrintInfo), sharedPrintInfo];
            let op: *mut AnyObject = msg_send![doc, printOperationForPrintInfo: info, scalingMode: SCALE_DOWN_TO_FIT, autoRotate: Bool::YES];
            if op.is_null() {
                let _: () = msg_send![doc, release];
                return Err("No print job could be made.".into());
            }
            let _: () = msg_send![op, setJobTitle: ns_string(title)];
            let _: () = msg_send![op, setShowsPrintPanel: Bool::YES];
            let _: () = msg_send![op, setShowsProgressPanel: Bool::YES];
            let _: Bool = msg_send![op, runOperation];
            let _: () = msg_send![doc, release];
        }
        Ok(())
    }
}

/// Testing aid (`--print-test IN.md`): makes the print job without showing
/// the dialog and says what it would print.
pub fn cli_test(input: &Path) -> i32 {
    let md = std::fs::read_to_string(input).unwrap_or_default();
    let title = input.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    match prepare(&md, &title, input.parent()) {
        Ok((path, page)) => {
            println!("paper {:.1} x {:.1} mm, margins {:.1}/{:.1}/{:.1}/{:.1} mm", page.width, page.height, page.top, page.right, page.bottom, page.left);
            #[cfg(target_os = "macos")]
            match mac::page_count(&path) {
                Ok(n) => println!("print job ready: {n} page(s)"),
                Err(e) => {
                    println!("print job failed: {e}");
                    return 1;
                }
            }
            if std::env::var_os("MW_KEEP_PRINT").is_some() {
                println!("kept {}", path.display());
            } else {
                let _ = std::fs::remove_file(&path);
            }
            0
        }
        Err(e) => {
            println!("couldn't lay out the pages: {e}");
            1
        }
    }
}
