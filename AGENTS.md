# AGENTS.md

Notes for AI coding agents that work on omega-zero. [README.md](README.md) tells what the program is; this file tells how to change it without breaking it.

omega-zero is a Rust frontend for Anbernic H700 handhelds on BaseOS. It draws a shelf of games and hosts libretro cores. The same code runs on a desktop (feature `host`, the default) and on the handheld (feature `device`, aarch64 Linux).

## Checks

`task check` is what a pull request must pass. It needs [Task](https://taskfile.dev) and the toolchain pinned in `rust-toolchain.toml` (1.96, through rustup). Without Task, run its parts:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p omega-zero --no-default-features --features device -- -D warnings
cargo test --workspace --no-fail-fast
OMEGA_CANVAS=640x480 cargo test --workspace --no-fail-fast
cargo test -p omega-zero --test emu -- --ignored
for t in card/test-*.sh; do sh "$t"; done
```

- The device clippy line is not optional. The host build never compiles code behind `#[cfg(feature = "device")]`.
- The tests run two times because the layout depends on the canvas: 720x480 by default, then 640x480.
- On Linux the host build needs `libasound2-dev`, `libudev-dev` and `pkg-config` (Debian names).
- On Linux, `task check` does not build. Use `--lib --tests` in place of `--all-targets`, and add `--lib --tests` to the test lines. Two examples of `omega-zero`, `screens` and `record`, import `omega_gfx::HeadlessSurface`, which is there only on macOS. No example is linted this way.
- The `emu` line is `task test:timing`: tests against real time, which need a quiet machine. CI does not run it.
- CI (`ci.yml`) runs on Linux, with the Linux lines above. `render.yml` runs the full lines on macOS, but only by hand (`gh workflow run render.yml --ref <branch>`) and one time each week: GitHub often has no Mac runner to give, and a job that gets none makes its run red.
- `task test:one FILTER=<name>` runs the tests whose names have `<name>` in them.
- Run `shellcheck` on each shell script you change. The scripts in `card/` are POSIX `sh`: CI runs them with dash.

### What a green run does not prove

- Most render tests are `#![cfg(target_os = "macos")]`: they draw through a headless GL context that only macOS has. On Linux they are compiled out. The faces are still compared with their references there; the composed frame is not. Say so in the pull request. `task screens` and `task screens:compare`, the pixel check before and after a change to what is drawn, are macOS only too.
- A green `ci` run did not run the render tests, and it did not lint the examples. Only a green `render` run says that. Look for one on the commit before you say the frame is tested.
- A test that needs a core returns early and passes when the core is not in `vendor/`. CI builds no cores. Some of these tests print "skipping" (seen only with `-- --nocapture`), some print nothing. Do not say a core path is tested unless you saw the core load.
- The `rumble` and `netpacket` tests of `omega-retro` look for `mgba_libretro.dylib` by name, so they never run on Linux.
- The tests open each core they find in `vendor/` by its name. Cores built for the handheld (arm64) in `vendor/` make them fail on an x86-64 host. That is the host, not the code.
- Grout is a stand-in in the tests (`Fake` in `tests/suite/romm.rs`), which answers what a test tells it to. That Grout's `fetch.art` writes a cover where `label_path` looks is not tested: check it against Grout's source when `GROUT_COMMIT` or the `[art]` section changes.
- Tests that open a real `Session` and look at what was played need an audio device. There are two, `sfx::a_clip_plays_with_no_core_running` and `sfx::a_cart_sound_is_played_at_the_volume_that_is_set`, and `ci.yml` skips them. Do not give them ALSA's null device: it has no clock, and the tests then fail a few times in a hundred.

## Layout

| Path | What it holds |
|---|---|
| `crates/omega-zero` | The program: state machine, screens, emulation, audio, input, link play, RomM |
| `crates/omega-ui` | Pixel-art faces, the kit of menu parts, the shelf, the cart models |
| `crates/omega-gfx` | GL compositor, canvas and surfaces |
| `crates/omega-retro` | libretro host: `RetroCore`, `MockCore`, FFI |
| `crates/omega-store` | The card: ROM scan, saves, save states, `atomic_write` |
| `crates/omega-input`, `omega-power` | Button gestures; battery, LED and motor behind `Platform` |
| `crates/omega-sfxcut` | Tool that cuts the insert and eject sounds |
| `card/System/` | Shell scripts that ship on the card, and the boot logos |
| `cores/<name>/` | `build.sh` and our patches for each core, and for Grout |
| `assets/ui` | The HTML design kit. It is the reference the screens are tested against |
| `site/` | The GitHub Pages site |
| `licenses/` | Third-party licence texts, which ship on the card |
| `vendor/`, `target*/`, `dist*/`, `sdcard/` | Built or downloaded. Not in git. Do not edit by hand |
| `scratch/` | An agent's work in progress: plans, patches, logs, work copies of the tree and their build output. Not in git |

In `crates/omega-zero/src`: `app.rs` holds `App` and `enum Phase`, the state machine. `App::apply` takes an action, `update` moves time, `draw` makes the frame. `session.rs` joins the app to the emulator and the sound; `frontend.rs` and `frontend/sync_*.rs` keep the GPU textures. `screens/` has one file for each menu. `host_app.rs` and `device_app.rs` are the two main loops.

To add a screen, follow `screens/controls.rs`, a simple one with all the parts: a `Phase` variant, `pub mod <name>;` in `screens/mod.rs`, the arms in `apply` and `draw_screen`, the bar's arm in `screens/bar.rs`, a `frontend/sync_<name>.rs` with its `mod`, `use`, field and call in `frontend.rs`, and `self.go(Phase::X, Dir::Deeper)` to open it.

## Rules

### Tests

- Each crate's tests are one binary, `tests/suite/main.rs`. A new `tests/suite/x.rs` needs a line `mod x;` there; a guard test fails if it is missing.
- A test that needs a process to itself is a file in `tests/`, beside `suite/`.
- Only one libretro core can be live in a process. Take the lock before you load one: `core_lock()` in `omega-zero`, `CORE_LOCK` in `omega-retro`.
- Test names are sentences: `a_core_without_link_mode_runs_player_1_alone`.
- Helpers and fakes are in `crates/omega-zero/tests/common/mod.rs`. RomM is faked at the `Engine` and `RommJobs` traits, not with an HTTP server. Radios and SSH have `Sim*` stand-ins.
- The pictures in `tests/suite/*/ref/` are made from `assets/ui` by the `make-refs.sh` beside them, in headless Chrome (set `CHROME` off macOS; some need ImageMagick or Pillow). When the design changes, change `assets/ui`, make the references again, then make the Rust match them. Do not edit a reference to make a test pass.

### Code

- Errors are hand-written types with `Display`, most of them enums. No `anyhow`, no `thiserror`.
- Logs are `eprintln!` with the crate's name as prefix, `omega-zero: `. No `log`, no `tracing`.
- The program logs a failure and goes on in a lesser way (a mock core, no overlay); it does not panic. Keep `unwrap` to tests. An `expect` says the invariant in words.
- Gate handheld code with `feature = "device"`, not with `target_os`. Use `any(feature = "device", test)` where the parsing must stay tested on a host.
- State files go through `omega_store::atomic_write`.
- Lay out with `out_w()` and `out_h()`. There are three canvases; do not write 640 or 720.
- New `unsafe` gets a `// SAFETY:` comment (most of the old ones have none). In `omega-retro`, each call into a core that can call back is inside `Active::bind`.
- Comments are full sentences that give the reason, in British spelling; code comments wrap near 100 columns. `CHANGELOG.md` and the README are written the same way, but with no hard wrap: one line for each paragraph and each list item, as in this file.
- New dependencies are rare here. Ask first.

### Things that go together

- `romm/firmware.toml` and `SLUGS` in `romm/jobs.rs`.
- `[art]` in `romm/firmware.toml` and `label_path` in `label_sync.rs`. Grout writes a game's box art where the definition says, and the shelf looks for it where `label_path` says: `Labels/<system folder>/<ROM's name>.png` for both.
- A new core. In `taskfile.yml`: its `*_COMMIT` pin, a `core:<name>` task, the deps of `cores:device`, `DEVICE_CORES` and `SOURCE_CORES`. Then `cores/<name>/build.sh`, the default in `scripts/console.sh`, the checks in `.github/workflows/release.yml`, and `licenses/`. In the code: `Core` in `omega-store/src/core.rs`, and the matches in `omega-zero/src/core.rs`, `romm/game.rs` and `omega-ui/src/board.rs`. Commit `683ce69` (FCEUmm) shows all of it. A core that ships must ship with its source and its patches.
- A new Grout pin (`GROUT_COMMIT`): `licenses/grout-*` and `licenses/sigil-*`.
- A change to a core is a patch in `cores/<name>/`. The source trees in `target-device/<name>` are wiped by a build. The patches are `-text` in `.gitattributes`: do not let a tool change their line endings.
- A change a user can see gets an entry under `## Unreleased` in `CHANGELOG.md`, in the words of a user, not of the code.

### Saves

A player's save is worth more than any feature. The code keeps these, and a change must too:

- A core does not open while RomM can still replace its save.
- A save in conflict is settled by the player, or put off by the player. The code does not choose.
- A removal is synced to the card before the shelf shows it.
- No test and no script sends data to a real RomM server or a real ScreenScraper account. The release workflow, which checks the key, is the one exception.

## Do not

- Do not commit `.env` or `.console-password`, and do not print what is in them. A binary built with `OMEGA_SS_DEVID` and `OMEGA_SS_DEVPASSWORD` set carries that key: do not publish one.
- Do not run `task deploy:device`, `task deploy:wifi` or `scripts/console.sh` unless the person you work for asked for it. They write to a real handheld and restart it, and a game in play loses what it has not saved.
- Do not run `task clean` or a `task core:<name>:update` to "start clean". `clean` deletes `target/` and `target-device/`; an `update` deletes a built handheld core and its source archive. They take a long time to make again. `task dist` and `task dist:device` start with `rm -rf` of `OUT`: do not point `OUT` at anything you want to keep.
- Do not put a work copy of the tree, a build directory or a log in `/tmp`. On some hosts `/tmp` is a RAM disk with a quota: a second `target/` fills it, and then every job that writes there fails. Use `scratch/` at the root of the repository, with `CARGO_TARGET_DIR` set to `scratch/target` for a build that must not touch `target/`. What is in `scratch/` also stays when a session ends.
- `task core` and `task run` are written for macOS (`.dylib`). On Linux the program looks for `vendor/<name>_libretro.so`, and with none it runs a mock core that shows a test pattern.

## Building for the handheld

`task build:device` builds in a `rust:1-bullseye` container (Docker) and expects it to be arm64: it sets no `--platform`. On an x86-64 host, Docker must be set to run arm64 images under emulation, which is slow, or the task fails at its `aarch64` check. `task build:device:cross` cross-compiles there, and puts the binary in `target-device/aarch64-unknown-linux-gnu/<profile>/`. `deploy:device`, `deploy:wifi` and `dist:device` call `build:device` and do not look in that folder. Three cores have a `:cross` task (`pce_fast`, `fceumm`, `genesis_plus_gx`); the other five do not. `PROFILE=device-dev` builds faster than the default `device` (fat LTO).

## Releases

`.github/workflows/release.yml` makes a release in the repository it runs in, a fork too.

- A pushed tag `v*` is released under its name. A tag with a dash in it, `v1.3.0-rc.1`, is a pre-release.
- A run by hand with a `tag` makes that tag on the commit it built and releases it: `gh workflow run release.yml --ref main -f tag=v1.3.0 -f prerelease=true`. The tag must not be there yet, and the commit's workflows must be those of the default branch: the job's token can release no other. With no `tag` the run builds the card tree as an artifact and releases nothing.
- A release needs the secrets `OMEGA_SS_DEVID` and `OMEGA_SS_DEVPASSWORD`, ScreenScraper's key. A pre-release goes out without them, and its notes say that Cart Labels fetches nothing.
- libgrout is built in its own job, on the runner, as Grout's build needs docker. The card tree's job runs in a container and takes the library as an artifact.
- The version a console shows on its About screen is the crates' `version`, not the tag. The two must agree, for a pre-release too: the workflow stops before it builds the card tree when a crate's `version` is not the tag without its `v`. A `release:` commit sets every crate and the changelog's heading, as `1a9196b` did.

## Commits and pull requests

- A commit subject is `area: what is now true`, as in `nes: NES games on FCEUmm`, the style of the recent history. The body says what a player or a maintainer sees, and why.
- The pull request template asks what was tested: `task check`, and which handhelds. Do not tick a handheld that the change did not run on.
- Say what you did not or could not test.
