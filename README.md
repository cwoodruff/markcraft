# MarkCraft

A calm Markdown editor that formats as you write. Edit in the formatted view,
Source Code Mode or side by side; browse a folder of articles in the sidebar;
export to PDF, Word and HTML. Built in Rust with eframe/egui.

## Build and run

You need Rust (from https://rustup.rs). Then, in this folder:

```
cargo run --release
```

`cargo test` runs the self-checks.

## Installers

See [INSTALLERS.md](INSTALLERS.md): `bash packaging/macos/build-dmg.sh` makes the
Mac disk image, and the GitHub workflow in `.github/workflows/installers.yml`
builds the Windows and Linux installers.

## What's where

| Path | What it is |
| --- | --- |
| `src/main.rs` | The window: title bar, tabs, sidebar, editors, menus' actions, settings |
| `src/live.rs` | The formatted (live) view: Markdown styling that stays editable |
| `src/highlight.rs` | Syntax colours for code blocks (127+ languages) |
| `src/edit.rs` | Text changes behind the Paragraph and Format menus |
| `src/menu.rs` | The commands and the native macOS menu bar |
| `src/files.rs` | The sidebar's folder / article list |
| `src/paste.rs` | Paste that keeps formatting (HTML / rich text to Markdown) |
| `src/titlecase.rs` | Capitalize Title in APA, AP, Chicago, MLA, AMA, Bluebook, NYT |
| `src/docmodel.rs`, `src/pdf_export.rs`, `src/docx_export.rs`, `src/export.rs` | Export to PDF, Word and HTML |
| `src/macos_open.rs`, `src/default_app.rs` | Opening files from Finder; "Make MarkCraft the Default for Markdown" |
| `vendor/genpdf` | A copy of the genpdf library with one fix (see `Cargo.toml`) |
| `assets/` | The app icon in every size (`cargo run --example make_icon` redraws it) |
| `packaging/` | Mac, Windows and Linux installer files |
| `tools/copy-source.sh` | Copies this source code to another folder |
| `tools/update-github.sh` | Copies it to `~/Git/markcraft`, commits and pushes to GitHub (`--release` also publishes installers) |
| `tools/trust-on-this-mac.sh` | Stops the first-open warning on your own Macs (see INSTALLERS.md section 5) |
