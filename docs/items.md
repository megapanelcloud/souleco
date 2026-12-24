# Items

Custom items with their own look, values, effects and recipes, plus rarities, extra loot, a menu
and dialogs. SoulEco comes with six enchanted materials; the other examples are files to copy.

Files, all below `plugins/souleco/items/`:

| File | What |
|---|---|
| `config.yml` | Recipe book, automatic updates, rarities, the menu |
| `lang.yml` | Messages |
| `items/**/*.yml` | One item per file; the file name is its id. Each folder is a category of the menu |
| `recipes/*.yml` | Optional: crafting recipes for any other item |
| `rarities/*.yml` | One rarity per file |
| `loots/*.yml` | Extra drops of blocks, mobs and fishing |
| `dialogs/*.yml` | Screens with a text and buttons |

Files that start with `_` are not loaded. `/souleco reload` reads all of it again; a mistake is
listed in the log with file and place, and only that part is left out.

## An item

`items/_example.yml` explains every setting in place. The short form:

```yaml
item:
  item: iron_sword hide_attributes
  name: "&bMithril Sword"
  lore:
    - "&7Damage: &c12"
  components:
    attribute_modifiers:
      - { type: "minecraft:attack_damage", id: "ecoitems:damage", amount: 11, operation: add_value, slot: mainhand }
  recipes:
    type: crafting_table
    recipe: ["", ecoitems:mithril 2, "", "", ecoitems:mithril 2, "", "", stick, ""]
slot: mainhand
effects:
  - id: damage_multiplier
    args: { multiplier: 1.5 }
    triggers: [melee_attack]
conditions: []
```

