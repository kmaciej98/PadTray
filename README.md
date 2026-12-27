<p align="center">
  <img src="app/icons/icon.svg" width="128" height="128" alt="PadTray icon">
</p>

<h1 align="center">PadTray</h1>

<p align="center">
  <b>Battery, power-off and Xbox compatibility for your PlayStation 5 pad on Windows.</b>
</p>

<p align="center">
  <img alt="Windows 10 and 11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4">
  <img alt="DualSense and DualSense Edge" src="https://img.shields.io/badge/pad-DualSense%20%7C%20Edge-1f62d0">
  <img alt="Licence: Apache-2.0" src="https://img.shields.io/badge/licence-Apache--2.0-4c6ef5">
</p>

<p align="center">
  Made with 🤖 Claude and ☕ coffee
</p>

---

PadTray looks after a DualSense or DualSense Edge connected to a Windows PC by cable or Bluetooth.

- The battery next to the clock: an icon with the level in colour, a bolt while charging, a struck-through pad when none
  is on. Several pads at once: the icon shows the emptiest one; the menu and the tooltip have a line for each pad.
- A notice at the top of the screen, also over games, when the battery gets low (25%) and almost empty (5%), when
  charging starts and when the pad is full. It takes no focus and clicks go through it.
- Turns a pad off that is not used for some minutes (5 to 60, or never), and on demand from the menu. Like holding the
  PS button: only a pad connected by Bluetooth can be turned off; one on a cable charges.
