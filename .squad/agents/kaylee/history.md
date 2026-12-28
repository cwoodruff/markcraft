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
