# AI agents

With [SoulMCP](https://github.com/hthoene/SoulMCP) on the server, AI agents can use functions of
SoulEco. SoulEco offers them as `souleco:tools`, following
[SoulKit's agreement](https://github.com/hthoene/SoulKit/blob/main/docs/tools.md). SoulEco does
not need SoulMCP: without it nothing changes.

## Functions

Agents know them as `souleco_` and the name with `_` for the dots, for example `souleco_item_give`.

| Function | What it does | Class |
|---|---|---|
| `enchantments` | Lists the enchantments | read |
| `enchantment.info` | What `/enchantinfo` tells | read |
| `book.give` | Gives enchanted books, as `/ecoenchants givebook` | danger |
| `enchantment.apply` | Sets or removes an enchantment on the item in a player's main hand, as `/ecoenchants enchant` | danger |
| `items` | Lists the custom items | read |
| `item.give` | Gives a custom item, as `/ecoitems give` | danger |
| `item.take` | Takes a custom item, as `/ecoitems take` | danger |
| `talismans` | Lists the talismans | read |
| `talisman.give` | Gives a talisman, as `/talismans give` | danger |
| `talisman.bagslots` | Changes the bought bag slots, as `/talismans bagslots` | danger |
| `skills` | Lists skills, stats, effects and magic types | read |
| `skills.player` | A player's skill and stat levels | read, private |
| `skills.top` | The leaderboard | read |
| `progress.give` | Adds experience, stat levels or magic, as `/ecoskills give` | danger |
| `progress.set` | Sets a level or an amount of magic, as `/ecoskills set` | danger |
| `progress.reset` | Resets a player's skills, as `/ecoskills reset` | danger |

A module that is switched off in `config.yml` offers none of its functions.

## What protects your server

* Agents need a key of SoulMCP with the right for these functions. SoulMCP asks a person before a
  `danger` function runs, unless you unlock that for a key. A `private` function needs
  `soulmcp.see.private`.
* Items, books and talismans only go to players who are online and alive, at most 36 stacks of an
  item at once. What does not fit into the inventory lies at their feet, as with the commands.
* Other plugins on your server can call these functions too.

## What is written down

The server log says who used which function with which inputs, without the new value of
`progress.set` and `talisman.bagslots`. What a change replaced in the data of a player (items
taken, the enchantment level before, skills, bag slots) goes to `plugins/souleco/changes.log`, so
that you can put it back. The file grows to 1 MiB, then it becomes `changes.old.log`, which
replaces the one before. Both files name players; delete their lines when you delete their data.
