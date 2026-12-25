# Effects, triggers, filters and conditions

Enchantments, talismans, items, stats, skills and actions all describe what they do in the same
way: a list of `effects` and a list of `conditions`.

```yaml
effects:
  - id: damage_multiplier          # what happens
    args:
      multiplier: "1 + 0.1 * %level%"
      chance: 25                   # in percent
    triggers:                      # when
      - melee_attack
    filters:                       # only if
      entities:
        - zombie
conditions:                        # all of them must hold for the effects to work
  - id: is_sneaking
```

There are two kinds of effects:

* **Triggered** effects run when something happens. They need at least one trigger.
* **Permanent** effects (attributes, multipliers) work as long as their owner is active, for
  example while the item is held. They take `conditions`, but no triggers, chance or cooldown.

Problems in a file are listed in the console with the file and the place. A wrong effect is left
out; everything else goes on working.

## Settings every triggered effect has

| In `args` | Default | What |
|---|---|---|
| `chance` | `100` | Percent of the times it runs |
| `cooldown` | `0` | Seconds until it can run again, per player |
| `send_cooldown_message` | `true` | Tell the player when it is still on cooldown |
| `delay` | `0` | Ticks to wait before it runs |
| `every` | `1` | Run only every n-th time |
| `require` | | An expression; the effect runs if it is not 0, e.g. `"%player_health% < 6"` |
| `<magic>_cost` | | Magic of the skills module it takes each time, e.g. `mana_cost: 10`. Without enough it does not run |

Next to `args`: `triggers`, `filters`, `conditions`, `mutators`.

A delayed effect runs after the event, so it can no longer change its damage, drops or outcome.
Inside a chain the delay counts from the start of the chain; `cooldown` and `every` work only on
the chain itself.

### Chains

An entry with `effects` instead of an `id` runs them together, with one chance and one cooldown:

```yaml
- triggers: [melee_attack]
  args:
    chance: 10
    chain-mode: normal        # or random: one of them
  effects:
    - id: burn_victim
      args: { ticks: 60 }
    - id: play_sound
      args: { sound: item.firecharge.use }
```

Chains used in several places can be named in `config.yml` under `named_chains` and run with
`run_chain`.

## Numbers

Every number can be an expression. It is compiled once when the file is loaded.

* Operators: `+ - * / % ^`, comparisons `< <= > >= == !=` (`=` is `==`), `&&`, `||`, parentheses. True is 1.
* Functions: `min`, `max`, `ceil`, `floor`, `round`, `abs`, `sqrt`, `pow`, `random(a, b)`.

| Variable | What |
|---|---|
| `%level%` | Level of the enchantment, talisman, stat or item |
| `%v%`, `%value%` | The number of the trigger, see below |
| `%victim_health%`, `%victim_max_health%`, `%victim_level%` | Of the victim (level: players only) |
| `%player_health%`, `%player_max_health%`, `%player_xp_level%`, `%player_food%` | Of the player |
| `%distance%` | Blocks between player and victim |

Any other placeholder works too, SoulEco's own (`%ecoskills_strength%`) and those of other
plugins. What is not a number counts as 0. SoulEco's own are the faster ones.

Texts may use `%player%`, `%victim%`, `%level%`, `%value%`, `%v%` and all placeholders of other
plugins. In commands `%victim%` is the name of a player or the type of a mob, never the name on a
name tag, because every player can choose that.

Answers of other plugins' placeholders are cleaned first, because a player can often choose
them. A command only takes an answer that is a single word, otherwise it is not run. A message
keeps colour codes and loses `<` and `>`.

## Triggers

