# Talismans

Items that work while a player carries them: in the inventory, in a shulker box, in the ender
chest or in the talisman bag. SoulEco comes with 25 talismans in 10 lines.

Files, all below `plugins/souleco/talismans/`:

| File | What |
|---|---|
| `config.yml` | Where talismans work, limits, the bag |
| `lang.yml` | Messages |
| `talismans/*.yml` | One talisman per file; the file name is its id. Subfolders are fine, files that start with `_` are not loaded |

`/souleco reload` reads all of it again. Players keep what they carry, and an open bag stays open.

## A talisman

```yaml
name: "&eArchery Talisman II"
description:
  - "&8Deal 20% more damage with bows"
higherLevelOf: archery_1
item: "player_head texture:eyJ0..."
craftable: true
recipe:
  - talismans:archery_1
  # ... nine entries, row by row
effects:
  - id: damage_multiplier
    args:
      multiplier: 1.2
    triggers:
      - bow_attack
conditions: []
```

| Setting | Meaning |
|---|---|
| `name`, `description` | Name and lore of the item |
| `higherLevelOf` | The talisman this one is the next level of |
| `item` | Any item, see [Items in texts](effects.md#items-in-texts) |
| `craftable` | Whether the recipe exists |
| `recipe` | Nine items, row by row; `""` is an empty slot. `a ? b` takes the first item that exists on this server |
| `shapeless` | `true`: the order does not matter, and there may be fewer than nine |
| `recipe-permission` | Who may craft it; everyone without it |
| `effects`, `conditions` | See [Effects](effects.md) |

`%level%` in an effect is the place in the line: 1 for `archery_1`, 2 for `archery_2`.

A custom item in a recipe (`talismans:archery_1`) must be exactly that item. A head with the same
texture is not enough.

Everywhere an item can be configured, `talismans:<id>` is that talisman. The condition
`has_talisman` (argument `talisman`) holds while that talisman works for the player.

## Which talismans work

1. All talismans the player has are counted in this order: bag, inventory slot by slot, ender
   chest. The same talisman counts once, however many there are.
2. If there are more than `talisman-limit`, the first ones count.
3. With `top-level-only`, only the highest level of each line works.

| Setting in `config.yml` | Default | Meaning |
|---|---|---|
| `crafting.discover` | `true` | Recipes appear in the recipe book of every player |
| `read-inventory` | `true` | Talismans work in the inventory, armor and off hand |
| `read-enderchest` | `true` | ... in the ender chest. It is read when a player joins and when the chest is closed |
| `read-shulkerboxes` | `true` | ... in shulker boxes in one of these places |
| `top-level-only` | `true` | See above |
| `talisman-limit` | `54` | See above; `0` asks for `talismans.limit.<n>` |
| `offhand-only` | `false` | Only the off hand counts, and the bag |
| `prevent-talisman-shulker-place` | `false` | Shulker boxes with a talisman inside cannot be placed |

A talisman itself can never be placed as a block.

## The bag

`/talismans bag` opens a menu that only takes talismans. They work from there.

| Setting below `bag` | Default | Meaning |
|---|---|---|
| `title` | `Talisman Bag` | |
| `size` | `0` | Slots for everyone; `0` asks for `talismans.bagsize.<n>` |
| `blocked-item`, `blocked-item-lore` | a pane | What slots show that the player does not have |
| `close` | off | A button that closes the menu |
| `upgrade` | off | A button that sells slots, see below |
| `custom-slots` | none | More items with commands (`left-click`, `right-click`, `shift-left-click`, `shift-right-click`). `console:` in front runs one from the console, `%player%` is the player |

Buttons have a `location` with `row` (1 to 6) and `column` (1 to 9); custom slots can have several
`locations`. The slots of the bag move around them. The menu has as many rows as the bag needs, and
at least enough for the `upgrade` button. Other buttons in rows it does not have are not shown.

With `upgrade.enabled`, players buy one slot after the other until the bag has `max-size` slots.
`price.value` can use `%slot%`, the size the bag will have. `price.type` is `coins` for the
server's economy, the name of another currency of it, or `levels` for experience levels. Bought
slots are added to `size` or to the permission. A bag without a limit has nothing to sell.

The content is saved with the player, in the same file as the inventory, after every click. If the
bag gets smaller, the talismans that do not fit any more rest and stay saved. They come back when
the bag grows or others are taken out.

## Commands and permissions

`/talismans` is also `/talisman`, `/talis`, `/talismen` and `/tal`. Without anything after it, it opens
the bag for players who may, and lists the commands on the console.

| Command | Permission | Default |
|---|---|---|
| `/talismans` | `talismans.command.talismans`, needed for all below | everyone |
| `/talismans bag` | `talismans.command.bag` | everyone |
| `/talismans give <player> <talisman> [amount]` | `talismans.command.give` | operators |
| `/talismans bagslots <add\|set\|remove> <player> <amount>` | `talismans.command.bagslots` | operators |
| `/talismans reload`, the same as `/souleco reload` | `talismans.command.reload` | operators |

`bagslots` changes the bought slots, also of players who are offline.

| Permission | Meaning |
|---|---|
| `talismans.bagsize.<n>` | Slots of the bag, 0 to 54, if `bag.size` is 0 |
| `talismans.limit.<n>` | How many talismans work, 0 to 100, if `talisman-limit` is 0 |

The highest number counts, and without one there is no limit. Permissions can only be asked for by
their full name, so only these numbers are looked for. Operators have all of them: 54 slots and 100
talismans.

## Placeholders

| Placeholder | Meaning |
|---|---|
| `%talismans_bagsize%` | Slots of the bag with the bought ones; 10000 without a limit |
| `%talismans_bag_slots%` | Bought slots |
| `%talismans_limit%` | How many talismans may work; 10000 without a limit |
| `%talismans_active%` | How many work now |
| `%talismans_has_<id>%` | 1 if that talisman works now, else 0 |

They are known for players who are online.

## Coming from Talismans

Copy your files from `plugins/Talismans/talismans/` to `plugins/souleco/talismans/talismans/` and
carry over what you changed in `config.yml` by hand; the names of the settings are the same. See
also [Coming from the Paper plugins](migration.md).

Talismans players have already keep working: items of the original plugin are recognised by their
id. They are not changed, though, so they are not accepted in upgrade recipes.

**The content of the original talisman bags is not taken over.** Ask players to empty them before
you switch.

## Differences

* Items of the original plugin do not work as ingredients (see above), and its bags, with their
  bought slots, are not read.
* A slot of a recipe takes one item. Amounts (`stone 3`) are reported and the recipe is left out.
* A plain material in a recipe takes only ordinary items, never a custom item made of that material.
* The crafter block cannot craft recipes with a `recipe-permission`.
* While a player has the ender chest open, a talisman moved in or out counts once it is closed.
* Numbers in permissions are looked for up to 54 (bag) and 100 (limit) only.
* The bag cannot be paid with experience points, only with levels.
* There are no item tag `#talismans:talisman` and no slot type `talisman` for effects.
* Effects and triggers of plugins SoulEco does not replace, such as those of pets and jobs, do not
  exist. They are reported when the configuration is read. The default talismans use none.
