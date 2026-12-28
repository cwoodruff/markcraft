# Squad Decisions

## Active Decisions

### 2026-12-28: Lasting rules (summary)

The entries below give the detail and the reasons.

- Documents, recovery drafts and settings are saved through `src/safe_write.rs`, never with a bare `std::fs::write`.
- A save never drops or widens a file's access rules. If they can't be kept exactly, the file is written in place.
- An assistant change belongs to one document, the one it was made for, whichever tab is in front.
- Words the user typed are never dropped without asking. The known exceptions are listed under "Assistant changes, Auto Save and File History".
- No release without passing tests on macOS, Windows and Linux for the same commit.
- Tests are not skipped, and their limits and assertions are not loosened, to get a pass.
- MathJax is changed only through `vendor/mathjax/build/faster.mjs`, never by editing the bundle.

### 2026-12-28: Documents, drafts and settings are saved with safe_write

**By:** Kaylee; revised by Wash, then Inara. **Final verdict (Mal):** APPROVE for 1.2.4.

#### Rule

- Documents and recovery drafts use `safe_write::write`. Settings (`state.txt`, `agents.json`, `agent-sessions.json`) use `safe_write::write_if_changed`.
- A save writes a temporary file in the same folder, syncs it, then renames it over the original. It follows symlinks and refuses read-only files.
- On every platform a save carries the access rules over exactly, or writes the file in place:
  - macOS: owner, group, mode and access list. The temporary file is created without the folder's inheritable access list.
  - Linux: owner, group, mode and ACL.
  - Windows: owner, integrity label, DACL and central access policy.
- Writing in place is allowed only when the file can't be replaced (such as permission denied, unsupported or busy) or its access rules can't be kept. It is never done after an out-of-space or I/O error.
- `ReplaceFileW` is not used, because it moves the document away before moving the new one in.
- Exports, the example theme, caches, logs and brand-new empty files may keep `std::fs::write`.

#### Replaced

- Kaylee's first version let settings use `std::fs::write`; they now use `safe_write`.
- Her second version left open that macOS could gain an inherited folder access list on save; that is closed.

#### Rejected and fixed

- First review: on Windows only the DACL was kept, so the owner and integrity label could change. Fixed by Wash.
- Second review: the central access policy (`SCOPE_SECURITY_INFORMATION`, 0x40) was not read. Fixed by Inara.

#### Accepted trade-offs

- A save breaks hard links to the document.
- Files whose owner can't be kept, and servers that refuse the policy query, are written in place without crash protection. Mal noted that preferring crash safety for files someone else owns would be the user's decision.
- The macOS Hidden flag is lost, and a crash can leave a private temporary file behind. Syncing happens on the UI thread. If the document was deleted, a retry makes an ordinary new file.

#### Still open

- No file with a real central access policy has been tested.
- Advisory: on macOS, the first save of a new document in a folder that allows adding but not deleting files leaves one hidden `.markcraft-*.tmp` copy.

### 2026-12-28: Windows tests for safe_write set up the access rules they test

**By:** Wash (test-only). **Final verdict (Mal):** APPROVE.

- On the Windows build server, files kept full access after `/inheritance:r`, so the save code was right to replace them. The test setup was wrong, not the save code.
- No production code changed and no assertion was removed or weakened. The three tests now also assert that exactly one access rule is left.
- All the module's tests passed on `windows-latest`. With the no-delete check removed, only the test for it failed.

### 2026-12-28: Releases are gated on tests for the same commit

**By:** Wash (gate) and Zoe (test setup); revised by Kaylee. **Final verdict (Mal):** APPROVE.

#### Rule

- `.github/workflows/test.yml` runs `cargo test --locked` on macos-15, windows-latest and ubuntu-22.04 for every branch push and pull request.
- `installers.yml` calls it as job `test`. The macos, windows, linux and release jobs all need it.
- Tag pushes don't trigger `test.yml` directly, so the tests run once per tag.
- Do not add `always()` or `!cancelled()` to those jobs' `if:`; it would bypass the gate.
- Tests are not skipped or relaxed to get a green gate.
- A test that can't run its check must fail in CI. Locally it may skip with a visible NOT TESTED note.

#### Rejected and fixed

