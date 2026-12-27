# Xbox compatibility mode

Some games know only Xbox pads. While the Xbox mode is on, every connected DualSense also appears to Windows as a wired
Xbox 360 controller, and the DualSense itself is hidden from games, so that a game sees exactly one pad.

```
 DualSense ──HID──► padtray-pad ──Input──► map() ──XboxInput──► VirtualPad ──► ViGEmBus ──► Windows' own
 (USB or Bluetooth)  reader thread                             (padtray-xbox)  (driver)      Xbox 360 driver
                         ▲                                          │                             │
                         └───────── rumble, player light ◄── Output ┘                             ▼
                                                                                             XInput games
```

## The driver

Windows has no way for a program to add a device that games take for a real pad. That needs a driver in the kernel, and
Windows loads only drivers signed by Microsoft. PadTray uses [ViGEmBus](https://github.com/nefarius/ViGEmBus), the one
that DS4Windows and many others use. Its author has ended the project, for a reason that has nothing to do with its
quality (another company owns a similar name), so there will be no updates. That is why:

- PadTray brings it: the installer of the last version, 1.22.0, is in [third_party/vigembus](../third_party/vigembus)
  and part of the setup. Nothing is downloaded, and nothing breaks when the project's pages disappear.
- Everything that knows the driver is in one file, `crates/xbox/src/bus.rs`. Another driver would need another one.

The driver carries the signature of the *Microsoft Windows Hardware Compatibility Publisher*, not one of the old
certificates of other companies that Windows stops trusting in 2026.

### Installing it

`crates/host/src/setup/driver.rs`, as the last step of the setup, and again from the settings:

| What is there | What happens |
|---|---|
| Nothing | It is installed, without a window. PadTray remembers that it brought it |
| A driver that answers and fits, of any version | It stays |
| One that is older than 1.21.442 | It stays, too. The settings offer the update. If another program uses it, that needs a restart in between |
| One that does not answer | The setup, and **Repair driver** in the settings, remove the package and install it again |
| A package that is newer than ours, and does not answer | It is left alone, and the settings say so |

Whether a driver fits is not decided by its version number: the driver and its clients compare a number of their
interface (`CHECK_VERSION`), which changes only when they stop understanding each other. So a newer driver works as long
as it still speaks the same language.

Details that matter:

- The package 1.22.0 contains the driver 1.21.442, like the package before it. The settings show the version of the driver.
- The installers report success also when Windows did not take the driver, or did not let the old one go, so the driver
  itself is asked after each step.
- While the driver is changed, the service unplugs its controllers and leaves the driver alone: the setup tells it so with
  two control codes that only administrators can send. If the setup never comes back, that ends after 15 minutes.
- Updating an older package with the installer restarts the PC in the middle. So the older one is removed first.
- The installer is written into a new folder in PadTray's program folder, which only administrators can change, compared
  with the original and kept open while it runs.
- It unpacks itself to `%ProgramData%\Nefarius Software Solutions\ViGEm Bus Driver 1.22.0` and cannot be told another
  place. Every user may create folders in `%ProgramData%`, so PadTray removes what is there and makes this folder first,
  for administrators only. Otherwise somebody could wait there to replace what runs with administrator rights.
- If anything of this fails, PadTray is installed anyway: only the Xbox mode needs the driver.
- Uninstalling PadTray asks whether to remove the driver, if it is still the package that PadTray brought. A quiet
  uninstallation keeps it. `--install --quiet` reports success also without the driver; `setup.log` says how it went.

### Talking to it

Requests are device control codes with small structures, taken from the headers of the driver's client library
([ViGEmClient](https://github.com/nefarius/ViGEmClient), MIT):

| Request | What it does |
|---|---|
| `CHECK_VERSION` | Refused if the driver speaks another version of the interface |
| `PLUGIN_TARGET` | Plugs in a controller under a number. PadTray takes the lowest free one from 1 to 16 |
| `WAIT_DEVICE_READY` | Answered when Windows has set the controller up. The driver gives up after a second, and Windows needs longer the first time, so PadTray asks for up to 15 seconds |
| `XUSB_SUBMIT_REPORT` | A new state: buttons, triggers, sticks |
| `XUSB_REQUEST_NOTIFICATION` | Answered when a game changes rumble or lights |
| `UNPLUG_TARGET` | Unplugs it |

- The driver takes a state only if Windows is waiting for one, and forgets it otherwise. `VirtualPad` therefore keeps the
  newest state and sends it again every millisecond until it is taken. Without that, a button released at the wrong
  moment would stay pressed.
- States that come faster than Windows takes them are skipped, but never the last one.
- All controllers of a connection disappear when it is closed, also when PadTray crashes.
- If requests keep failing for two seconds, or Windows does not ask for a waiting state for ten, the controller counts as
  lost. The service then plugs in a new one.

## Xbox 360 or a newer Xbox pad

The virtual pad is the wired Xbox 360 controller (045E:028E). XInput, which nearly every PC game with pad support uses,
shows Xbox 360, Xbox One and Xbox Series pads the same way: same buttons, same axes, two rumble motors. Its driver has
been part of Windows since Windows 7. A newer pad would only add impulse triggers and other button pictures in a few games,
and old games that look for the 360 pad by its ids would not work.

## Mapping (`crates/xbox/src/map.rs`)

| DualSense | Xbox 360 |
|---|---|
| Cross, Circle, Square, Triangle | A, B, X, Y |
| L1, R1 | LB, RB |
| L2, R2 (analog) | LT, RT |
| L3, R3 | left and right stick click |
| Options, Create | Start, Back |
| PS | Guide |
| D-pad | D-pad |
| Sticks 0-255 | -32768..32767 (`v * 257 - 32768`); Y inverted with a bitwise NOT, which mirrors the range exactly |

Not mapped: touchpad, mute, and the DualSense Edge's Fn buttons and back paddles (the Edge's own profiles can put a
mapped button on the paddles).

## DualSense output (`crates/pad/src/output.rs`)

Rumble and player lights go out as the DualSense's output report: USB report 0x02 (48 bytes); Bluetooth report 0x31
(78 bytes) with a sequence nibble, tag 0x10 and a CRC-32 over the byte 0xA2 (the Bluetooth HID header of an output
report) and the first 74 bytes, stored little-endian at the end. The pad ignores Bluetooth reports with a wrong CRC.
Only fields with their "valid" bits set are applied, so rumble does not touch the light bar. Rumble uses the pad's
rumble emulation: flag 0x02 plus 0x01, or the newer emulation flag 0x04 in byte 38, which feels closer to a classic
rumble pad. Which one is decided from data (`RumbleMode::Auto`): the Edge always gets the newer one; a DualSense gets
it from update version 0x0224 on (feature report 0x20, bytes 44-45). That threshold is not certain (0x0215 is also
quoted), so `Watcher::set_rumble_mode` can force either, and `pad_probe --rumble --rumble-mode classic --both-rumbles`
tries both on a real pad. Writes happen on a writer thread per pad, newest value wins, so a game's rumble never delays
the input path; a report that stops the rumble is sent once more if the pad did not take it.

## Hiding the DualSense

While the Xbox mode is on, PadTray opens the DualSense without sharing (`CreateFile` with share mode 0) and reads it
through that one handle, so battery, idle power-off and notices keep working. Nobody else can open it then: DirectInput,
SDL, Steam and Windows' own interfaces for games all find only the Xbox controller.

That works only if nobody has the pad open before, and on Windows 11 somebody always has: Explorer opens every pad, to be
used with it, and so does the Game Bar. So PadTray takes the pad away from them (`Device::open_first` in
`crates/pad/src/hid.rs`):

1. It asks Windows to remove the device, like the *Safely remove hardware* of a USB stick. Windows asks every program that
   has it open. If one refuses, nothing happens.
2. It has Windows set the device up again, and tries to open it all the time meanwhile. The device is there a moment before
   Windows tells the others, so PadTray is the first.

Together this takes about 5 milliseconds. The Bluetooth connection of the pad stays. When the mode is turned off, the
device is removed and set up once more, because the others look for a pad only when one appears.

Not hidden:

- If a program does not let go of the pad, or is faster, the pad stays open shared, and the settings say that games may see
  both controllers (`PadInfo::exclusive` is false).
- Programs that only list HID devices still show the DualSense, without being able to read it.

## Trying it out

`cargo run --release -p padtray-xbox --example xbox_test` plugs in a controller, checks that every control reaches XInput
and that rumble comes back, and measures the delay. With `--pad` it goes on with the first DualSense and measures from the
pad's report to XInput; `--exclusive` hides the pad as the Xbox mode does, and `--hold N` leaves the controller plugged in
for joy.cpl or a game. `crates/pad/examples/pad_probe.rs` shows what PadTray reads from the pads.

## Sources

- The driver and its client library: <https://github.com/nefarius/ViGEmBus>, <https://github.com/nefarius/ViGEmClient>
- Why the project ended: <https://docs.nefarius.at/projects/ViGEm/End-of-Life/>
- Which drivers Windows loads: <https://support.microsoft.com/topic/ecd2a78c-750c-415d-93f2-e37302ce0443>
- XInput XINPUT_GAMEPAD: <https://learn.microsoft.com/windows/win32/api/xinput/ns-xinput-xinput_gamepad>
- DualSense report layouts: public descriptions of the pad's HID reports, and PadTray's earlier C# version for what it
  already read (input report offsets, battery byte, feature reports 0x05 and 0x09, Bluetooth disconnect).
