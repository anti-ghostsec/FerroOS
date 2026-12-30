# FerroOS

A private, hardened Linux with a Windows 95 desktop. It is built on Debian, plays games through Steam and Proton, and keeps your disk encrypted.

![The FerroOS desktop](docs/screenshots/heavy-desktop.png)

## What it does

- A real Windows 95 style desktop: Start menu, taskbar, My Computer, Task Manager and a green Command Prompt
- Full-disk encryption (LUKS2 with Argon2id) and no swap on the disk
- A duress PIN that wipes the disk's keys and powers off, at boot, logon or the lock screen
- Never sleeps, and Ctrl+Alt+End wipes the disk's key and cuts power at once, even with the display hung
- A password on the boot menu, and a warning if the startup files are changed behind your back
- USB Kill: powers off when a device is plugged in or pulled out without your say-so
- Tor built in, kill switches for camera, mic and network in the tray, and programs ask before they see the screen
- Steam, Proton, Vulkan, and NVIDIA drivers with CUDA when you want them

| | |
| --- | --- |
| ![Start menu](docs/screenshots/heavy-start-menu.png) | ![Files and Command Prompt](docs/screenshots/heavy-files-and-prompt.png) |
| ![Task Manager](docs/screenshots/heavy-taskmgr.png) | ![Logon screen](docs/screenshots/heavy-logon.png) |

FerroOS has had no outside security audit. It can't protect against what runs beneath it, like Intel AMT or a virtual machine's host (see [what it can't protect against](docs/DETAILS.md#what-ferroos-cant-protect-against)). If your life depends on it, use Tails or Whonix.

## Install

1. Download `ferroos-heavy.iso` from [Releases](https://github.com/anti-ghostsec/FerroOS/releases) and check it:
   ```sh
   minisign -Vm ferroos-heavy.iso -P RWQEzC0eP9R4JRArq2/Lu6i7CMipnLZxho2hzinHo3WaJzYuFZedq+48
   ```
2. Write it to a USB stick with Rufus (DD mode), balenaEtcher or `dd`.
3. Boot from it. Secure Boot works as it is. The live session keeps every change in RAM.
4. To install, open **Install FerroOS Heavy** from the Start menu.

## Lite

FerroOS Lite is a 29 MB version for old or air-gapped machines: one static Rust program, drawing straight to the screen, running from RAM with an encrypted vault for your files. It isn't published as a download; build it with `cargo xtask iso`.

## Build

You need Rust, QEMU, and clang, llvm and musl-tools.

```sh
cargo run -p ferro-preview   # try the desktop in a window
cargo xtask heavy-iso        # build/ferroos-heavy.iso
cargo xtask iso              # build/ferroos.iso (Lite)
cargo xtask run              # boot Lite in QEMU
```

[docs/DETAILS.md](docs/DETAILS.md) covers every feature, the keyboard shortcuts and how releases are signed.

## License

MIT or Apache-2.0, at your option. The images also contain Linux (GPL-2.0), GRUB (GPL-3.0), Tor (BSD-3-Clause) and Debian packages under their own licenses.
