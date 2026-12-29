# Squad Decisions

## Active Decisions

### 2026-12-28: Lasting rules (summary)

The entries below give the detail and the reasons. **Look here first:** "User decision: 1.2.7: scope, and approval to merge and publish when ready", the other 1.2.7 entries after it, "1.2.8 list", "1.2.7 list, in order" and "1.2.6 retrospective: action items", all dated 2026-12-29.

- Documents, recovery drafts, settings and (since 1.2.6) exports are saved through `src/safe_write.rs`, never with a bare `std::fs::write`.
- A save never drops or widens a file's access rules. If they can't be kept exactly, the file is written in place.
- An assistant change belongs to one document, the one it was made for, whichever tab is in front.
- Words the user typed are never dropped without asking. The known exceptions are listed under "Assistant changes, Auto Save and File History" and "1.2.6: accepted limits".
- Closing or quitting never drops text without asking, or saving with Auto Save.
- A file keeps its own line endings. Documents are written with `App::write_doc`, never by writing `text` to the file directly.
- A git command started without a window must not be able to wait for an answer.
- No release without passing tests on macOS, Windows and Linux for the same commit. The user's exceptions cover only the equation timing test: 1.2.4 and 1.2.5 on all three systems (see "The equation timing test only warns"), and 1.2.6 on Windows and Linux (see "User decision: 1.2.6: the equation timing test").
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
- The example theme, caches, logs and brand-new empty files may keep `std::fs::write`. Exports could too until 1.2.6; that is replaced by "1.2.6: exports are crash-safe" (2026-12-29).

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

- A short word it hasn't seen also appears elsewhere in the document. (Narrowed in 1.2.6: see "1.2.6: short words, and line endings when nobody was asked".)
- It was given the newer text but works from an older version, on disk or remembered. Mal judged this borderline, not a rejection, because it looks the same as deleting words on purpose.

### 2026-12-28: MathJax speed edits live in faster.mjs

**By:** Inara; revised by Kaylee. **Final verdict (Mal):** APPROVE for 1.2.4.

**Update 2026-12-29:** since 1.2.7 the engine is QuickJS (`rquickjs`), not Boa; see "1.2.7: MathJax runs in QuickJS instead of Boa". The points below are corrected for that.

#### Rule

- MathJax's npm sources stay unmodified. `build.mjs` applies the edits in `vendor/mathjax/build/faster.mjs` while bundling, replacing JavaScript that is slow in QuickJS with equivalent plain code. The edits were chosen for Boa, the engine until 1.2.6. A few more edits tell `src/math.rs` what an equation defines.
- Never hand-edit `mathjax.js.gz`. Change `faster.mjs` and rebuild.
- The build stops when a listed edit or a general rewrite doesn't match the expected number of times, or when a constructor could take more than three arguments.
- `math::tests::faster_mathjax_draws_the_same` holds hashes of SVG drawn by the unedited bundle. A new MathJax version may change them; `faster.mjs` may not.
- Until 1.2.6, `src/math.rs` gave Boa's collector about 4 MB more headroom at start. That no longer applies.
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

**Update 2026-12-29:** this exception has ended. For 1.2.6 the user made a new decision; see "User decision: 1.2.6: the equation timing test" and "1.2.6: equation speedup and the timing step".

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

- Mal required a real Dock quit and a real Mac logout with unsaved text before release. The session handoff says nobody has tried them. Now item 15 on the 1.2.7 list.
- Signing out of Windows closes MarkCraft without asking; the last few seconds typed can be lost, also with Auto Save on. It was listed as a known issue in 1.2.4. Fixed in the 1.2.6 work; see "1.2.6: Windows sign-out keeps the drafts".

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

- Every route on which closing is certain calls `agent_closing()`, which looks at the agents' files itself. Never call it where the person may still choose Cancel, because it stops the agents. Since 1.2.6, ends nobody was asked about call `agent_closing_unasked()` instead; see "1.2.6: short words, and line endings when nobody was asked".
- A file that can't be written never holds up closing.

#### Replaced

- Kaylee's first version decided at the end of the turn and measured against the document's endings. Her later entries replaced both.

#### Rejected and fixed

- A change waiting as a card held up a quit or logout. Wash fixed it: `agent_settle_file` and `endings_to_put_back()` now share one test, `change_waits`.

#### Accepted limits

- For 1.2.5 only: a quit that goes through after 10 s because the window can't be shown, and a session deleted within 0.4 s of its assistant's last write, don't put line endings back. Mal had asked for fixes; the coordinator relayed these as accepted for 1.2.5. The 1.2.6 work fixes both.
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

#### Limit, not yet confirmed

- A clock set wrongly ahead can expire already seen text early. Mal left this for the coordinator to confirm; no entry records an answer. Open for the user: item 14 on the 1.2.7 list.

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

**By:** Mal. **Status:** design, not yet implemented when recorded. Written for 1.2.5; API keys moved to the carried-over part of the 1.2.7 list.

