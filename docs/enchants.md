# Enchantments

The module `enchants` adds 81 enchantments (100 together with the module `skills`) and lets you
write your own in YAML. It continues the EcoEnchants plugin; most of its files can be used as they
are.

The enchantments are real ones. At start the plugin writes a data pack to
`<world>/datapacks/souleco/`, and the server registers it in the same start. So the enchanting
table, villagers, loot, the anvil, the grindstone, `/enchant`, `/give`, `/loot` and other data packs
know them, and the client shows their names itself.

* Commands of the game take their ids:
  `/give @s diamond_sword[enchantments={"souleco:lifesteal":3}]`.
* Do not edit the data pack. It is written again whenever your configuration changes, and files
  that do not belong there are removed.

## What needs a restart

The game reads enchantments only when it starts. A change of these needs a restart, and
`/souleco reload` tells you so and names the enchantments:

* a new or removed enchantment, its name, `type`, `targets`, `conflicts`, `rarity`, `max-level`,
  `tradeable`, `discoverable`, `enchantable`;
* `rarity.yml`, `types.yml`, `items` in `targets.yml`, the three settings of
  `vanillaenchants.yml` that change the game's enchantments;
* in `config.yml` whatever is marked with `(restart)`.

Effects, conditions, descriptions, requirements, the slots of targets, menus, messages and the
rules of the anvil change at once with `/souleco reload`.

**Items lose enchantments the server does not know.** If you delete a file, change `namespace` or
remove the data pack, the enchantments disappear from the items as soon as these are loaded; the
items stay. A mistake in a file does no such harm: the enchantment stays on items without an effect
until the file is right again. The same goes for switching the module or one it depends on off in
SoulEco's `config.yml`.

## Files

All in `plugins/souleco/enchants/`. They are written once and never changed afterwards.

| File | What |
|---|---|
| `config.yml` | worlds, table, villagers, loot, anvil, books, menus |
| `enchants/*.yml` | one enchantment per file, also in folders; the file name is the id |
| `types.yml` | normal, curse, spell, special: colour and limits |
| `rarity.yml` | how often and from which power on |
| `targets.yml` | groups of items, and extra items for the table |
| `vanillaenchants.yml` | how the menus show the game's enchantments, and changes to them |
| `lang.yml` | messages |

Files that start with `_` are not loaded. `enchants/_example.yml` explains every key of an
enchantment.

### config.yml

| Key | What |
|---|---|
| `namespace` | First half of the ids, `souleco` by default. See "Switching from EcoEnchants". (restart) |
| `disabled-in-worlds` | Worlds where our enchantments do nothing |
| `enchanting-table.enabled`, `villager.enabled`, `loot.enabled` | Where they can be got. (restart) |
| `enchanting-table.maximum-obtainable-level` | The power at which the highest levels come, 30 for the game's table. (restart) |
| `enchanting-table.cap` | The most enchantments one use of the table gives |
| `anvil.cost-exponent` | Cost to the power of this |
| `anvil.enchant-limit` | The most enchantments an anvil puts on an item, `-1` for any number |
| `anvil.use-rework-penalty` | Whether each use makes the next one dearer |
| `anvil.max-repair-cost`, `anvil.clamp-repair-cost` | From this cost on the anvil refuses, or asks one level less with `clamp` |
| `anvil.color-names` | `&a` in names for players with `ecoenchants.anvil.color` |
| `books.descriptions`, `books.word-wrap` | Descriptions as lore on books from our commands, off by default |
| `enchantinfo`, `enchant-gui` | The two menus |

### An enchantment

```yaml
display-name: "Lifesteal"
description: "Heals &a%placeholder%%&r of damage dealt"
placeholder: "%level% * 10"
type: normal
targets: [sword]
conflicts: []            # ids, or `everything`
rarity: rare
max-level: 6
tradeable: true          # villagers
discoverable: true       # or chests, fishing, mob-drops, raids one by one
enchantable: true        # the enchanting table
effects:
  - id: give_health
    args:
      amount: "%v% * (%level% * 0.1)"
    triggers: [melee_attack]
conditions: []
```

Optional: `required` (what an item needs before an anvil adds it), `no-anvil`,
`hide-from-enchantgui`, `dependencies` (modules it needs), `placeholders`.

Effects, triggers, filters and conditions are those of all modules, see `docs/effects.md`. Three
effects are of special use here:

| Effect | What |
|---|---|
| `remove_this_enchant` | Takes the enchantment off its item. Only in an enchantment |
| `apply_random_enchant` | Puts a random one on the held item: `types`, `rarities`, `enchants` (lists, empty for all), `allow_unsafe` |
| `extra_arrows` | More arrows with the trigger `shoot_bow`: `amount`, `scatter` in degrees |

The trigger `enchant_special` runs when the enchanting table gives a player an enchantment of the
type `special`.

An enchantment works while its item is in a slot of one of its targets: a sword in the main hand, a
helmet on the head. The target `all` counts anywhere in the inventory.

### rarity.yml

The game chooses by weight. `table-chance` divided by five is the weight, `minimum-level` the power
the first level needs. `weight` (1 to 1024) and `anvil-cost` set the game's numbers directly. For
comparison: sharpness has the weight 10, fortune 5, mending 2, thorns 1.

### types.yml

`limit` is how many enchantments of a type an item can have (table and anvil). `high-level-bias`
from 0 to 1 makes high levels harder to get at the table. `no-grindstone` also makes it a curse for
the game: red name, kept by the grindstone.

