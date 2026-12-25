# astack

Shared Rust parts for sound, for all applications of the owner. An application takes a part by a git tag, as it does with `dstack`, and keeps only what is its own.

## What the owner decided (25.12.2026, zbynekdrlik/airuleset#1568)

- Belongs here: processing (equaliser, compressor, gate, limiter, loudness, meters as numbers), hosting plug-ins and the pictures of their windows, our own replacements of plug-ins, and running a trained network in the sound thread.
- Training a network does not belong here: it has other tools, needs a graphics card and runs for days. It is a project of its own (`dfb` today) and hands over the finished model.
- Does not belong here: Dante and sample-rate conversion (`dstack`), anything of a page (`wstack`). astack knows nothing of pages; an application may compile a part to WASM, for example to draw the curve of the equaliser that it hears.
- A part comes here when a second project needs it, with its tests. It has moved when each application has deleted its own copy; until then its ticket stays open.
- The repository is public.

## How parts are kept

- What runs in the sound thread allocates nothing, locks nothing, waits for nothing and cannot panic; a test proves it.
- No part knows an application: no channel names, no presets of one.
- Whoever takes one part does not get the others with it.
- The sound of a released part does not change without the notes saying so, because people have tuned by ear on it. Golden sound files guard it.
- Licence `MIT OR Apache-2.0`. iemmixer's `iem-limiter-mga` is a port of GPL-3.0 code and stays out.
- Applications change over at their own next work on that part, so a released version stays usable and a breaking change says in its notes what to do.

## Build, test, release

- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`. The version is in the root `Cargo.toml`, one for all parts.
- A push to `main` makes the release: CI tags `v<version>` with the part `## <version>` of `CHANGELOG.md` as its notes. There is nothing to deploy.
- `crates/*/goldens` is frozen: never edited, never generated anew, and no limit in a golden test is loosened.
- A part that moves in keeps its sound: run the old and the new crate on the same input and compare the bits before its release.

The stack and the other shared parts are in `~/.claude/rules/house-stack.md`.

## Tickets in other projects

This account can write tickets in every project it has a peer link with (`peers` lists them). When a part is ready, each project that has a copy gets a ticket: take the part, delete the copy. For a project without a link ask airuleset.