- Keys for local model servers are stored only through one module (`src/keys.rs`) using `keyring` 4.2 with its default `v1` feature: macOS login Keychain, Windows Credential Manager, Linux Secret Service.
- A key is never in `AgentDef`, `agents.json`, `agent-sessions.json`, an error, a log or an agent program's environment. The key type prints as "hidden".
- One entry per assistant name plus normalized server address. Changing the address never carries the key over.
- A server is first asked for its models without a key. The key is read and sent only after a 401 or 403, and never when the server identifies itself as a different product. No redirects are followed with a key.
- With no store, or a refused one, the key is kept in memory for this run only, and the panel says so. There is no file fallback.
- Every store call runs off the UI thread, one at a time.
- Map store errors to our own words and check a key's characters before use: `keyring` and `ureq` errors can carry the secret.
- Trade-offs: ad-hoc signed Mac builds ask for Keychain access again after each update, and only Developer ID signing fixes that. Do not open the item to all apps to avoid the prompt. On Windows, credentials can roam with a roaming profile.

### 2026-12-28: Design: MarkCraft's own data is private, and new default assistants are offered once

**By:** Mal. **Status:** design, not yet implemented when recorded. Written for 1.2.5; private assistant chat files moved to the carried-over part of the 1.2.7 list.

- macOS and Linux: the settings folder, `Drafts` and `Pending` are 0700 and the files MarkCraft writes there 0600, checked at every start. On macOS, access lists that let others in are removed from them.
- Only things owned by the user are changed. Links inside the folders are not followed. The parent folder is never touched.
- New private files are created private (`safe_write::write_private`), not tightened afterwards.
- Working copies for untitled documents go in one randomly named 0700 folder per process in the system's temporary folder, not the shared `MarkCraft` folder.
- Windows: no access rules are changed. A test checks that ordinary other users have no access.
- `agents.json` gets an `offered` list of default assistants already added. A missing one is appended at the end, once, because conversations refer to assistants by position. An entry whose name already contains the new one's name counts as present.
- The updated list is saved only when the existing file was read successfully.

### 2026-12-28: Design: undecided assistant changes are kept as private records and asked about before leaving

**By:** Mal. **Status:** replaced for 1.2.6 on 2026-12-29 by "1.2.6: drafts carry undecided assistant changes, and leaving asks about them". There is no `Pending/` folder or record format. Kept below for reference.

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

**Update 2026-12-29:** the scope question is answered and signing is postponed (see "1.2.6: scope, and Mac signing postponed"). The timing test has a new user decision. What is still open is on "1.2.7 list, in order", which replaces the open lists below.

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

### 2026-12-29: 1.2.6: what is final and what isn't

**By:** Scribe, from Mal's final verdict of 2026-12-29T11-53-17 (UTC) and the coordinator.

#### Final

- **1.2.6 is approved for the pull request at 91603b2 plus `.squad` files only (Mal).** Any other change needs a review, and code outside the tests, Cargo.toml, Cargo.lock, assets or vendor also a new Windows run.
- `windows-signout-126` is approved and its lockout cleared. No 1.2.6 subject is locked any more.
- The full Windows run on 528d18a (run 52508360427): 612 cases, 5,881 checks passed, 3 failed, all three within the agreed exceptions. It counts for 91603b2, which against 528d18a changes only test modules, workflow files and Markdown files. See "1.2.6: the full Windows sign-out run".
- The three-system tests on 91603b2 (run 52509740066): success. macOS 332, Windows 306, Linux 311 passed. Timing test: macOS 263 ms passed; Windows 677 ms and Linux 519 ms warned, as the user decided.
- In force: code 939f9f0, texts 73013d5 and 9073b19, test folders 2fd2e0f, timing rule cd77f8c. Approved earlier: exports 671192f, drafts and quit warning 9372def, short words e7118a9, signing preparation and line endings on unasked ends ed7a0e7, equation speedup (6bdc7eb with ef064d4), finding G 0d67e9e, and the version bump.

#### Still open

**Update 2026-12-29:** both points are closed; see "1.2.6: merged and published".

- The pull request's three-system tests must pass on its final commit.
- Merging, tagging and publishing 1.2.6. These are the user's decision.

### 2026-12-29: User decision: 1.2.6: the equation timing test warns only on Windows and Linux; it blocks on macOS

**By:** Chris Woody Woodruff. **Status:** binding, for 1.2.6 only. Replaces the Windows-only decision in the next entry.

User's words, 2026-12-29: "warn only on Linux too for 1.2.6". This extends the decision of the same day for Windows. For 1.2.6 only, a timing test over its limit is a warning on Windows and Linux and a failure on macOS. The test and its 500 ms limit are unchanged; every other failure blocks on all three systems. Reason: the sped-up version was over the limit in 2 of 7 Linux runs on GitHub (503 and 500.5 ms).

### 2026-12-29: User decision (replaced): 1.2.6: the equation timing test warns only on Windows; it blocks on macOS and Linux

**By:** Chris Woody Woodruff. **Status:** replaced the same day by the entry above, which adds Linux.