| Trigger | When | Value |
|---|---|---|
| `melee_attack` | The player hits an entity by hand | Damage * |
| `bow_attack` | The player's arrow hits an entity | Damage * |
| `trident_attack` | The player's thrown trident hits an entity. What was active at the throw counts | Damage * |
| `headshot` | The player's arrow hits an entity in the head | Damage * |
| `projectile_hit` | The player's projectile hits a block or an entity | 1 |
| `shoot_bow` | The player shoots a bow or crossbow | Force |
| `kill` | The player kills an entity | Its maximum health |
| `take_damage` | The player takes damage of any kind | Damage * |
| `take_entity_damage` | The player takes damage from an entity | Damage * |
| `shield_block` | The player blocks a hit with a shield | Damage blocked |
| `regain_health` | The player regains health | Health * |
| `death`, `after_respawn`, `enter_server`, `enter_world` | As named | 1 |
| `mine_block` (`break_block`) | The player breaks a block | 1 |
| `mine_block_cascade` | Plants above a mined one break along (cane, bamboo, cactus, ...) | How many |
| `build_block` | The player places a block | 1 |
| `block_item_drop` | A block the player broke drops items | How many |
| `entity_item_drop` | An entity the player killed drops items | How many |
| `click_block`, `interact_entity` | Right click on a block or an entity | 1 |
| `alt_click` | Any right click, also one another plugin cancelled | 1 |
| `catch_fish` | The player catches something | Experience |
| `catch_entity` | The player pulls an entity with a rod | 1 |
| `damage_item` | An item loses durability | How much * |
| `break_item` | An item breaks | 1 |
| `consume` | The player eats or drinks | 1 |
| `potion_effect` | The player is about to get a status effect * | Level |
| `move` | The player moves | Distance in blocks |
| `jump_up` | The player jumps | 1 |
| `sneak_change`, `sprint_change` | The player starts or stops | 1 for start, 0 for stop |
| `brew_ingredient` | A stand the player started finishes brewing | How many potions |
| `enchant_item` | The player enchants at the table | The level the chosen offer asks for |
| `enchant_special` | The table gives the player a `special` enchantment | 1 |
| `receive_xp` | The player gains experience | How much * |
| `reach_xp_level` | The player's experience level rises | New level |
| `take_crafted`, `take_smelted` | The player takes something crafted or smelted | How many |
| `complete_trade`, `use_shears`, `tame_mob`, `breed_animals` | As named | 1 |
| `collect_item`, `toss_item` | As named | How many |
| `switch_hands` | The player swaps the items of both hands | 1 |
| `gain_skill_xp` | A skill gains experience | How much |
| `level_up_skill` | A skill levels up | New level |
| `static_<ticks>` | Every so many ticks, e.g. `static_20` | 1 |

\* `cancel_event`, `replace_value` and `multiply_value` can change it.

`move` and `static_<ticks>` run often. Give them a cooldown, a filter or a long period where
possible.

What an effect does itself (damage, healing, potion effects, experience) starts no further effects, so
two effects can never set each other off without end. Two things still count: a `kill` by such damage,
and blocks taken along by `mine_vein`, `mine_radius` and `drill`, though those take no more blocks
along. The server may note this once per start as "Plugin souleco was called again while in a call";
that is no fault.

## Filters

Filters look at what the trigger is about. `not_` in front turns any of them around:
`not_entities`.

