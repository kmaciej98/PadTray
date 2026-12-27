# Architecture

PadTray is one file, `PadTray-Setup.exe`, which installs itself as `C:\Program Files\PadTray\PadTray.exe`. A service owns
the pads; a small process in each user's session shows the icon, the menu and the notices; the settings window is a web
page. They talk through a named pipe.

```
┌───────────────────────────────────────────────────────────────────────────────────────────────────┐
│ --service   SYSTEM, from the start of Windows                                                     │
│   pads (crates/pad): battery, activity, Bluetooth power-off                                       │
│   Xbox controllers (crates/xbox): the driver ViGEmBus                   notices, idle power-off   │
│   hub: one thread decides, see service/core.rs                                                    │
│        │ \\.\pipe\PadTray.service: JSON messages, see protocol.rs                                 │
│        ▼                                                                                          │
│ --tray      the user, at logon: icon, menu, notices on the screen        one per session          │
│ --settings  the user: window with the settings, no administrator rights                           │
│ (none)      not installed, or another version: setup window; otherwise tray and settings          │
│ --install, --uninstall   administrator                                                            │
└───────────────────────────────────────────────────────────────────────────────────────────────────┘
```

## One program, several processes

The first argument decides what the executable is.

| Command | Runs as | Purpose |
|---|---|---|
| (none) | user | Not installed, or another version is: setup window. Otherwise the tray and the settings |
| `--tray` | user | Icon next to the clock, its menu and the notices. Starts at logon, from the machine's Run key |
| `--settings` | user | Settings window |
| `--install` (`--remove-old`, `--quiet`), `--uninstall` (`--quiet`) | administrator | Install, update, remove |
| `--install-driver` | administrator | Install, repair or update the driver for the Xbox mode, from the settings |
| `--service` | SYSTEM, by the service manager | Owns the pads |

A process that starts itself again with administrator rights adds `--elevated`. If it still has none, for example for a
standard user with UAC turned off, it says so instead of asking again.

Why a service:

- A pad that is left on at the logon screen, or after its user has signed out, still runs empty. The service turns it
  off after the idle time also then.
- The Xbox mode must open the pads once, not in every session, and its controllers must not go when a user signs out.
- When another user signs in, their tray connects to the same service; nothing about the pads changes.

The tray starts the service if it does not run (every signed-in user may), because Windows sometimes leaves out services
with automatic start after a fast startup, and because with **Start with Windows** off nothing starts it otherwise.

## The pipe

The service makes `\\.\pipe\PadTray.service`. Its first instance is created with `FILE_FLAG_FIRST_PIPE_INSTANCE`, so
the service fails instead of serving on a pipe somebody else made first. Who may connect:

- SYSTEM and the owner (the service) everything;
- interactive users (`IU`) may read and write messages, but not create instances of the pipe: `FILE_APPEND_DATA` is left
  out of their rights, which is why clients open the pipe with `FILE_WRITE_DATA` instead of `GENERIC_WRITE`;
- remote clients are refused by `PIPE_REJECT_REMOTE_CLIENTS`.

Everybody may look, but only the user at the screen of the PC (the active console session) and administrators may
change something: the service asks Windows for the client's session and, by impersonating it for identification only,
whether it is an administrator. Other sessions get `forbidden`; changes are logged with the session. One session may
hold at most 6 connections and all together 32, a client must send its first request within 10 seconds and a connection
that only asks is closed after a minute of silence, so that nobody can take the pipe away from the others. Complaints
about clients are logged at most once a minute. The next instance of the pipe is made before a connected one is handed
to its thread. If somebody else has taken the name, everything else of the service works on, and the pipe is tried
again every few seconds.

Clients check that the process at the other end is the service (`GetNamedPipeServerProcessId` against the service
manager); only while the service is not installed at all, during development, any server is accepted.

Every message is one JSON object of at most 64 KiB. Requests (`protocol::Request`): `watch`, `get`, `setSettings`,
`setStartWithWindows`, `turnOff`. Unknown fields, wrong types and values out of range are refused and end the
connection; the settings are checked once more before they are saved. The changes a user can make are harmless: the
settings of the pads, turning pads off, and whether PadTray starts with Windows. So the window needs no administrator
rights, unlike the setup.

