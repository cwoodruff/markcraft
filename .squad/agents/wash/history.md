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
