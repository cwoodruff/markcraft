# Squad Decisions

## Active Decisions

### 2026-12-28: Lasting rules (summary)

The entries below give the detail and the reasons.

- Documents, recovery drafts and settings are saved through `src/safe_write.rs`, never with a bare `std::fs::write`.
- A save never drops or widens a file's access rules. If they can't be kept exactly, the file is written in place.
- An assistant change belongs to one document, the one it was made for, whichever tab is in front.
- Words the user typed are never dropped without asking. The known exceptions are listed under "Assistant changes, Auto Save and File History".
- Closing or quitting never drops text without asking, or saving with Auto Save.
- A file keeps its own line endings. Documents are written with `App::write_doc`, never by writing `text` to the file directly.
- A git command started without a window must not be able to wait for an answer.
- No release without passing tests on macOS, Windows and Linux for the same commit. The user's one exception, for 1.2.4 and 1.2.5 only, is under "The equation timing test only warns".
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
- A crash can leave a private temporary file behind. Since 1.2.5 leftovers are cleaned up and the macOS Hidden flag is kept (see "Leftover temporary files, recovery and the Hidden flag"). Syncing happens on the UI thread. If the document was deleted, a retry makes an ordinary new file.

#### Still open

- No file with a real central access policy has been tested.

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
- A test left out of the main test step must be run by another step that fails when it doesn't run. The equation timing test is the only one (see its own entry).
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

### 2026-12-28: The equation timing test only warns, for 1.2.4 and 1.2.5 only

**By:** the user. Built by Wash. **Final verdict (Mal):** APPROVE.

#### Rule

- `math::tests::twenty_inline_equations_are_quick` runs in its own CI step on macOS, Windows and Linux, because other tests running beside it slowed it down. If it fails, CI only warns.
- This covers 1.2.4 and 1.2.5 only. 1.2.6 needs Inara's speedup or a new decision from the user.
- When the speedup is in, remove `continue-on-error`, the warning step and the matching texts.
- The test, its 0.5 s limit, `[profile.test]` and plain `cargo test --locked` are unchanged.
- Every other test still blocks on all three systems. CI also fails if the timing test is renamed, removed or ignored.
- Any failure inside that one test, a rendering error included, is only a warning. The coordinator accepted that as part of the user's decision.

#### Replaced

- First the user had the test run alone but still block. Then a failure only warned on Windows, for 1.2.4. The warning on all three systems replaces both; the separate step stays.
- This closes the earlier open point about the test failing in CI.

#### Still open

- GitHub had no branch protection on main at the review, so a red run doesn't stop a merge there. Requiring the three test jobs is the user's decision.

### 2026-12-28: Closing and quitting never drop text without asking

**By:** Kaylee; revised by Wash, then Zoe. **Final verdict (Mal):** APPROVE for 1.2.4.

#### Rule

- Closing or quitting never drops text without asking, or saving with Auto Save. Input received before it goes into the document first.
- On the Mac, quitting goes through `applicationShouldTerminate:`, added to winit's delegate, and then the normal close path.
- A window that isn't drawn runs only `App::logic`, so a close is also handled there (`close_unseen`). Any new reason to ask must work from both.
- If the window can't be shown, a second try 10 s or more after the first goes through, with the drafts kept.

#### Rejected and fixed

- First review: input just before a quit could be lost, drafts could miss the last seconds, and quitting with a file panel open could crash. Fixed by Wash.
- Second review: closing a minimized window skipped the question. Fixed by Zoe.

#### Accepted limits

- Input a hidden window hasn't taken in is lost if the 10 s limit is used.
- Leftover input that wouldn't change the text can bring a clean minimized window back before it closes.
- On Wayland, and where an X11 window manager refuses, MarkCraft can only ask for attention.
- A quit is ignored while a file panel is open over unsaved text.

#### Still open

- Mal required a real Dock quit and a real Mac logout with unsaved text before release. The session handoff says nobody has tried them.
- Signing out of Windows closes MarkCraft without asking; the last few seconds typed can be lost, also with Auto Save on. It was listed as a known issue in 1.2.4. The fix was planned for 1.2.5 and is now on the 1.2.6 list.

