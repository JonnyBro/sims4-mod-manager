# The Sims 4 Mod Manager Linux

Native Linux mod manager for The Sims 4. Works with the game under Proton.

> Written in Rust with [gpui](https://www.gpui.rs/). Early work: the window and settings are in place, mod management comes next.

## Installing

Unpack `sims4-mod-manager-vX.Y.Z-linux-x86_64.tar.gz` (or `-linux-aarch64` on ARM) from the releases page into a folder you own, such as `~/Apps/sims4-mod-manager`. Settings > Application > Add to Menu adds the app to the application menu.

The app checks GitHub for updates at start (this can be turned off in the settings).\
If an update is available, the sidebar shows a button that downloads the release, verifies its checksum and replaces the binary.

## Building

Needs Rust 1.95+, clang, mold and the gpui dependencies: fontconfig, freetype, wayland, xkbcommon, xcb and Vulkan headers.

```bash
cargo build --release
```

```bash
cargo test
```
