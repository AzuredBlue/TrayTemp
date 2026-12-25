# TrayTemp

A small lightweight tray app for Windows 10/11 and KDE Plasma that shows the CPU and GPU temperature. Hovering an icon shows the current, minimum, maximum and average temperature since the app started.

## Footprint

Binary sizes are those of the released files.

| Platform | Binary | Memory | CPU |
|---|---|---|---|
| Windows | 306 KB | ~2 MB | ~0 % |
| Linux (KDE Plasma 6) | 1.7 MB | ~8 MB | ~0 % |

Windows memory is the private working set (Task Manager, Details, "Memory" column); the total working set is larger because it includes pages shared with the system. Linux memory is RSS.

## Download and run

TrayTemp is a single executable (`traytemp.exe` on Windows, `traytemp-linux-x86_64` on Linux). There is no installer: download it and run it. On Linux, make it executable first (`chmod +x traytemp-linux-x86_64`). Releases are attached to the tags of this repository.

To update on Windows, run the new exe: it closes an older TrayTemp that is running and takes its place, and with "Start with Windows" on it also replaces the copy in Program Files. This works from version 0.1.2 on; to leave 0.1.1, exit it from its menu first.

## Screenshots

Windows, tray icons:

![Windows tray icons](assets/windows-tray-icons.png)

Windows, taskbar text:

![Windows taskbar text](assets/windows-taskbar-text.png)

KDE Plasma 6, Breeze Light:

![KDE Plasma, Breeze Light](assets/kde-light.png)

KDE Plasma 6, Breeze Dark:

![KDE Plasma, Breeze Dark](assets/kde-dark.png)

## Windows CPU temperature

Reading the CPU temperature needs kernel access to CPU registers, which Windows does not offer to normal programs. TrayTemp uses [PawnIO](https://github.com/namazso/PawnIO.Setup), a signed driver by namazso, and therefore needs administrator rights when "Show CPU temperature" is on. Use it from an administrator account: on a standard account, Windows runs TrayTemp as the administrator whose password was typed, with that administrator's settings and "Start with Windows".

If the driver is missing, TrayTemp asks before it downloads the PawnIO installer from `github.com/namazso/PawnIO.Setup`, and it checks the installer's signature before running it.

GPU temperature needs neither the driver nor administrator rights.

## What TrayTemp changes on your system

- **Settings file:** `%APPDATA%\TrayTemp\settings.ini` on Windows, `~/.config/traytemp/settings.ini` on Linux (or under `$XDG_CONFIG_HOME`).
- **"Start with Windows":**
  - With CPU temperature on: a Task Scheduler task named "TrayTemp" that runs with the highest privileges, and a copy of the exe at `C:\Program Files\TrayTemp\traytemp.exe`. The copy exists because an administrator task must never point at a file a normal user can modify. Windows remembers where a tray icon sits per exe location, so after the first start from that copy you may need to drag the icon to where you want it once.
  - With CPU temperature off: a value in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
- **Linux autostart:** `~/.config/autostart/traytemp.desktop`.
- **PawnIO**, if TrayTemp installed it.

## Uninstall

1. Untick "Start with Windows". This removes the task and the `Run` value, and, when TrayTemp runs as administrator, the Program Files copy. If the copy is still there afterwards (or TrayTemp is running from it), delete `C:\Program Files\TrayTemp` by hand.
2. Untick "Show CPU temperature". This offers to remove PawnIO, if TrayTemp installed it.
3. Exit TrayTemp.
4. Delete the exe and `%APPDATA%\TrayTemp`. On Linux, delete `~/.config/traytemp` and `~/.config/autostart/traytemp.desktop`.

## KDE notes

TrayTemp uses a StatusNotifierItem tray icon and follows the desktop font and colours. Only icon mode is available; the taskbar text mode is Windows-only. Plasma orders tray icons itself and has no way to move one; TrayTemp's sit on the left, with other applications. Without a GPU temperature sensor (most Intel integrated graphics have none), the GPU icon stays hidden.

On a computer with an NVIDIA card and an AMD or Intel one that has a sensor, TrayTemp shows the latter; "Graphics card" in its menu switches to the NVIDIA card. Reading that one can keep it from sleeping, which on a laptop costs battery.

## Building

```
cargo build --release
```

Windows needs the MSVC build tools and the Windows SDK. Linux release builds in CI use cargo-zigbuild, targeting glibc 2.28.

## Licence

TrayTemp is licensed under the [MIT License](LICENSE). The PawnIO modules in `res/pawnio` are not covered by it; they keep their own licence, listed below.

## Third-party notices

- **PawnIO modules** (`res/pawnio`: `IntelMSR.bin`, `AMDFamily17.bin`): from [PawnIO.Modules](https://github.com/namazso/PawnIO.Modules) 0.2.12, licensed LGPL-2.1. The licence text is `res/pawnio/COPYING`; checksums are in `res/pawnio/README.md`.
- **Rust crates** (direct dependencies):
  - `windows-sys` 0.61: MIT OR Apache-2.0
  - `ksni` 0.3: Unlicense
  - `libloading` 0.8: ISC

  Transitive dependencies and their licences are listed by `cargo tree` and `cargo metadata`.
