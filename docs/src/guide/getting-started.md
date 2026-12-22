# Getting Started

## Install

On macOS and Linux, run in a terminal:

```sh
curl -fsSL https://artifactory.rbc.com/artifactory/aiden-release/install.sh | sh
```

On Windows, run in PowerShell:

```powershell
irm https://artifactory.rbc.com/artifactory/aiden-release/install.ps1 | iex
```

The installer downloads the newest release for your machine, checks it
against the release's signed manifest and installs it where Aiden keeps itself
up to date:

- **macOS:** `Aiden Studio.app` in `/Applications` (`~/Applications` when you can't
  write to `/Applications`).
- **Linux:** `~/.local/share/aiden/build`, with the `aiden` command linked in
  `~/.local/bin` and Aiden added to your app menu.
- **Windows:** Aiden's own installer, run for your account only: Aiden in
  `%LOCALAPPDATA%\Programs\Aiden`, a Start menu entry and the `aiden` command
  on your `PATH`.

On Linux, browser blocks need a web engine, which Aiden loads when it is
installed (optional): WPE WebKit 2.0 (Debian and Ubuntu `libwpewebkit-2.0-1
libwpebackend-fdo-1.0-1`, Fedora `wpewebkit wpebackend-fdo`, Arch
`wpewebkit`) or WebKitGTK 4.1 (`libwebkit2gtk-4.1-0`).

To install a given release, or to remove Aiden (your settings and sessions
stay):

```sh
curl -fsSL https://artifactory.rbc.com/artifactory/aiden-release/install.sh | sh -s -- --version 0.9.60
curl -fsSL https://artifactory.rbc.com/artifactory/aiden-release/install.sh | sh -s -- --uninstall
```

```powershell
& ([scriptblock]::Create((irm https://artifactory.rbc.com/artifactory/aiden-release/install.ps1))) -Version 0.9.60
& ([scriptblock]::Create((irm https://artifactory.rbc.com/artifactory/aiden-release/install.ps1))) -Uninstall
```

Every build, its disk image, installer and archives, and the apps for
iPhone, iPad and Android are also on
[artifactory.rbc.com/artifactory/aiden-release/aiden](https://artifactory.rbc.com/artifactory/aiden-release/aiden):

- **macOS:** open the disk image and drag Aiden to Applications. When your
  shell can't find the `aiden` command, Aiden links it into the first of
  `~/.local/bin`, `~/bin`, `/usr/local/bin` and `/opt/homebrew/bin` that
  your shell searches.
- **Windows:** run the installer. It, the portable ZIP's `aiden.exe` and the
  `aiden.com` console launcher are signed by **Royal Bank of Canada (RBC)**, which
  **Properties › Digital Signatures** shows. The installer can add **Open in
  Aiden** to folders and
  Aiden to **Open with**; Settings › General › System › Explorer integration
  turns that on or off later.
- **Linux:** unpack the archive for your machine and run `aiden/aiden`. The
  build page lists each file's SHA-256 if you want to compare it with
  `sha256sum`.
- **Phones and tablets:** see [Aiden on iPhone, iPad and
  Android](../guides/mobile.md).

## First launch

Aiden opens a window with a shell block: a terminal running your login shell
in your start folder. Nothing needs configuring:

- The shell is your login shell. Settings › General › Shell › Shell picks
  another one.
- Aiden's [shell integration](../guides/shell.md) loads by itself after your
  own startup files. It gives Aiden prompts, commands and their exit status,
  the directory and the title.
- Your programs run in the session daemon, so they keep running when you
  close the window. See [Tabs, Panes and
  Sessions](tabs-panes-sessions.md#the-session-daemon).

On macOS, run **Set up macOS permissions** (also in Settings › General ›
System) once to let Aiden and Aiden Daemon reach your local network, read
every folder and start programs quickly. See
[Troubleshooting](troubleshooting.md#macos-permissions).

## Signing in

Aiden works and updates itself without an account. **Sign in to Aiden**
adds Aiden Cloud; **Sign out of Aiden** signs out.

## Updates

Settings › General shows the version Aiden runs. With **Update
automatically** on, Aiden checks every hour, downloads new builds in the
background and installs them when you quit. **Check for updates** checks
now, and **Restart to update** installs a downloaded build at once. On
macOS and Linux your programs keep running across the update.

Aiden keeps the version an update replaced. If the new one misbehaves,
**Go back to <version>** beside **Check for updates** (or **Go back to the
previous version** in the palette) reinstalls it and restarts Aiden. Aiden
then skips the version you left, even when you check for updates, and
installs the next newer one as usual.

**What's new: release notes** shows what changed.
