# Zoe — History

## Core Context

- **Role:** Test Engineer
- **Joined:** 2026-12-23

## Learnings

<!-- Append new learnings below -->

- 2026-12-28: `instance::tests::a_second_copy_hands_its_files_to_the_first` returns early (a pass in ~0.00 s that checks nothing) when port 47917 is taken by a running MarkCraft, or when the command sandbox blocks binding. A real run takes about 0.3 s. To really run it locally, use a throwaway copy with another PORT, outside the sandbox.
- 2026-12-28: To imitate another machine's git setup without touching global config, run the tests with `GIT_CONFIG_GLOBAL=<file>` (include user.name/email, or the real-repository test stops early). `core.autocrlf=true` imitates Git for Windows; `init.defaultBranch=master` makes `git::tests::reads_a_new_repository` fail, because it expects "main".

- 2026-12-28: `git::tests::reads_a_new_repository` now re-runs itself in a child process with an empty `GIT_CONFIG_GLOBAL` and `GIT_CONFIG_NOSYSTEM=1`, so it no longer fails under `init.defaultBranch=master`. Use this pattern when a test needs its own environment: `set_var` would affect parallel tests. Check the child's output for "1 passed", since a renamed test would otherwise run nothing and still succeed.

- 2026-12-28: `src/safe_write.rs` can be tested in about a second in a tiny throwaway crate (a stub `files::scan` is all it needs), which makes breaking it on purpose cheap. `cargo check --tests --target x86_64-pc-windows-msvc` or `x86_64-unknown-linux-gnu` type-checks its Windows and Linux code there; both targets are installed on this Mac.
- 2026-12-28: `write_with`'s last argument runs just before the swap: use it to change or delete the document mid-save. The other-group test skips itself inside the command sandbox (with a "NOT TESTED" note), so check ownership changes outside it.

- 2026-12-28: Fast way to break app code on purpose: copy the tree without `target`, clone `target` with `cp -cR` (instant on APFS) and set CARGO_TARGET_DIR to the clone; each rebuild then takes under 10 s. egui windows can be driven in tests with `ctx.run_ui` and pointer events, given fonts named "bold", "italic" and "bolditalic".
- 2026-12-28: `App::docs[active]` is a stale copy of the tab in front (the live text is in `App::text`), and the same file can be open in two tabs after Save As onto an open document's path. Test both when state is kept per path or per tab.