### vanillaenchants.yml

`name`, `description`, `rarity` and so on are only shown in the menus. Three keys change the
enchantment itself:

```yaml
sharpness:
  max-level: 7
  conflicts: []       # goes together with smite and bane of arthropods
  use-rarity: true    # weight, power and cost of its rarity in rarity.yml
```

Without them an enchantment stays exactly as the game has it.

## Commands

| Command | Permission | Default |
|---|---|---|
| `/ecoenchants` | `ecoenchants.command.ecoenchants` | everyone |
| `/ecoenchants gui` | `ecoenchants.command.gui` | everyone |
| `/enchantinfo <name> [level]` | `ecoenchants.command.enchantinfo` | everyone |
| `/ecoenchants givebook <player> <id[:level],...> [amount]` | `ecoenchants.command.givebook` | operators |
| `/ecoenchants giverandombook <player> [all\|rarity\|type] [min] [max] [vanilla]` | `ecoenchants.command.giverandombook` | operators |
| `/ecoenchants enchant <id> [level] [player]` | `ecoenchants.command.enchant` | operators |
| `/ecoenchants reload` | `ecoenchants.command.reload` | operators |

* `/ecoenchants enchant` ignores levels, targets and conflicts; level 0 removes the enchantment.
  `/enchant` stays the command of the game and knows our enchantments, too.
* `/ecoenchants reload` only points to `/souleco reload`.
* In `/ecoenchants gui` a player puts an item in the slot at the top and sees what can still be
  added to it. The item goes back when the menu closes.

More permissions:

| Permission | Default | What |
|---|---|---|
| `ecoenchants.fromtable.<id>` | everyone | Get this enchantment from the enchanting table |
| `ecoenchants.anvil.color` | operators | Colour codes in anvil names |
| `ecoenchants.seehidden` | operators | See enchantments with `hide-from-enchantgui` |

Whether `ecoenchants.*` works depends on your permission plugin.

## Placeholders

`%ecoenchants_count%`, and for every enchantment, also those of the game:
`%ecoenchants_<id>_name%`, `_max_level%`, `_type%`, `_rarity%`, `_description%` (for the highest
level) and `_level%`: the level at work for the player now, 0 for none (only our enchantments).

## Switching from EcoEnchants

1. **Before the first start with the world**, set `namespace: minecraft` in
   `plugins/souleco/enchants/config.yml`. EcoEnchants registered its enchantments as
   `minecraft:<id>`; with another namespace items lose them. If the file is not there yet, start
   SoulEco once without the world (or with an empty one), change it, and then copy the world in.
   Make a backup first.
2. Copy your own files from `plugins/EcoEnchants/enchants/`, and `rarity.yml`, `types.yml`,
   `targets.yml` if you changed them. The log names everything that is not understood, with file
   and place; the rest of the file still works.
3. Permissions stay the same, except that `/enchant` is now `/ecoenchants enchant`.
4. Enchantments you deleted from EcoEnchants come back with the defaults. Delete their files again,
   or let the name start with `_`.

## Differences to EcoEnchants

* Drop bonuses work on loot only, never on what a mob carried or a container held (see
  [effects](effects.md#blocks-and-drops)); Shulker Harvest works on shulkers only.
Not there:

* **Descriptions in tooltips** and everything else of `display` (sorting, collapsing, formats,
  numerals, `not-met-lines`), and `/ecoenchants toggledescriptions`. The client writes the tooltip;
  EcoEnchants rewrote every item in every packet for it, which costs time for each player and each
  item. Use `/enchantinfo`, the menu, or `books.descriptions`. The client has names for the levels 1
  to 10; higher ones show as `enchantment.level.11` without a resource pack.
* Drag and drop of books onto items, lore conversion, the grouped menu (`group-gui`),
  `custom-slots` and several `locations` of a button.
* `hard_worker` and `petkeeper`: they need EcoJobs and EcoPets.
* The 19 enchantments in `enchants/ecoskills/` load only with the module `skills`.

Different:

* **Chances.** The game itself chooses, by weight among all enchantments that fit, ours and its own.
  `book-multiplier`, `reduction` and `pass-through-chance` do not exist. A villager or a chest
  chooses like with any enchantment of the game.
* `discoverable`: chests, fishing and raids are one switch for the game. If one of the three is
  true, all of them can give it. `mob-drops` is separate and stands for equipment mobs spawn with.
* Permissions and `limit` of a type are checked when the table gives something. The hint on the
  table can name an enchantment the player does not get then. If nothing would be left, nothing is
  taken from the player and a message says why.
* Enchantments with `required` come from books and commands, never from the table.
* The enchantment on a trident works for the throw although it has left the hand; on a bow the one
  held when the arrow hits counts.
* Limits of the engine: areas that are mined reach at most 5 blocks from the centre.
* Changed defaults, because the old text promised something else or could not work: `metabolism`,
  `brightness`, `slaughter`, `wyvern`, `angler`, `carve`, `xray`, `soul_storm`, `one_for_all`,
  `poison_ivy`, `wound`, `neptune`, `enriched_plating`; `tripleshot` uses `extra_arrows`,
  `lumberjack` knows newer kinds of wood.

## What it costs

Nothing runs on a timer for the module itself. Items are read once when a slot changes, and items
without enchantments are left after one look. Events that no loaded enchantment needs are switched
off, those of the table and the anvil come only while somebody uses one. All files are compiled when
they are loaded. The data pack is compared at start and written only where something changed.