User's words, 2026-12-29: "warn only on Windows for 1.2.6". For 1.2.6 only, a timing test over its limit is a warning on Windows and a failure on macOS and Linux. The test and its 500 ms limit are unchanged. All other tests block on all three systems. After 1.2.6 the test blocks on Windows again unless the user decides otherwise. Known at the time: ef064d4 failed once in three attempts on Linux (503 ms), so Linux may still block a release.

### 2026-12-29: User decision: 1.2.6: Zoe finishes windows-signout-126; proven-late complete saves may pass the Windows run

**By:** Chris Woody Woodruff. **Status:** binding. Point 1 extends the lockout decision in the next entry; it ended with Mal's approval of the item.

Two answers from the user on 2026-12-29.
1. "Let Zoe finish it": her lockout on windows-signout-126 is lifted until Mal approves the item, further rejections on this item included. Mal reviews every change. Point J (letters behind a queued arrow, Delete, shortcut or input-method key are missing from the draft) is to be fixed, not accepted.
2. "Yes, for 1.2.6 only": in the full Windows run, a failed save check doesn't block 1.2.6 when the recording shows that the full text arrived by itself, with nothing sent to the window, within 10 seconds. The test, its waits and its failure reports stay unchanged. A lost or incomplete save still blocks. All other failures block, except those that show only the two known click bugs. Faster saving goes on the 1.2.7 list.

### 2026-12-29: User decision: windows-signout-126: lockout lifted for Zoe on this item only

**By:** Chris Woody Woodruff. **Status:** extended the same day by the entry above.

All four engineers were locked out after Mal rejected 8006cbe. Asked how to continue, the user chose "Let Zoe fix it": the lockout is lifted for Zoe on windows-signout-126 only. She fixes both open points (H: the interrupted letter leaves the draft for one frame; I: letters queued behind it are not in the draft when a certain sign-out is answered). Mal still reviews, and the full Windows harness and the three-system tests must still pass on the merge that ships.

### 2026-12-29: 1.2.6: scope, and Mac signing postponed

**By:** recorded by squad (coordinator).

#### Decided by the user, 2026-12-28

