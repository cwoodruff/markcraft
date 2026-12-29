# MarkCraft

**An AI-enhanced Markdown editor that formats as you write.**

MarkCraft is a calm, fast Markdown editor for Mac, Windows and Linux. You write
in a clean formatted view where headings, lists, tables and code blocks look
finished as you type, and the Markdown underneath stays plain text you own. When
you want the raw text, switch to source mode, or put both side by side and they
scroll together.

It's built for real documents: a sidebar shows a whole folder of articles with
previews, tables wrap neatly however wide they are, Mermaid diagrams (C4
included) draw right in the page, and you can export to PDF, Word and HTML or
print. An optional AI assistant sits beside your document and works with the
agents you already use (Claude Code, GitHub Copilot, and local models in Ollama,
oMLX or MTPLX). Unless you turn on automatic edits, each change waits for your Accept
or Reject.

MarkCraft is written in Rust with [eframe/egui](https://github.com/emilk/egui).
It's free and needs no account; the app never stores an AI key.

## Get the latest release

**Download the newest installers from the repository's
[Releases page](https://github.com/cwoodruff/markcraft/releases/latest).**
Each release has:

| Platform | Installer |
| --- | --- |
| macOS (Apple Silicon and Intel) | `MarkCraft-<version>-macOS.dmg` |
| Windows 10 / 11 | `MarkCraft-<version>-Windows-Setup.exe` |
| Debian, Ubuntu and similar (x86_64) | `markcraft_<version>-1_amd64.deb` |
| Other Linux (x86_64) | `MarkCraft-<version>-Linux-x86_64.tar.gz` |

[INSTALLERS.md](INSTALLERS.md) walks through installing on each system,
including the "Open Anyway" step macOS asks for with each new version.

## What it does

- **Write in the formatted view, source mode or side by side.** Every view is
  editable; in side by side the two panes keep the same line at the top.
- **A folder in the sidebar.** File ▸ Open Folder shows every Markdown file as a
  title and a short preview; an outline of the current document is one click away.
- **Tabs.** Open as many documents as you like, including files with the same
  name from different folders (each tab then shows its folder). Files opened
  from Finder, File Explorer or a file manager join the window that's already
  open, each in a new tab.
- **Tables that read well.** Full-width tables with shaded rows; long cells wrap
  inside their column instead of breaking the grid.
- **Diagrams.** Mermaid code blocks become diagrams: flowcharts, sequence, class,
  state, ER, Gantt, mind maps and the C4 model (Context, Container, Component,
  Dynamic, Deployment). Double-click a diagram to edit its text side by side.
- **Code blocks** highlighted in 127+ languages.
- **Paste that keeps formatting** from web pages, Word and Google Docs, turned
  into clean Markdown (or Paste and Match Style for plain text).
- **A right-click menu** in the editor: Copy as Markdown, HTML or plain text,
  Format, Paragraph and Insert submenus (tables, images, code, Mermaid diagrams),
  Clear Format, open or copy the link under the pointer, search the web, and Ask
  Assistant to improve, fix, shorten, explain or summarize the selection.
- **Git built in.** When the open folder is a git repository, the title bar
  shows the branch, changed files are marked in the sidebar, Compare with Last
  Commit shows what you've changed, and the Changes tab commits the files you
  tick, pulls, pushes and discards (after asking; new files go to the Trash, or
  the Recycle Bin on Windows). File History shows and restores older versions, the
  branch menu switches or creates branches, and you can turn a folder into a
  repository or clone one from GitHub. The assistant can write the commit message
  for you.
- **Find, search and open quickly.** Find and Replace in the document (⌘F,
  ⌥⌘F) with case, whole-word and regular-expression options; Search in Folder
  (⇧⌘F) lists every match in the folder's files; Open Quickly (⇧⌘P) jumps to a
  file by typing part of its name; File ▸ Open Recent.
- **Spelling** checked as you type (on the Mac), with suggestions, Learn and
  Ignore on right-click.
- **Pictures** by drag-and-drop or paste (screenshots too): they're copied into a
  "<name>.assets" folder beside the document and linked for you.
- **Auto Save and drafts.** File ▸ Auto Save saves as you go; unsaved work is
  kept as drafts you can recover after a crash. A save or export that's
  interrupted leaves the old file whole (with a few exceptions, see 1.2.4 and
  1.2.6 below).
- **Math.** `$E=mc^2$` and `$$` blocks are typeset by MathJax, the engine
  Typora uses, right in the page and in exports. Two exceptions: PDFs and
  printed pages show an equation inside a line of text as its TeX code, and
  LaTeX files keep the TeX.
- **Tables of contents** (`[toc]`), YAML front matter, and optional line
  numbers in code blocks.
- **Capitalize Title** in APA, AP, Chicago, MLA, AMA, Bluebook or New York Times
  style, or in sentence case (Wikipedia).
- **Focus and typewriter modes**, System, Light, Paper and Dark app themes, and
  separate editor themes for the formatted and source views (nine built in, or
  your own as a small .json file).
- **Export and print.** PDF, Word (.docx), HTML, EPUB, LaTeX, RTF and image
  export. Diagrams go in as pictures, except in LaTeX, which gets their Mermaid
  text (and a few cases listed under 1.2.7's known issues). File ▸ Print uses
  the system print dialog on the Mac; on Windows and Linux it opens the pages in
  your PDF viewer, to print from there.
- **AI assistant (optional).** A panel on the right (⌘J) for Claude Code and
  GitHub Copilot (through the Agent Client Protocol) and local models in Ollama,
  oMLX and MTPLX. Send it your selection, the current section or the whole document.
  Two switches decide how much it can do alone, both off at first:
  *auto-accept document edits* (otherwise each change is a before-and-after card
  with Accept and Reject) and *auto-accept commands*. If a change is already in
  your file and still waits when you close MarkCraft, it asks which version to
  keep. Keep several sessions, name them, and pick up where you left off.

## Releases

The newest release is always on the
[Releases page](https://github.com/cwoodruff/markcraft/releases/latest).

### 1.2.7
**If you use Discard on Windows or Linux, or the assistant with a model on your
own computer, please update.** Earlier versions could lose text there.

New:
- **MTPLX** is in the list of assistants, next to Ollama and oMLX, for models on
  your own computer. If you already have a list, it's added once at the end.
- You can change the address of a model server more easily: the **Server
  address** box in the panel's settings takes a short one such as
  `localhost:8001`, has a **Use default** button, and says why it can't use an
  address. oMLX and MTPLX both start at port 8000. To run them together, start
  one on another port and change its address here. If the wrong one answers and
  says what it is, MarkCraft tells you.
- Equations are drawn about five times as fast, and the first one after you
  start MarkCraft appears sooner. We measured this with 20 short equations on
  GitHub's Mac, Windows and Linux computers. They look the same.
- Equations can be nested much deeper. One that's still too deep, or needs too
  much memory, shows a message; the others are still drawn, and macros you
  defined with `\newcommand` or `\def` keep working. A message about a mistake in
  an equation no longer ends in "(unknown at ...)".

Fixed in Discard:
- New files now go to the Recycle Bin on Windows and to the Trash on Linux, as
  they already did on the Mac. Before, they were deleted for good. A file that
  can't go there, for example on a network drive, stays where it is, and
  MarkCraft says so.
- The question before it says what happens to renamed files, and names every
  open document whose unsaved changes go. Escape closes it.
- What you type after you click Discard is kept: for a new file, in an untitled
  document. Until it's done, its files aren't saved, also not by Auto Save, and
  quitting waits up to 10 seconds for it.
- It waits for the assistant. If the assistant is working on one of the files,
  or its change there waits for Accept or Reject, the question says which file
  and what to do. While Discard runs, the assistant can't change those files
  through MarkCraft, and Reject no longer brings a discarded file back. If
  another program writes to one of them meanwhile, MarkCraft names it.
- It also works for files you changed after `git mv` or `git add`, no longer
  deletes a file added with `git add -N` for good, and no longer overwrites a
  new file that has the old name of one it puts back.

Fixed in the assistant:
- A change from a local model that arrives cut off or garbled isn't made any
  more. Before, it could empty your document or delete a passage. The step now
  shows as failed, and the model can try again.
- When a document or a conversation is too long for a local model, MarkCraft
  says so in plain words, with the model's limit if the server gives it. You can
  then go on in the same conversation; before, every later message failed too. A
  message that failed or that you stopped still shows, but the model doesn't
  see it again, so repeat it if it still matters. An answer cut off at the
  model's limit is marked.
- After **Stop**, nothing the assistant still sends goes into your document, also
  with *auto-accept document edits* on. Quitting while it waits for your answer
  no longer sends one more request to a local model.
- Settings you edit by hand in `agents.json` are kept, also while MarkCraft runs,
  and show after a restart. If MarkCraft can't use that file, or the one with
  your conversations (`agent-sessions.json`), it leaves it as it is, and the
  panel says so. It also says when it can't save a setting.
- If a conversation's assistant can't be found, nothing is sent until you choose
  one, also in conversations from earlier versions.
- On the Mac, the question whether MarkCraft may connect to devices in your
  network says what it's for: a model server on another computer. If that server
  can't be reached, MarkCraft names the setting to check.

Known issues:
- Servers with an https address, or that require an API key, don't work yet.
  MarkCraft says so.
- If you go back to 1.2.6 and edit the list of assistants by hand there, a
  conversation can have a different assistant once you return to 1.2.7, so check
  its name before you send.
- Chemistry reactions with an arrow aren't drawn, as in 1.2.6:
  `\ce{2H2 + O2 -> 2H2O}` shows an error, and with text over the arrow, as in
  `\ce{A ->[x] B}`, there's a box in its place. Formulas such as `\ce{H2O}` work.
- Some diagrams are exported as their Mermaid text instead of a picture: in HTML
  and EPUB those inside a block quote, and in PDF, Word and RTF those inside a
  footnote. Earlier versions do this too.
- These are still open from 1.2.6, where you'll find the details:
  - On Windows, signing out, restarting or shutting down closes MarkCraft without
    asking and without saving. Your text is offered at the next start, but we've
    never tried this with a real sign-out: save first.
  - The assistant can still replace something you typed without asking, for
    example when you use **Save As** while it works. Save before you ask, and
    wait until it finishes before you type.
  - After **Save As**, accepting a change to the old file puts it in the new
    document.
  - A change another program makes to a file the assistant is working on is taken
    for the assistant's, and your older text can replace it.
  - Letters typed in the same instant as a click can be lost, and a click on a
    tab's × can miss.
  - On Windows, Git's own window can open for a moment and take what you type.
- The installers aren't signed. macOS warns you the first time you open each new
  version, and Windows when you run the installer. [INSTALLERS.md](INSTALLERS.md),
  section 5, says what to do; on your own Macs, `tools/trust-on-this-mac.sh`
  stops the warning.

### 1.2.6
- Assistant: closing or quitting MarkCraft now says so when the assistant has
  changed your file and you haven't chosen Accept or Reject yet. **Save** puts
  your text back in the file, **Don't Save** keeps the assistant's version. This
  also works for a change made just before you close, and for a document whose
  tab you closed while the assistant was working: it opens again for the
  question. (If its file was changed once more since, your text opens as an
  untitled document, and Save asks where to put it.) Auto Save no longer writes
  over such a change while MarkCraft is closing; if you cancel closing, it can
  do so again afterwards. A change that's only proposed, and not in the file
  yet, isn't asked about: it's dropped, and your file stays as it is.
- After a crash, the next start offers your text from before the assistant's
  change, if that change was still waiting for Accept or Reject. A change that
  was already accepted, by you or automatically, isn't covered.
- Assistant: MarkCraft now notices when a short word you added is dropped, even
  if the same word is elsewhere in the document. The change then waits for you.
  (One rare case is left, see below.)
- Line endings the assistant changed are now also put back when MarkCraft closes
  without having been able to ask, and when you delete an assistant session just
  after its last change. On the Mac, quitting while a file window is open can
  still leave them changed.
- If an export fails, for example because the disk is full, or is interrupted by
  a crash or power cut, the file that was there stays as it was. The exception
  is a file MarkCraft has to write into directly, for example in a folder where
  you can't add files, when the file belongs to someone else, or on Windows when
  another program has it open: a crash or a disk error can still damage that
  one. An interrupted export can leave a temporary file in the folder. It's
  hidden on Mac and Linux; on Windows its name starts with ~markcraft.
- Recovery drafts: text you chose not to keep with **Don't Save** is no longer
  offered at the next start, and quitting right after saving no longer leaves an
  older draft behind.
- Typesetting equations takes about 12% less time, measured on one Mac.

Known issues:
- On Windows, signing out, restarting or shutting down with unsaved text closes
  MarkCraft without asking and without saving, also with Auto Save on. Your text
  is kept in the recovery drafts and offered at the next start, now with what
  you typed in the last few seconds too. We tried this with the messages Windows
  sends, not with a real sign-out. A few limits are left, so it's still safest to
  save before you sign out:
  - If Windows ends MarkCraft while your last keys are still coming in, the
    recovered text can be slightly off there. What you did last with Backspace,
    Delete, Tab or a shortcut such as Paste can be missing, and letters typed
    after one of those, an arrow key or a click can be in the wrong place.
  - Text you're still composing with an input method, for Chinese or Japanese
    for example, isn't kept.
  - Letters can still be lost if you switch between typing and clicking many
    times while MarkCraft is responding very slowly.
  - If one of MarkCraft's question or file windows is open and the assistant is
    still working, or its change still waits for you, the file can keep the
    assistant's line endings.
- The assistant can still replace something you typed without asking. This
  mostly matters with **Auto-accept document edits** on, but all three cases can
  also happen after you allow a single edit:
  - It works from an older version of the text, from the file on disk or
    remembered from earlier in the conversation, even though MarkCraft gave it
    the newer one. Then whole sentences can go.
  - Rarely: it rewrites the place where you added a word, and its own sentence
    has the same word next to the same neighbor. If you made "it is here" into
    "it is not here" and it writes "it is not there. it is here", your "not" is
    gone from your sentence, but MarkCraft takes the assistant's "not" for
    yours.
  - Rarely: while it works, you save its document under another name, open the
    first file again, add words and save. The assistant can then write over that
    file without asking, and your words are gone from it. Its version also
    replaces the text in the document with the new name.

  Until it's fixed: turn that setting off, save before you ask, and wait until
  the assistant finishes before you type. In the first two cases, Undo brings
  your text back in an open document until you leave its tab.
- After **Save As**, accepting a change to the old file puts it in the new
  document. It replaces words you typed there before the change arrived; the
  button then says **Accept and Replace**. Undo brings them back until you leave
  the document's tab.
- If another program changes a file while the assistant is working on it, or
  after the assistant stopped unexpectedly, MarkCraft takes that for the
  assistant's change, also for a document you've closed. Your own older text can
  then replace it if you save, or by Auto Save, usually once the assistant has
  finished. For a document you've closed, it can happen if you choose Save when
  MarkCraft closes, or by Auto Save if you cancel closing.
- Letters typed in the same instant as your first click into the text can be
  lost, most likely in a large document. Letters typed while you hold a mouse
  button down can be lost too.
- A click on a tab's × can miss if it comes in the same instant as the mouse
  reaches the tab: nothing happens, or the tab only comes to the front. No text
  is lost; click again.
- On Windows, Git's own window can still open for a moment when you commit, pull,
  push, clone, discard changes or switch branches, because Git may ask for a
  password there. Wait until it's gone before you type.
- (Fixed in 1.2.7.) On Windows and Linux, **Discard** deletes new files for
  good, although its question says they go to the Trash. Only the Mac moves them
  there. If Git lists a file as renamed (R), its renamed copy is deleted too, and
  the old one comes back as it was in the last commit. A file renamed outside Git usually
  shows as one new and one deleted file: discarding only the new one doesn't
  bring the old one back.

### 1.2.5
- Windows: closing MarkCraft while it's minimized, with unsaved text to ask
  about, now shows its question in front. In 1.2.4 the question stayed hidden,
  and a key could answer it. A question now also ignores the keyboard until you
  can see it and have stopped typing for half a second.
- Windows: letters no longer go missing while you type. Every few seconds
  MarkCraft asked Git for news, and Git's own window opened for a moment and
  took what you typed. We measured this in 1.2.4; 1.2.0 to 1.2.3 start Git in
  the same way.
- Line endings: Windows and other systems mark the end of a line differently. A
  file now keeps the kind it has when you save it, also when the assistant edits
  it. Before, saving a Windows file changed every line, and Git showed all of
  them as changed.
- After a crash or a power cut in the middle of a save, text could stay behind
  in a hidden file. MarkCraft now moves such text to its drafts and offers it at
  each start, until you recover or delete it. (Once you've seen it there, it's
  kept for 14 days.) This happens a day or more after the crash: at the next
  start, or for a document's folder when you save something in it. In your
  document folders MarkCraft only touches files it made on this computer.
  Leftovers on network folders and most USB drives, and those from 1.2.4 and
  earlier, stay where they are. In Dropbox and other shared folders, leftovers
  made by another computer stay where they are too.
- Recover Unsaved Drafts: Delete All asks first, and a double-click takes only
  one draft. A draft that can't be read is kept, and MarkCraft says why. Text
  that's still open in MarkCraft isn't listed.
- Mac: a hidden file stays hidden after you save it.
- Mac: saving a new document in a folder where you may add files but not delete
  them no longer leaves an extra hidden file there.
- The ready-made GitHub tools that build and test MarkCraft are now locked to
  exact versions, so a change to one of them can't slip in unnoticed.
- Installers are only published once the tests pass on macOS, Windows and Linux
  (for this release too, except one speed test).

Known issues:
- The assistant can still replace something you typed without asking, in two
  cases. One: you typed a short word it hasn't seen (while it works, or before
  you asked without saving), and the same word is elsewhere in the document.
  Two: it works from an older version of the text, from the file on disk or
  remembered from earlier in the conversation, even though MarkCraft gave it the
  newer one; then whole sentences can go. This mostly matters with **Auto-accept
  document edits** on, but also after you allow a single edit. Until it's fixed:
  turn that setting off, save before you ask, and wait until the assistant
  finishes before you type. Undo brings your text back until you leave the
  document's tab.
- On Windows, signing out, restarting or shutting down with unsaved text closes
  MarkCraft without asking, and the last few seconds of typing can be lost, also
  with Auto Save on. Earlier text is kept in the recovery drafts and offered at
  the next start. Save before you sign out. A fix is planned for a later release.
- On Windows, Git's own window can still open for a moment when you commit, pull,
  push, clone, discard changes or switch branches, because Git may ask for a
  password there. Wait until it's gone before you type.
- Text you chose not to keep with **Don't Save** can still be listed in **File ▸
  Recover Unsaved Drafts…**.
- If you quit right after saving, the next start can offer an older draft of that
  document. The saved file is the right one: delete the draft.

### 1.2.4
**If you use the assistant, please update.** Earlier versions could put its
change into the wrong document.

- Assistant: a change only goes into the document it was made for, even after
  you switch tabs. Before, it went into whichever document was in front and
  could overwrite it, also with automatic edits on. If the document has been
  closed, no other document is changed and the assistant panel says so; an
  assistant that writes files itself may already have changed the file on disk.
- Mac: quitting with unsaved changes now asks first, as closing the window does.
  Before, ⌘Q closed MarkCraft without asking, and so did the quit request macOS
  sends when you quit from the Dock or log out. Drafts were still offered at the
  next start, but the last few seconds of typing could be lost, also with Auto
  Save on. If you're logging out, that stops while MarkCraft asks or saves: log
  out again afterwards. With unsaved text behind an open file window, close that
  window first, then quit again.
- Closing MarkCraft while it was minimized, for example from the Windows
  taskbar, closed it without asking about unsaved changes, and without saving
  them when Auto Save was on. Now it asks, or saves first. Where MarkCraft isn't
  allowed to bring its window back, as on some Linux desktops, open the window
  yourself to answer. If you close it again after 10 seconds instead, it closes,
  and your unsaved text is offered at the next start. On Windows, saving first
  works, but the question stays hidden (see the known issues).
- Mac: quitting while an Open, Open Folder or Save As window was showing, with
  nothing unsaved, could crash MarkCraft. Now it quits normally. No text was
  lost.
- What you type, paste or choose in a menu just before closing the window or
  quitting is now in the document before MarkCraft asks or saves. Before, the
  last key could be missing from the saved file, also with Auto Save on.
- Assistant: when its version may be missing words you typed, the change waits
  for you, even with automatic edits on. The button then says **Accept and
  Replace** (see the known issues for the exceptions).
- File History: Restore only changes the document whose history you opened.
  Before, it changed whichever document was in front.
- Safer saving: a crash, a power cut or a full disk while saving leaves either
  the old file or the new one, never half of it. This covers documents, drafts
  and settings, and keeps who may open the file. The exception: when a file can't
  be replaced that way, MarkCraft writes it directly, as before. That happens in
  some folders, with files someone else owns, and on Windows also with files
  another program has open or that a program run as administrator made.
- New File no longer empties an existing `.md` file when you type its name
  without the ending.
- A commit stops, and says why, when an open document can't be saved first.
- Rejecting an assistant's change tells you when the file couldn't be put back,
  and you can try again.
- Auto Save reports a file it can't save once instead of over and over, also for
  documents in other tabs.
- Equations are typeset faster: about 40% less time in our test build, and 37%
  fewer processor instructions per equation in the release build.
- Installers are only published once the tests pass on macOS, Windows and Linux
  (for this release, except one speed test).

Known issues:
- On Windows, if you close MarkCraft while it's minimized and it has unsaved text
  to ask about, its window comes back but the question stays hidden, and
  MarkCraft keeps the processor busy. This happens with Auto Save off, or when
  Auto Save can't save the text, as in a document without a file. **If the window
  comes back without a question, don't type:** a key can answer it, and "n" closes
  MarkCraft without saving. To get out, end MarkCraft in Task Manager: it offers
  the text from its recovery drafts at the next start. If it closed because of a
  key, look in **File ▸ Recover Unsaved Drafts…**. Save before you minimize or
  close. A fix is planned for the next release.
- On Windows, letters can go missing while you type, in short gaps every few
  seconds. We don't know the cause yet, and earlier versions probably do it too.
  Check what you typed. A fix is planned for the next release.
- The assistant can still replace something you typed without asking, in two
  cases. One: you typed a short word it hasn't seen (while it works, or before
  you asked without saving), and the same word is elsewhere in the document.
  Two: it works from an older version of the text, from the file on disk or
  remembered from earlier in the conversation, even though MarkCraft gave it the
  newer one; then whole sentences can go. This mostly matters with **Auto-accept
  document edits** on, but also after you allow a single edit. Until it's fixed:
  turn that setting off, save before you ask, and wait until the assistant
  finishes before you type. Undo brings your text back until you leave the
  document's tab.
- On a Mac, saving a file marked Hidden makes it visible again. This will be
  fixed in the next release.
- On Windows, signing out, restarting or shutting down with unsaved text closes
  MarkCraft without asking, and the last few seconds of typing can be lost, also
  with Auto Save on. Earlier text is kept in the recovery drafts and offered at
  the next start. Save before you sign out. This will be fixed in the next
  release.

### 1.2.3
- Editor themes: choose the formatted view's and the source view's colours and
  fonts separately (Themes ▸ Formatted View / Source View): GitHub, Newsprint,
  Night, Pixyll and Whitey after Typora's themes, plus Solarized Light and Dark,
  Dracula and Monokai, or your own in the Themes folder.
- File ▸ New Window (⇧⌘N) opens another MarkCraft on every system.
- Close Folder also closes the folder's open documents (asking about unsaved
  changes first).

### 1.2.2
- Selecting text no longer makes the lines jump about.
- Dragging a selection past the top or bottom of the page scrolls it, so you can
  select more than fits on screen.

### 1.2.1
- Files opened from File Explorer (Windows) or a file manager (Linux) while
  MarkCraft is running open as new tabs in that window, instead of starting
  another copy; several opened together all land in one window. (Finder on the
  Mac already did this.)
- The sidebar's preview of each file leaves out equations instead of showing
  their TeX.
- A new featured image and release posts for 1.2.0 in `marketing/`.

### 1.2.0
- Git, read-only: the title bar shows the open folder's branch, changed files get
  a mark in the sidebar (M modified, U new), and View ▸ Compare with Last Commit
  (⌥⌘D) shows the document's changes as a before-and-after.
- Git, everyday actions: a Changes tab in the sidebar lists changed files with
  tick boxes, then Commit (with ✨ Write Message, where the assistant drafts the
  message), Pull, Push and Discard (always asks first; new files go to the Trash
  on the Mac, but were deleted for good on Windows and Linux until 1.2.7).
- Git, history and branches: File History (⌥⌘H) lists a document's commits, shows
  any older version or what changed since, and restores it (after asking; undo
  with ⌘Z). The Changes tab's branch menu switches branches or makes a new one,
  turns a plain folder into a repository, and File ▸ Clone Repository copies one
  from GitHub.
- Find and Replace (⌘F, ⌥⌘F) with case, whole-word and regular-expression
  options; Search in Folder (⇧⌘F) in the sidebar; Open Quickly (⇧⌘P); File ▸
  Open Recent.
- Spell checking as you type (Mac), with suggestions on right-click.
- Pictures by drag-and-drop or paste, copied into a "<name>.assets" folder
  beside the document.
- Auto Save (File menu) and Recover Unsaved Drafts after a crash.
- Math: `$…$` and `$$` blocks typeset by MathJax (as in Typora), in the page and in exports.
  PDFs and printed pages show math inside a line as its TeX code; LaTeX keeps the TeX.
- `[toc]` tables of contents, YAML front matter, and line numbers in code blocks.
- Export as EPUB, LaTeX, RTF and Image.
- Every menu shortcut now works on Windows and Linux too (Image is Ctrl+Shift+I
  there).

### 1.1.1
- A right-click menu in the formatted view and source mode with Copy / Paste As,
  Format, Paragraph, Insert, link, search and Ask Assistant actions; Clear Format
  (⌘\) and Insert Mermaid Diagram also in the menu bar. Right-clicking selected
  text keeps it selected, so the menu acts on it.
- The assistant panel's bottom row no longer overlaps when the panel is narrow:
  the Selection / Section / Document choice wraps and the Send button keeps its space.
- Open files with the same name from different folders: File ▸ Open, Finder and
  links open a new tab, and tabs with the same name show their folder.
- The assistant panel shows file paths as short names, so your folders don't
  appear in its steps (or in screenshots of it).

### 1.1.0
- New AI assistant panel (⌘J) for Claude Code, GitHub Copilot, Ollama and oMLX,
  with replies as they're written, the agent's plan and steps, and a Stop button.
- Two settings: auto-accept document edits and auto-accept commands, both off by
  default; edits otherwise wait as before-and-after cards with Accept and Reject.
- Assistant sessions: start new ones, switch between them, rename and delete
  them; they're kept between launches.
- Printing with File ▸ Print (⌘P): on the Mac through the system print dialog, on
  the paper your printer uses; on Windows and Linux from your PDF viewer.
- Tables now span the page with shaded alternate rows and roomier cells.
- Diagrams follow the theme (a dark diagram theme in the Dark theme) and use
  cleaner spacing.
- Long headings in PDFs get proper space between their lines.

### 1.0.3
- Mermaid diagrams, including the C4 model, are drawn in the formatted view.
- The formatted view shows only the diagram; double-click it to edit its text in
  the side-by-side view, where it redraws as you type.
- PDF and Word exports include diagrams as pictures; HTML export includes them as
  sharp vector images.

### 1.0.2
- In the side-by-side view, scrolling either pane keeps the other on the same line.

### 1.0.1
- Wide tables wrap their text inside each column instead of running off the page.
- Updated PDF and ZIP libraries with security fixes.

### 1.0.0
- First release: the formatted, source and side-by-side views (all editable),
  focus and typewriter modes, and four themes.
- A sidebar with a folder of articles and a document outline; File ▸ Open Folder.
- Tabs, syntax-highlighted code blocks, paste that keeps formatting, and
  Capitalize Title.
- Export to PDF, Word and HTML.
- Installers for macOS, Windows and Linux, and "Make MarkCraft the Default for
  Markdown" on the Mac.

## Build it yourself

You need Rust 1.95 or later (from https://rustup.rs) and, new in 1.2.7, a C
compiler. If you can already build Rust programs, you probably have one:

- **Mac:** Apple's Command Line Tools (`xcode-select --install`).
- **Windows:** Visual Studio 2022 version 17.5 or later, or its Build Tools, with
  "Desktop development with C++".
- **Linux:** gcc or clang (on Ubuntu: `sudo apt install build-essential`).

Then, in this folder:

```
cargo run --release
```

On Linux, first install the packages listed under "System libraries" in
`.github/workflows/test.yml`.

`cargo test` runs the self-checks. To build the installers yourself, see
[INSTALLERS.md](INSTALLERS.md).

The assistant is optional and uses the agents you install yourself: Claude Code
through `npx @agentclientprotocol/claude-agent-acp`, GitHub Copilot through
`copilot --acp`, or a local [Ollama](https://ollama.com), oMLX or MTPLX server. The first two
sign themselves in; MarkCraft never sees a key, and can't use a local server that
requires one. oMLX and MTPLX both use port 8000 at first, so running both at once
means starting one on another port and changing its Server address in the panel's
settings.

## What's where

| Path | What it is |
| --- | --- |
| `src/main.rs` | The window: title bar, tabs, sidebar, editors, menus' actions, settings |
| `src/live.rs` | The formatted (live) view: Markdown styling that stays editable |
| `src/highlight.rs` | Syntax colours for code blocks (127+ languages) |
| `src/diagram.rs` | Mermaid diagrams (C4 too), drawn with the merman library |
| `src/agent.rs`, `src/agent_panel.rs` | The AI assistant panel: Claude Code and Copilot over ACP, Ollama, oMLX and MTPLX over their local servers |
| `src/trash.rs` | Moves a file to the Trash or the Recycle Bin, or says why it can't |
| `src/git.rs` | Git: branch, changed files, a file's history and older versions, commit, pull, push, discard, branches, init and clone |
| `src/discard_gate.rs` | Keeps assistants from writing files while their changes are discarded |
| `src/print.rs` | File ▸ Print: the system print dialog on the Mac, the PDF viewer on Windows and Linux |
| `src/edit.rs` | Text changes behind the Paragraph and Format menus |
| `src/menu.rs` | The commands and the native macOS menu bar |
| `src/find.rs`, `src/extras.rs` | Find and Replace, folder search, Open Quickly, Open Recent, Auto Save and drafts, pictures by drop or paste |
| `src/safe_write.rs`, `src/made_here.rs` | Saving without leaving a half-written file, keeping the file's permissions, and clearing up after interrupted saves |
| `src/line_endings.rs` | Keeping each file's own line endings |
| `src/question.rs` | Question and error boxes, and what Windows needs to show them |
| `src/themes.rs` | Editor themes: built-in ones, custom .json themes and finding their fonts |
| `src/spell.rs` | Spell checking with the Mac's spell checker |
| `src/math.rs`, `src/math_memory.rs`, `vendor/mathjax` | Math, typeset by MathJax 4 running in the QuickJS JavaScript engine |
| `src/files.rs` | The sidebar's folder / article list |
| `src/paste.rs` | Paste that keeps formatting (HTML / rich text to Markdown) |
| `src/titlecase.rs` | Capitalize Title in APA, AP, Chicago, MLA, AMA, Bluebook, NYT and sentence case |
| `src/docmodel.rs`, `src/pdf_export.rs`, `src/docx_export.rs`, `src/export.rs`, `src/export_more.rs` | Export to PDF, Word, HTML, EPUB, LaTeX, RTF and PNG |
| `src/instance.rs` | One MarkCraft at a time on Windows and Linux: files opened while it runs join its window |
| `src/macos_open.rs`, `src/default_app.rs` | Opening files from Finder; "Make MarkCraft the Default for Markdown" |
| `vendor/genpdf` | A copy of genpdf with PDF encoding and dependency compatibility fixes |
| `vendor/printpdf` | A copy of printpdf 0.3.4 adapted to use a current lopdf |
| `assets/` | The app icon in every size (`cargo run --example make_icon` redraws it) |
| `marketing/` | Release images, e.g. the 1200 × 630 featured image (`cargo run --release --example feature_image -- SCREENSHOT.png OUT.png "Headline" "Subtitle" "Footer" "Tagline"` makes one from a `--screenshot` picture) |
| `packaging/` | Mac, Windows and Linux installer files |
| `.github/workflows/test.yml`, `.github/workflows/installers.yml` | The tests on macOS, Windows and Linux, and the installers and release built once they pass |
| `tools/copy-source.sh` | Copies this source code to another folder |
| `tools/update-github.sh` | Copies it to `~/Git/markcraft`, commits and pushes to GitHub (`--release` also publishes installers) |
| `tools/trust-on-this-mac.sh` | Stops the first-open warning on your own Macs (see INSTALLERS.md section 5) |
