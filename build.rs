//! Puts the MarkCraft icon and name inside the Windows program file.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    {
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("assets/icon.ico");
            res.set("ProductName", "MarkCraft");
            res.set("FileDescription", "MarkCraft");
            res.compile().expect("could not add the Windows icon");
        }
    }
}