### 2026-12-28: A file keeps its own line endings

**By:** Kaylee; revised by Wash. **Final verdict (Mal):** APPROVE for 1.2.5.

#### Rule: documents

- The editor's text, and everything compared with it, has `\n` only. Text from a file, git or an assistant goes through `line_endings::plain`. Lone `\r`, a BOM and a missing final newline are kept.
- `App::write_doc` puts the document's own line endings back and saves through `safe_write`.
- Line endings belong to the document (by draft id) and follow it across tabs, Save As and drafts. Reading the file again takes the file's current ones. New documents have `\n`.
- In mixed files, a line that was there keeps its ending. New and edited lines get the file's most common one (`\r\n` on a tie).

#### Rule: assistants that write the file themselves

- Each file has one record (`Due` in `src/agent_panel.rs`), shared by all sessions. `App::agent_settle` is the only place that decides, once no agent is at work on the file and none of its changes waits.
- What is put back is measured against the file's bytes when the turn starts, or as last saved during it. If the assistant kept those endings, nothing is converted and nothing is said.
- If a text change was kept, the file gets its endings back, with a note in the panel. Only the file's own current text is rewritten, never the editor's unsaved text.
- If only the endings changed in the whole turn, the document takes them over.
- Reject restores the bytes last saved. They are fixed on the card when the change is noticed.
- What can't be done yet (locked file, text someone else wrote) is tried again at the next save or question. A record is dropped once nothing is due or waiting on it; text someone else wrote since means nothing is due.

#### Rule: leaving MarkCraft

- Every route on which closing is certain calls `agent_closing()`, which looks at the agents' files itself. Never call it where the person may still choose Cancel, because it stops the agents.
- A file that can't be written never holds up closing.

#### Replaced

- Kaylee's first version decided at the end of the turn and measured against the document's endings. Her later entries replaced both.

#### Rejected and fixed

- A change waiting as a card held up a quit or logout. Wash fixed it: `agent_settle_file` and `endings_to_put_back()` now share one test, `change_waits`.

#### Accepted limits

- A quit that goes through after 10 s because the window can't be shown, and a session deleted within 0.4 s of its assistant's last write, don't put line endings back. Mal had asked for fixes; the coordinator relayed these as accepted for 1.2.5.
- Asking an assistant to change text and convert line endings in one step has the conversion undone, with the note.
- A record is lost when the app crashes, or quits while the file is locked.
- Behind an open file dialog, a quit is ignored while endings are due. A change made after the dialog opened isn't noticed there, and the file keeps the agent's endings.

### 2026-12-28: Leftover temporary files, recovery and the Hidden flag

**By:** Wash; revised by Zoe. **Final verdict (Mal):** passed as part of the 1.2.5 release review.

#### Rule: cleaning up

- Only files with our exact name, owned by the user, over a day old by both name and modified time, and not made by a running MarkCraft are touched.
- MarkCraft looks in its settings and Drafts folders at start-up, and in a document's folder after a save there (at most once an hour per folder), in the background and never in subfolders.
- In a document's folder, only a leftover this computer's MarkCraft made is touched. Each run writes a note in `Sessions/` that proves it; the raw computer id is never stored. No note, a damaged one, another computer's, or a 1.2.4 name means the file stays. MarkCraft's own folders also accept 1.2.4 names.
- Only disks whose owners can be trusted are touched: local, non-removable APFS or HFS+ that doesn't ignore owners, listed local Linux file systems, and fixed Windows drives with access rules. When unsure, the file stays.
- Possible document text is copied to Drafts as a new private file and synced, folder included, before the original is deleted. If anything fails, the original stays. Two copies are acceptable, none is not.
- Only empty files and recognisable settings or draft notes are deleted outright.
- If the temporary name format changes, `temp_name`, `parse_temp_name` and `is_short_name` must change together.

#### Rule: recovery

- Text from interrupted saves is offered at every start until it is recovered or deleted. It can't expire before it has been seen; the 14 days count from the last time it was seen.
- Recover never deletes a draft it couldn't read; it shows the error.
- The list leaves out drafts of text open in this window or belonging to another running window. A draft's owner note is written before its text.
- In a confirmation shown in place, the button that deletes is in another column than the one that asked, so a double-click can't confirm.
- A session lock file is made under another name, locked, then renamed.