`watch` keeps the connection: the service sends the state whenever it changes and at least every 5 seconds, so that both
sides notice when the other has gone, and the notices as they come. A watcher that does not read is dropped.

## The service

`service/hub.rs` is the one thread that decides. It receives what the pads say (`padtray_pad::watch`), what
the clients ask, and a tick every second, and hands them to `service/core.rs`, which decides without Windows and is
tested with a PC that exists only in memory:

- Notices: when the battery is worth one is decided by `padtray_pad::notices`, as the first version did: two warnings
  (25 % and 5 %) once each while the pad is on, charging after two seconds, and the same charging notice of a pad seen
  twice (cable and Bluetooth) at most once a minute. The service sends them to every tray if notices are on.
- Idle power-off: a Bluetooth pad whose last activity is older than the idle time is disconnected, which turns it off;
  again after 30 seconds if it is still there. A tick that comes more than 5 seconds late means that the PC slept: no pad
  is turned off for a minute after that. The hub ticks also while requests keep coming.
- Xbox mode: a controller for each pad that is on, while the mode is on and the driver ViGEmBus answers. Attaching and detaching take seconds, so they run in threads of their own and report back; until a detach has
  ended the pad gets no new controller, and both hold a lock of the physical pad, so that they never overlap even when the
  pad comes back under a new id. A failed attempt is tried again after 30 seconds, then 1, 2 and 5 minutes; its error is
  part of the state. Every tick checks that each controller is still connected: one that the driver has dropped (an
  update of the driver, sleep) is detached and attached again after 5 seconds. The pad is
  opened again without sharing first, which hides it from games, see [xbox.md](xbox.md); if another program does not let
  go of it, it stays shared, and the settings say so. When the mode is turned off, the pad goes off or away, or the service stops, the
  controller is detached and the pad shared again. When the service stops, the pipe closes first, so that no client waits,
then attaching that has begun is waited for and everything is detached. A panic ends the process (release builds abort),
so that Windows restarts the service.

The controls of a pad go from the thread that reads it straight to its Xbox controller (`service/hardware.rs`), not
through the hub, so that nothing the service does delays them.

## User interface

