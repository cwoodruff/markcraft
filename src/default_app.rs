//! "Make MarkCraft the Default Markdown App" on each system.
//!
//! * macOS: sets MarkCraft as the handler for Markdown files directly.
//! * Windows: apps may not change defaults themselves, so this opens
//!   Settings > Default apps on MarkCraft's page (registered by the installer).
//! * Linux: `xdg-mime default markcraft.desktop text/markdown` for this user.

/// Returns a message to show the person.
pub fn make_default() -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        crate::macos_open::make_default()?;
        Ok("MarkCraft now opens Markdown files. Double-click any .md file to try it.".into())
    }
    #[cfg(target_os = "windows")]
    {
        let r = std::process::Command::new("cmd")
            .args(["/C", "start", "", "ms-settings:defaultapps?registeredAppUser=MarkCraft"])
            .spawn();
        match r {
            Ok(_) => Ok("Windows lets you choose this yourself: in the Settings page that just opened, \
                         set .md (and .markdown) to MarkCraft."
                .into()),
            Err(e) => Err(format!("Couldn't open Settings: {e}")),
        }
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let types = ["text/markdown", "text/x-markdown"];
        let status = std::process::Command::new("xdg-mime")
            .arg("default")
            .arg("markcraft.desktop")
            .args(types)
            .status()
            .map_err(|e| format!("Couldn't run xdg-mime: {e}"))?;
        if status.success() {
            Ok("MarkCraft now opens Markdown files.".into())
        } else {
            Err("xdg-mime couldn't change the default. Is MarkCraft installed (the .deb or install.sh)?".into())
        }
    }
}