- The second-copy test in `src/instance.rs` passed without checking anything when port 47917 was taken. With `CI` set it now fails and names the port. Assertions are unchanged.

### 2026-12-28: Assistant changes, Auto Save and File History

**By:** Kaylee; revised by Wash, then Inara. **Final verdict (Mal):** APPROVE for 1.2.4.

#### Rule

- An assistant change goes only into the document it was made for, even after a tab switch.
- An edit that may drop words the agent hasn't seen changes nothing. It waits as a card, marked unsaved (**Accept and Replace**), with the reason shown. This also covers automatic and already approved edits.
- What counts as seen is text the agent was given in full, or its own last text. A partial read, a selection or a section doesn't count.
- After a failed save, Auto Save doesn't retry or show the error again until the text changes or the user saves.
- A document whose Reject failed stays marked unsaved.

#### Rejected and fixed

- First review: a failed Reject with Auto Save on showed an error dialog on every frame. Mal also confirmed an older bug, accepted changes landing in whichever document was in front, and recommended fixing it in 1.2.4. Wash's revision covered both.
- Second review: edits sent through MarkCraft could drop unsaved words when the agent had seen only part of the text. Fixed by Inara.
- Mal approved two departures from his condition: the comparison uses the file as it was when the agent was asked, not as it is now; and an edit that keeps the added words needs no card.

#### Known limits

The assistant can still drop words without asking in two cases, both in the release notes:

- A short word it hasn't seen also appears elsewhere in the document.
- It was given the newer text but works from an older version, on disk or remembered. Mal judged this borderline, not a rejection, because it looks the same as deleting words on purpose.

### 2026-12-28: MathJax speed edits live in faster.mjs

**By:** Inara; revised by Kaylee. **Final verdict (Mal):** APPROVE for 1.2.4.

#### Rule

- MathJax's npm sources stay unmodified. `build.mjs` applies the edits in `vendor/mathjax/build/faster.mjs` while bundling, replacing JavaScript that is slow in Boa with equivalent plain code.
- Never hand-edit `mathjax.js.gz`. Change `faster.mjs` and rebuild.
- The build stops when a listed edit or a general rewrite doesn't match the expected number of times, or when a constructor could take more than three arguments.
- `math::tests::faster_mathjax_draws_the_same` holds hashes of SVG drawn by the unedited bundle. A new MathJax version may change them; `faster.mjs` may not.
- `src/math.rs` gives Boa's collector about 4 MB more headroom at start, for about 10 MB more peak memory.
- When MathJax is upgraded, check that no base class has moved outside the rewritten files and `core/Tree/`; the argument check wouldn't see it.

#### Rejected and fixed

- The general rewrites could stop matching without stopping the build. Kaylee added the counts and the argument check. The rebuilt bundle is byte-identical.
- On Mal's advice, `vendor/mathjax/LICENSE` now says the files are modified.

### 2026-12-28: 1.2.4 version bump and release notes

**By:** Wash; revised by Kaylee. **Final verdict (Mal):** APPROVE (condition met). Mal first rejected it with exact replacement wording, to count as approved without another review once that wording was in and nothing else had changed. The diff against the reviewed copies showed only his wording plus re-wrapped lines in the same bullets.

- The version bump passed as submitted.
- Three passages were too narrow or untrue: the known issue about dropped words and the closed-document sentence in `README.md`, and the known limits in `MECHANICS.md`. Scribe confirmed the corrected wording is in both files.

### 2026-12-28: Open point: the equation timing test failed in CI

**Flagged by:** Scribe, from Mal's review of the Windows test setup.

- `twenty_inline_equations_are_quick` failed on macOS and Windows in both of two CI runs, and on Linux in one of them. Measured against the 0.5 s limit: ubuntu-22.04 0.529 s and one pass; macos-15 0.743 s and 0.651 s; windows-latest 1.004 s and 1.188 s. Mal wrote that the fix is Inara's change, reviewed separately, and that CI stays red until it is in.
- No decision or review of that change was in the inbox at this merge. The test's limit in `src/math.rs` is still 0.5 seconds.
- Until it passes, the release gate blocks a release. The limit is not to be loosened to get a pass.

## Governance

- All meaningful changes require team consensus
- Document architectural decisions here
- Keep history focused on work, decisions focused on direction
