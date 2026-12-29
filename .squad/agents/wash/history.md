# Wash — History

## Core Context

- **Role:** Platform and Integrations Engineer
- **Joined:** 2026-12-23

## Learnings

<!-- Append new learnings below -->

- 2026-12-28: CI test gate added (`test.yml`, called by `installers.yml`); not yet run on GitHub. Baseline at 6127dc0 on macOS, outside the sandbox: 92 passed, 1 failed (`math::tests::twenty_inline_equations_are_quick`: about 3.5 s against a 0.5 s limit in a debug build; about 0.3 s at opt-level 2).
- The macOS spell tests need the system spell service, which the Claude command sandbox blocks (error 159): 6 false failures there. Run the suite outside the sandbox. TMPDIR differs outside it, so use absolute paths.
- PDF tests on Linux need `fonts-liberation`. `git::tests::reads_a_real_repository` returns early without a git identity, so CI sets one.
- Expected Windows failures from reading the code: the `instance` test compares `/tmp/...` with drive-prefixed paths; the git test expects LF after `git restore`, but autocrlf gives CRLF.

- 2026-12-28: `[profile.test]` (opt-level 2, debug assertions and overflow checks on) added to Cargo.toml, uncommitted. It does not make `twenty_inline_equations_are_quick` reliable: about 0.31-0.39 s when the Mac is quiet, 0.61-0.95 s when it is busy, against a 0.5 s limit. Turning the debug checks off barely helps. This corrects the earlier "about 0.3 s" note, which was a quiet-machine figure.

- 2026-12-28: `src/safe_write.rs` on Windows now reads, sets and compares the owner and integrity label with the DACL (pending Mal's re-review; Windows behaviour not yet run anywhere). From Microsoft's docs: creating a file grants every right requested on that handle, WRITE_OWNER included; reading a label needs only READ_CONTROL, setting the owner or label needs WRITE_OWNER; set the DACL along with an owner, or OWNER RIGHTS entries are switched off.
- While others edit the tree, test one file as HEAD plus that file: a snapshot of `src/` can catch a half-finished edit.

## Learnings (1.2.4: Auto Save after a failure, assistant changes and tabs)
- A document's identity is its `draft_id` (kept through tab moves, Save As, untitled; `load()` into a tab makes a new one). The assistant's `Aim` (agent_panel.rs) records which document a turn, an ACP connection and each proposed change belong to; anything the assistant writes must go through `agent_change`, never `agent_apply` (front document only).
- Auto Save (timed and on close) is `auto_save_now`; failures are held in `Drafts.failed` by path and text fingerprint. Any new code that saves a document should call `save_failed` / `save_worked`.
- `App::for_test()` makes `drafts_tick` return before Auto Save, and rfd dialogs can't run in tests: test `auto_save_now` instead.
- When testing Auto Save with a wrong write to disk, check the file before Auto Save runs: it can write the right text back and hide the bug.

- An agent's direct write to a file goes into the document automatically only if the document equalled the file's previous contents (modulo CRLF); otherwise it waits as a card. "The agent was sent the unsaved text" is not proof that its version contains it.
- `Drafts.failed` is keyed by draft id (not path: one file can be in two tabs). `change_tab` replaces any tab's text with undo; File History keeps its document's draft id and uses it.
- The scratchpad is shared between agents: work in an own named folder and delete only that.


### 2026-12-28: Windows access-rule tests on the build server
- The GitHub Windows runner's TEMP gives new files and folders their rules (SYSTEM, Administrators, user: F) without the inherited mark (I), so `icacls /inheritance:r /grant:r` leaves full access in place. Run `/reset` first, and assert the rules left. `safe_write.rs` tests use the `only` helper for this.
- A Windows file can be deleted with DELETE on the file or DELETE_CHILD on its folder. Opening the file with DELETE accounts for both, and matched what a rename over it really did.
- In a folder with only (RX,W), a new temporary file can't be deleted again, so the no-delete check must come before making one.


### 2026-12-28: Leftover temp files, add-only folders, Hidden flag (1.2.5, not yet reviewed)
- Windows' file copy gives the temp file the document's old date for a moment, so a leftover's age needs both the time in its name and its modified time.
- Short temp names look like `.profile`. They count only where a long name doesn't fit, with 8 or more characters, and when the time in them matches the modified time.
- macOS: `access(folder, _RMFILE_OK)` sees a folder's own no-delete rule and the append-only flag, but not an inherited `deny delete,file_inherit` rule. Read the folder's access list for that.
- ExFAT on macOS: renaming a dot file to a name without a dot clears Hidden, so the flag is set again after the rename. Only a disk image shows this.
- `flock` on a file stays held while a parallel test is starting a program (fork before exec). Tests must call `unlock()`, not just drop the file.
- hdiutil with an ExFAT volume name over 11 characters fails, silently with `-quiet`.
- To see the recovery window without touching real settings: a temporary HOME, `MW_DRAFTS_DIR`, `MW_DEMO_SELECT=0,1 MW_DEMO_CMD=RecoverDrafts` and `--screenshot`.


### 2026-12-28: Leftover cleanup, round 2 after Zoe (1.2.5, not yet reviewed)
- File ownership proves nothing on network disks or `noowners` mounts: everything shows as the user's own. `owners_count` in safe_write.rs lists the disks to trust; anything unknown is a no.
- `clear_with` and `write_steps` take their steps as arguments, so tests can force a failing delete, a foreign owner or a file made mid-save.
- In tests, `drafts_window`, `drafts_start` and `open_drafts` use the real Drafts folder, even with `App::for_test()`. Run them through `in_own_home` (extras.rs tests), which restarts the test with a temporary home.
- egui 0.37 panics if a frame's `textures_delta` is dropped: call `out.textures_delta.clear()` after `ctx.run_ui`.
- $TMPDIR is shared between agents too: another agent's `mut.py` replaced mine. Keep scripts in the worktree's own `target/`.


### 2026-12-28: Quitting on the Mac (1.2.4, awaiting Mal's re-review)
- A quit reaches the app two ways: `terminate:` (Cmd+Q) and, for the Quit event (Dock, logout), `applicationShouldTerminate:` directly. Test both. With a file dialog open, `terminate:` spins the run loop before asking the delegate, winit's queued events run and winit panics, so `terminate:` itself has to be caught.
- Calling `drawRect:` on winit's view runs a whole eframe frame synchronously (only `logic` when the window isn't visible). Find the view with `isKindOfClass:`: AppKit can put an observer class in front, so its class name isn't "WinitView".
- Save and print panels have `preventsApplicationTerminationWhenModal` set: AppKit refuses the Quit event itself while they're open. Open panels don't.
- eframe doesn't show input it's holding, but `raw_input_hook` sees all of it, also in logic-only frames.
- Real-window tests need to run outside the Claude sandbox (it blocks the window server). A synthetic Cmd+Q does nothing while the app isn't active: check `keyWindow` before trusting such a run.


