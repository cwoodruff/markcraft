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
