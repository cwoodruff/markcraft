# Mechanics sheet

The original program wasn't on this computer when it was studied
(/Applications/Typora.app was missing), so nothing here comes from its code:
every value is **estimated** from the person's pictures and requests.

Decompiling was tried again on 2026-12-07: opening /Applications/Typora.app
failed with "not found", and nowhere else on the computer has it. The person
chose to keep these estimates instead of reinstalling it. (Typora is an
Electron app, so its table rules would be in its JavaScript and CSS, read with
js_app_map, not in native functions.)

## Editing
- Every view can be edited: formatted, source, side by side, focus, typewriter (estimated).
- File menu has "Open Folder…" (person's request).

## Tables in the formatted view
- A table whose rows fit on one line each is drawn as a one-line grid (cells padded to the widest cell).
- A table too wide for the page is drawn as a grid whose cells wrap inside their columns (estimated, like a web browser):
  - each column first gets its widest word (capped at 35% of the page so a long web address can break),
  - the room left is shared in proportion to how much more each column's longest text needs;
  - cell side padding 13 pt, cell line height 1.5× the font size, top and bottom padding 0.5× the font size;
  - header row bold on the sidebar colour; column alignment (`:---`, `:---:`, `---:`) is kept.
- Clicking a cell puts the cursor on that character; the row being edited then shows as text with its `|` marks, outlined, and goes back into the grid when the cursor leaves it.

## Side-by-side view scrolling (estimated)
- Scrolling either pane moves the other so the same line of the document is at its top, including how far into that line (the formatted pane's lines are taller, so this is matched line by line, not by percentage).
- At the very bottom of one pane, the other goes to its bottom too.
- The pane you scrolled leads; if both move at once (a window resize), the pane under the mouse leads.

Decompiling was asked for again on 2026-12-07 (twice). /Applications/Typora.app was still missing each time, so these values remain estimates.