- **Xbox compatibility mode** for games that do not know the DualSense: each pad also appears as a wired Xbox 360
  controller, and games do not see the pad itself. See [Xbox compatibility](#xbox-compatibility).
- Works from the start of Windows, before anybody signs in, and for every user of the PC.
- In English and Polish, following the display language of Windows.

## Requirements

- Windows 10 or 11, 64-bit
- A DualSense or DualSense Edge, by USB cable or Bluetooth

Nothing else has to be installed by hand: the setup brings the driver for the Xbox mode.

## Install

1. Download [PadTray-Setup.exe](https://github.com/kmaciej98/PadTray/releases/latest/download/PadTray-Setup.exe) (all
   versions are on the [releases](https://github.com/kmaciej98/PadTray/releases) page), open it and choose **Install**.
   The program is not signed, so Windows SmartScreen may warn you: choose **More info**, then **Run anyway**.
2. Windows asks for permission once. The setup installs PadTray and, if it is missing, the driver for the
   [Xbox mode](#xbox-compatibility). On a Windows 10 without Microsoft Edge WebView2, PadTray offers to install that, too;
   only this needs the internet.
3. The settings open. The icon appears next to the clock; Windows may hide it behind the arrow at first. Drag it next
   to the clock to keep it in view.

To update, open the newer setup file. Your settings stay. If the first version of PadTray (a single `PadTray.exe` that
starts with Windows) is found, the setup offers to take it out of the startup programs and to close it; its files are
left where they are, and you can delete them.

## Use

Click the icon for its menu: a line for each pad, **Turn the pad off now**, **Turn off when idle**, the Xbox mode,
**Settings**, which need no administrator rights, and **Hide icon until next sign-in**. Hiding the icon also stops the
notices on the screen until you sign in again; the pads are still looked after, and turned off when idle.

Only the user at the screen of the PC, and administrators, can change the settings or turn pads off. A user who was
switched away from (fast user switching) or who is signed in remotely sees the state, but cannot change it.

### Xbox compatibility

Some games only know Xbox controllers. In the Xbox mode PadTray adds a virtual wired Xbox 360 controller for each pad and
passes the pad's buttons, sticks and triggers to it; rumble and the player lights come back to the pad. Cross is A, Circle
B, Square X, Triangle Y, L1 and R1 are the bumpers, L2 and R2 the triggers, Options is Start, Create is Back and the PS
button is the Guide button. What an Xbox 360 controller does not have is lost while the mode is on: the adaptive
triggers, the motion sensor, the touchpad, the mute button and the back buttons of the DualSense Edge.

Turn on **Xbox compatibility mode** in the tray menu or in the settings; there is nothing else to set up. Windows needs a
driver for the virtual controller, [ViGEmBus](https://github.com/nefarius/ViGEmBus), which many pad programs use. The setup
contains it and installs it only if it is missing. A driver that is already there stays, also a newer one. If it does not
work, or is an old one, the settings offer to repair or update it.

While the mode is on, games see only the Xbox controller. PadTray takes the pad from the programs that have it open, which
includes Windows itself, and keeps it for itself: that looks as if the pad had been disconnected for a moment. If a program
does not let go of it, a game may see both controllers. The settings say so then: close Steam, DS4Windows or browser tabs
that use pads, and turn the mode off and on. Battery, notices and turning off work as before.

### If something does not work

| What you see | What helps |
|---|---|
| The icon shows a struck-through pad | Turn the pad on with the PS button, or connect it again by cable or Bluetooth |
| "PadTray is not running" | Open the settings and choose **Start**. If it stops again, the log (settings, *More*) says why |
| The battery says "?" for a moment | A pad on Bluetooth sends its battery only in its full reports. PadTray asks for them; it takes a second |
| The pad is not turned off | Only pads connected by Bluetooth can be. Check that Bluetooth is on |
| The Xbox mode does nothing | The settings say whether the driver is missing or does not work, with a button that installs it again, and show the error of each pad |
| A game sees two controllers | Close Steam, DS4Windows or other pad programs, then turn the Xbox mode off and on |

## Privacy and security

- PadTray reads the pads and talks to nobody: no network, no telemetry. The only exception is the installation of WebView2
  from Microsoft, if it is missing and you agree.
- It runs as a Windows service, so that it works before anybody signs in. The icon and the settings window of each user
  talk to it through a local pipe that only users signed in at this PC can open. Nothing it offers is dangerous, so they
  need no administrator rights; the service checks every message anyway, and takes changes only from the session at the
  screen and from administrators.
- Settings and logs are in `%ProgramData%\PadTray`. Everybody may read the logs, only the service may write.

Security problems: see [SECURITY.md](SECURITY.md).

## Uninstall

In Windows 11: *Settings > Apps > Installed apps > PadTray*; in Windows 10: *Settings > Apps > Apps & features >
PadTray*; or in the settings of PadTray under *More*. If
PadTray installed the driver ViGEmBus, it asks whether to remove that as well: keep it if another program uses it.

## Build

You need [Rust](https://rustup.rs) with the MSVC tools, and [Node.js](https://nodejs.org) 22.18 or newer.

```powershell
.\build.ps1
```

The result is `dist\PadTray-Setup.exe`, a build without a version number (0.0.0): it installs over any version, and any
version installs over it. `.\build.ps1 -Version 1.2.3` builds a numbered version. How it all works is in
[docs/architecture.md](docs/architecture.md); the Xbox controller in [docs/xbox.md](docs/xbox.md).

To try it without installing, run the service in a console with administrator rights, then the tray of a debug
build:

```powershell
cargo run -p padtray-host --example console
cargo run -p padtray -- --tray
```

To look at the user interface in a browser, without the program:

```powershell
cd app\ui
npm ci
npm run dev
```

Then open <http://localhost:5173/?scene=pads>. The other scenes are listed in `app/ui/src/fake.ts`.

### Releases and versions

The version is never written into the code: the files in the repository say 0.0.0, and the build sets the real one.

1. On GitHub, create a release with a new tag `X.Y.Z` (for example `1.0.0`, without a `v`) and publish it.
2. The *Release* workflow checks and builds that version and attaches `PadTray-Setup.exe` and its SHA-256 checksum to
   the release. The download link above always points at the newest release.

Every push to `main` and every pull request runs the *CI* workflow, whose setup can be downloaded from the
run.

## Licence

Copyright 2026 kmaciej98

Licensed under the [Apache License 2.0](LICENSE). The driver ViGEmBus in the setup is the unchanged work of Nefarius
Software Solutions under the BSD 3-Clause licence, see [third_party/vigembus](third_party/vigembus). If you pass the program on, changed or not, keep the [NOTICE](NOTICE)
file with the name of the author. The licences of the libraries in it are in
[THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt).

This is an unofficial project. It is not affiliated with, endorsed or supported by Sony Interactive Entertainment or
Microsoft. PlayStation, DualSense and DualSense Edge are trademarks of Sony Interactive Entertainment Inc. Xbox and
Windows are trademarks of Microsoft Corporation.
