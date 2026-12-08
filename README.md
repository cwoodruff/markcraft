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

The first release, [MarkCraft 1.0.0](https://github.com/cwoodruff/markcraft/releases/tag/v1.0.0),
includes these installers:

| Platform | Installer |
| --- | --- |
| macOS (Apple Silicon and Intel) | [MarkCraft-1.0.0-macOS.dmg](https://github.com/cwoodruff/markcraft/releases/download/v1.0.0/MarkCraft-1.0.0-macOS.dmg) |
| Windows 10 / 11 | [MarkCraft-1.0.0-Windows-Setup.exe](https://github.com/cwoodruff/markcraft/releases/download/v1.0.0/MarkCraft-1.0.0-Windows-Setup.exe) |
| Debian, Ubuntu and similar (x86_64) | [markcraft_1.0.0-1_amd64.deb](https://github.com/cwoodruff/markcraft/releases/download/v1.0.0/markcraft_1.0.0-1_amd64.deb) |
| Other Linux (x86_64) | [MarkCraft-1.0.0-Linux-x86_64.tar.gz](https://github.com/cwoodruff/markcraft/releases/download/v1.0.0/MarkCraft-1.0.0-Linux-x86_64.tar.gz) |

See [INSTALLERS.md](INSTALLERS.md) for installation instructions and details on
building installers locally.

## What's where

| Path | What it is |
| --- | --- |
| `src/main.rs` | The window: title bar, tabs, sidebar, editors, menus' actions, settings |
| `src/live.rs` | The formatted (live) view: Markdown styling that stays editable |
| `src/highlight.rs` | Syntax colours for code blocks (127+ languages) |
| `src/diagram.rs` | Mermaid diagrams (C4 too), drawn with the merman library |
| `src/agent.rs`, `src/agent_panel.rs` | The AI assistant panel: Claude Code and Copilot over ACP, Ollama and oMLX over their local servers |
| `src/edit.rs` | Text changes behind the Paragraph and Format menus |
| `src/menu.rs` | The commands and the native macOS menu bar |
| `src/files.rs` | The sidebar's folder / article list |
| `src/paste.rs` | Paste that keeps formatting (HTML / rich text to Markdown) |
| `src/titlecase.rs` | Capitalize Title in APA, AP, Chicago, MLA, AMA, Bluebook, NYT |
| `src/docmodel.rs`, `src/pdf_export.rs`, `src/docx_export.rs`, `src/export.rs` | Export to PDF, Word and HTML |
| `src/macos_open.rs`, `src/default_app.rs` | Opening files from Finder; "Make MarkCraft the Default for Markdown" |
| `vendor/genpdf` | A copy of genpdf with PDF encoding and dependency compatibility fixes |
| `vendor/printpdf` | A copy of printpdf 0.3.4 adapted to use a current lopdf |
| `assets/` | The app icon in every size (`cargo run --example make_icon` redraws it) |
| `packaging/` | Mac, Windows and Linux installer files |
| `tools/copy-source.sh` | Copies this source code to another folder |
| `tools/update-github.sh` | Copies it to `~/Git/markcraft`, commits and pushes to GitHub (`--release` also publishes installers) |
| `tools/trust-on-this-mac.sh` | Stops the first-open warning on your own Macs (see INSTALLERS.md section 5) |