#### Rule: macOS

- A new document in a folder that doesn't allow deleting is written directly, and only if no file has that name.
- Saves keep the Hidden and no-dump flags. A flag that can't be kept never fails a save. This replaces the earlier trade-off that Hidden is lost.

#### Rejected and fixed

- A double-click on Recover for an unreadable draft could recover another one, and a draft briefly had no owner. Zoe revised both.

#### Accepted limit

- A clock set wrongly ahead can expire already seen text early. Mal left this for the coordinator to confirm; no entry records an answer.

### 2026-12-28: Git commands without a window can't wait for an answer

**By:** revised by Zoe. **Final verdict (Mal):** APPROVE of the whole 1.2.5 release at a4274b6.

#### Rule

- A git command that may ask for a password keeps its window.
- Background: in 1.2.4 on Windows, 8 to 10% of typed letters went missing in tests. The suspected cause was the console window of the git check that runs about every 4 s; it was unconfirmed when recorded.
- Every git command started without a window goes through `unseen()` in `src/git.rs`, which sets `GIT_ALLOW_PROTOCOL=none` for that process only. The check about every 4 s stays windowless.
- Accepted by the coordinator for 1.2.5: a partial clone shows a message on every system, where git used to fetch silently on Mac and Linux.

#### Rejected and fixed

- In a partial clone, reading commands without a window could call ssh and freeze MarkCraft unseen. The guard fixes that.
- The release notes didn't mention Dropbox and other shared folders, which the user had asked for. They now do.

### 2026-12-28: Design: assistant API keys live only in the system password store

**By:** Mal. **Status:** design, not yet implemented when recorded. Written for 1.2.5; API keys are on the 1.2.6 list.

- Keys for local model servers are stored only through one module (`src/keys.rs`) using `keyring` 4.2 with its default `v1` feature: macOS login Keychain, Windows Credential Manager, Linux Secret Service.
- A key is never in `AgentDef`, `agents.json`, `agent-sessions.json`, an error, a log or an agent program's environment. The key type prints as "hidden".
- One entry per assistant name plus normalized server address. Changing the address never carries the key over.
- A server is first asked for its models without a key. The key is read and sent only after a 401 or 403, and never when the server identifies itself as a different product. No redirects are followed with a key.
- With no store, or a refused one, the key is kept in memory for this run only, and the panel says so. There is no file fallback.
- Every store call runs off the UI thread, one at a time.
- Map store errors to our own words and check a key's characters before use: `keyring` and `ureq` errors can carry the secret.
- Trade-offs: ad-hoc signed Mac builds ask for Keychain access again after each update, and only Developer ID signing fixes that. Do not open the item to all apps to avoid the prompt. On Windows, credentials can roam with a roaming profile.

### 2026-12-28: Design: MarkCraft's own data is private, and new default assistants are offered once

**By:** Mal. **Status:** design, not yet implemented when recorded. Written for 1.2.5; private assistant chat files are on the 1.2.6 list.

- macOS and Linux: the settings folder, `Drafts` and `Pending` are 0700 and the files MarkCraft writes there 0600, checked at every start. On macOS, access lists that let others in are removed from them.
- Only things owned by the user are changed. Links inside the folders are not followed. The parent folder is never touched.
- New private files are created private (`safe_write::write_private`), not tightened afterwards.
- Working copies for untitled documents go in one randomly named 0700 folder per process in the system's temporary folder, not the shared `MarkCraft` folder.
- Windows: no access rules are changed. A test checks that ordinary other users have no access.
- `agents.json` gets an `offered` list of default assistants already added. A missing one is appended at the end, once, because conversations refer to assistants by position. An entry whose name already contains the new one's name counts as present.
- The updated list is saved only when the existing file was read successfully.

### 2026-12-28: Design: undecided assistant changes are kept as private records and asked about before leaving

**By:** Mal. **Status:** design, not yet implemented when recorded. Written for 1.2.5; the quit warning is on the 1.2.6 list.

