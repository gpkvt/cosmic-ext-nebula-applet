# Installation and updates

[Documentation index](README.md) · [Project README](../README.md)

Install the panel applet on a COSMIC desktop. Normal use requires neither root nor ADB.

## Prerequisites

**Target:** Pop!_OS 24.04 / COSMIC. The pinned libcosmic revision requires Rust 1.93 or newer.

Install the build dependencies from your distribution:

```sh
sudo apt install cargo rustc iproute2 python3 build-essential cmake pkgconf \
    libexpat1-dev libfontconfig-dev libfreetype-dev libxkbcommon-dev \
    libwayland-dev libudev-dev libdbus-1-dev libgbm-dev libclang-dev
```

If the distribution's Rust version is too old, use a compatible build environment rather than installing an unofficial system toolchain.

## Build and install

Clone the repository if you have not already done so:

```sh
git clone https://github.com/gpkvt/cosmic-ext-nebula-applet.git
cd cosmic-ext-nebula-applet
```

Build and install from the repository directory as your desktop user:

```sh
make install
```

Then add **Nebula Remote** under **COSMIC Settings → Desktop → Panel → Applets**. On first installation, a panel reload or logout/login may be necessary.

## Updating and uninstalling

| Command | Effect |
| --- | --- |
| `make build` | Build using the committed lockfile |
| `make install` | Clear the terminal, pull with fast-forward only, build, install and request an applet restart |
| `make install UPDATE=0` | Install the checkout as it is, without pulling |
| `make install RESTART=0` | Install without restarting |
| `make restart` | Request a restart of the installed applet |
| `make uninstall` | Remove installed files; preserve saved configuration |

Only file installation needs sudo. Restart requests affect running Nebula applets owned by the invoking desktop user; COSMIC's panel supervisor relaunches them. The panel itself is not restarted, and no standalone applet is launched. Staged installs with `DESTDIR` never restart live processes. Staged uninstalls use the same `DESTDIR` and do not use sudo or touch the live installation.

## Optional dependencies

- Casting requires the COSMIC ScreenCast portal, PipeWire and the distribution GStreamer runtime packages described in [casting](casting.md#using-cast).
- Bluetooth-assisted wake requires an existing pairing managed by COSMIC Settings and the system BlueZ service.
- The Flipper Zero USB serial device must be accessible to the desktop user; see [Flipper setup](remote-controls.md#flipper-zero-infrared).
- The private D-Bus tests require the distribution's `dbus-daemon`. Run `make check` for development verification.

## Installation paths and staging

The default binary is `/usr/local/bin/cosmic-ext-nebula-applet`. The desktop entry and icon are installed below `/usr/share/applications/` and `/usr/share/icons/hicolor/scalable/apps/` respectively. `PREFIX`, `BINDIR` and `DATADIR` can be overridden; use the same values for uninstalling. A staged install such as `make install DESTDIR=/absolute/staging/path` writes only to that staging tree and does not request a live restart. Use the same `DESTDIR` for staged uninstall.

The panel supervisor owns the running applet. The applet takes a per-user runtime lock to reject a duplicate no-argument instance; CLI commands are independent. If the panel does not pick up an update, see [troubleshooting](troubleshooting.md#panel-and-installation).

Continue with [first-time setup](setup.md).
