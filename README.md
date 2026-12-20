# The Sims 4 Mod Manager Linux

Native Linux mod manager for The Sims 4. Works with the game under Proton.

> Written in Rust with [gpui](https://www.gpui.rs/). Early work.

- Finds the game in Steam libraries (Proton) and in Lutris, Heroic and Bottles prefixes, or in a folder you add.
- Shows the Mods folder as a tree and marks files the game will not load: too deep, or not readable.
- Installs from .zip, .7z and .rar archives (archives inside them too), folders and single files: drop them on the window or use Install.
- A mod library: mods live in `Mods Library` inside the game folder and are laid out into Mods as copies that share data (reflink on btrfs and XFS), hard links or symbolic links. Each mod has an order (later wins), a source and a version; turning a mod off takes its files out of Mods. Files the manager does not own, like configs that mods write, are never touched. Everything can be put back into plain folders.
- Without a library, turns mods off and on by adding or removing `.disabled`, moves files that sit too deep, sends files to the trash and restores Resource.cfg.
- Profiles: named sets of turned-off mods for each game.
- CurseForge: search, install in one click, and update checks for mods installed from there. When the author allows downloads only on the website, the browser opens the file's page and the manager installs the file once it shows up in the downloads folder with the right checksum, the same way Prism Launcher handles it. Library mods can be found on CurseForge by their files' fingerprints, which also tells the installed version. Needs an API key: built in with `S4MM_CURSEFORGE_KEY` at build time, or entered in the settings.
- The Conflicts tab: two versions of one script mod, identical files, and packages that replace the same resources.
- The Game tab: the mods switches from Options.ini, turning all script mods off or on after an update, clearing the cache, and the game's last error reports with the mods named in them.

## Installing

Unpack `sims4-mod-manager-vX.Y.Z-linux-x86_64.tar.gz` (or `-linux-aarch64` on ARM) from the releases page into a folder you own, such as `~/Apps/sims4-mod-manager`. Settings > Application > Add to Menu adds the app to the application menu.

The app checks GitHub for updates at start (this can be turned off in the settings).\
If an update is available, the status bar shows a button that downloads the release, verifies its checksum and replaces the binary.

## Building

Needs Rust 1.95+, clang, mold and the gpui dependencies: fontconfig, freetype, wayland, xkbcommon, xcb and Vulkan headers.

```bash
cargo build --release
```

```bash
cargo test
```

## Command line

- `sims4-mod-manager games`: found game folders, the current one first.
- `sims4-mod-manager list [folder] [--problems]`: mods of the current game, or of the folder given.
- `sims4-mod-manager install <files...>`: installs into the current game.
- `sims4-mod-manager conflicts [--all]`: script packages in several files, identical files and packages that share resources.
- `sims4-mod-manager profile [switch|create <name>]`: lists the profiles, or switches to or creates one.
- `sims4-mod-manager <files...>`: opens the window and installs the files there.
