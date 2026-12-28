# Mal — History

## Core Context

- **Role:** Lead / Architect
- **Joined:** 2026-12-23

## Learnings

<!-- Append new learnings below -->

- 2026-12-28: Rejected the first macOS quit fix. In `App::ui` the close decision and save run before the editor applies that frame's input, so check input order, not only the dirty flag, in any close or save review. `App::ui` can be driven in tests with `egui::Context::run_ui` and `eframe::Frame::_new_kittest()`.

- 2026-12-28: eframe 0.37 runs only `App::logic`, not `ui`, for a minimized or covered window, and closes it if `logic` doesn't send `CancelClose`. Anything that must happen on close has to work from `logic` too. On macOS, winit's queued events panic inside AppKit's `terminate:` when a modal panel is open, before `applicationShouldTerminate:` is asked.

- 2026-12-28: Approved the user's Windows-only exception for the timing test and the 1.2.4 known issues (fix/math-ci). Remove the exception with the next speedup. The missing letters are probably git's console window (about every 4 s), not confirmed.

- 2026-12-28: Approved the timing test as warning-only on all three systems for 1.2.4 and 1.2.5 (user's decision, fix/timing-warning). This replaces the Windows-only exception. A separate step still fails the job if that test is renamed, removed or ignored.

- 2026-12-28: Rejected release/1.2.5 at de1df7b: in a partial clone git's reading commands (log --follow, show, cat-file, status) can call ssh, and they lost their console window. File History and the comparison run on the UI thread. Everything else passed, apart from the Dropbox limit missing in the README.

- 2026-12-28: Approved release/1.2.5 at a4274b6. Git commands without a window may not reach a remote (GIT_ALLOW_PROTOCOL=none), so a partial clone gets a message instead of an unseen password question. The new test still has to pass on Windows and Linux in the pull request's CI.
