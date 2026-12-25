# Ruvai

A Roblox launcher written in Rust, based on [Kuro](https://github.com/scenegore/kuro). It runs on Windows, Linux and macOS.

- **Several accounts at once**: add accounts with Quick Login or a cookie, give them names and tags, launch any mix of them into the same server, and save launch profiles.
- **FastFlags and mods**: a flag editor with presets and JSON import (including from Bloxstrap, Fishstrap and Voidstrap), plus cursor, sound, font and icon-recolour mods.
- **Shaders** (Linux): reflections, ambient shadows, bloom, colour and more over the game, in Ruvai Droid and Ruvai Mac, plus ReShade presets and shader packs.
- **Menu in the game** (Linux): Ctrl+Shift+E for the server and where it is, other servers, friends, chat and shaders, with frame rate and time on screen.
- **Fast joins**: Ruvai keeps Roblox's files in memory, keeps connections open and fetches a sign-in ticket when you hover Play, so joining skips most of the waiting. No hidden Roblox process runs in the background.
- **Everything Kuro has**: server browser with regions, best-fit server finder, server hop, rejoin after crash or disconnect, private servers, party, friends, chat, inbox, profiles, communities, trades, portfolio, marketplace with price alerts, outfits, playtime stats and yearly recap, Discord status, desktop notifications.
- **Kuro backups**: restore `.kuro` backups (accounts, settings, mods, playtime) and import settings from a Kuro install.

## How Roblox runs on each system

| System  | Engine | Several accounts at once |
|---------|--------|--------------------------|
| Windows | The official Roblox player, downloaded from Roblox's servers | Ruvai holds Roblox's single-instance lock |
| macOS   | The official Roblox app | `open -n` per account |
| Linux (x86-64) | Ruvai Droid: Roblox's Android app on Ruvai's own runtime (`crates/ruvai-droid`) | Each account gets its own profile folder and session |
| Linux (x86-64), optional | Ruvai Mac (experimental): Roblox's macOS app, and Studio, on a fork of [Rosemary](https://github.com/microlift/rosemary) | Each account gets its own macOS-shaped folder |

On Linux, Ruvai keeps its own copy of Roblox's Android app (`Roblox/<version>/` in Ruvai's data folder). It downloads x86-64 builds from the APKPure mirror, checks for updates at start and every 6 hours, and installs them in the background (Settings › Roblox › "Update Roblox automatically"). Nothing is installed unless it passes APK Signature Scheme v2 verification against Roblox's pinned signing key, so the mirror can't substitute or modify the app. You can also install an APK or XAPK from a file, and roll back to the previous version.

## Install (Linux)

Download `ruvai.flatpak` from the [latest release](https://github.com/scenegore/ruvai/releases/latest), then:

```sh
flatpak install --user ruvai.flatpak
flatpak run org.ruvai.Ruvai
```

It needs the GNOME 51 runtime (`flatpak install flathub org.gnome.Platform//51` if Flatpak doesn't fetch it). Ruvai downloads Roblox itself on first start.

## Build

```sh
cargo build --release -p ruvai -p ruvai-droid
./target/release/ruvai
```

On Linux, shaders and the menu in the game need the Vulkan layer beside `ruvai`:

```sh
cargo build --release -p ruvai-fx
```

Ruvai Mac is optional and has a workspace of its own. It needs a C compiler (for its memory allocator and encryption libraries, the parts that aren't Rust) and GStreamer's development files:

```sh
(cd runtimes/rosemary && cargo build --locked --release --bin rosemary)
cp runtimes/rosemary/target/release/rosemary target/release/ruvai-mac
```

Flatpak, with all of the above in it:

```sh
flatpak install flathub org.gnome.Sdk//51 org.freedesktop.Sdk.Extension.rust-stable//26.08
flatpak run org.flatpak.Builder --user --install --force-clean build-dir packaging/flatpak/org.ruvai.Ruvai.yml
flatpak run org.ruvai.Ruvai
```

Options:

- `ruvai roblox-player:…`: handle a link from roblox.com
- `ruvai --hidden`: start minimised
- `ruvai --page <name>`: open on a page (`accounts`, `flags`, `game:<universeId>`, …)
- `RUVAI_HOME=<dir>`: keep data somewhere else

## Layout

- `crates/ruvai-core`: accounts (AES-256-GCM, key in the system key store), Roblox web APIs, engines (Windows/macOS player, Ruvai Droid with the Roblox APK manager and signature check), launching, activity tracking from logs, warm start, playtime, backups
- `crates/ruvai`: the egui desktop app
- `crates/ruvai-droid`: Ruvai Droid, the runtime that runs Roblox's Android app on x86-64 Linux (ELF loader, bionic and JNI in Rust, Vulkan on X11, input, sound, gamepads)
- `crates/ruvai-fx`: the Vulkan layer that draws shaders and the menu in the game
- `runtimes/rosemary`: the fork of Rosemary that Ruvai Mac is built from, from [QuadraHQ's fork](https://github.com/QuadraHQ/rosemary-fork) at `ffe752d3`. Ruvai's changes: the hook for the menu in the game (`crates/sdl3/src/effects.rs`), its C files rewritten in Rust, and OpenAL and unused tools removed

## License

GPL-3.0-or-later, like Kuro.