### 2026-12-28: Leftover cleanup, round 3 (1.2.5, partly open)
- A synced folder (Dropbox and the like) passes both the owner and the disk check, so neither proves that this computer made a leftover. The fix (a random part in the temp name plus a local record) is designed but not built: it contradicts Zoe's `interrupted_saves_are_cleared_at_start_up_and_after_a_save`, and the coordinator has to decide on that test first.
- Recovered text in Drafts is named `left-<id>.md`, so it's known without its `.info` note. `DraftInfo.unfinished` is the flag to test, not `left_in`.


### 2026-12-28: Leftover cleanup, round 4: made on this computer (1.2.5, not yet reviewed)
- Built (replaces "designed but not built" above): `src/made_here.rs` notes each session in `Sessions/` beside the settings. `clear_made_here` is for document folders; `clear_leftovers` is only for MarkCraft's own folders and doesn't ask who made a file.
- Tests record a session with `made_here::note_for_test(&sessions_dir().unwrap(), number, here)` inside `in_own_home`; it refuses folders outside the temporary one. `leave_from(folder, text, Some(number))` leaves a matching file.
- A test that expects a file to stay proves nothing if its name is from an unknown session: give it a known one.
- To try a change to a test without applying it, copy src, assets, vendor, packaging, build.rs and the Cargo files, with `cp -cR target/debug` as the copy's target. The sandbox refuses to copy `.mcp.json`.

