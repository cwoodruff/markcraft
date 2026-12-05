# Installing MarkCraft on your laptops

MarkCraft comes as a normal installer for each kind of computer:

| Computer | Installer file | What it does |
| --- | --- | --- |
| Mac (Apple Silicon or Intel) | `MarkCraft-1.0.0-macOS.dmg` | A disk image: drag MarkCraft into Applications |
| Windows 10 / 11 | `MarkCraft-1.0.0-Windows-Setup.exe` | A setup wizard with Start Menu and Desktop shortcuts and an uninstaller |
| Linux (Ubuntu, Debian, Mint, Pop!_OS…) | `markcraft_1.0.0-1_amd64.deb` | A package you open with the Software app |
| Linux (any other) | `MarkCraft-1.0.0-Linux-x86_64.tar.gz` | A folder with an `install.sh` that installs it for you |

The Mac installer is already built: it's in the `dist` folder next to this file.
A Mac can't build the Windows and Linux installers, so GitHub builds those for
you for free (part 2 below).

---

## 1. Mac

### Install

1. Copy `dist/MarkCraft-1.0.0-macOS.dmg` to the Mac (AirDrop, a USB stick or a
   shared folder all work).
2. Double-click the `.dmg`. A window opens showing MarkCraft and your
   Applications folder.
3. Drag **MarkCraft** onto **Applications**. You can then eject the disk image.
4. Open MarkCraft from Applications or Launchpad.

**The first time only**, macOS may say *"MarkCraft can't be opened because Apple
cannot check it for malicious software"*. That's because the app isn't
registered with Apple (that costs $99 a year). To open it anyway:

- **Control-click** (or right-click) MarkCraft in Applications, choose
  **Open**, then click **Open** again. *or*
- Open **System Settings → Privacy & Security**, scroll down and click
  **Open Anyway** next to MarkCraft.

After that it opens normally.

### Make a new Mac installer yourself (after changes)

1. Open **Terminal** (in Applications → Utilities).
2. Type `cd ` (with a space), drag the `app` folder onto the Terminal window,
   and press Return.
3. Paste this and press Return:

   ```
   bash packaging/macos/build-dmg.sh
   ```

4. After a few minutes the new installer is in the `dist` folder.

---

## 2. Windows and Linux (built by GitHub)

You do this once; after that, new installers are one click away.

### Put MarkCraft on GitHub

1. Make a free account at **github.com**.
2. Install **GitHub Desktop** from **desktop.github.com** and sign in.
3. In GitHub Desktop choose **File → Add Local Repository…**, pick the `app`
   folder, and when it says it isn't a repository yet click
   **create a repository**, then **Create Repository**.
4. Click **Publish repository**. Leave **Keep this code private** ticked if
   you don't want others to see it, and click **Publish**.

### Build the installers

1. On github.com open your new **markcraft** repository.
2. Click the **Actions** tab. If GitHub asks, click
   **I understand my workflows, go ahead and enable them**.
3. Click **Build installers** on the left, then **Run workflow** →
   **Run workflow**.
4. Wait about 15 minutes until all three jobs have a green tick. Click the run
   and scroll to **Artifacts** at the bottom:
   - **MarkCraft-Windows**: the Windows setup program
   - **MarkCraft-Linux**: the `.deb` and the `.tar.gz`
   - **MarkCraft-macOS**: the same kind of `.dmg` as in part 1

   Each one downloads as a `.zip`; double-click it to get the installer out.

> Private repositories get 2,000 free build minutes a month. One full build
> uses about 150 of them, because Mac minutes count ten times.

### Install on Windows

1. Copy `MarkCraft-1.0.0-Windows-Setup.exe` to the laptop and double-click it.
2. If you see **"Windows protected your PC"**, click **More info**, then
   **Run anyway** (the installer isn't signed with a paid certificate).
3. Click **Next**, **Install**, **Finish**. MarkCraft is in the Start Menu and
   on the Desktop.
4. To open a Markdown file with it: right-click the file → **Open with** →
   **MarkCraft**.
5. To remove it: **Settings → Apps → Installed apps → MarkCraft → Uninstall**.

No administrator password is needed: it installs just for you.

### Install on Linux

**Ubuntu, Debian, Mint, Pop!_OS and similar:** double-click
`markcraft_1.0.0-1_amd64.deb` and click **Install**, or in a terminal:

```
sudo apt install ./markcraft_1.0.0-1_amd64.deb
```

**Other Linux:** unpack `MarkCraft-1.0.0-Linux-x86_64.tar.gz`, open the folder
in a terminal and run:

```
./install.sh
```

MarkCraft then appears in your applications menu. (`./install.sh --uninstall`
removes it again.)

---

## 3. Open Markdown files with MarkCraft

Once MarkCraft is installed, every system lists it as an editor for Markdown
(`.md`, `.markdown`) files. To make it the app that opens them when you
double-click, the easiest way everywhere is in MarkCraft itself:
**File → Make MarkCraft the Default for Markdown…**

What that does, and the manual way, on each system:

- **Mac:** it switches Markdown files to MarkCraft straight away. (By hand:
  click a `.md` file in Finder, **File → Get Info**, under **Open with** pick
  **MarkCraft**, then **Change All…**.) It works once MarkCraft is in
  Applications and you've opened it from there once.
- **Windows:** Windows only lets *you* change default apps, so it opens
  **Settings → Default apps → MarkCraft**; set `.md` and `.markdown` to
  MarkCraft there. (By hand: right-click a `.md` file → **Open with** →
  **Choose another app** → **MarkCraft** → **Always**.)
- **Linux:** it makes MarkCraft the default for Markdown for your account.
  `install.sh` already does this; after installing the `.deb`, use the menu
  item once. (By hand: right-click a `.md` file → **Open With** → MarkCraft →
  **Set as default**.)

---

## 4. Making a new version

1. In `Cargo.toml` change `version = "1.0.0"` to the new number, e.g. `"1.1.0"`. Everything else (the About box, every installer and its file name) picks it up from there.
2. Send the changes to GitHub. Open **Terminal** and paste:

   ```
   bash "/Users/cwoodruff/Documents/Craft Anything/typora/app/tools/update-github.sh"
   ```

   It copies the latest code into `~/Git/markcraft`, saves it as a commit and
   pushes it. Add a description in quotes at the end if you like, e.g.
   `… update-github.sh "Added Save All"`.
3. To publish the installers for the new version on a download page, run it
   with `--release` at the end:

   ```
   bash "/Users/cwoodruff/Documents/Craft Anything/typora/app/tools/update-github.sh" --release
   ```

   GitHub builds the Mac, Windows and Linux installers and attaches them to a
   Release named after the version (e.g. `v1.1.0`) about 15 minutes later.
   (Or run **Build installers** by hand, as in part 2.)

---

## Good to know

- **Settings** (your open folder, theme, title style) are kept per computer in:
  Mac `~/Library/Application Support/MarkCraft`, Windows
  `%APPDATA%\MarkCraft`, Linux `~/.config/markcraft`.
- **PDF export** uses the computer's Arial and Courier New fonts. Windows has
  them. On Linux, install the free look-alikes (on Ubuntu:
  `sudo apt install fonts-liberation`).
- **Opening files from Windows, Linux or a second click** starts another
  MarkCraft window; on a Mac the file opens in a new tab of the running app.
- **Signed installers** (no "unknown developer" warnings) need an Apple
  Developer account and a Windows code-signing certificate; the build can be
  extended to use them later.
