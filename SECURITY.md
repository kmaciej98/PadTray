# Security

PadTray runs a Windows service with system rights, accepts requests from every user signed in at the PC, and brings a
driver for its Xbox mode. So security problems matter. Thank you for reporting
them.

## Reporting a vulnerability

Please report it privately through
[GitHub's private vulnerability reporting](https://github.com/kmaciej98/PadTray/security/advisories/new), not in a
public issue. Describe what an attacker can do, under which conditions, and how to reproduce it.

## Supported versions

Only the latest release gets security fixes.

## Scope

What the service accepts and from whom is described in [docs/architecture.md](docs/architecture.md), how the driver
is installed and used in [docs/xbox.md](docs/xbox.md). The driver, ViGEmBus, is not developed any more, so problems of the
driver itself matter here, too.
