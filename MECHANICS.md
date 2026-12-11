# Mechanics sheet

Read from Typora 1.14.18 (`/Applications/Typora.app`, studied 2026-12-07). On the Mac,
Typora is a native program (`Contents/MacOS/Typora`, Objective-C) around a web editor
(`Contents/Resources/TypeMark`: its scripts and styles). Values marked **estimated**
were looked for there and not found, or belong to features the original doesn't have.

## Editing
- Every view can be edited: formatted, source, side by side, focus, typewriter (person's request; Typora has no side-by-side view).
- **File ▸ Open Folder…** opens a folder in the sidebar. Source: `-[ControllerCommands openFolder:]` at 0x10000c254 and `-[TyWindowController(Files) openFolder:]` at 0x1000803a4 — the front window opens the folder (`controller.openFolder`, string at 0x1000a27ee); with no window, a new one is made first. MarkCraft has one window, so it always opens there. The sidebar footer shows the folder's name, or "Open Folder..." when none is open (`TypeMark/appsrc/window/frame.js`).

## Tables in the formatted view
Source: Typora's default theme `TypeMark/style/themes/github.css` lines 211–243 and `style/base.css`.
- `table { width: 100% }` (base.css): every table spans the text column. A table that fits gets the spare width shared among its columns in proportion to their widths (a few points are kept spare so a row never wraps).
- Cell padding `6px 13px` (github.css `table th`, `table td`): 13 pt left and right, 6 pt above and below.
- Line height 1.6 (github.css `body { line-height: 1.6 }`, 16 px text), bold header (`table th { font-weight: bold }`).
- The header and every other body row are shaded (`table tr:nth-child(2n), thead { background-color: #f8f8f8 }`); borders 1 px (`#dfe2e5`, drawn in MarkCraft's own line colour so they suit its themes).
- Narrowest column 32 pt (`table.md-table td { min-width: 32px }`, base.css).
- Column alignment (`:---`, `:---:`, `---:`) is kept.
- A table too wide for the page: cells wrap inside their columns, as the browser engine does for Typora (`word-break: initial`): each column first gets its widest word (plus a little room, capped at 35% of the page so a long web address can break), then the room left is shared by how much more each column's longest text needs (**estimated**: this is the web engine's own rule, not in Typora's files).
- Clicking a cell puts the cursor on that character; the row being edited shows as text with its `|` marks, outlined, until the cursor leaves it (**estimated**: Typora edits cells in place).

## Side-by-side view scrolling (estimated: Typora has no side-by-side view)
- Scrolling either pane moves the other so the same line of the document is at its top, including how far into that line (the formatted pane's lines are taller, so this is matched line by line, not by percentage).
- At the very bottom of one pane, the other goes to its bottom too.
- The pane you scrolled leads; if both move at once (a window resize), the pane under the mouse leads.


## Mermaid diagrams (person's request)
Typora draws them with mermaid.js (`TypeMark/lib/diagram/mermaid.min.js`); MarkCraft uses the merman library with **Typora's own settings**, from the options it passes to `mermaidAPI.initialize` (`TypeMark/appsrc/window/frame.js`, function built from the theme's CSS variables):
- `theme`: the theme's `--mermaid-theme`, else "base" with colours from `--node-fill` etc., else "default"; the Night theme uses "dark". MarkCraft: "default" in its light themes, "dark" in its dark theme, drawn on `#363B40` (Night's `--bg-color`).
- `fontFamily: "sans-serif"`, `securityLevel: "strict"`.
- `flowchart: { htmlLabels: true, useMaxWidth: true }` (fits the width), `sequence: { useMaxWidth: false, diagramMarginX: 8, diagramMarginY: 8, boxMargin: 8 }`, `gantt: { leftPadding: 75, rightPadding: 20 }`.
- Diagrams are centred (`.mermaid-svg { margin: auto }`) and never wider than the page (`[lang=mermaid] svg { max-width: 100%; height: auto }`, base.css).
- A block's own `%%{init}%%` comes after these and wins.

- A fenced code block whose language is `mermaid` (or `mmd`) is drawn as a diagram in the formatted view, using the merman library (Mermaid 12 syntax, no browser): flowcharts, sequence, class, state, ER, Gantt, pie, journey, mind maps, timelines, Git graphs, quadrant/XY charts, and C4 (`C4Context`, `C4Container`, `C4Component`, `C4Dynamic`, `C4Deployment`).
- Drawn at 2× for sharp Retina display, at most 1600 × 4000 points, on a white card (Mermaid's default theme), centred; wider than the page shrinks to fit.
- The formatted view never shows a diagram's Mermaid text, even while editing nearby: the cursor steps over the block. Double-click a diagram (the hint "Double-click to edit" shows on hover) to open the side-by-side view with its text in the source pane; the diagram redraws as you type.
- While a diagram is being drawn: "Drawing diagram…" (or the block's previous drawing, so the page doesn't jump). A diagram with a mistake shows the first line of the error instead.
- Exports: PDF and Word get each diagram as a picture; HTML gets it as SVG (sharp at any size).

## AI assistant panel (person's request; Typora has no assistant, so this is designed, not read)
- A panel on the right (⌘J, View ▸ Show Assistant, or the title-bar switch at the far right), 300–640 points wide, remembered between launches (with the settings below) in `agents.json` beside the app's other settings.
- Agents: **Claude Code** and **GitHub Copilot** over ACP (Agent Client Protocol, JSON-RPC on the agent program's stdin/stdout): `npx -y @agentclientprotocol/claude-agent-acp` and `copilot --acp`. **Ollama** (`http://localhost:11434/v1`) and **oMLX** (`http://localhost:8000/v1`) through their OpenAI-style `/chat/completions`, streamed, with tools `read_document`, `edit_document(old_text, new_text)`, `replace_document(text)`, `save_document`, `open_file(path)`. Each command or address can be changed in the panel's settings.
- The app never holds keys: Claude Code and Copilot use their own sign-in; local servers need none.
- ACP: the app offers file reading and writing (`fs/read_text_file`, `fs/write_text_file`); for the open document it answers with the live text (saved or not) and takes writes as edits. Copilot is told a person drives the session (`_meta.github.com/copilot.interactive = true`). Agents that change the file on disk by themselves are noticed (checked every 0.4 s during a turn) and treated the same way.
- Each message carries the document's name and path and one of: the selection, the heading section around the cursor, or the whole document (the Send choice under the message box). Enter sends, Shift-Enter starts a new line; Stop cancels (ACP `session/cancel`).
- **Auto-accept document edits** (off at first): on, edits go straight into the document and ⌘Z undoes them; off, each edit is a before-and-after card (removed lines red, added green, one line of context, at most 40 lines) with Accept and Reject. Rejecting a change an agent already wrote to disk puts the file back.
- **Auto-accept commands** (off at first, with a confirmation when turned on): on, the agent's other permission questions are answered "allow once" automatically; off, each shows as a card with the agent's own choices. Claude Code and Copilot also follow their own permission settings, so commands already allowed there run without a question.
- Local models that can't use tools answer only; thinking (`<think>…</think>` or `reasoning_content`) is folded under "Thinking".

### Assistant sessions
- Each session is its own conversation with its own agent connection (its own ACP session or local-model history). The row under the agent menu picks a session (● marks one that's working), **New** starts an empty one with the current agent, **Delete** removes the shown one and stops its agent (asking first when it has messages). There is always at least one session.
- Sessions in the background keep running: their edits, questions and cards are handled while another session is shown.
- A session is named after its first message (up to 40 letters) unless the person named it first. **Rename** turns the session menu into a name box, following Typora's own inline rename (its sidebar's `renameFileCommand` and `bindRename`, `TypeMark/appsrc/window/frame.js`; the native side is `-[ContextMenuCommands(Files) renameFileInLibraryView:]` at 0x10002ace4 and `-[LibraryCommands renameFile:to:]` at 0x100059190): the box opens focused with the name selected; Enter, Save or clicking elsewhere keeps the new name; Escape or Cancel keeps the old one; control characters are removed and the ends trimmed (inner spaces kept); an empty or unchanged name changes nothing. (Typora also removes `/` and `\` because its names are file names; session names keep them.) Names are saved with the sessions.
- Sessions are kept between launches in `agent-sessions.json` beside the app's settings: their words, steps and decisions as notes. A brought-back session says so, and its agent starts fresh (it doesn't remember the earlier turns).

## Printing (File ▸ Print…, ⌘P)
Source: Typora's native print path, `-[TyWindowController(Export) printOperationWithSettings:error:]` at 0x10007571c (an `NSPrintOperation` with the system print dialog), `-[TyWindowController(Export) printSetting:]` at 0x100079c10, and the page set-up of `export.printToPDF` in `TypeMark/appsrc/window/frame.js`.
- The system's own print dialog (macOS: AppKit's, through PDFKit's `printOperationForPrintInfo:scalingMode:autoRotate:`, pages shrunk to fit if needed). On Windows and Linux the pages open in the PDF viewer to print from there (**estimated**: Typora's Windows/Linux print path wasn't studied).
- Paper: the print settings' paper (`NSPrintInfo.sharedPrintInfo.paperSize`); A4 (210 × 297 mm) when unknown, as Typora's `a.paper || "A4"`. Points become millimetres with Typora's own ratio, 595 pt = 210 mm (the floats at 0x1000a0a68 / 0x1000a0a70: 595, 842 and 210, 297).
- Margins, from `+[TyExport marginFor:in:]` at 0x10002e138 (read with native_function_pseudocode and its disassembly): unless the `paper.margin` setting is "custom", `paper.marginLeft` and `paper.marginRight` (CFStrings at 0x1000d5dd8 / 0x1000d5df8) get 36 pt = 12.7 mm (NSNumber 36.0 at 0x1000e1170), and the top and bottom get 45.33 pt = 16 mm (NSNumber at 0x1000e1180). With "custom", each value is millimetres × 595 / 210 (doubles at 0x1000a0970), and a missing one is 45 pt (`mov w8, #0x42340000` at 0x10002e230). The web side is told `hidePrintPageMarginX: 1` (string at 0x1000a75de), so the text column's own side padding is dropped and the page margins are the whole side margin. MarkCraft uses the defaults: 16 mm top and bottom, 12.7 mm at the sides (it has no custom-margin setting).
- Always printed light: Typora refuses dark themes for printing ("Sorry, current version of Typora won't print background color. So dark theme is not yet supported for printing", string at 0x1000ad9e4) and offers "Print with default theme"; MarkCraft's pages are always black on white, so a dark theme simply prints light.
- The pages are the same layout as Export as PDF (tables, code, pictures, Mermaid diagrams), and the job is named after the document.

## PDF export and printing: headings
- Wrapped heading lines are spaced by the heading's own size: the font's line height × 1.15, about 1.3 × the type size (person's request for "a touch more space between wrapped lines of headers"; Typora's github theme uses h1 1.2, h2 1.225, h3 1.43, h4 1.4 × the size). Before, the PDF layout spaced them like 11 pt body text, so long headings looked cramped.

## Opening files (tabs)
Source: `-[DocumentController openDocumentWithContentsOfURL:display:completionHandler:]` at 0x1000846e0 (read with native_function_pseudocode). Typora loads a file into the front window only when that window holds an empty, unchanged document; otherwise it opens a new window, and documents are identified by their full URL (so same-named files in different folders are separate documents, and an already-open file is brought forward).
- MarkCraft's tabs stand in for Typora's windows: File ▸ Open, files opened from Finder and links to Markdown files open in a new tab unless the current tab is an empty, unchanged page; a file that's already open (same resolved location) shows its tab.
- Clicking a file in the sidebar keeps Typora's file-list behaviour: it replaces the current tab's document unless that has unsaved changes.
- When two open tabs have files with the same name, each tab (and the title bar) adds as much of the file's folder path as tells them apart, e.g. "README.md — client-a" / "README.md — client-b" (**estimated**: macOS shows this for Typora's windows in the window title and Window menu).

## Right-click menu in the editors (formatted view and source mode)
Source: Typora's editor context menu (`#context-menu` in `TypeMark/index.html`: Open/Copy link, Cut, Copy, Paste, Copy As, block style, Insert, Search) and its "Copy / Paste As…" submenu (`TypeMark/appsrc/window/frame.js`: Copy as Markdown, Copy as HTML Code, Copy as Plain Text, Paste as Plain Text, Clear Format).
- On a link: Open Link, Copy Link Address.
- Cut ⌘X, Copy ⌘C, Paste ⌘V; Copy / Paste As ▸ Copy as Markdown, Copy as HTML Code, Copy as Plain Text, Paste as Plain Text.
- Format ▸ Bold, Italic, Strikethrough, Code, Hyperlink, Clear Format (⌘\; removes emphasis, strikethrough, highlight, code, sub/superscript, link and simple HTML marks, also marks just outside the selection; snake_case and escaped characters stay).
- Paragraph ▸ Heading 1–4, Paragraph, Quote, Bullet / Numbered / Task List. Insert ▸ Table, Image, Code Block, Mermaid Diagram (a starter flowchart), Horizontal Line.
- MarkCraft's own: Ask Assistant ▸ Improve Writing, Fix Spelling and Grammar, Make Shorter, Explain, Summarize, Ask About This… (opens the panel and sends the request about the selection, or the section around the cursor when nothing is selected, without changing the panel's Send choice); Capitalize Title.
- Search with Google (the selection, opened in the browser), Select All.
- Items that need selected text are greyed out without one. A right-click on the selection keeps it selected (the text box would otherwise drop it when any mouse button goes down), so the menu acts on it; a right-click outside the selection moves the cursor there first, as macOS text editors do, so Paragraph and Insert act where you clicked.
- Copy As, Clear Format and Mermaid Diagram are in the menu bar too (Edit ▸ Copy As, Format ▸ Clear Format, Paragraph ▸ Mermaid Diagram).

- Assistant panel, bottom row: the Send choice (Selection, Section, Document) wraps onto a second line when the panel is narrow; the Send / Stop button keeps its own space on the right, so nothing overlaps.
