<img src="docs/images/icon.png" alt="MegaPanel logo" width="128">

# SoulEco

Enchantments, talismans, skills, custom items and actions for
[Soulshale](https://soulshale.org), as one native plugin. **SoulEco is not a money or economy
plugin**: the name stands for the plugins it brings over.

![The enchantment menu of SoulEco](docs/images/enchants.png)

> [!TIP]
> **Need a Minecraft server?** Host your Soulshale server at [MegaPanel](https://megapanel.cloud/): free Soulshale package, plugins, console and backups in one panel.

SoulEco is a reimplementation of five GPL-3.0 Paper plugins by **Auxilor** for Soulshale, after
their configuration files: [EcoEnchants](https://github.com/Auxilor/EcoEnchants),
[Talismans](https://github.com/Auxilor/Talismans),
[EcoSkills](https://github.com/Auxilor/EcoSkills), [EcoItems](https://github.com/Auxilor/EcoItems)
and [Actions](https://github.com/Auxilor/Actions). It is written in Rust on one shared,
event-driven effects engine. It is an independent project, not affiliated with or supported by
Auxilor. [NOTICE](NOTICE) has the details.

| Talisman bag | Skills | Custom items |
|---|---|---|
| ![Talisman bag](docs/images/talisman-bag.png) | ![Skills menu](docs/images/skills.png) | ![Item menu](docs/images/items.png) |

| Module | What | Docs |
|---|---|---|
| enchants | 100 new enchantments, as real enchantments of the game: table, books, anvil, loot, villagers | [enchants](docs/enchants.md) |
| talismans | Items with passive effects that work while carried, with a talisman bag | [talismans](docs/talismans.md) |
| skills | Skills that level up by playing, stats, magic, leaderboards | [skills](docs/skills.md) |
| items | Custom items with effects, recipes and rarities | [items](docs/items.md) |
| actions | Your own "when this happens, do that" rules | [actions](docs/actions.md) |

All of them use the same [effects, triggers, filters and conditions](docs/effects.md).

With [SoulMCP](https://github.com/hthoene/SoulMCP) installed, AI agents can look up enchantments,
items, talismans and skills and, after a person has said yes, give items or change progress: see
[AI agents](docs/ai-agents.md). Without SoulMCP nothing changes.

## Requirements

* Soulshale 0.1.0-beta.39 (Minecraft 26.4.1) or a later version with the same plugin API
* Optional: [soulshale-placeholders](https://github.com/MobilGame06/soulshale-placeholders) for
  placeholders in other plugins, an economy plugin for the effects with money, a permissions
  plugin
* Optional: [SoulMCP](https://github.com/hthoene/SoulMCP) for [AI agents](docs/ai-agents.md)

## Installation

1. Put `souleco-<version>.soul` into the `plugins` folder and start the server.
2. The default configuration appears in `plugins/souleco`.
3. Change what you like and run `/souleco reload`. New enchantments and switched modules need a
   restart; the console says so.

Do you come from the Paper plugins? Copy your definitions into the folder of the module and read
the console: it names everything SoulEco does not know, with file and place. SoulEco has its own
names for many effects, triggers, conditions and arguments, so **configurations written for
libreforge do not run without changes**. See [Coming from the Paper plugins](docs/migration.md).

## Configuration

```
plugins/souleco/
  config.yml            which modules run, cooldown message, named chains
  core/lang.yml         messages
  <module>/config.yml   settings of a module
  <module>/lang.yml     its messages
  <module>/<folder>/    one file per enchantment, talisman, skill, item or action
```

Files are written once and never changed afterwards. A file that starts with `_` is an example and
is not loaded. A mistake in one file never stops the others: it is listed in the console with the
file, the place and the reason.

A module that is switched off in `config.yml` costs nothing: no commands and no event handlers. What
players have stays: enchantments and items do nothing until the module is on again.

## Languages

SoulEco comes with English and German texts.

* **What a player reads** (chat, menus, action bar, level up messages) follows the language of
  their game: German for every German locale, English for all others. After a `/plugin reload`
  players read English until they join again.
* **What is stored on items** (names and lore of items and talismans, names of the enchantments) is
  the same for everybody, because it is part of the item. `item-language: de` in `config.yml` makes
  it German. The change needs a restart. Items that players already have keep their texts; only the
  names of the enchantments on them change.
* **Your own wording** stays as you write it. A text is translated only when it is still worded as
  SoulEco ships it. To translate your own texts or to change a translation, create
  `plugins/souleco/translations.yml` with the text of your files on the left:

  ```yaml
  de:
    "&aMy own sword": "&aMein eigenes Schwert"
  en:
    "&aMein Schild": "&aMy shield"
  ```

## Commands and permissions

| Command | Permission | Default |
|---|---|---|
| `/souleco` | `souleco.command.souleco` | operators |
| `/souleco reload` | `souleco.command.reload` | operators |

Each module has its own commands. They keep the permissions of the original plugins, so existing
groups go on working. See the docs of the module.

## Placeholders

With [soulshale-placeholders](https://github.com/MobilGame06/soulshale-placeholders) other plugins
can show these values, and SoulEco resolves their placeholders in its own texts. Each module lists
all of its placeholders in its docs.

| Placeholder | Answer | Example |
|---|---|---|
| `%ecoskills_<id>%` | Level of a skill, stat or effect | `%ecoskills_mining%` → `14` |
| `%ecoskills_<skill>_percentage_progress%` | Progress to the next level | `%ecoskills_mining_percentage_progress%` |
| `%ecoskills_leaderboard_rank%` | Place by total level | `3` |
| `%talismans_active%`, `%talismans_limit%` | Talismans at work, and how many may | `%talismans_active%` → `8` |
| `%talismans_has_<id>%` | Whether a talisman works now | `%talismans_has_immunity%` → `1` |
| `%ecoenchants_<id>_level%` | Level of an enchantment at work | `%ecoenchants_thor_level%` |
| `%ecoitems_count%`, `%ecoitems_name_<id>%` | How many items there are, the name of one | `%ecoitems_count%` → `6` |

All of them: [skills](docs/skills.md), [talismans](docs/talismans.md),
[enchants](docs/enchants.md), [items](docs/items.md). Try one with `/papi parse me <placeholder>`.

## Known limitations

* The server does not say which blocks a retracting sticky piston moves. SoulEco then marks every
  block the piston may have pulled as placed by a player, and keeps the mark at the old place, so a
  block that stayed or grew there counts as placed too.
* Sand and gravel that fall lose the mark "placed by a player"; mining them again earns mining XP.
* Marks of placed blocks made by 0.1.0 are not carried over.
* After a crash up to five minutes of skill progress are lost.
* `alt_click` also runs when another plugin cancelled the click.
* Soulshale up to beta.39 shows a plugin the drops as they were before another plugin changed
  them. SoulEco therefore works on the items in the world, but Telekinesis does not fetch items
  another plugin adds to the drops of a block: they lie where the block was. Filters and the value
  `%v%` of the two drop triggers count the drops as they were, too. Details:
  [Blocks and drops](docs/effects.md#blocks-and-drops).
* Mobs that die on exactly the same spot in the same moment get neither `autosmelt` nor
  `multiply_drops`, because what they carried cannot be told from their loot.
* Telekinesis lays the drops at the player's feet for the server to pick up: a hopper under them
  or a mob that collects items can be faster.
* Area mining together with Telekinesis costs noticeably more server time than in 0.1.5. Every
  drop is moved on its own, up to 256 blocks in one tick: with radius 3 that tick can take longer
  than the 50 ms a tick has. The default Dynamite enchantment reaches radius 4 at level 2, so this
  happens without any change of the configuration (only radius 3 was measured).

## Performance

* Work follows events. Effects are found when an item moves, not when something happens, and event
  handlers no configuration needs are switched off at the server. Timers run only where
  there is no event: permanent effects with a condition (checked twice a second, only for players who
  have one), the trigger `static`, the optional action bar of the skills, and saving.
* Numbers, items, blocks and texts are compiled when the configuration is loaded. While the server
  runs, nothing is parsed.
* Files are read and written away from the server's tick.
* Only online players are kept in memory.

## Building

```sh
cargo test
scripts/package.py          # builds and writes dist/souleco-<version>.soul and dist/SHA256SUMS
```

`rust-toolchain.toml` names the Rust version. For other systems name the targets:
`scripts/package.py x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu`. After a change of the
dependencies run `scripts/third-party-licenses.py`.

## Licence

GPL-3.0-only, see [LICENSE](LICENSE). [NOTICE](NOTICE) names the works SoulEco is derived from,
[THIRD_PARTY_LICENSES](THIRD_PARTY_LICENSES) the libraries in the plugin. No texture, model or
sound files of the original plugins are included; the default configuration has head texture values
from them.
The MegaPanel name and logo are not covered by the GPL-3.0 license.

---
Made by [MegaPanel](https://megapanel.cloud/) · Host your Soulshale server now at [megapanel.cloud](https://megapanel.cloud/)

Not an official Minecraft product. Not approved by or associated with Mojang or Microsoft.
