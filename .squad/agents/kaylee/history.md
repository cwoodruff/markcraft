# Kaylee — History

## Core Context

- **Role:** Rust Editor UI Engineer
- **Joined:** 2026-12-23

## Learnings

<!-- Append new learnings below -->

- 2026-12-28: Document and draft saves go through `src/safe_write.rs` (atomic replace). About 7 ms per 50 KB save on the Mac's SSD, because sync_all is a full drive flush; keep that in mind before calling it every frame.
- 2026-12-28: The `spell::tests::mac` tests fail inside the Claude command sandbox (no spell service) and pass outside it. `math::tests::twenty_inline_equations_are_quick` (0.5 s limit) fails in debug builds on this Mac without any change of ours.

- 2026-12-28: macOS folders with an inheritable access list apply it to new files even when created 0600; `openx_np` with ACL_FLAG_NO_INHERIT avoids that. On a full APFS disk `openx_np` can fail with ENOSPC and still leave the empty file behind, so remove it after a failure.
- 2026-12-28: Test save changes on small full disk images (HFS+, APFS, ExFAT) with `hdiutil`; it needs to run outside the command sandbox.

- 2026-12-28: In `safe_write`, the errors that allow in-place writing are an explicit list per platform (`can_overwrite`, `keep`); any other error is returned with the document untouched. `overwrite` never creates a file. On macOS and Linux the original stays open during a save, so its access rules survive a deletion mid-save.
- 2026-12-28: Path-length tests must resolve links first: macOS counts what `/tmp` stands for (`/private/tmp`) towards the 1,023-byte limit.

- 2026-12-28: `App::for_test()` (main.rs, tests only) makes an app without a window, native menu or the person's settings, so save, git and assistant logic can be tested end to end. Avoid paths that open an `rfd` dialog: it would block the test. `save_to` shows one; `write_to` returns the error instead.
- 2026-12-28: `math::tests::twenty_inline_equations_are_quick` can fail when other builds load this Mac (load average about 35); run it alone before blaming a change.

- 2026-12-28: `vendor/mathjax/build/faster.mjs` now counts every general rewrite (`expected`) and `checkArguments` stops the build if a constructor in the rewritten files or `core/Tree/` could use more than 3 arguments. A break-the-pattern proof should also break each alternative in a regex: `.search` in `hoistRegexes` matches nothing today. LICENSE preamble has the Apache 4(b) modification notice.

- 2026-12-28: (1.2.5, branch fix/line-endings, not yet reviewed) `src/line_endings.rs` is the one place for line endings: `plain` for text coming in, `App::write_doc` for documents going out. Endings are kept in `App::endings` by draft id, not in `Doc`, because existing tests build `Doc` with every field listed, so a new field would break them.
- 2026-12-28: Tests that touch drafts must run in a process of their own with `MW_DRAFTS_DIR` set: `drafts_dir()` is otherwise the person's real Drafts folder, and listing sessions there deletes leftover session files. See `a_recovered_draft_keeps_its_line_endings`.
- 2026-12-28: To check that tests don't depend on git's autocrlf, point `GIT_CONFIG_GLOBAL` at a file that sets it. `GIT_CONFIG_COUNT` overrides even a test repository's own setting and fails `reads_a_real_repository` for the wrong reason.

- 2026-12-28: On macOS, Cmd+Q, Dock Quit and logout send `terminate:`; winit 0.30 has no `applicationShouldTerminate:`, so `close_requested` never fires for them. `src/macos_open.rs` adds it (branch fix/mac-quit). `App::asks_before_closing` is the one place for reasons to ask; each reason also needs its question in `ui`'s closing block.
- 2026-12-28: `rfd::MessageDialog` without a parent uses CFUserNotification on macOS: it's drawn by another process, the main thread stands still, and `NSApp.modalWindow` is nil. File panels do run in-process and set `modalWindow`.
- 2026-12-28: eframe runs `App::logic` but not `App::ui` while the window is minimized or fully covered, so drafts and Auto Save (both in `ui`) stop until it is seen again.
- 2026-12-28: To drive a real copy without touching the person's: separate bundle id, own HOME and CFFIXED_USER_HOME, `--new-window` (skips port 47917), and a small dylib via DYLD_INSERT_LIBRARIES that sends events and answers CFUserNotificationDisplayAlert. Needs to run outside the command sandbox.

