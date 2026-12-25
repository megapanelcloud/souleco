# Changelog

## 0.1.7

**Needs Soulshale 0.1.0-beta.39 or later.**

New:

* With SoulMCP installed, AI agents can list enchantments, items, talismans and skills, read a
  player's skills and the leaderboard, give and take custom items, talismans and enchanted books,
  enchant the item a player holds and change skill progress and talisman bag slots. Everything
  that changes something needs the approval of a person. See `docs/ai-agents.md`. Without SoulMCP
  nothing changes.
* `changes.log` in the plugin's folder keeps what such a change replaced in the data of a player.

Fixed:

* If the server refused to change a dropped item, the part an effect had split off it appeared as
  well, so that it existed twice.
* A dropped item that an effect could not remove could not be picked up by anyone any more.

## 0.1.6

**Fixes item loss and duplication of drops. Update every server that runs SoulEco.**

Fixed:

* Custom loot of blocks and mobs was lost when an enchantment or another effect changed the drops,
  for example Telekinesis or Infernal Touch.
* Together with a plugin that changes drops, SoulEco threw away what that plugin had added, or
  brought back what it had taken, so that items existed twice.

Changed:

* The effects on drops now work on the items in the world, one tick after the block broke or the
  mob died.
* Telekinesis moves the drops to the player, who picks them up like any other item. For two
  seconds nobody else can. What does not fit into the inventory stays where the block was or the
  mob died; what another plugin forbids to pick up lies at the player's feet.
* A server stop or plugin reload right after a block broke delivers its drops at once.
* Linux packages load on glibc 2.28 and later.

## 0.1.5

New:

* German texts. Chat, menus, action bar and level up messages follow the language of each player's
  game. `item-language` in `config.yml` (`en` or `de`) sets the language of what is stored on items.
  Your own wording stays; `translations.yml` in the data folder adds or replaces translations.
* The enchantment menu says that a click shows more, and the page about an enchantment and the
  item categories explain themselves. The page about an enchantment has a close button.

Changed:

* New default wording and one prefix, "SoulEco", for all modules. Files that exist are not changed;
  the old default wording is shown in the new one.
* `/skills toggleactionbar` also hides the messages about gained XP.
* The permanent action bar of the skills waits a few seconds after another message in the action
  bar.
* Built for Soulshale 0.1.0-beta.38.

## 0.1.4

**Fixes item loss: Soulbound items were lost on death. Update every server that runs SoulEco.**

Fixed:

* Items with Soulbound were lost on every real death (mob, fall, lava and so on) on Soulshale
  beta.38; only `/kill` and `/damage` kept them. Items already lost cannot be restored.
* Rebounding and Adrenaline did not work when a shield blocked a real hit on beta.38.
* Telekinesis switched Infernal Touch (and drop multipliers) off when it came first on the item.
  The drops now go into the inventory after every other effect, whatever the order.
* A drop Telekinesis cannot hand over now drops normally.
* `/ecoitems` and its aliases showed their list of operator commands to every player.

Changed:

* `ecoitems.command.ecoitems` now defaults to operators. A group that was given single
  `ecoitems.command.*` permissions needs this one as well.
* `/talismans` without anything after it opens the talisman bag (new messages `help` and `no-bag`).

## 0.1.3

**Fixes item duplication. Update every server that runs SoulEco.**

Fixed:

* Item duplication with Shulker Harvest: it multiplied shulker shells in the drops of every mob, so
  shells from the chest of a donkey, mule or llama, or picked up by a piglin, came out several times.
* Item duplication with Foraging: it multiplied apples that dropped out of a broken chest or other
  container.
* `multiply_drops` and `autosmelt` now leave alone what a mob carried and what a block with a block
  entity drops, also with configurations written by older versions.
* Transmission could put a player through a thin floor or into a ceiling, also into protected areas.
  It now needs room for the whole body and a clear way there. `teleport` (Warp Drive, for one) only
  teleports where the player fits.
* NOTICE names the parts of the code that follow the originals closely and the head texture values
  in the default configuration.

Changed:

* The default `shulker_harvest.yml` works on shulkers only. Files already written are not changed;
  they are protected all the same.

## 0.1.2

Changed:

* The lightning of `strike_lightning` (used by Thor, for one) lights no fire, charges no creepers
  and no longer hurts the player whose effect it is. It deals 5 damage in that player's name within
  3 blocks of the strike. Like other area damage, it does not run the effects with which SoulEco
  answers damage taken.

Fixed:

* Protection plugins could not tell who caused the damage of `strike_lightning`, which 0.1.1 did
  not fix: the server names no one as the cause of damage by lightning.
* A leftover attribute bonus on a player stopped the new value from being set, with the warning
  `an attribute: invalid argument`.

## 0.1.1

First published release.

**Incompatible with 0.1.0:** many effects, triggers, conditions, filters and arguments have new
names, and so has the section of named chains in `config.yml`. `docs/effects.md` lists the names.
The console names everything it does not know, with file and place. Defaults already written are not
changed: delete the files you did not edit, or adjust them.

Fixed:

* Placed ores, logs and ancient debris could be multiplied after a piston moved them, or without
  the module `skills`. Placed kelp and vines could be multiplied by harvesting.
* Soulbound items were lost by leaving on the death screen.
* `repair_item` of skills did not repair the damaged item.
* A named chain that runs itself crashed the server.
* Area damage and lightning had no player as their cause, so protection plugins could not tell.
* Large radius mining broke all blocks in one tick; it now breaks at most 256 a tick.
* Recipe permissions could be passed by a double click in a furnace, and changed the default of
  permissions of other plugins.
* Placeholder answers of other plugins could shift command arguments or add tags to messages.
* Recipes stayed after the plugin was reloaded.
* Block click effects ran although another plugin had cancelled the click.

New: warnings for unknown variables, condition arguments, chain modes and settings.

## 0.1.0

First version, for Soulshale 0.1.0-beta.37 (Minecraft 26.4.1).

* Modules: enchants, talismans, skills, items and actions, each of which can be switched off.
* One event-driven effects engine for all of them, see `docs/effects.md`.
* Placeholders for soulshale-placeholders.