| Setting | Meaning |
|---|---|
| `item.item` | What it is made of, see [Item strings](#item-strings). Can be another custom item |
| `item.name`, `item.lore` | Name and lore. A name given at an anvil shows in place of `name` |
| `item.display-name` | A name that shows like one from an anvil |
| `item.components` | [Item components](https://minecraft.wiki/w/Data_component_format) of the game, as in commands |
| `item.recipes` | How it is made, see [Recipes](#recipes) |
| `item.craftable` | `false` switches the recipe off |
| `slot` | Where it has to be for its effects: `mainhand` (default), `offhand`, `hands`, `helmet`, `chestplate`, `leggings`, `boots`, `armor`, `any`, a slot number from 0 to 40, or several |
| `effects`, `conditions` | See [Effects](effects.md) |
| `repair-items` | What repairs it at an anvil, a quarter of its durability each |
| `keep-when-broken` | `true`: it stays at its last point of durability. It then breaks no blocks and deals one damage until it is repaired |
| `rarity` | One of the files in `rarities/` |
| `fuel.burn-ticks` | How long it burns in a furnace; `0`: not at all |
| `exclude-from-gui`, `exclude-from-commands` | Hides it in the menu or from the suggestions of commands |
| `template` | Takes over the settings of `_<name>.yml`, or of a list of them; what the item sets itself wins |
| `base-damage`, `base-attack-speed`, `base-attack-range` | Total values, for older configurations. `components` is the newer way |

Good to know:

* A custom item with the material of a block cannot be placed, and one with the material of an arrow
  or rocket cannot be shot.
* Two copies of an item stack if its material does.
* An item without `amount` or `give-amount` is always one, whatever number `item.item` has.

### Item strings

Every item in every configuration of SoulEco is written like this:

```
<item> <amount> <enchantment>:<level> <option>:<value> <flag>
```

* `<item>`: a material (`diamond`) or a custom item (`ecoitems:mithril`). In recipes and filters
  also a tag (`#planks`) and `*diamond` for a diamond of any kind, custom items included.
* `a ? b`: `b` if `a` does not exist on this server.
* Options: `name:"&aText"`, `item_name:"&aText"`, `texture:<value>` and `head:<player>` for heads,
  `color:#ff8800`, `item_model:`, `custom_model_data:`, `damage:`, `max_damage:`, `max_stack_size:`,
  `potion:`, `potion_effect:`, `trim:`, `rarity:`.
* Flags: `glint`, `no_glint`, `unbreakable`, `hide_enchants`, `hide_attributes`, `hide_tooltip` and
  the other `hide_...`.

Enchantments given to a custom item are added to those it has.

### Changing an item later

With `auto-update-items: true` copies players already have follow the definition: when a player
joins, picks one up or opens a chest, barrel, shulker box, hopper, dispenser or crafter with one,
and after a reload. Damage, the name from an anvil, higher or additional enchantments, the content
of bundles and shulker boxes, dye, trims a player added and the data of other plugins stay. Lore
that another plugin changed stays as well.

## Recipes

`item.recipes.type` names the workstation. `give-amount` is how many it makes, `permission` who may
make it (leave it out for everyone).

| `type` | Ingredients | Further settings |
|---|---|---|
| `crafting_table` | `recipe`: nine entries, row by row, `""` for an empty slot | `shapeless` |
| `furnace`, `blast_furnace`, `smoker` | `input` | `cook-time` (ticks), `experience`, `required-fuel` |
| `campfire` | `input` | `cook-time`, `experience` |
| `stonecutter` | `input` | |
| `smithing_table` | `template`, `base`, `addition` | |
| `anvil` | `base`, `material` (optional) | `repair-cost` (levels) |
| `brewing_stand` | `base`, `ingredient` | `brew-time` |

* A plain material in a recipe never accepts a custom item, and no crafting recipe of the game uses
  a custom item up as its material.
* `cobblestone 32` means 32 in that slot. Such recipes need a crafting table: the small grid of the
  inventory and crafter blocks do not make them. Only crafting tables and anvils take amounts.
* **A `permission` belongs to operators until you give it to players.** The default items have none.
* Crafter blocks never make recipes with a permission, as nobody is there to ask.
* `required-fuel` is known from the moment the fuel starts to burn. A furnace that burns another fuel
  uses it up and keeps the ingredient; after a restart, fuel that was half burnt no longer counts.
* `discover-recipes: true` shows every recipe in the recipe book. Recipes with amounts show there as
  a picture only: clicking them does not fill the grid with the right amounts.

A recipe for something that is no custom item goes into `recipes/<name>.yml`:

```yaml
result: saddle
recipe-give-amount: 1
shapeless: false
permission: my.permission # optional
recipe: [leather 2, leather, leather 2, "", iron_ingot, "", "", "", ""]
```

## Rarities

Switch them on with `rarity.enabled` in `config.yml`. Items then end with the `lore` of their
rarity. `default` is for items that name none, `display-default: false` leaves those without.

## Loot

`loots/_example_loot.yml` explains the settings. `chance` decides whether the file applies at all,
then every item has a chance of its own. Nothing drops for players in creative mode, and mobs only
drop for a player who killed them. While fishing, the first item rolled replaces the catch. Blocks a
player has placed drop loot, too, so keep that in mind for blocks that are easy to place again.

## Dialogs

A dialog is a screen of the game itself. `/ecoitems dialog <id> [players]` shows it. A button runs
`commands` as the player and `console-commands` as the console, `%player%` being the player's name.
Each dialog that is shown answers one click; a click for a dialog that was not shown does nothing.

## Commands

`/ecoitems`, also `/ei`, `/e`, `/ecoi` and `/items`:

| Command | Permission | What |
|---|---|---|
| `/ecoitems` | `ecoitems.command.ecoitems` (operators) | Lists the commands; needed for every command below |
| `give <players> <item> [amount]` | `ecoitems.command.give` | Gives an item; what does not fit is dropped |
| `gui` | `ecoitems.command.gui` | The menu. With the permission for `give`, a click gives one |
| `take <players> <item> [amount]` | `ecoitems.command.take` | Takes items, all without an amount |
| `drop <item> <player> [amount]`, `drop <item> <x y z> [world] [amount]` | `ecoitems.command.drop` | Drops an item |
| `totem <item> [players]` | `ecoitems.command.totem` | Plays the totem animation with the item |
| `dialog <dialog> [players]` | `ecoitems.command.dialog` | Shows a dialog |
| `rename <name>` | `ecoitems.command.rename` | Renames the held item, with colours |
| `repair` | `ecoitems.command.repair` | Repairs the held item |
| `durability <remaining>` | `ecoitems.command.durability` | Sets the durability of the held item |
| `reload` | `ecoitems.command.reload` | Names the command that reloads: `/souleco reload` |

Operators have all of them. Permissions of recipes are the ones you write into them, by custom
`ecoitems.craft.<id>`.

## Placeholders

| Placeholder | Value |
|---|---|
| `%ecoitems_count%` | How many items there are |
| `%ecoitems_exists_<id>%` | `true` or `false` |
| `%ecoitems_name_<id>%`, `%ecoitems_rarity_<id>%` | Name and rarity of an item |
| `%ecoitems_is_active_<id>%` | Whether its effects work for the player now |

In effects, the condition `has_ecoitem` (argument `item`) holds while the player holds or wears that
item.

## Coming from EcoItems

1. Start the server once with SoulEco, then stop it.
2. Copy `items/`, `recipes/`, `rarities/`, `loots/` and `dialogs/` from `plugins/EcoItems/` to
   `plugins/souleco/items/`. Files of the same name replace the defaults.
3. Copy what you changed in `config.yml` and `lang.yml` by hand.
4. Give players the permissions of recipes, if you had done so before.
5. Remove the old plugin, start the server and read the log: it lists what it could not use.

Items in the world keep working: SoulEco knows the mark of the original plugin and replaces it with
its own when it brings an item up to date.

## Differences

What the original has and SoulEco does not:

* Custom blocks, crops, furniture, paintings, glyphs, HUDs and sounds; textures, models and
  resource packs; materials, parts and modular items; the effect that raises the mining tier. The
  sections for them are named in the log and have no effect.
* The tags `#ecoitems:item` and `#ecoitems:<rarity>`.
* Rarities for ordinary items (`items` in a rarity file) and `weight`.
* Placeholders in the lore for each viewer, and lines that show whether a condition holds: name and
  lore are part of the item and the same for everyone.
* In `items-gui`: own slots, a background picture and model options.
* `required-fuel` and `fuel-cost` of brewing stands: they always take blaze powder.
* The commands that convert old configurations.

What works differently:

* The effects are those of SoulEco, see [Effects](effects.md). An unknown one is named in the log.
* An ingredient of a brewing stand must be an ordinary item or a custom one just as it is given:
  a renamed copy does not work there.
* `brew-time` counts for every brew with that ingredient.
* If the game has a cooking recipe for the same plain ingredient, it may win over yours. Custom
  ingredients are not affected.
* Furnaces, stonecutters and smithing tables still take a custom item for the game's own recipes of
  its material; only crafting is guarded.