- Covers changes an agent wrote to a document's own file that still wait and were not saved over since. Proposals that never reached the file, and untitled documents' working copies, are not covered.
- One JSON file per change in `Pending/` beside `Drafts/`, readable only by the user, with the owner process, order, file path, draft id, and the file's exact text before and after.
- It is written before the prompt goes to an agent that can write the file ("armed"), completed when the change is noticed, and removed when the change is decided, when MarkCraft saves over the file, or when the turn ends with no change.
- The original is written back only if the file still has exactly the recorded "after" text. Otherwise, or when only an armed record exists, it can only be opened as a new document.
- Reject writes the file first and removes the record second.
- The question comes before Auto Save and before "Save changes?". It applies to Quit, closing a window, closing a document and deleting a conversation.
- A record whose owner is still running is never offered in another window. One window at a time runs recovery, under a lock. Records are never removed by age.
- The Mac quit handler this design needs shipped separately (see "Closing and quitting never drop text without asking").

### 2026-12-28: Session handoff: 1.2.4 and 1.2.5 are released; open work for 1.2.6

**By:** squad (coordinator)

**State.** v1.2.4 (299f96c) and v1.2.5 (895c980) are published with four installers each. PRs #10, #11 and #12 are merged, #9 is closed. Nothing is running. 1.2.6 has not started.

**Waiting for the user**
- Whether 1.2.6 should be only Mac signing plus the fixes that protect people's text, with the rest in 1.2.7. The coordinator suggested it; the user has not answered.
- The five signing secrets on GitHub (INSTALLERS.md section 5): MACOS_CERT_P12, MACOS_CERT_PASSWORD, APPLE_ID, APPLE_TEAM_ID, APPLE_APP_PASSWORD. The user enters them and says when they're in; then Wash makes a signed test build, checks that it opens without a warning, and updates the install instructions and notes.
- A real quit from the Dock and a real Mac logout with unsaved text have not been tried by anyone.

**User decisions still in force**
- The equation timing test only warns on all three systems, for 1.2.4 and 1.2.5 only. The limit stays 0.5 s. For 1.2.6 it needs Inara's speedup or a new decision from the user.
- The user wants small scope and minimal testing; the last releases took too long.

**Open, protects text:** Windows sign-out closes without asking (Wash's plan: handle WM_QUERYENDSESSION, write drafts, keep the session lock, no question); short-word text loss; text declined with Don't Save still listed as a draft; outdated draft after save then quit; crash-safe exports (Inara); quit warning for undecided assistant changes, also after a crash; line-ending limits (quit after 10 s, session deleted within 0.4 s).

**Open, features and the rest:** Inara's math speedup; math rendering fixes; MTPLX in the assistant list with an editable address; API keys for MTPLX, Ollama and oMLX (the Keychain prompt note needs a signed build first); private assistant chat files; Zoe's new tests for main.rs, files.rs and print.rs; Git and cmd launches that still open a console window; INSTALLERS.md:172 wording.

**Open, small, from Mal's 1.2.5 review:** a stray CR before a Windows line ending is lost in recovered text; an interrupted draft note can be offered as a draft, because is_our_own_data doesn't know `endings=`; in question.rs, remove the hook through a drop guard and check visibility at each key. Also: orphan .info note after a crash; put-back note shown in the wrong session; second click after the recovery window closes; other hidden message boxes after restore; the Windows key check's script should wait for its second window.

**Housekeeping left**
- Uncommitted in the main checkout: .squad histories, lockouts.json, and this inbox, which Scribe still has to merge.
- The main checkout is on ci-tests-and-safe-saves (48effd6), behind main.
- Merged worktrees can be removed: line-endings, temp-files, mac-quit, typed-letters, math-ci, release-125, windows-close, and zoe-win/wt in the scratchpad. mac-quit and typed-letters hold uncommitted originals of fixes that shipped in 1.2.5.
- try/wash-windows-close can be deleted on GitHub, but its wintest/drive.py harness isn't in saved-work: copy it first if the sign-out fix needs it.
- Keep .claude/worktrees/saved-work/inara-math-speed: it's the only copy of Inara's speedup.

## Governance

- All meaningful changes require team consensus
- Document architectural decisions here
- Keep history focused on work, decisions focused on direction
