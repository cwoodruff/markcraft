# Installing MarkCraft on your laptops

MarkCraft comes as a normal installer for each kind of computer:

| Computer | Installer file | What it does |
| --- | --- | --- |
| Mac (Apple Silicon or Intel) | `MarkCraft-1.2.7-macOS.dmg` | A disk image: drag MarkCraft into Applications |
| Windows 10 / 11 | `MarkCraft-1.2.7-Windows-Setup.exe` | A setup wizard with Start Menu and Desktop shortcuts and an uninstaller |
| Linux (Ubuntu, Debian, Mint, Pop!_OS…) | `markcraft_1.2.7-1_amd64.deb` | A package you open with the Software app |
| Linux (any other) | `MarkCraft-1.2.7-Linux-x86_64.tar.gz` | A folder with an `install.sh` that installs it for you |

Download the installers from the
[Releases page](https://github.com/cwoodruff/markcraft/releases/latest). You can
also build them yourself: the Mac one on a Mac (part 1 below; it ends up in the
`dist` folder), the Windows and Linux ones for free with GitHub (part 2 below).

---

## 1. Mac

### Install

1. Copy `MarkCraft-1.2.7-macOS.dmg` to the Mac (AirDrop, a USB stick or a shared
   folder all work).
2. Double-click the `.dmg`. A window opens showing MarkCraft and your
   Applications folder.
3. Drag **MarkCraft** onto **Applications**. You can then eject the disk image.
4. Open MarkCraft from Applications.

**The first time you open each new version**, macOS may say *"Apple could not
verify MarkCraft is free of malware"*. See **5. The first-open warning** below
for how to avoid it, or open it anyway: open **System Settings → Privacy &
Security**, scroll down and click **Open Anyway** next to MarkCraft. After that,
this version opens normally.

### Make a new Mac installer yourself (after changes)

You need Rust 1.95 or later (from https://rustup.rs) and a C compiler, which comes
with Apple's Command Line Tools (`xcode-select --install`). For an installer that
works on both kinds of Mac, run this once first:
`rustup target add aarch64-apple-darwin x86_64-apple-darwin`. Without the Intel
part (`x86_64`) it's only for Apple Silicon.

1. Open **Terminal** (in Applications → Utilities).
2. Type `cd ` (with a space), drag the `markcraft` folder onto the Terminal
   window, and press Return.
3. Paste this and press Return:

   ```
   bash packaging/macos/build-dmg.sh
   ```

4. After a few minutes the new installer is in the `dist` folder.

---

## 2. Windows and Linux (built by GitHub)

You do this once; after that, new installers are one click away.
GitHub's computers already have the Rust and C compilers it takes. (To build on
your own Windows or Linux computer, see "Build it yourself" in
[README.md](README.md).)

### Put MarkCraft on GitHub

1. Make a free account at **github.com**.
2. Install **GitHub Desktop** from **desktop.github.com** and sign in.
3. In GitHub Desktop choose **File → Add Local Repository…**, pick the
   `markcraft` folder, and if it says it isn't a repository yet click
   **create a repository**, then **Create Repository**.
4. Click **Publish repository**. Leave **Keep this code private** ticked if
   you don't want others to see it, and click **Publish**.

### Build the installers

1. On github.com open your new **markcraft** repository.
2. Click the **Actions** tab. If GitHub asks, click
   **I understand my workflows, go ahead and enable them**.
3. Click **Build installers** on the left, then **Run workflow** →
   **Run workflow**.
4. Wait until every job has a green tick. GitHub runs MarkCraft's tests first,
   then builds the installers, which takes about half an hour more. Click the
   run and scroll to **Artifacts** at the bottom:
   - **MarkCraft-Windows**: the Windows setup program
   - **MarkCraft-Linux**: the `.deb` and the `.tar.gz`
   - **MarkCraft-macOS**: the same kind of `.dmg` as in part 1

   Each one downloads as a `.zip`; double-click it to get the installer out.

> Builds are free in a public repository, like MarkCraft's own. For private
> ones, a free GitHub account includes $12 of build time a month (December
> 2026). Our estimate from recent builds: one full build uses about $1.60 to
> $2.25 of it, mostly for the Mac. The tests use more on top, and they also run
> each time you send changes to GitHub.

### Install on Windows

1. Copy `MarkCraft-1.2.7-Windows-Setup.exe` to the laptop and double-click it.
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
`markcraft_1.2.7-1_amd64.deb` and click **Install**, or in a terminal:

```
sudo apt install ./markcraft_1.2.7-1_amd64.deb
```

**Other Linux:** unpack `MarkCraft-1.2.7-Linux-x86_64.tar.gz`, open the folder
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

1. In `Cargo.toml` change `version = "1.2.7"` to the new number, e.g. `"1.2.8"`. The About box, every installer and its file name pick it up from there. Then run `cargo check` once in the same folder: it puts the new number in `Cargo.lock` too. Without that the tests on GitHub stop.
2. Send the changes to GitHub. With the `main` branch checked out, open
   **Terminal** and paste:

   ```
   bash ~/Git/markcraft/tools/update-github.sh
   ```

   It saves everything you changed in `~/Git/markcraft` as a commit and pushes
   it. (Run from a copy of the code elsewhere, it copies that there first.) Add a
   description in quotes at the end if you like, e.g.
   `… update-github.sh "Added Save All"`.
3. To publish the installers for the new version on a download page, run it
   with `--release` at the end:

   ```
   bash ~/Git/markcraft/tools/update-github.sh --release
   ```

   GitHub first runs MarkCraft's tests on Mac, Windows and Linux. If they all
   pass, it builds the installers and attaches them to a Release named after
   the version (e.g. `v1.2.8`), about half an hour after the tests finish.
   (Or run **Build installers** by hand, as in part 2.)

   On each system the test that times 20 equations runs by itself, after all the
   others: beside them it would measure how busy the machine is, not the math.
   It must pass too, on all three. (`cargo test` on your own computer runs
   everything together.)

   **If a test fails, nothing is built or published.** Open the **Actions** tab
   and click the run with the red cross to see which test failed. Fix it, then
   release again with a new version number.

---

## 5. The first-open warning ("Apple could not verify…")

macOS shows this for any app that isn't **signed with an Apple Developer ID and
notarized** (checked by Apple). MarkCraft isn't malware; macOS just can't tell
who made it. The installers on the Releases page, 1.2.7 included, aren't signed
this way. There are two ways to stop the warning.

### Option A — for everyone, permanently: sign and notarize (needs Apple membership)

This is what makes the warning disappear on *any* Mac, including ones you
download the installer to.

1. Join the **Apple Developer Program** at developer.apple.com/programs
   ($99 a year).
2. **Make your certificate.** Install Xcode from the App Store, open
   **Xcode → Settings → Accounts**, add your Apple ID, click **Manage
   Certificates…**, click **+** and choose **Developer ID Application**.
3. **Make an app-specific password** at **account.apple.com → Sign-In and
   Security → App-Specific Passwords** (name it "MarkCraft notarization").
4. **Save the notarization login on this Mac** (once). In Terminal, with your
   details filled in (your Team ID is on developer.apple.com → Account →
   Membership):

   ```
   xcrun notarytool store-credentials markcraft-notary --apple-id "you@example.com" --team-id "ABCDE12345" --password "xxxx-xxxx-xxxx-xxxx"
   ```

5. **Build the Mac installer** as usual, telling it which login to use:

   ```
   MARKCRAFT_NOTARY_PROFILE=markcraft-notary bash packaging/macos/build-dmg.sh
   ```

   It finds your certificate by itself, signs the app, sends it to Apple
   (a few minutes) and attaches Apple's approval to the `.dmg`. The last line
   says **"Signed and notarized"**.

**To have GitHub do the same** for the installers it builds, add these
**repository secrets** on github.com (your repository → **Settings → Secrets
and variables → Actions → New repository secret**):

| Secret | What to put in it |
| --- | --- |
| `MACOS_CERT_P12` | Your certificate: in **Keychain Access**, find "Developer ID Application: …", right-click → **Export…** as a `.p12` with a password, then in Terminal run `base64 -i Certificates.p12 \| pbcopy` and paste |
| `MACOS_CERT_PASSWORD` | The password you gave the `.p12` |
| `APPLE_ID` | Your Apple ID e-mail |
| `APPLE_TEAM_ID` | Your Team ID |
| `APPLE_APP_PASSWORD` | The app-specific password from step 3 |

Add all five. With none of them, GitHub builds the installer unsigned. With
only some, the build stops and its log names the missing ones. It also stops if
the certificate isn't a **Developer ID Application** one.

### Option B — just your own Macs, free: trust it on each Mac

macOS only checks apps that arrived from the internet, AirDrop, Mail or
Messages. After dragging MarkCraft into Applications, run this on each Mac,
and again for each new version you download (copy `tools/trust-on-this-mac.sh` to it, or paste the one line inside):

```
bash trust-on-this-mac.sh
```

or simply:

```
xattr -dr com.apple.quarantine /Applications/MarkCraft.app
```

MarkCraft then opens without the warning on that Mac. (A MarkCraft you build
yourself with `build-dmg.sh` on a Mac never gets the warning on that Mac.)

> **Windows** shows a similar "Windows protected your PC" message for unsigned
> programs: click **More info → Run anyway**. Removing it needs a Windows
> code-signing certificate.

---

## Good to know

- **Settings** (your open folder, theme, title style), recovery drafts and
  assistant sessions are kept per computer in:
  Mac `~/Library/Application Support/MarkCraft`, Windows
  `%APPDATA%\MarkCraft`, Linux `~/.config/markcraft`.
- **PDF export** uses the computer's Arial and Courier New fonts. Windows has
  them. On Linux, install the free look-alikes (on Ubuntu:
  `sudo apt install fonts-liberation`).
- **Opening files** while MarkCraft is running adds them as tabs in its window,
  on every system.
- **Signed installers**: the Mac build signs and notarizes automatically once
  you set it up (section 5). Windows signing needs a code-signing certificate.
