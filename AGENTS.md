# Working on SoulEco

SoulEco is one native Soulshale plugin (Rust, `cdylib`) with five modules on one effects engine.
Code, comments, messages and docs are in English.

## Layout

| Path | What |
|---|---|
| `src/core/` | YAML (`yaml::Node`), expressions (`expr::Num`), texts, messages (`lang::Lang`), item strings (`lookup`), menus (`gui`), files, helpers |
| `src/engine/` | triggers, filters, conditions, effects, holders, attributes, event handlers |
| `src/module.rs` | `Module`, `Setup` (load), `Reload` (configuration) |
| `src/plugin.rs` | starts the modules listed in `MODULES`, `/souleco` |
| `src/<module>/` | one folder per module; `src/actions/mod.rs` is the smallest example |
| `defaults/` | default configuration, embedded by `build.rs`, written to the plugin's folder once |
| `docs/` | documentation for admins |

## Rules

* **Licences.** SoulEco is GPL-3.0-only. Default configurations come from the GPL-3.0
  repositories named in `NOTICE`. `libreforge` is under the Business Source License: never read,
  copy or port its code, documentation, configuration or names. SoulEco has its own engine.
* **No unsafe code**, except in `src/core/lent.rs`.
* **Never rewrite a file of an admin.** Defaults are written only where nothing exists.
* **Nothing may stop the server or the other files.** A broken definition is noted
  (`compiler.note(at, problem)`, `notes.push`) and skipped. No `unwrap`, `expect`, `panic` or
  slice indexing that can fail outside of tests.

## Code

* Rust, edition 2024, the toolchain of `rust-toolchain.toml` and the SDK tag of the supported
  Soulshale release.
* At most 400 lines per file and 80 per function (tests not counted). A new feature gets its own
  file.
* Keep pure logic free of SDK calls and unit-test it.
* No dupes: take the items or money first, check, then give.
* No credentials in the code, no dead code, no copied blocks.
* Add a dependency only when really needed: fitting licence, fixed version, `Cargo.lock` committed.
* Unit tests for the logic, then a run on a test server with bot players and two worlds.

## Performance

* No polling. React to events; timers only for what cannot be an event, per player who needs it.
* Handlers a configuration does not need are at rest (`Needs` in `engine/events.rs`,
  `raw::events::set_armed`). A module that registers its own handlers does the same. The server
  rests a kind of event, not a handler, so every handler asks its `core::rest::Switch` first.
* A handler decides on the cheapest test first and allocates only when something will happen.
* Compile once, at reload: names to `Key`, expressions to `Num`, texts to templates. No string
  parsing, YAML access or registry lookup per event.
* Keep in memory only what online players need. Bounded collections only.
* File access never on a tick: `scheduler::run_async`. Save with `files::write_atomic`.
* Locks are held for a moment, never over a call into the server, and never two at once.

## Things to know about the SDK

* Never write the list of drops (`set_drops` on `BlockDrop` or `EntityDrops`): up to beta.39 every
  handler sees the drops as they were before any handler changed them, so writing them back loses or
  duplicates items. Plan the change in `engine.plans`; `engine/delivery.rs` does it on the item
  entities after the event.
* `load` runs before the worlds exist. `registry_entries`, `tag_entries` and data pack functions
  fail there; read and compile in `Module::reload`, which runs from `enable` on.
* The plugin is concurrent: handlers of several worlds run at the same time.
* `Uuid`, `BlockPos` and `WorldHandle` cannot be compared or hashed: `util::id`, `util::is`,
  `util::spot`, `World(handle)`.
* Changes made in an event are applied at the end of the step. One that fails (removing a modifier
  that is not there) drops the later ones of the same handler. `effects::after_event` and
  `scheduler::run_on(owner, 0, ...)` run after it.
* Own calls do not fire the plugin's own handlers unless those are `.nested()`.
* An entity an event has just made (hook, arrow) may not be in the world yet; wait a tick.
* `ItemRef` and event strings are lent for the call. `lookup::lent(handle)` reads a lent stack,
  `try_clone` keeps one.
* Placeholder answers come from any thread and must not read a world: answer from memory.

## Checks

Before handing over a change:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release
```

Then try it on a server (`soulshale run --dir <folder>`, offline mode, a port of its own) and read
the log: every problem of a configuration is listed there with file and place.
