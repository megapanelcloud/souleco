# Skills

Players gain experience by playing, reach levels in skills, and are rewarded with stats and
effects. A port of EcoSkills (GPL-3.0) with the same files, commands, permissions and placeholders.

Switch the module off with `skills: false` under `modules` in `plugins/souleco/config.yml`, if you
do not need it.

## Files

Everything is in `plugins/souleco/skills/`. The file name is the id. Files that begin with `_` are
examples and not loaded. After a change run `/souleco reload`; every problem is listed in the
console with its file and place, and only the broken part is left out.

| File | What |
|---|---|
| `config.yml` | Menus, messages on gain and level up, leaderboard, AFK, multipliers |
| `lang.yml` | Messages |
| `skills/*.yml` | Skills: how to gain experience, what levels cost and give |
| `stats/*.yml` | Stats (strength, health ...): effects with a level |
| `effects/*.yml` | Effects skills give as rewards: the same as stats, but not in the stats menu |
| `magic_types/*.yml` | Magic (mana): limit and regeneration |

Players are in `plugins/souleco/data/skills/<uuid>.yml`, one small file each. Edit one only while
its player is offline. They are saved on leaving, at a stop and every `save-every-minutes`. A file
that cannot be read is renamed to `<uuid>.broken-<time>` and reported, never overwritten.
`ranking.txt` in the same folder is the list for the leaderboard; it is made again if you delete it.

### A skill

| Setting | Meaning |
|---|---|
| `name`, `description` | Shown in menus and messages |
| `gui.icon`, `gui.lore`, `gui.position` | The icon in `/skills`. `gui.enabled: false` hides it |
| `hide-before-level-1` | Show an unknown skill until level 1 |
| `xp-requirements` | A list: experience for level 1, 2, ... Its length is the highest level |
| `xp-formula`, `max-level` | Instead of the list. `%level%` is the level the player has |
| `rewards` | `reward` (stat or effect), `levels` for each level, optional `start-level`, `end-level`, `every` |
| `reward-messages` | Lines for `%rewards%` from a level on |
| `level-up-effects` | Effects that run once for every level reached, also when several are reached at once |
| `xp-gain-methods` | `trigger`, `multiplier` (times the value of the trigger) or `value`, `filters`, `conditions`, `args` such as `chance` |
| `conditions` | Needed by all gain methods |

`player_placed: false` as a filter excludes blocks that players placed; they are remembered over
restarts. `from_spawner: false` excludes mobs of spawners. `chance` is in percent.

### Stats, effects and magic

A stat has `name`, `description`, `effects`, `conditions` and `gui`. `%level%` is its total level:

    (base + every add_stat) x every multiply_stat x every multiply_all_stats

The base comes from rewards and `/ecoskills give`. `placeholders` in a file define your own values
for its description.

A magic type has `limit`, `regen-rate` (per second) and `join-on-full`. **Any** effect of any module
can cost magic: add `mana_cost: 10` (`<id>_cost`) to its `args`. It does not run if the player has
too little.

## Commands

| Command | Permission | Default |
|---|---|---|
| `/skills`, `/skill` | `ecoskills.command.skills` | everyone |
| `/skills <skill>` | `ecoskills.command.skills` | everyone |
| `/skills top [skill] [page]`, `/ecoskills top ...` | `ecoskills.command.top` | everyone |
| `/stats`, `/stat`, `/attributes` | `ecoskills.command.stats` | everyone |
| `/skills toggleactionbar` | `ecoskills.command.toggleactionbar` | everyone |
| `/skills togglexpgainsound` | `ecoskills.command.togglexpgainsound` | everyone |
| `/ecoskills` | `ecoskills.command.ecoskills` | everyone |
| `/ecoskills give <player> <id> <amount> [notify]` | `ecoskills.command.give` | operators |
| `/ecoskills set <player> <id> <amount>` | `ecoskills.command.set` | operators |
| `/ecoskills reset <player\|all>` | `ecoskills.command.reset` | operators |
| `/ecoskills recount <player\|all>` | `ecoskills.command.recount` | operators |
| `/ecoskills reload` | `ecoskills.command.reload` | operators |

* The id is a skill, stat, effect or magic type. `give` adds experience to a skill and levels to the
  others. With `notify` `true` the player sees it as an ordinary gain.
* `set` gives a skill a level without its rewards; use `recount` afterwards. `recount` sets all stats
  and effects to what the skill levels give, so it also takes away what `give` and `set` added.
* All of them work for players who are offline, except for magic.
* `reload` only points to `/souleco reload`, which reads all modules again.
* `toggleactionbar` hides the permanent action bar and the messages about gained XP. The permanent
  one also waits a few seconds after another plugin or command wrote into the action bar.

