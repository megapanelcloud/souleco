# Actions

An action is a set of effects every player always has, without an item, a skill or an enchantment:
coins for kills, a message at low health, a bonus for a permission.

Each action is a file in `plugins/souleco/actions/actions/`. The file name is its id, subfolders are
fine, and files that start with `_` are not loaded. `/souleco reload` reads them again.

```yaml
enabled: true
effects:
  - id: give_money
    args:
      amount: "0.25 * %victim_max_health%"
    triggers:
      - kill
    filters:
      entities:
        - monsters
conditions:
  - id: in_world
    args:
      worlds:
        - world
```

| Setting | Meaning |
|---|---|
| `enabled` | `false` switches the action off; `true` if it is missing |
| `effects` | What it does and when, see [Effects](effects.md) |
| `conditions` | All of them must hold for the effects to work |

These examples are there from the start, all switched off:

| File | What |
|---|---|
| `coins_on_kill.yml` | Coins for every monster, by its health. Needs an economy plugin |
| `low_health_warning.yml` | A warning above the hotbar when a hit leaves little health |
| `runner.yml` | More speed by day for players with the permission `actions.runner` |

## Commands and permissions

| Command | Permission | Default |
|---|---|---|
| `/actions` | `actions.command.actions`, needed for all below | operators |
| `/actions reload`, the same as `/souleco reload` | `actions.command.reload` | operators |

## Placeholder

`%actions_<id>_is_met%` is `1` if the conditions of the action hold for the player, else `0`. It is
`0` for an action that is off or does not exist.

A placeholder must not look into a world, so the answer is worked out ahead: when a player joins,
respawns or changes world, after a reload, and again after every question if the answer is more than
a second old. A line that is asked for regularly, such as one on a scoreboard, is therefore one
round behind at most. A single question after a long time gets the answer from back then. To decide
something at that moment, use `conditions` instead.

## Differences to the original plugin

* An action without `enabled` is on. The original leaves it off.
* The answer of the placeholder can be one question old (see above).
* The messages `no-permission`, `not-player` and `reloaded` do not exist here: the server hides
  commands a player may not use, and `/actions reload` answers like `/souleco reload`.