The settings and the setup are the same web page, drawn by WebView2 through [Tauri](https://tauri.app). The page can do
only what `app/src/commands.rs` offers; it has no access to files, the network or other pages.

- `app/ui/src/backend.ts` is the whole interface between the page and the program. `tauri.ts` implements it with the
  commands, `fake.ts` with made-up states for the browser (`npm run dev`). The Rust side of the types is
  `app/src/view.rs` and `crates/host/src/protocol.rs`.
- All texts are in `texts.ts`, English and Polish with the same type: a missing translation does not compile. Those of
  the tray, the notices and the message boxes are in `app/src/texts.rs`, in the same way.
- The page asks for the state every second. Changes are sent at once; `saving.ts` sends them one after another, and
  while one is on its way the page shows it rather than an older answer.
- WebView2 keeps its files in `%LOCALAPPDATA%\PadTray\WebView2`, in `setup` for windows with administrator rights and in
  `user` for the others, as Microsoft recommends. `setup` must not be closed to the user: the browser then says that it
  cannot read and write its data, although the window has administrator rights.
- If WebView2 is missing, which happens on Windows 10, the program offers to install it: it downloads Microsoft's small
  installer, checks that Microsoft has signed it, and runs it without administrator rights (`app/src/webview.rs`).
- If the setup window cannot be shown after the user has agreed to install, the installation runs anyway, with a progress
  window of Windows. Uninstalling uses message boxes for the same reason.
- An open settings window waits for a named event, so that the tray can bring it to the front.

The tray icon is made by the program from the state (`app/src/icon.rs`): the icon of the program in the middle, in colour
with the level below it as a green, orange or red bar, or in grey without a bar when no pad is on. Whether a pad charges
is in the tooltip and the menu. The notices (`app/src/overlay.rs`) are plain windows, not web pages: cards in the colours
of the settings, on top of everything, without focus, click-through, for nine seconds, with a sound of Windows.

## Installation

`crates/host/src/setup` installs, updates and removes. `plan.rs` holds the order and the way back when something fails,
tested with a PC in memory; `machine.rs` does each step on the real PC:

1. Secure the data folder and the program folder (folders made by somebody else are moved aside), copy the new program
   next to the old one.
2. Stop the service without letting Windows restart it, and close the trays and windows of the old version (they listen
   for a named event; the rest are terminated).
3. Swap the files, register the service (automatic start, restart after a crash), the event log source, the tray in the
   machine's Run key, the Start menu entry and the entry in *Apps & features*.
4. Start the service and wait until it keeps running.
5. Install the driver for the Xbox mode if it is missing, see [xbox.md](xbox.md), then ask the service to start the tray in
   the user's session.

If one of the first four steps fails, everything is put back as it was, including the old version. The driver is an extra:
if it cannot be installed, the setup says so, and the settings offer to try again. **Start with Windows** switches the start
type of the service and the Run entry together. Uninstalling stops everything, removes all of it, and optionally the
settings and logs, and the driver if PadTray brought it.

The first version of PadTray started itself from the user's own Run key, under the name `PadTray`. The setup window looks
for it as the user; if the user agrees, the process with administrator rights removes that Run value (and its entry in
Windows' list of startup apps) and ends the old process, after the new version is in place. It acts only if it runs as
the account that agreed, which it gets on its command line; with the rights of another administrator it says so instead.
Only processes named `PadTray.exe` in the user's session and of the user are ended, and the old files are never deleted.
If the old program was where this version is installed, it is kept next to it as `PadTray (first version).exe`; a user who
keeps the old version gets the Run value pointed there, so that it does not start the new one at every logon.

## Files on the PC

| Place | Contents | Who can read it |
|---|---|---|
| `C:\Program Files\PadTray` | The program | everybody |
| `C:\ProgramData\PadTray\config.json` | Settings | administrators; others through the service |
| `C:\ProgramData\PadTray\logs` | Logs of the service and the setup, rotated at 1 MB | everybody |
| `%LOCALAPPDATA%\PadTray\WebView2` | Files of the window | the user |

## Version

The repository always says 0.0.0. `build.ps1 -Version 1.2.3` passes the version to the build through two environment
variables, so no tracked file changes:

- `PADTRAY_VERSION` is read at compile time by `padtray_host::VERSION` (`option_env!`, falling back to the 0.0.0 of
  Cargo.toml). The setup, *Apps & features* and the about text take it from there.
- `TAURI_CONFIG` (`{"version": "1.2.3"}`) is merged into `app/tauri.conf.json` by tauri-build and becomes the version
  resource of the exe.

`build.ps1` accepts only three numbers from 0 to 65535 without leading zeros and checks the version resource of the
result. 0.0.0 stands for a build without a number: it installs over any version and any version over it. Numbered versions are
compared; installing an older one over a newer one asks first.

GitHub Actions: `.github/workflows/ci.yml` checks and builds every change; `.github/workflows/release.yml` runs when a
release is published, takes the version from its tag (`1.2.3`, without a `v`), builds it from scratch without caches and
attaches the setup and its checksum. Only that last job may write to the repository.

## Build

`build.ps1` builds the user interface and then the executable, which contains it. The C runtime is linked statically, and
libraries that Windows loads before `main` come only from System32 (`/DEPENDENTLOADFLAG:0x800`), so that a downloaded
setup cannot load a library lying next to it. Paths of the build machine are replaced in the result and checked for. The hash and the
signature of the driver's installer are checked before it becomes part of the program.

## Source

| Folder | Contents |
|---|---|
| `crates/pad` | The DualSense: finding, reading, battery, notices, rumble, Bluetooth power-off |
| `crates/xbox` | The virtual Xbox 360 controller, with the driver ViGEmBus |
| `third_party` | The installer of that driver, unchanged, with its licence and hash |
| `crates/host` | Everything else about Windows: service, pipe, settings, installation |
| `app` | The executable: command line, tray, notices, windows |
| `app/ui` | The user interface, a web page in WebView2 |
| `app/icons` | The icon: SVG sources and the files made from them with `npm run icons` in `app/ui` |
| `tools` | Collects the licences of the libraries |
