# The Sims 4 Mod Manager Linux

[![CI](https://github.com/JonnyBro/sims4-mod-manager/actions/workflows/ci.yml/badge.svg)](https://github.com/JonnyBro/sims4-mod-manager/actions/workflows/ci.yml)
[![GitHub Release](https://img.shields.io/github/v/release/JonnyBro/sims4-mod-manager)](https://github.com/JonnyBro/sims4-mod-manager/releases/latest)

Mod manager for The Sims 4 running under Proton on Linux. Available in English
and Russian.

Written in Rust with [gpui](https://gpui.rs) and
[GPUI Kit](https://gpui-kit.com).

## Features

- Find the game in Steam, Lutris, Heroic and Bottles, or use a folder you add.
- Install mods from ZIP, 7z and RAR archives, folders and single files.
- Install from CurseForge, Nexus Mods, LoversLab, Patreon, GitHub, MEGA,
  synthira.ru and aqxaromods.com by a link.
- Keep mods in a library with their order, source and version, and turn them
  on and off without renaming files.
- Group mods under separators and save sets of turned-off mods as profiles.
- Check installed mods for updates and update them all at once.
- Find files the game won't load, conflicts between mods and the mods named in
  the game's error reports.
- Turn script mods off and on after a game update, clear the cache and restore
  Resource.cfg.

## Installing

1. Download `sims4-mod-manager-<version>-linux-x86_64.tar.gz` (or
   `-linux-aarch64` on ARM) from the
   [latest release](https://github.com/JonnyBro/sims4-mod-manager/releases/latest).
1. Unpack it into a folder you own, such as `~/Apps/sims4-mod-manager`.
1. Start `sims4-mod-manager`.
1. If the game isn't found, open **Settings**, **Game** and press
   **Add Folder**.

If you use Nix, run it with `nix run github:JonnyBro/sims4-mod-manager`.

Notes:

- To add the app to the application menu, open **Settings**, **Application**
  and press **Add to Menu**. This also makes **Mod Manager Download** on Nexus
  Mods open the app.
- The app checks for a new version at start. When there is one, the status bar
  shows a button that downloads it and replaces the binary. That's why the
  folder has to be yours.

## Installing mods

1. Drop archives, folders or files on the window, or use **File**,
   **Install...** (Ctrl+O).
1. For a link, use **File**, **Install from a Link...** (Ctrl+L) and paste it.
1. If the page has several files, pick the one you need.

Notes:

- Mods from CurseForge, Nexus Mods and the link pages remember where they came
  from, so **Mods**, **Check for Updates** (F5) finds new versions.
- CurseForge needs an API key.
- When a CurseForge author allows downloads only on the website, the app opens
  the file's page in your browser. Download it there, and the app installs it
  once it shows up in your downloads folder.
- Nexus Mods needs your Personal API key, and LoversLab and Patreon need your
  sign-in. Paste them in **Settings**, **Accounts**, or press
  **Take from the Browser...** after signing in on the site.

## Mod library

The library works like in [Mod Organizer 2](https://github.com/ModOrganizer2/modorganizer):
each mod has its own folder, the lower mod in the list takes the priority, and there are
separators and profiles. Instead of a virtual file system, the mods go into Mods
as copies or links, so the game needs nothing extra to see them.

Without a library the app works on the plain Mods folder: it turns mods off by
adding `.disabled` to their names.

1. Open **Mods**, **Move to Library...**.
1. Drag mods to change their order. The lower mod wins the overwrites.

Notes:

- Each folder in Mods becomes a mod, and each loose file a mod of its own.
- The mods move to `Mods Library` inside the game folder, and Mods gets copies
  that share their data. On the same disk this takes no space.
- The app never touches files it didn't put into Mods, like configs that mods
  write.
- **Mods**, **Put Everything Back into Mods...** turns the library back into
  plain files.
- Back up Mods before moving it to a library, just in case.

## Where things are

- `~/.config/sims4-mod-manager` - settings.
- `~/.local/share/sims4-mod-manager` - profiles, install sources, logs.
- `~/.cache/sims4-mod-manager` - downloads and unpacked archives while
  installing.

To keep everything in one folder, put an empty `portable.txt` next to the app.
It'll use `config`, `data` and `cache` beside it and won't add itself to the
application menu.

## Command line

- `sims4-mod-manager games` - found game folders, the current one first.
- `sims4-mod-manager list [folder] [--problems]` - mods of the current game,
  or only the files the game won't load.
- `sims4-mod-manager install <files...>` - install into the current game.
- `sims4-mod-manager conflicts [--all]` - turned-on mods that clash.
- `sims4-mod-manager profile [switch|create <name>]` - list, switch or create
  profiles.
- `sims4-mod-manager <files...>` - open the window and install the files
  there.

## Building

You'll need:

- [Git](https://git-scm.com)
- [Rust](https://rustup.rs) 1.95+
- `clang`, [mold](https://github.com/rui314/mold) and the dev packages for
  fontconfig, freetype, Wayland, xkbcommon, xcb and Vulkan

1. Clone the repository -
   `git clone https://github.com/JonnyBro/sims4-mod-manager.git`.
1. Open its folder - `cd sims4-mod-manager`.
1. Build the app - `cargo build --release`.
1. Start it - `./target/release/sims4-mod-manager`.

Notes:

- With Nix, `nix develop` gives you everything from the list.
- `cargo run` starts a debug build. It's always portable and never changes the
  application menu.
- To build in a CurseForge key, set `S4MM_CURSEFORGE_KEY` when building. Don't
  commit it.
- Run the tests with `cargo test`.

## License

GPL-3.0-or-later, see [LICENSE](LICENSE).