- 2026-12-28: Line endings an agent changes are decided only in `App::agent_settle`, from one `Due` record per file. Deciding at each 400 ms check was wrong: the same edits gave different results depending on how they fell into checks. Decide such things from the whole turn.
- 2026-12-28: In assistant tests the agent doesn't exist, so calling `agent_poll` before the assertion delivers "couldn't find the program" and the agent no longer counts as at work. Call `agent_settle` directly to test what happens during a turn.

- 2026-12-28: `$TMPDIR` differs inside and outside the command sandbox, so a script split over both must use full paths, and `cd X || exit 1`: a failed `cd` leaves the command running in the main checkout.
- 2026-12-28: What Reject writes belongs on the card (`disk_before`), fixed when the change is noticed. Looking it up later in shared state gave the wrong bytes once that state was refreshed or stale.

### 2026-12-28: Merging line endings with the quit fix (38dc99d)
- `agent_poll` runs from `ui`, so nothing about agents is noticed while the window is minimized or covered. Anything decided in `logic` must look for itself (`agent_look`).
- `KEEP_DRAFTS` in macos_open.rs is shared by all tests, and any test that runs `App::logic` can take it from another. New tests call `close_unseen` / `quit_asked` directly.
- Trying a quit in the real app: patch a throwaway copy with a thread that sends `terminate:` / `miniaturize:` / `performClose:` through `performSelectorOnMainThread`, run its binary directly with `--new-window` (no port), a temporary HOME and a small ACP script as the agent. It needs to run outside the sandbox (window server). Print file bytes with Python: zsh's `echo` interprets `\r`.

### 2026-12-28: Last line-ending round
- Two different questions: `endings_due()` = a record is unsettled (the agent wrote something); `endings_to_put_back()` = leaving would change a file. Only the second may hold up a quit.
- Put-back needs the file's exact bytes to be the agent's (`raw == d.last`); comparing texts blames the agent for another program's conversion.
- Tests that fake a Mac quit take turns inside `put_off_for_test` / `keep_drafts_for_test` (macos_open.rs, `my_turn`); other tests can't take those flags.

### 2026-12-28: Drafts and undecided assistant changes (1.2.6, not yet reviewed)
- `App::for_test()` counts as a screenshot run, so `drafts_off` is true and `drafts_tick` used to return before Auto Save: tests of the tick passed without testing it. With `drafts.dir` set it now runs. Break the safeguard once to see the test fail.
- `drafts_tick` (Auto Save) runs before `agent_poll` and `closing` in the same frame, so anything `logic` notices can be overwritten before it's asked about.
- Tests can answer "Save changes?" through `drafts.answer`; `close_folder` only takes files that exist (it resolves paths).

### 2026-12-28: 1.2.6 revision of signing, sign-out and line endings (r126/revision)
- Start boxes with `message_box()` / `file_dialog()` on App, so the drafts are current when they open.
- `agent_closing_unasked()` is for ends nobody was asked about; `agent_closing()` is for an ordinary close. Making the second behave like the first broke `a_change_that_still_waits_as_a_card_doesnt_hold_up_a_quit`: run the full suite, not just the targeted tests, before calling a change done.
- Break each safeguard alone and see a test fail before trusting its test.
- Windows harness: a window restored by another program can end up behind the runner's terminal, so clicks and keys go there. Check that MarkCraft is in front before typing, and keep a control without the sign-out.
- To check that tests don't touch the real settings folder, run the test binary with HOME set to an empty folder and look for files there afterwards.