### 2026-12-28: temp-files, round 5 (double-click, dates, session race, open drafts)
- A confirmation in the centred recovery window moves up or down as it grows, never sideways: keep what deletes in another column (right) than the button that asked (left). Test with two press/release pairs across the button's height, since only its lower part overlapped.
- `UNIX_EPOCH.checked_add` isn't enough for dates from files: a date near the maximum still overflows at the next sum.
- A lock file must be locked before it gets its name (make `session-<id>.new`, lock, rename), or a window that sweeps unheld files removes it in between. A race test needs threads that sweep all the time; starts alone missed one wrong order.
- `App::recoverable` leaves out drafts by the ids of open tabs, not by process id: a crashed window can have had the same process id.

### 2026-12-28: temp-files, round 6 (row double-click, smallest window)
- When a list row goes, the next one's buttons come under the pointer. `drafts_window` disables the rows' Delete and Recover for 0.6 s, and up to 2 s while the pointer is within 12 points of the click. egui never makes a click of a press that began on a disabled button. The wait is in egui's memory, not in App, and the keyboard doesn't start it.
- The recovery list's height is the window's minus 268 points (the rest needs at most 242). Measuring the rest from the last frame gave wrong values (even negative), because the window's size lags its contents.
- Two guards that cover each other hide a missing one: give each a test case only it catches.


### 2026-12-28: The equation timing test runs alone in CI (worktree branch `fix/math-ci`, awaiting Mal)
- `cargo test -- --exact --skip <full name>` leaves out exactly one test. `cargo test -- --exact <wrong name>` runs zero tests and exits 0, so the CI step also requires "1 passed" in the result line.
- Alone on GitHub at 05865a2, against the 0.5 s limit: macos-15 0.41-0.46 s, ubuntu-22.04 0.36-0.44 s, windows-latest 0.57-0.77 s (varies by machine). Windows needs Inara's speedup to pass.
- On Windows, Git Bash puts its own `whoami` before Windows' one, which the save tests call; keep the main test step on the default shell.
- In zsh, `$C:refs/...` applies the `:r` modifier; write `"${C}:refs/..."`.

### 2026-12-28: What driving the real app on Windows taught (05865a2, GitHub windows-latest)
- A `MessageBoxW` opened from a frame just after restoring a minimized window can exist but stay HIDDEN, with the main thread inside `MessageBoxW` and one core at 100%. `ShowWindow` from outside makes it usable. When it is the foreground window it takes keys: "n" answered Don't Save unseen. Always check that a question is visible, not just that a `#32770` exists.
- Typed letters go missing in bursts about every 4 to 5 s at 4, 8 and 12 keys/s on 05865a2, and in the old build too. Not compared with v1.2.3 (run cancelled). The Mac check could not test this: its driver types on the app's own main thread.
- Signing out (simulated with WM_QUERYENDSESSION and WM_ENDSESSION): no question, the file is not saved even with Auto Save on, the last draft is what remains.
- GitHub's Windows screen is 1024x768: move the window inside it before clicking its caption buttons.
- Job logs of a cancelled run can still be read through the API; its artifacts may be missing.

### 2026-12-28: line-endings, quit held up by a waiting card
- `endings_to_put_back` (asks before a quit) and `agent_settle_file` (does the putting back) must agree on what is put back: both now use `change_waits` in agent_panel.rs. A question that holds up a quit has to share its test with the code that settles it.


### 2026-12-28: 1.2.6 items 1, 2, 5 and 7 (awaiting review; sign-out not yet run on Windows)
- `cargo check --locked --target x86_64-pc-windows-msvc` works on this Mac (use a CARGO_TARGET_DIR of its own; outside the sandbox if a crate has to be downloaded). It type-checks the Windows code without a build server.
- A frame runs `raw_input_hook`, `logic`, then `ui`: what `ui` takes in is in the drafts only after the next frame's `logic`.
- `sessions()` always counts this process's own id as running. To test "the next start", rename the lock file to another id and change `owner=` in the draft's note.
- Don't settle line endings before a session is deleted: the note would go into the session that's going.
- Tests with app-wide quit flags must take the turn (`my_turn`) in macos_open.rs, or they answer another test's quit.

- 2026-12-28, 1.2.6 drafts revision: a test for "Auto Save would write now" needs one drawn frame after the assistant's turn ended; without it the 3 s wait restarts in the closing frame and the test passes with the safeguard removed. Remove each safeguard once to find such tests.
- An assistant that fails to start leaves its `watch` set with nobody at work (`agent_watches` true, `agent_works_on` false). A change it left may still be unnoticed.
