# Third-party notices

Ruvai is licensed under the GNU General Public License v3.0 or later (see `LICENSE`).

Ruvai is a Rust rewrite of Kuro, also GPL-3.0, and carries over Kuro's own
code and the logic Kuro adapted. Ruvai contains original code and logic adapted from the open-source projects
below. Their licenses and copyright notices are reproduced here as those
licenses require.

## MultiAlt — GPL-3.0

Quick Login flow, multi-instance approach (`ROBLOX_singletonMutex` /
`ROBLOX_singletonEvent`) and launch-URI layout were adapted from MultiAlt
(<https://github.com/luanmacea/MultiAlt>), itself a continuation of
Roblox Account Manager by ic3w0lf22. Licensed under the GNU GPL v3.0.

## Rosemary — GPL-3.0

Ruvai Mac (`ruvai-mac`) is a build of a fork of Rosemary
(<https://github.com/microlift/rosemary>), taken from QuadraHQ's fork
(<https://github.com/QuadraHQ/rosemary-fork>). Licensed under the GNU GPL v3.0.
Its source is in `runtimes/rosemary`, with its own `LICENSE` and
`THIRD_PARTY_NOTICES.md`.

## ReShade.fxh — CC0

`crates/ruvai-fx/src/reshade/headers/ReShade.fxh` is ReShade's own header
(<https://github.com/crosire/reshade-shaders>), in the public domain.

## Quadra — MIT

The settings Ruvai passes to Rosemary, the Studio launch arguments and the
release-channel handling were adapted from Quadra
(<https://github.com/QuadraHQ/Quadra>).

```
MIT License

Copyright (c) 2026-present QuadraHQ and Quadra contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Voidstrap — MIT

Package directory map and CDN fallback order for installing the Roblox player
were adapted from Voidstrap (<https://github.com/KloBraticc/Voidstrap>),
which builds on Bloxstrap and Fishstrap.

```
MIT License

Copyright (c) 2026 Bratic

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

Voidstrap's repository also ships `LICENSE.BLOXSTRAP` and `LICENSE.FISHSTRAP`
(both MIT); see the Voidstrap source for their full text.

## Fonts and icons

- **Inter** (`resources/fonts/Inter-*.ttf`) by Rasmus Andersson, under the
  SIL Open Font License 1.1; see `resources/fonts/INTER-LICENSE`.
- **Lucide** icons (`resources/fonts/lucide.ttf`), under the ISC License;
  see `resources/fonts/LUCIDE-LICENSE`.

## Rust crates

egui/eframe, tokio, reqwest, serde, rfd, image, zip and the other crates in
`Cargo.lock` are used under their MIT / Apache-2.0 (or compatible) licenses.
Run `cargo about` or see each crate's source for the full texts.

Ruvai is not affiliated with or endorsed by Roblox Corporation.
