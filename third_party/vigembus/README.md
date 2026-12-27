# ViGEmBus 1.22.0

The driver with which PadTray adds a virtual Xbox 360 controller. `ViGEmBus_1.22.0_x64_x86_arm64.exe` is the unchanged
installer from its author, [Nefarius Software Solutions](https://github.com/nefarius/ViGEmBus/releases/tag/v1.22.0),
under the BSD 3-Clause licence in [LICENSE](LICENSE). PadTray's setup contains it and runs it when the driver is missing.

It is kept here because the project has ended: 1.22.0 is its last version, so this file will not change, and a build does
not depend on a download that may disappear.

To compare it with the original:

- SHA-256: `89220a7865076b342892f98865f3499fb7c4cfd673159e89d352c360fd014c6a`, also in [SHA256SUMS](SHA256SUMS). The
  packages of winget and Chocolatey name the same value.
- The installer is signed by *Nefarius Software Solutions e.U.*, the driver in it by *Microsoft Windows Hardware
  Compatibility Publisher*.

`build.ps1` checks the hash and the signature, and stops if either is wrong.
