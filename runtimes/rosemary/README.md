> **Ruvai's fork.** Ruvai Mac is built from this copy of [microlift/rosemary](https://github.com/microlift/rosemary),
> taken from [QuadraHQ's fork](https://github.com/QuadraHQ/rosemary-fork) at `ffe752d3`, GPL-3.0. OpenAL (which Roblox
> doesn't use) and the tools and packaging for other systems are left out; upstream has them. Comments here that name
> `tools/`, `kernel/`, `nix/` or `packaging/` mean upstream's.

# Rosemary

<a href="https://discord.gg/HUaPNwFwae">
  <img alt="Discord" src="https://img.shields.io/discord/1558958766211338350?label=discord&cacheSeconds=3600">
</a>

Rosemary is a compatibility layer and high level emulator hybrid that 
runs macOS applications across architectures and operating systems, pairing
up as both a replacement to Rosetta 2 when Apple removes it, and a way to run
macOS apps on non-macOS systems.

It combines two closely related projects:

* a high-level x86-64 emulator built on the [Microlift](https://github.com/microlift/microlift) binary lifter and JIT
* a macOS compatibility layer that reimplements Darwin APIs and Apple frameworks on non-macOS hosts.

Rosemary aims to make macOS software portable across macOS and non-macOS systems while
sharing one Mach-O loader, runtime, ABI bridge, and framework implementation. It
is an experimental compatibility project rather than a drop-in replacement for
Apple's Rosetta 2, and application coverage is still incomplete.

The runtime uses [`machish`](crates/machish) to load and link Mach-O images. Its
framework crates provide cross-platform implementations of APIs such as
Objective-C, Foundation, AppKit, CoreAudio, and IOKit. Together these pieces let
the same runtime execute a host-architecture Mach-O directly or recompile an
x86-64 image through Microlift.

Rosemary is designed with the following goals in mind:

* Run x86-64 macOS applications through Microlift on supported host
  architectures.
* Run macOS applications on non-macOS hosts by translating Darwin behavior to
  portable Rust, libc, and SDL3 implementations.
* Share the loader, ABI definitions, shims, and framework implementations between
  native and emulated execution instead of maintaining separate runtimes.
* Prefer behavioral compatibility and correctness first, then improve application
  coverage and performance incrementally.
* Replace Rosetta 2 on macOS when Apple removes its general availability.

Rosemary currently has two execution backends:

* `native` loads a slice matching the host CPU, links it to the available native
  or reimplemented libraries, and calls it directly.
* `emulated` recompiles an x86-64 slice through Microlift. On an x86-64 host,
  native execution is normally selected because recompiling the same instruction
  set provides no benefit.

## Building

Rust 1.100 or newer:

```sh
cargo build --locked --release --bin rosemary
```

Building needs a C compiler for three libraries that aren't written in Rust: the memory allocator (mimalloc) and the
encryption behind HTTPS and certificates (aws-lc and ring). It also needs GStreamer's development files. SDL 3.4 or
newer and WebKitGTK 6.0 are loaded when they are used.

## Running

Rosemary automatically uses a native Mach-O slice when one matches the host and
falls back to an available emulated slice. A backend can also be selected
explicitly:

```sh
target/release/rosemary /path/to/application [args...]
target/release/rosemary --emulated /path/to/application [args...]
target/release/rosemary --native /path/to/application [args...]
```

See [`docs/usage.md`](docs/usage.md) for runtime options and environment
variables.