More permissions: `ecoskills.xpmultiplier.50percent`, `.double`, `.triple`, `.quadruple` and the
numbers of `skills.xp-multiplier-permissions` (all off by default, for operators too; the best one
counts, a change is noticed within 10 seconds) and `ecoskills.enable-persistent-action-bar`.

## Placeholders

Levels are 0 for players who are not online.

| Placeholder | Answer |
|---|---|
| `%ecoskills_<id>%` | Level of a skill, stat or effect; amount of a magic type |
| `%ecoskills_<id>_numeral%`, `_name%` | Roman number, name |
| `%ecoskills_<id>_description%` | Description (not for magic) |
| `%ecoskills_<skill>_current_xp%`, `_required_xp%`, `_percentage_progress%` | Progress to the next level |
| `%ecoskills_<stat>_base%`, `_bonus%` | Level without items and effects; what those add (`+5`, or nothing) |
| `%ecoskills_<magic>_limit%` | The most a player can have |
| `%ecoskills_total_skill_level%`, `%ecoskills_average_skill_level%` | All skills |
| `%ecoskills_leaderboard_rank%`, `_rank_display%` | Place by total level: `3`, `#3` |
| `%ecoskills_<skill>_leaderboard_rank%`, `_rank_display%` | Place in a skill |
| `%ecoskills_top_<n>_name%`, `_level%` | Player at a place by total level |
| `%ecoskills_top_<skill>_<n>_name%`, `_level%` | Player at a place in a skill |
| `%ecoskills_leaderboard_tracked%` | How many players the ranking has |

Rankings are up to `leaderboard.refresh-seconds` old. After a start the first request gets an empty
one and has the new one made.

## For other modules

Effects: `add_stat`, `multiply_stat`, `multiply_all_stats`, `add_stat_temporarily`,
`multiply_stat_temporarily` (`duration` in ticks), `skill_xp_multiplier` (`skills` optional),
`give_skill_xp` (exactly the amount, silently), `give_skill_xp_naturally` (as if played for: with
multipliers and messages), `make_skill_crit`, `give_magic`, `multiply_magic`,
`magic_regen_multiplier`.

Conditions: `has_skill_level`, `stat_above` and `above_magic` (at least), `stat_below` (less than),
`stat_equals`, `below_magic` (at most).

Triggers: `gain_skill_xp` (the value is the experience) and `level_up_skill` (the level), with the
filter `skill`.

## Switching from EcoSkills

1. Start the server once with SoulEco, then stop it.
2. Copy your `skills`, `stats`, `effects` and `magic_types` folders over the new ones, and your
   changes of `config.yml` and `lang.yml` into the new files. These two have new settings, so do not
   replace them as a whole.
3. Start and read the console. It names every effect, trigger, filter or item that is not known here.
4. **Progress of players is not taken over.** EcoSkills keeps it in the storage of eco. Enter levels
   with `/ecoskills set <player> <skill> <level>` and then run `/ecoskills recount <player>`.

Things to look at in your own files:

* Block filters need the names of blocks, not of items: `sweet_berry_bush`, not `sweet_berries`.
* `move` runs once for every whole block walked, not for every movement packet. Raise `chance` and
  lower `multiplier` to get gains as often as before; the default of Exploration does that.
* `potion_effect` is for the player. Use `apply-to-player: false` for the victim.

## Differences from EcoSkills

Missing:

* Damage indicators, health scaling (`scale-health`) and the `priority` of the action bar.
* Storage in a database and synchronisation between servers.
* Importing the progress of players from EcoSkills.
* Filters for critical hits and magic types, and a trigger for regenerating magic.

Different:

* The persistent action bar is off by default, because it needs a timer for every player.
* Bountiful Harvest and Golden Yield count kelp and vines only when they grew: these plants have no
  last stage.
* Magic is not saved. Players join with all or nothing of it (`join-on-full`).
* `add_stat_temporarily` and `multiply_stat_temporarily` start again when they run again. They do not
  add up.
* If a player reaches more than five levels at once, only the last one is announced. Rewards and
  `level-up-effects` are given for all.
* Offline players who reach levels with `/ecoskills give` get the rewards but no `level-up-effects`.
* The second hit of `damage_twice` (Ferocity) does not run other effects of SoulEco. The server notes
  this once in the log ("called again while in a call"); nothing is wrong then.
* A ranking keeps the first `leaderboard.size` players (500). Others have no place.
* A player is AFK after `skills.afk-after-seconds` without any input.
* The toggles for the action bar and sound are for everyone, not only for operators.
* Dazzle and Dynamic Mining last longer with each level. The original formula had a typing error and
  jumped up and down. Magnetic Rod describes what it does here: fish bite sooner.
