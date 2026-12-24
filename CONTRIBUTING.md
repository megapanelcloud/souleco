# Contributing

Thank you for helping. `AGENTS.md` describes the layout, the performance rules and what to know
about the SDK. It is meant for people as well.

## Licences

* SoulEco is under the GNU General Public License, version 3 only. What you contribute is, too.
* Default configurations come from the GPL-3.0 plugins named in `NOTICE`. Say in the change where
  something comes from if it is not your own work.
* **`libreforge` is not free software for our purpose.** The upstream plugins run on that effects
  engine, which is under the Business Source License 1.1. Do not copy or port its code,
  documentation, configuration or names into SoulEco, and do not describe its inner workings in
  issues or changes. If you know its code well, please leave the effects engine (`src/engine/`) to
  others and help elsewhere.
* No texture, model, sound or other asset files of the upstream projects, and nothing from their paid
  editions.

## Before you send a change

```sh
cargo test
cargo fmt --check
cargo clippy --all-targets -- -D warnings
```

Then start a server with it and read the log. New effects, triggers, filters and conditions belong
in `docs/effects.md`, everything an admin notices in `CHANGELOG.md`.
