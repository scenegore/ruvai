# ruvai-fx

Post-processing effects for Vulkan games on Linux, as a Vulkan layer written in
Rust. It takes the place of [VKIntox](https://git.buwryy.net/VKIntox/VKIntox)
in Ruvai.

It works on the finished picture only. It doesn't read or change the game.

Settings are a JSON file named by `RUVAI_FX_CONFIG`; changes show up in a
running game within half a second. See `src/config.rs` for the options.

    VK_ADD_LAYER_PATH=<folder with the manifest>
    VK_INSTANCE_LAYERS=VK_LAYER_RUVAI_effects
    RUVAI_FX_CONFIG=<settings.json>

The manifest comes from `ruvai_fx::manifest(<path to libruvai_fx.so>)`.

## What it does

- FXAA, sharpening, colour, bloom, vignette, film grain
- Reflections, ambient shadows and background blur, from the game's depth
- Keeps effects off menus, by finding where the game starts drawing them
- ReShade presets (`preset`: the `.ini`, `shaders`: a folder of packs). The
  `.fx` compiler and runner are in `src/reshade`; how a preset went is written
  to `reshade.json` beside the settings

Not supported in `.fx` files: atomics, reading storage textures, stencil, DDS
and 3D picture files. Mouse and keyboard values are always 0.

`src/reshade/headers/ReShade.fxh` is ReShade's own, in the public domain
(CC0), for packs that come without it.

## The menu in the game

Drawn by the layer (`src/overlay.rs`, `src/tabs.rs`, `src/paint.rs`): the
server, others to join, friends, chat, the effects, and a small display of
frame rate and time. The layer sees no input, so the program that shows the
game hands it over through the exported `ruvai_fx_*` functions. Everything
about Roblox is asked of Ruvai over the socket in `RUVAI_OVERLAY_SOCKET`
(`src/link.rs`); without it the effects and the display still work.

## Checking

    cargo test                           every effect, on every Vulkan device
    cargo run --release --example fxrun  draw shader packs on a picture
    cargo run --example menushot         pictures of the menu's tabs