- 1.2.6 has eight items: (1) Mac signing; (2) Windows sign-out losing text; (3) crash-safe exports; (4) quit warning for undecided assistant changes, also after a crash; (5) assistant dropping a short unseen word; (6) draft fixes (Don't Save text still listed, outdated draft after save then quit); (7) line endings after a forced 10 s quit or a session deleted within 0.4 s; (8) Inara's equation speedup. Everything else goes to 1.2.7.
- Work continues until done, and the coordinator decides anything that needs an answer.
- Later that day: signing is postponed, because he is still getting his Apple developer information. For now he uses Option B (INSTALLERS.md section 5), trusting the app on his own Mac by removing its quarantine mark. This replaces signing as part of 1.2.6.

#### Coordinator's reading

- 1.2.6 ships unsigned (ad-hoc), as before, and doesn't wait for the secrets or a signed test build. The signing preparation stays in.
- Release notes and docs must not say the app is signed. Option B has to be repeated for each newly downloaded version.
- Signing resumes when the user says the secrets are in.
- Merging, tagging and publishing stay with the user.

### 2026-12-29: 1.2.6: equation speedup and the timing step

**By:** Inara (speedup), Kaylee (CI step). **Final verdict (Mal):** APPROVE; `equation-speedup-126` is closed.

- New edits in `faster.mjs`. In Mal's 9,192 test renders every drawn equation was identical to the unedited bundle's. Typesetting takes about 12% less time, measured on one Mac.
- Debug assertions and overflow checks stay on, and the memory allocator isn't changed. Both would have been faster, but turning checks off to get a pass isn't allowed, and mimalloc affects the whole app.
- Build settings that only speed up the test (`[profile.test.package."*"]`) aren't allowed without the user. Mal rejected them; ef064d4 removed them.
- The timing step's version check covers 1.2.6 only. A run that is too slow warns on Windows and Linux and fails on macOS. A build error, another panic, a crash without a result line, a missing time or no test run still fails everywhere. From 1.2.7 it blocks on all three again.
- Accepted: if the test is too slow and its process then also crashes while exiting, the step warns.
- The 1.2.6 notes don't have to mention the exception.

#### Replaced

- Inara's statement that the timing test blocks everywhere again, and 88be182 (Windows only). cd77f8c does what the user decided last.

### 2026-12-29: 1.2.6: exports are crash-safe

**By:** Inara, 671192f. **Final verdict (Mal):** APPROVE; the CI condition is met on all three systems.

- Every export the person chooses a file for (PDF, Word, HTML, EPUB, LaTeX, RTF, image, `--export-pdf`, `--export-docx`) is built in memory and written with `safe_write::write`. This replaces "Exports may keep `std::fs::write`". Printing still uses the system's temporary folder.
- Tests for PDF and Word are enough, because the others make the same single call.
- Accepted: a file that must be written in place can still be damaged by a crash or disk error. An interrupted export can leave a temporary file: hidden on Mac and Linux, named `~markcraft...` on Windows. Text ones can be offered as an interrupted save.

### 2026-12-29: 1.2.6: drafts carry undecided assistant changes, and leaving asks about them

**By:** design by Mal; Kaylee (d198bca), revised by Wash (4950bab), then Inara (9372def). **Final verdict (Zoe):** APPROVE 9372def. Finding G fixed by Inara (0d67e9e), APPROVE by Mal. Replaces the `Pending/` design.

#### Rule: the draft is the record

- While an assistant is at work on a document's own file, or its change to it waits, the draft is kept even if the document is clean, with a last line `assistant=1` in its note.
- "Save changes?" is the warning. It says the file has the assistant's version: Save puts the person's text back, Don't Save keeps the assistant's.
- Every route that decides whether to ask before closing first calls `agent_notice(ctx)`.
- After a crash the normal recovery window offers the text from before. Recover then Save undoes the change; Delete keeps it. A flagged draft with the same text as its file is removed at start-up.
- The recovery row says the assistant changed the file only if the file differs and is newer than the draft. Otherwise it says an assistant was at work and may have changed it.
- Not covered: changes only proposed and never in the file, and untitled documents.

#### Rule: when drafts go

- `draft_gone(i)` removes a draft at once (declined, or replaced by `load`). `draft_saved(i)` does so after a save, unless an assistant is at work on the file.
- `drafts_end` may be called only when closing is certain and the person had their say. The 10 s forced close and Windows sign-out keep drafts and the session lock, and never call it or set `allow_close`.
- All "Save changes?" questions go through `ask_to_save`.
- Changes from automatic edits count as decided, unless they may lack words the assistant hasn't seen; then they wait as a card, also for a closed document.

#### Rule: documents that left their tab or file

- A document that left its file while an assistant was at work on it, by closing, another file from the sidebar, closing the folder or Save As, is treated like an open one until the last look at the file and until its change is decided. Leaving a tab calls `draft_leaves(i)`.
- Closing and quitting call `closed_come_back(ctx)`: such a document opens again for the question. If its file no longer has the assistant's version, it comes back untitled, so nothing writes its text over the file, and Save asks where to put it.
- Auto Save never writes over an undecided change once a close or quit is pending (`about_to_close`). Its 3 s wait starts again when a change starts to wait or the turn ends. It also runs when there is no settings folder.
- Putting line endings back unasked leaves a waiting change waiting. (G: at sign-out it used to count as saved over, and a closed document's only copy of the old text was deleted.)

#### Replaced

- Kaylee's limit that closing a tab in mid-turn loses its draft, and Wash's limit that Save As in mid-turn doesn't keep the old file's text. Both are fixed.

### 2026-12-29: 1.2.6: Windows sign-out keeps the drafts

**By:** Wash; revised by Kaylee, Inara, then Zoe under the user's decision. **Final verdict (Mal):** APPROVE for the whole item; `windows-signout-126` is cleared. The code is 939f9f0, with 7cdb962, 8006cbe and 804f3a9 below it.

#### Rule: signing out

- `WM_QUERYENDSESSION` is always answered yes, with no question and no saving to documents. Drafts are written before the answer. `WM_ENDSESSION` with TRUE is a certain close. A cancelled sign-out leaves MarkCraft as it was, a minimized window's placement included.
- Keys still in the message queue are taken in first: at most five frames when Windows asks and five more when it's certain. Meanwhile queued commands, assistant actions and Auto Save wait, and message boxes answer Cancel by themselves.
- MarkCraft never hands winit messages in the middle of a key. The draft gets that key's letters, and winit finishes the key once it runs again.
- Once a draft written for a sign-out has a letter, no later write lacks it until the document has it, and it is never doubled.
- At the certain answer the draft has the text of every key pressed before it, also behind an arrow, Delete, shortcut or input-method key. Missing is worse than misplaced. Queued keys are read, translated once and posted back in order; the document gets every letter from winit only.

#### Rule: boxes and mouse presses, on every system

- A message box or file dialog on `App` starts with `self.message_box()` or `self.file_dialog()`, not `rfd` directly, so the drafts are current first. Exception: dialogs in a queued command's arm in `run()`, which writes the drafts before each command on Windows.
- Letters received before a click, or in the frame of an Auto Save error or a handed-over file, are in their own document and its draft before the box opens. An assistant's `save_document` and `open_file` always run from `App::after_typing`, in the conversation that asked, and not at all if it was stopped or deleted.
- A mouse press held back after typing gets a frame of its own; later input never merges into it. Shift, Ctrl, Alt and Super alone don't count as typing.

#### Test rules

- Never click in the editor at a fixed position; use `place_in_text`. Windows and Linux draw the menu bar in the window, 27 px lower. Fixed positions in the tab strip are fine.
- A test that puts a folder where the document was gets a folder name of its own per call (2fd2e0f). A program holding a folder keeps Windows from deleting it; MarkCraft's own background git was the likely one, not proven. Mal judged it not an app fault.
- The full Windows run is r1, r2, r3a to r3e, r5, r5f and r67, on the merge that ships or the same code. Failures that show only the two known click bugs (1.2.7 items 1 and 3) are reported and don't block. A proven-late, complete save doesn't block for 1.2.6, by the user's decision. Everything else blocks, any other missing letter included.

#### Not tried

- A certain sign-out that arrives inside a key with more keys waiting (I and J) has only been tested in the model: Zoe's tests and Mal's 60,000 simulated runs. In the Windows run those sign-outs were cancelled.
- The harness sends the messages Windows sends. A real sign-out and input methods haven't been tried. All three are on the 1.2.7 list.

#### History

- Five versions were rejected: Wash's (47b453b), Kaylee's ed7a0e7, Inara's fb03cc4, Zoe's 8006cbe and 804f3a9. Each lost letters or drafts in a further order of events; fb03cc4 also changed ordinary clicking.
- f062a8d was approved, then suspended because two tests failed on Windows and Linux. The test setup was wrong, not the app. 7cdb962 corrects it, and the approval stands again.
- 8006cbe was rejected for H and I, 804f3a9 for J only. 939f9f0 clears H, I and J.
- The late Ctrl+S in the harness was judged a slow save, not a missing frame; no code changed for it.

### 2026-12-29: 1.2.6: the full Windows sign-out run

**By:** Mal, judged from the recordings. Run 52508360427, commit a7190ac (528d18a plus the harness). **Result:** passed; 612 cases, 5,881 checks passed, 3 failed, none of which blocks.

#### The three failures

- r2, one late save: the full text arrived by itself 420 ms after the check, with nothing sent. Covered by the user's decision for 1.2.6.
- r3a, twice: a click on a tab's x did nothing, the known click bug. No text was lost.

#### What it had to show

Every typed letter is compared with the best copy on disk.

1. `WM_QUERYENDSESSION` then `WM_ENDSESSION(TRUE)` during fast typing, then the process killed: no letters missing, no box shown, the document file not written. Auto Save on and off, window normal and minimized, at least 20 runs each.
2. The same with keys still in the message queue, and with a window minimized right after typing.
3. The same with each dialog open that no queued command opened: "Save changes?" from a tab's close button, "Auto Save couldn't save", folder access, "Clone Into", and the error box for a handed-over file. Added later: letters and the click on the tab's x in the queue together, and "Save changes?" from closing the window.
4. After each kill the Sessions lock file remains, and the next start offers the full text.
5. After `WM_ENDSESSION(FALSE)`, typing, a held command, Auto Save and a normal close all work. A minimized window stays minimized, and one that was maximized before restores to maximized.
6. `WM_QUERYENDSESSION` is answered within 5 s on a large document, with no panic or hang. (Slowest answer in the run: 2.6 s with 1 MB.)
7. A CRLF file changed by an assistant has CRLF back after a certain sign-out with no dialog open.

Accepted differences: sent messages instead of a real sign-out; results 5 and 7 five times per variant, result 6 three times; with Auto Save on, the full text in the file counts for folder access, Clone Into and the handed-over file; no Auto Save off variant for the Auto Save error.

### 2026-12-29: 1.2.6: short words, and line endings when nobody was asked

**By:** Wash; item 7 revised by Kaylee. **Final verdict (Mal):** APPROVE (e7118a9; ed7a0e7).

- `drops_words` compares words and single signs by place. It also asks when the assistant's text fits equally well without the added words. A rare case is left and is in the notes: it rewrites the place where a word was added, and its own sentence has the same word next to the same neighbor.
- `agent_closing_unasked()` is for ends nobody was asked about (forced quit, forced close, certain sign-out). It puts line endings back even while a change waits as a card, because no decision can come any more. This changes the earlier rule, which waited. `agent_closing()` is for an ordinary close and still leaves a waiting card's file alone. Neither writes the editor's text.
- A forced Mac quit draws one last frame that can't ask.
- `App::agent_delete_session` is the only way to delete a session that may have an agent, because it looks at the file first. `Panel::delete_session` doesn't look.

### 2026-12-29: 1.2.6: Mac signing preparation

**By:** Wash; revised by Kaylee (8b2b73c). **Final verdict (Mal):** APPROVE.

- The Mac build fails when only some of the five signing secrets are set, naming the missing ones and never a value. With none it builds unsigned.
- The certificate and its password aren't passed to the build step, where dependencies' build scripts run. The check is `build-dmg.sh --check-signing`, run before and after the import.
- No real certificate has been tried. Signing itself is postponed.

### 2026-12-29: 1.2.6: combined release and texts

**By:** Wash (merge, version, texts); revised by Inara (G) and Kaylee (texts). **Final verdict (Mal):** APPROVE for all of it. Merge 277b7ea was rejected for finding G only, cleared by 0d67e9e. The texts were first rejected with exact wording; the final ones are 73013d5 and 9073b19, whose condition (the Windows run) is met.

- A change that's only proposed isn't asked about when leaving, and an accepted change replaces the draft. Both are acceptable limits and belong in the README.
- The Auto Save case in the last frame of a forced Mac quit needs only MECHANICS.md.
- The texts say sign-out was tried on GitHub's Windows machine, not with a real sign-out. Neither file says the app is signed.
- Optional, not required: say in the README too that no real sign-out was tried.

### 2026-12-29: 1.2.6: accepted limits

**By:** squad (coordinator), under the user's delegation of 2026-12-28, except where another name is given.

#### Sign-out and typing

- Signing out of Windows for certain with a MarkCraft dialog open doesn't put line endings back. No text is lost.
- Letters beyond five plus five frames of waiting input at sign-out would be lost. Practically never.
- Letters typed while a mouse button is held can go nowhere, as before 1.2.6.
- Letters in the same frame as the first click into the editor are dropped, and a click on a tab's x can do nothing. Both are older and are 1.2.7 items 1 and 3.
- In the sign-out draft only (Mal): letters typed behind a queued arrow, Delete, Backspace, Tab, shortcut or click can be misplaced, what those keys do isn't applied, and a Tab can be missing. A queued paste can be missing. Text an input method is still composing isn't kept.

#### Assistant changes

- F: with automatic edits on, words saved mid-turn in a file left through Save As and opened again can be dropped without a card. It breaks a lasting rule; 1.2.7 item 2.
- A change another program makes while the turn runs, or after the assistant was lost mid-turn, counts as the assistant's, now also for closed documents.
- A later change by another program to an open document isn't noticed before Save or Auto Save (as in 1.2.5; 1.2.7 item 5).
- After Cancel, Auto Save may write the person's text over a waiting change once the turn is over, as long as the file still has the assistant's version (Zoe, under the 1.2.4 rule).
- In the last drawn frame of a forced Mac quit, Auto Save can write the person's text over a waiting change without asking. Only the assistant's version is lost; 1.2.7 item 8.

### 2026-12-29: 1.2.6 retrospective: action items

**By:** Mal, from the inbox, lockouts, histories and git times. Members were not asked.

#### Action items

1. **Zoe:** give the test helper a folder name of its own per call. **Closed:** 2fd2e0f, approved by Mal.
2. **Zoe:** search the tests for remaining fixed click positions in the editor and use `place_in_text`.
3. **Wash:** when platform or input code is handed in, start the three-system tests on that commit and name the run in the hand-in. First use: the first 1.2.7 item.
4. **Mal:** no APPROVE for such code without that run passing; until then "code approved, run pending". Before the first 1.2.7 item (letters with the first click), write its list of input orders, at most ten lines.
5. **Kaylee:** make the timing step warn on Linux too for 1.2.6. **Closed:** cd77f8c, approved by Mal.

#### What changes

- Three-system tests run before the verdict, not after it.
- For input or closing code, the cases are listed before the first version is written.
- No new ceremony, document or gate beyond that.

#### What happened

- 12 rejections by lockout subject: windows-signout-126 five; drafts-quit-126 two; line-endings-126, signing-prep-126, merge-126, texts-126 and equation-speedup-126 one each. Crash-safe exports passed the first time.
- The sign-out design didn't list the ways input can be waiting, so each review found the next one. Mal missed the queued-keys gap in two reviews and approved f062a8d after running it on a Mac only.
- The timing test compares one run with 500 ms on machines whose speed varies. Saves on GitHub's Windows can take over a second; why is not known.

### 2026-12-29: 1.2.7 list, in order

**By:** Mal, with the coordinator's changes of 2026-12-29: F moved up to second because it can lose text, the put-back key list item removed because 939f9f0 already does it, and items 14, 16, 17 and 18 added. Replaces the open lists in the session handoff. Items 1 to 12 are the proposed core. The user wants small scope, so "Carried over" needs his choice before it's started.

**Update 2026-12-29:** the order is replaced by "User decision: 1.2.7: scope, and approval to merge and publish when ready". Discard and MTPLX come first and the rest of this list moves behind them. MTPLX is no longer "Carried over". For item 12, see "1.2.7: the timing test blocks on all three systems".

#### Fixes

1. Letters that arrive in the same frame as the first click into the editor are dropped.
2. F: with automatic edits on, words saved mid-turn in a file left through Save As and opened again are dropped without a card.
3. A click on a tab's x does nothing when the pointer arrives in the same frame as the press (`tab_strip`, main.rs).
4. After Save As, Accept on the old file's card replaces words typed in the new document.
5. Another program's later change to an open document isn't noticed before Save or Auto Save.
6. A document that came back untitled is listed as Untitled after a crash.
7. Faster saving (user's decision). Measure the single steps of a save on Windows first.
8. `about_to_close` (src/extras.rs) is also true once a quit was forced, with a test. This fixes Auto Save in the last frame of a forced Mac quit.

#### Tests

9. The closed-document message (`agent_held_back`, agent_panel.rs).
10. Queue order in `hold_presses`: [a, press] [release, b, press, release, c] [d, press] [release, e] must give a b c d e; must fail with `push_back`.
11. The Allow button's route through `after_typing` (`agent_ask_decide`).

#### Waiting for the user

12. A fairer timing test. The Windows and Linux exceptions are for 1.2.6 only: from 1.2.7 the test blocks on all three again, so this must be decided before the 1.2.7 release. The exception in test.yml goes then.
13. Mac signing, once the user's Apple details and the five secrets are in.
14. A question: is it acceptable that a clock set wrongly ahead can expire already seen recovery text early? Open since 1.2.5.

#### Not tried on real systems

15. One sign-out of a real Windows session with unsaved text, and typing with an input method. Also a real Mac logout and a quit from the Dock (open since 1.2.5). None was ever tried.
16. A certain Windows sign-out that arrives inside a key with more keys waiting. Only tested in the model, not on real Windows.

#### Carried over from the 1.2.5 handoff

Not re-checked; confirm that each is still open.

- Text: a stray CR before a Windows line ending is lost in recovered text; an interrupted draft note can be offered as a draft; orphan .info note after a crash; put-back note in the wrong session.
- Windows: git and cmd launches that still open a console window; other message boxes hidden after restore; question.rs hook removed through a drop guard, visibility checked at each key.
- Other: second click after the recovery window closes; Windows key check's script should wait for its second window; INSTALLERS.md:172 wording; tests for main.rs, files.rs and print.rs.
- Features: math rendering fixes; MTPLX in the assistant list with an editable address; API keys for MTPLX, Ollama and oMLX (needs a signed build first); private assistant chat files.

#### Last, from Mal's reviews

17. Strip "(unknown at ...)" and the stack lines from equation errors (`tidy_error`, src/math.rs). Older than 1.2.6.
18. A test that fails when `agent_settle_file` doesn't call `wrote`. Nothing depends on it today.

#### Stays a stated limit, not on the list

Line endings with a dialog open at sign-out; a very crowded sign-out (more than 5+5 frames); letters typed with a mouse button held; another program's change during a turn counting as the assistant's; later letters misplaced in the draft behind a queued arrow, shortcut or click.

### 2026-12-29: 1.2.6: merged and published

**By:** squad (coordinator), at the user's request.

- User's words, 2026-12-29: "merge and publish 1.2.6". PR #14 was merged as 9297362 (same content as the tested 55527a5) and tagged v1.2.6. Run 52525247794 passed on all three systems. The release is public and marked Latest, with the same four installers as 1.2.5, unsigned.
- Still for the user: a Dock quit, a Mac logout and a real Windows sign-out with unsaved text.
- The unmerged 1.2.6 test branches (`try/*-126-*`) have since been deleted on GitHub, with the user's yes.
- Finished worktrees can go; keep `.claude/worktrees/saved-work`.

### 2026-12-29: 1.2.6 docs approved; bugs found while reviewing them

**By:** squad (coordinator). **Docs verdict (Zoe):** APPROVE 6de1796 (docs/1.2.6), after rejecting Wash's and Inara's versions; Kaylee made the last fix.

The bugs were found by reading the code and running git by hand, not by running Discard in the app. Line numbers are those of 1.2.6.

1. Loses files: on Windows and Linux, Discard deletes new files, and files Git lists as renamed, for good (`move_to_trash`, src/git.rs:493-496), while the question says "goes to the Trash" (src/main.rs:4825-4828). Since 1.2.0. First in 1.2.7, by the user's decision in the next entry.
2. After `git mv` plus an edit (RM), `git rm --cached` fails and the error is ignored (src/git.rs:455), so the file still shows as changed after Discard.
3. HTML export (and so probably EPUB) leaves a diagram inside a block quote as text; PDF, Word and RTF draw it. A diagram inside a footnote stays as text in PDF, Word and RTF.

### 2026-12-29: User decision: 1.2.7: scope, and approval to merge and publish when ready

**By:** Chris Woody Woodruff, recorded by squad (coordinator). **Status:** binding; carried out, see "1.2.7: merged and published".

#### Scope

- The user said yes to a small 1.2.7 that starts with the Discard bug and then adds MTPLX to the assistant list with an editable server address. He had asked why MTPLX wasn't in 1.2.6; the coordinator had moved it to 1.2.7 without making that clear.
- The scope recorded with the later approval: Discard, MTPLX with an editable address, readable handling of too-long documents, and faster equations.
- The API key for MTPLX, Ollama and oMLX waits for Mac signing. The rest of the earlier 1.2.7 list moves behind these.
- He also said yes to merging PR #15 (the 1.2.6 docs) once its tests passed.

#### Merging and publishing

- User's words, 2026-12-29: "merge and publish 1.2.7 when it's ready". This replaces the coordinator's earlier note of the same day that merging and publishing weren't approved yet.
- Ready means: every part approved by a reviewer who isn't an author, the version bumped, and the tests, the equation timing test included, passing on macOS, Windows and Linux for the same commit, with no check changed to get there.
- If the equations can't be made reliably fast enough, stop and ask him.
- It's released unsigned, like 1.2.6.

### 2026-12-29: 1.2.7: Discard and MTPLX approved, with one known limit

**By:** squad (coordinator). **Verdicts:** Discard a2c1d1e (`r127/discard-fix`) APPROVE by Zoe; MTPLX a0caa65 (`r127/mtplx-done`) APPROVE by Mal. These verdicts cover those commits only. The two are combined on `release/1.2.7` and tested together.

- Known limit, accepted by Mal: if the assistant list is edited by hand after 1.2.6 last saved, a conversation it saved can open with another assistant. It takes an upgrade, a hand edit, a downgrade, a chat there, a second hand edit and another upgrade. 1.2.6 itself does the same.
- Never tried: a real MTPLX or oMLX server, USB drives, real network shares, the desktop Trash windows.
- Small item left: the panel says nothing when `agent-sessions.json` can't be written.
- When this was recorded, the version was to stay 1.2.6 until the equation timing test was settled.

### 2026-12-29: 1.2.7: MathJax runs in QuickJS instead of Boa

**By:** Inara (aa26158); revision by Kaylee. **Final verdict (Mal):** APPROVE for 1.2.7, after rejecting aa26158.

- MathJax runs in QuickJS (`rquickjs`) instead of Boa, about five times faster.
- Why aa26158 was rejected: the app could crash when an equation ran out of memory or was nested deeply, and macros were lost.
- Kaylee's revision had to fix these and also draw whatever nesting 1.2.6 drew on each system.
- Her tests could not be loosened to pass.

### 2026-12-29: 1.2.7: the timing test blocks on all three systems

**By:** squad (coordinator).

- The exception for Windows and Linux, which was for 1.2.6 only, is removed in 1.2.7. `math::tests::twenty_inline_equations_are_quick` blocks on macOS, Windows and Linux.
- This carries out what the 1.2.6 decision already said. The test must pass before 1.2.7 is released, or the user is asked.

### 2026-12-29: 1.2.7: chemistry reactions with an arrow are a known issue

**By:** squad (coordinator).

- `\ce{A -> B}` fails with "console is not defined", and text over the arrow gives a "?" box. 1.2.6 fails too, so 1.2.7 didn't cause it.
- It goes in the 1.2.7 notes as a known issue. The fix is planned for 1.2.8; see "1.2.8 list".

### 2026-12-29: Open question for the user: third-party licence notices

**By:** squad (coordinator). **Status:** not decided.

- Should third-party licence notices ship with the app? QuickJS and `rquickjs` are MIT.
- A page of these notices is suggested for 1.2.8. The user hasn't decided.

### 2026-12-29: User decision: 1.2.7: the duplicated-draft run is the last test before release

**By:** Chris Woody Woodruff, recorded by squad (coordinator). **Status:** for 1.2.7 only; carried out.

- User's words, 2026-12-29: "this is the last test. If it fails we will release 1.2.7". The test is Kaylee's duplicated-draft run (PR #16).
- It covers the intermittent Linux failure of `extras::tests::interrupted_saves_are_cleared_at_start_up_and_after_a_save` (installer run 52607055095, commit cbca40d), where a recovered draft was listed twice.
- The release candidate dd7b85b passed all tests on macOS, Windows and Linux in runs 52607425491 and 52607420256.
- The test is not changed. Any fix goes to 1.2.8; see "1.2.8 list".

### 2026-12-29: 1.2.7: merged and published

**By:** squad (coordinator), under "User decision: 1.2.7: scope, and approval to merge and publish when ready".

- PR #16 was merged as 90f5b05 (content identical to dd7b85b) and tagged v1.2.7. Installer run 52624270717 passed on macOS, Windows and Linux.
- Published 2026-12-29 with four installers, unsigned (ad hoc) like 1.2.6.
- Verdicts, beyond those in "1.2.7: Discard and MTPLX approved, with one known limit": release candidate dd7b85b APPROVE by Zoe; equations APPROVE by Mal; Discard with an assistant (5161755) APPROVE by Mal; long documents (2194094) APPROVE by Zoe.

### 2026-12-29: 1.2.8 list

**By:** squad (coordinator). Not in order of priority. This doesn't say what happens to the unfinished items of "1.2.7 list, in order".

1. A recovered draft is listed twice when two windows clear the same leftover at once. An app bug, also in 1.2.5 to 1.2.7; no text is lost. Kaylee's fix is 955882b (`r127/leftover-twice`): CI green, **not yet reviewed**.
2. Chemistry reactions with an arrow; see "1.2.7: chemistry reactions with an arrow are a known issue".
3. Mermaid diagrams exported as text: in block quotes (HTML and EPUB) and in footnotes (PDF, Word and RTF).
4. An equation with `\label` fails when it's drawn a second time.
5. A macro copied with `\let` is lost after 256 or more definitions plus running out of memory.
6. The "Stopped after 10 steps" note.
7. API key and https for model servers. Waits for Mac signing.
8. Suggested, not decided by the user: a page of third-party licence notices; see "Open question for the user: third-party licence notices".

## Governance

- All meaningful changes require team consensus
- Document architectural decisions here
- Keep history focused on work, decisions focused on direction
