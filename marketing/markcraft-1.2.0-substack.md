# Substack post: MarkCraft 1.2.0

Image: markcraft-1.2.0-featured.png (1200 × 630), at the top of the post

---

## Title

MarkCraft 1.2.0: Git, Math and the Everyday Tools a Writer Needs

## Subtitle

The free Markdown editor gets version control, MathJax equations, Find and Replace, folder search, pictures by paste, crash-safe drafts and four new export formats.

---

When MarkCraft 1.1.0 shipped, it had an AI assistant that asks before it changes anything. It still had gaps, though. There was no Find and Replace, and no way to see what had changed since the last commit. Equations showed as raw code, and pasting a screenshot did nothing.

Version 1.2.0 closes those gaps. Here's everything that's new since 1.1.0.

### Git, built in

Plenty of writing lives in git repositories (docs, books, blogs), so MarkCraft now speaks git directly. It uses the git already on your computer, and it never asks for a password of its own.

- **See where you are.** The title bar shows the branch. Changed files get a letter in the sidebar: M for modified, U for new.
- **Compare with Last Commit** (⌥⌘D) shows what you've changed in the current document as a before-and-after, unsaved edits included.
- **The Changes tab** lists every changed file with a tick box. Write a message and commit the files you ticked, then Pull or Push. Discard always asks first, and new files go to the Trash rather than vanishing.
- **✨ Write Message** hands the changes to the assistant, which drafts a short commit message for you to check.
- **File History** (⌥⌘H) lists every commit that touched the document. Pick one to see that version, or what's changed since. Restore it with one click; it isn't saved until you save, and ⌘Z undoes it.
- **Branches.** The branch name is a menu: switch branches or start a new one.
- **Getting started.** A plain folder gets a "Make It a Repository" button, and File ▸ Clone Repository copies one from GitHub and opens it.

### Find, search and open

- **Find and Replace** (⌘F, ⌥⌘F) works like Typora's search panel, with Whole Word, Case Sensitive and Regular Expression options. Replace All is a single step, so one ⌘Z undoes it.
- **Search in Folder** (⇧⌘F) looks through every Markdown file in the open folder. Results are grouped by file with each match highlighted; click one to jump straight there.
- **Open Quickly** (⇧⌘P) jumps to a file by typing part of its name.
- **File ▸ Open Recent** lists your last ten files and five folders.

### Math

Write `$E=mc^2$` in a sentence or a `$$` block on its own lines, and MarkCraft typesets it. It uses MathJax 4, the same engine and font Typora uses, so fractions, sums, matrices and aligned equations look the way you'd expect. The TeX shows while you edit that line, and the equation appears when you move on. Equations come along in exports too: as vector graphics in HTML and EPUB, as pictures in Word, RTF and the image export, and as TeX in LaTeX.

### Pictures, the easy way

Drag a picture onto the page, paste a screenshot, or use Format ▸ Insert Local Image. MarkCraft copies it into a `name.assets` folder beside your document and writes the link for you. That's Typora's "copy image to ./${filename}.assets" convention, so your documents stay portable.

### Spelling

On the Mac, misspelled words get a wavy red underline as you type, using the Mac's own spell checker. Right-click one for suggestions, Learn Spelling or Ignore Spelling. Code, links and equations are left alone.

### Never lose a draft

- **File ▸ Auto Save** saves documents a few seconds after you stop typing.
- **Draft recovery.** Even with Auto Save off, MarkCraft keeps a copy of anything unsaved. If it ever closes badly, the next start offers to recover your drafts, and File ▸ Recover Unsaved Drafts is always there.

### More ways out

PDF, Word and HTML are now joined by four more exports:

- **EPUB** for e-readers, with a contents page built from your headings.
- **LaTeX**, with your equations kept as TeX.
- **RTF**, for Word, Pages and LibreOffice.
- **Image**, one tall PNG of the whole document, laid out like the page.

### Smaller things that add up

- **Tables of contents.** Type `[toc]` on its own line and the document's headings appear there; click one to jump to it.
- **YAML front matter** at the top shows as a tidy grey box, and exports leave it out.
- **Line numbers in code blocks**, if you like them (View menu).
- **A right-click menu** in the editor: Copy as Markdown, HTML or plain text, Format, Paragraph and Insert submenus, Clear Format, link actions, Search with Google, and Ask Assistant to improve, fix, shorten, explain or summarize the selection.
- **Same-named files from different folders** each get their own tab, and the tab tells you which folder it's from.
- **Shortcuts everywhere.** Every menu shortcut now works on Windows and Linux too.

### Get it

MarkCraft is free and needs no account. Installers for Mac, Windows and Linux (.deb and a general tarball) are on the Releases page:

https://github.com/cwoodruff/markcraft/releases/latest

It's written in Rust, and the source is on GitHub if you'd like to see how it's put together. If something you rely on is still missing, reply and tell me what it is.
