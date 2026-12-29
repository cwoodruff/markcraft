# Inara — History

## Core Context

- **Role:** Rendering and Export Engineer
- **Joined:** 2026-12-23

## Learnings

<!-- Append new learnings below -->

### 2026-12-28: Faster MathJax in Boa
- Typesetting is ~96% of an equation's cost; drawing pixels is ~0.4 ms. MathJax load is ~0.15 s once. The profile is flat across MathJax's functions.
- Costly in Boa 0.21: regex literals (recompiled each time reached), for-of / array destructuring / spread (an iterator plus an object per step), and garbage collections. Flattening class prototypes saved only 4% and cost 17 ms at startup, so it was dropped.
- `vendor/mathjax/build/faster.mjs` rewrites those at bundle time; an edit that no longer matches MathJax's source stops the build. `npm ci && node build.mjs` reproduces the checked-in bundle byte for byte (checked for the old bundle too).
- Measure with instruction counts (macOS `proc_pid_rusage`), not elapsed time: they barely move when the machine is busy.
- Already broken before this work: `\ce{SO4^2- + Ba^2+ -> BaSO4 v}` fails with "not a callable function", a `\toggle`/`\class`/`\style` line fails with "console is not defined", and error messages end in "(unknown at :21:72090)".
- In the agent sandbox the six `spell::tests::mac` tests fail (the spelling service is blocked).

- 2026-12-28: Windows central access policies (`SCOPE_SECURITY_INFORMATION`, 0x40): reading one takes only READ_CONTROL, setting one takes ACCESS_SYSTEM_SECURITY (a privilege). So `src/safe_write.rs` reads and compares it but never passes the bit when setting; a mismatch is written in place. A new file gets its folder's policy without a privilege. `win::parse` works on hand-made descriptors, so it can be tested without a real policy. No real policy has been tested.

- 2026-12-28: `src/agent_panel.rs` has one rule for "would this drop the person's words?": `drops_words(known, now, new)`, used by edits sent through the app and by changes the agent writes to the file. `Aim.knows` is the text the agent has for certain; `Aim.seen` is only for the "edited since" check. Any new way for an agent to get or change the text must decide whether it updates `knows`. Every save of an open document has to go through `write_to` or `write_tab`, which call `Panel::saved`; without that, a save looks like the agent's change and Reject can put back an old text. `Ev::ReadPart` and `Ev::EditDoc` exist because the model isn't shown the text `edit_document` reads.

- 2026-12-28: In `src/agent_panel.rs`, only ACP agents are counted as having the file's text when asked; local models can't read files, so only a full message, full read or their own full write counts, and `open_file` counts for nothing. `Aim.knew` holds the known text from before the last message (`from_earlier`). Every card for a change on disk now marks the document unsaved, so in tests `close_tab` after such a change opens a system dialog and blocks the run.

- 2026-12-28: `App::agent_holds` (`src/agent_panel.rs`) pauses Auto Save for a document while an agent at work on its file has a change waiting. It must always end: it needs the watch (dropped at Done and Error), a live connection, and no Stop. The watch alone isn't enough, because after Stop or a lost connection Done may never come. Any waiting card that drops the person's words switches the pause off, which keeps "until Auto Save writes your text" true.

### 2026-12-28: Equation speedup for 1.2.6 (commit 6bdc7eb, awaiting review)
- Boa's debug assertions and overflow checks cost about 29% more instructions (15-25% more time). The per-access `finalizer_safe()` assertion in `boa_gc` reads a thread-local each time and looks like a large part of it (from a profile, not measured alone). All Windows and Linux timings in the saved TABLES.txt have these checks OFF, so don't compare them directly with a checks-on build.
- The timing test can take 0.5-1.0 s in the full suite on this Mac when other agents are building. The old code does it too (6 of 11 suite runs over 0.5 s, against 0 of 11 for the new one, in turn). MathJax's start slows down with it, so the whole thread is slowed. Always run old and new in turn.
- In the agent sandbox, set `CARGO_HOME` and npm's `--cache` to the scratchpad: `~/.cargo` and `~/.npm` are read-only there. The six `spell::tests::mac` tests need a run outside the sandbox.
- After this, the profile is flat. I know of no single edit left that would give another 20%.

### 2026-12-28: Exports go through safe_write (branch r126/exports, awaiting review)
- To test that a failed save keeps the old file, the failure must come after the file is opened. A read-only file proves nothing, because the old code failed there harmlessly too. Mac/Linux: a child process with `ulimit -f`. Windows: hold the file open without delete sharing and lock its contents; without the lock, safe_write falls back to writing in place and succeeds.
- `cargo check --locked --tests --target x86_64-pc-windows-msvc` (and `x86_64-unknown-linux-gnu`) works on this Mac, so Windows-only test code can be type-checked before CI.
- Printing also uses `pdf_export::write_page`, so its temporary PDF is now written with safe_write too.

### 2026-12-28: Letters that come with a box (Windows sign-out, finding A)
- egui's TextEdit loses the keyboard on a press elsewhere before it handles that frame's text. Letters and a press in one frame are lost from the document itself, so putting off the box isn't enough: `App::hold_presses` keeps a press that comes after typing for the next frame.
- Boxes that no command opened go through `App::after_typing` (`Later`), after the editor. It waits for `input_waiting` and opens nothing during a sign-out. A new box of that kind belongs there too.
- eframe hands the events of undrawn frames to `raw_input_hook` again with the next frame's, so anything held back there has to remember its place (`Held::after`).
- System file dialogs can't be answered in tests. Setting `sign_out_for_test(Asked)` in the click's frame shows what would open, without opening it.

### 2026-12-28: Documents that left their file in mid-turn (items 4 and 6)
- A test of Auto Save has to draw two frames more than 3 s apart with no change between them. Editing after every frame restarts its wait, so the test passes without the fix.
- When removing a fix fails a test, look at which assertion failed: an earlier one can hide that a later one proves nothing.
- `$TMPDIR` is another folder outside the sandbox. Backups made in the sandbox aren't there: restore from git, and compare before committing.
- `App::turn_done` and `turn_stopped` (tests only) end a turn properly. Without them the tests' assistant is only ever lost, and its file stays watched.

### 2026-12-28: Finding G (line endings put back unasked, combined 1.2.6)
- `Panel::saved` means "the document's text went into the file" and marks waiting changes as `saved_since`. When MarkCraft writes the assistant's own text again with other line endings, use `Panel::wrote`: it only updates what the watches compare with.
- On the asked paths `agent_settle_file` returns early while a change waits, so only the unasked ends (sign-out, forced quit or close) can write a file whose change still waits.
- Sign-out runs several frames once it's certain. Tests of what's left on disk need at least two of them.