| Filter | Value |
|---|---|
| `entities` | Entity types, or `monsters`, `animals` |
| `blocks` | Blocks, or a tag: `#logs` |
| `items` | Item strings, see [Items in texts](#items-in-texts) |
| `damage_cause` (`damage_type`) | Damage types of the game (`minecraft:lava`) or Bukkit's names (`FALL`) |
| `potion_effect` | Status effects |
| `is_boss` | `true` or `false` |
| `on_max_health` | Whether the victim has full health |
| `from_spawner` | Whether the victim came from a spawner |
| `player_placed` | Whether a player placed the block. Name the `blocks` it is about in the same filter, else every placed block is remembered |
| `fully_grown` | Whether the crop is ripe |
| `item_durability_over`, `item_durability_below` | Durability left |
| `above_value`, `below_value` | A limit for the value of the trigger |
| `victim_has_effect` | Status effects the victim has |
| `skill` | Skills, for `gain_skill_xp` and `level_up_skill` |

## Conditions

```yaml
conditions:
  - id: in_world
    args:
      world: world_nether
  - id: is_sprinting
    args:
      inverse: true       # or write the id as not_is_sprinting
```

A condition or filter with a mistake in it is reported and never holds, so an effect does not run for
players or blocks it is not meant for. The same goes for conditions of a module that is switched off.

| Condition | Arguments |
|---|---|
| `is_sneaking`, `is_sprinting`, `is_on_elytra`, `is_in_swim_pose`, `is_in_flight`, `is_dropping` | |
| `is_burning`, `in_air`, `in_water` | |
| `is_storm`, `is_thundering`, `is_day`, `is_nighttime` | |
| `in_world` | `world` or `worlds` |
| `in_biome` | `biomes` |
| `inside_block`, `on_block` | `blocks` |
| `above_health`, `health_under` | `health` |
| `health_percent_over`, `below_health_percent` | `percent` |
| `food_level_over`, `food_level_under` | `hunger` |
| `xp_level_over`, `xp_level_under` | `level` |
| `height_over`, `height_under` | `y` |
| `holds_permission` | `permission` |
| `carries_item` | `item` |
| `has_talisman` | `talisman`: its id. It must work now, after limits and levels |
| `has_ecoitem` | `item`: the id of a custom item in a hand or worn |
| `provider_in_slot` | `slots`: where the item with the effect must be |
| `placeholder_is` | `placeholder`, `value` |
| `expression` | `expression`: holds if it is not 0 |

## Mutators

They change whom or what place an effect is about.

| Mutator | What |
|---|---|
| `victim_as_player` | The effect works on the victim as if they were the player (players only) |
| `target_self` | The player counts as the victim |
| `switch_roles` | Both of the above |
| `location_to_victim`, `happens_at_player`, `happens_at_block`, `happens_at_projectile` | Where it happens |

## Triggered effects

### Damage and combat

| Effect | Arguments | What |
|---|---|---|
| `damage_multiplier` | `multiplier` | Multiplies the damage of the event |
| `add_damage` | `damage` | Adds to the damage of the event |
| `crit_multiplier` | `multiplier` | Multiplies it on a critical hit |
| `damage_victim` | `damage`, `use_source` = true | Hurts the victim again, as an attack of the player or, with `use_source: false`, as magic. The player is named as the cause either way |
| `damage_twice` | | Repeats the hit |
| `bleed` | `damage`, `amount`, `interval` = 20 | Hurts the victim several times |
| `damage_nearby_entities` | `damage`, `radius`, `damage_as_player` = true, `damage_self` = false | As attacks of the player or as magic; the player is named as the cause either way |
| `damage_armor` | `damage` | Wears the armor of the victim |
| `clear_invulnerability` | | The victim can be hit again at once |
| `burn_victim` | `ticks` | Sets the victim on fire |
| `set_freeze_ticks` | `ticks` | Freezes the victim |
| `strip_ai` | `duration` | The victim can neither move nor fight for so many ticks |
| `strike_lightning` | `amount` = 1 | Lightning that hurts everyone near it but the player, in the player's name; lights no fire and charges no creepers |
| `smite` | `damage`, `silent` = false | Lightning that only hurts the victim |
| `create_explosion` | `power`, `amount` = 1, `start_fires` = false, `destroy_blocks` = true | |
| `pull_to_location` | `velocity` | Pulls the player to the place, or, if there is none, the victim to the player |
| `drag_to_player` | `velocity` | Pulls the victim to the player |
| `extra_arrows` | `amount`, `scatter` = 10 (degrees) | More arrows for one shot, for `shoot_bow`. They cannot be picked up |

### Player

| Effect | Arguments |
|---|---|
| `give_health`, `restore_food`, `restore_saturation`, `give_xp`, `restore_air` | `amount` |
| `give_money`, `charge_money` | `amount`; needs an economy plugin |
| `hand_out_item` | `item`: an item string |
| `potion_effect` | `effect`, `level` = 1, `duration` (ticks), `apply_to_player` = true (false: the victim) |
| `end_potion_effect` | `effect`, `apply_to_player` = true |
| `put_out_fire` | |
| `repair_item` | `damage`: durability the item gets back |
| `item_cooldown` | `ticks`: the item cannot be used, as after an ender pearl |
| `shuffle_hotbar` | Mixes the hotbar of the victim |
| `teleport` | To the place of the trigger, if the player fits there |
| `transmission` | `distance`: teleports towards where the player looks, at most that far, to a place where the whole body fits and nothing solid is in the way |
| `launch` | `velocity`: throws the player where they look |
| `set_motion` | `x`, `y`, `z` |
| `send_message`, `send_action_bar`, `announce` | `message` |
| `show_title` | `title`, `subtitle`, `fade_in` = 10, `stay` = 70, `fade_out` = 20 |
| `run_command` | `command`, run by the console |
| `command_as_player` | `command`, run by the player |

### Blocks and drops

| Effect | Arguments | What |
|---|---|---|
| `break_block` | | Breaks the block of the trigger |
| `mine_vein` | `limit` | Blocks of the same kind that touch each other |
| `mine_radius` | `radius` (5 at most) | Blocks around the mined one, at most 256 a tick; it stops if the player changes the tool or the world |
| `drill` | `amount` | Blocks behind the mined one |
| `replant_crops` | `consume_seeds` = false, `only_fully_grown` = true | Seeds are taken from the drops first, then from the inventory |
| `telekinesis` | | The drops move to the player, who picks them up; experience is given directly |
| `autosmelt` | `drop_xp` = true | Drops come out smelted |
| `multiply_drops` | `multiplier` = 2 or `fortune`, `on_items` | |
| `drop_random_item` | `items` | One of the items, all equally likely |

`autosmelt` and `multiply_drops` only work on loot. What a mob carried (equipment, picked-up items,
inventories, the chests of donkeys, mules and llamas), what an enderman holds and everything a block
with a block entity drops (chests, furnaces, shulker boxes and the like) stays as it is, whatever
the configuration says. Filters on the drops of a trigger see the loot only.

`autosmelt`, `multiply_drops`, `drop_random_item` and `telekinesis` work on the items in the world,
right after the block broke or the mob died, so that they also work with drops another plugin
changed:

* An item another plugin took, removed or kept from appearing stays gone.
* Telekinesis lays the items at the player's feet, where for two seconds nobody else can pick them
  up. What does not fit into the inventory stays where the block was or the mob died. What another
  plugin forbids to pick up stays at the player's feet, free for everybody after the two seconds.
* Hoppers and mobs that pick up items do not ask whose an item is: a hopper under the player's feet
  can take it first.
* A server stop or plugin reload between a block breaking and the next tick delivers at once,
  telekinesis straight into the inventory.
* Soulshale (up to beta.39) shows a plugin only the drops as they were before another plugin
  changed them. Filters and the value `%v%` of the two drop triggers count those.
* Items another plugin *adds* to the drops of a block are not moved by telekinesis; they lie where
  the block was. Added drops of mobs are moved.
* Mobs that die on exactly the same spot in the same moment get neither `autosmelt` nor
  `multiply_drops`, because what they carried cannot be told from their loot.
* Custom loot of the items module is never smelted or multiplied.

`mine_vein`, `mine_radius` and `drill` also take `check_hardness` = true (nothing harder than the
mined block), `disable_on_sneak` = false and `blacklisted_blocks`. The blocks break as if the player
had mined them, so protection plugins are asked and the tool wears.

### Looks

| Effect | Arguments |
|---|---|
| `play_sound` | `sound`, `volume` = 1, `pitch` = 1 |
| `show_particles` | `particle`, `amount` = 10, `scatter` = 0.3 |
| `spawn_potion_cloud` | `effect`, `level` = 1, `duration` (ticks), `radius` = 3 |
| `particle_animation` | `particle`, `animation` (`flat_ring`, `ground_spiral`, `coil`, `double_coil`, `rise`), `particle_amount` = 5, `tick_multiplier` = 1, `entity` (`player`, `victim`), `use_eye_location`, `particle_args` with `radius`, `duration`, `height` |
| `glow_nearby_blocks` | `radius`, `duration` (ticks), `colors`: block to colour name; only the player sees it |

### Control

| Effect | Arguments | What |
|---|---|---|
| `cancel_event` | | The event does not happen |
| `replace_value` | `value` | Sets the number of the event |
| `multiply_value` | `multiplier` | Multiplies it |
| `run_chain` | `chain` | Runs a named chain of `config.yml`. A chain that runs itself is left out; chains nest at most 16 deep |
| `add_holder` | `duration` (ticks), `effects`, `conditions` | Gives the player other effects for a while, also permanent ones |

## Permanent effects

| Effect | Argument | What |
|---|---|---|
| `movement_speed_multiplier`, `attack_speed_multiplier`, `dig_speed_multiplier`, `jump_height_multiplier`, `gravity_pull_multiplier`, `melee_knockback_multiplier` | `multiplier` | Attributes of the player |
| `bonus_health` | `health` | |
| `bonus_armor` | `armor` | |
| `bonus_luck` | `luck` | |
| `knockback_resistance` | `resistance` | 0 to 1 |
| `build_reach`, `attack_reach`, `step_height` | `blocks` | |
| `attribute` | `attribute`, `value`, `operation` = `add` or `multiply` | Any other attribute |
| `hunger_multiplier` | `multiplier` | Hunger lost |
| `food_multiplier` | `multiplier` | Hunger restored by eating |
| `regen_multiplier` | `multiplier` | Health regained |
| `xp_multiplier` | `multiplier` | Experience gained |
| `potion_duration_multiplier` | `multiplier` | Duration of status effects |
| `durability_multiplier` | `multiplier` | Durability lost; 0.5 makes items last twice as long |
| `brew_time_multiplier` | `multiplier` | Time a stand the player started needs. Conditions that look at the player do not hold here |
| `reel_speed_multiplier` | `multiplier` | Fish bite sooner |
| `rapid_bows` | `percent_faster` | Bows need less drawing |
| `elytra_boost_save_chance` | `chance` | Fireworks are not used up |
| `dont_consume_xp_chance`, `dont_consume_lapis_chance` | `chance` | At the enchanting table |
| `feather_step` | | Farmland is not trampled |
| `keep_item` | | The item stays after death |
| `add_permanent_holder_in_radius` | `radius`, `effects`, `conditions` | Effects for every player around |

## Of the skills module

Without the module these do not exist and are left out.

| Permanent effect | Arguments | What |
|---|---|---|
| `add_stat` | `stat`, `amount` | Raises a stat |
| `multiply_stat` | `stat`, `multiplier` | |
| `multiply_all_stats` | `multiplier` | |
| `skill_xp_multiplier` | `multiplier`, `skills` (all if missing) | Skill experience gained by playing |
| `magic_regen_multiplier` | `multiplier`, `types` (all if missing) | |

| Triggered effect | Arguments | What |
|---|---|---|
| `add_stat_temporarily`, `multiply_stat_temporarily` | `stat`, `amount` or `multiplier`, `duration` (ticks) | |
| `give_skill_xp` | `skill`, `amount` | Exactly this much, without a message |
| `give_skill_xp_naturally` | `skill`, `amount` | As if played for: with multipliers and messages |
| `make_skill_crit` | `chance`, `multiplier` | |
| `give_magic`, `multiply_magic` | `type`, `amount` or `multiplier` | |

| Condition | Arguments |
|---|---|
| `has_skill_level` | `skill`, `level` |
| `stat_above`, `stat_below`, `stat_equals` | `stat`, `level` |
| `above_magic`, `below_magic` | `type`, `amount` |

## Items in texts

Items are written in one line, everywhere: filters, recipes, icons, commands.

```
iron_sword
iron_sword 1 sharpness:5 unbreaking:3 name:"&cRed blade"
player_head texture:<value>
ecoitems:mithril_sword
talismans:strength_1
netherite_ingot ? diamond        # the first one that exists
```

When testing an item, `iron_sword` means the plain item, `*iron_sword` any item of that material,
custom ones included, and `#swords` a tag of the game.
