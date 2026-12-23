# Coming from the Paper plugins

SoulEco reads the same kind of files as EcoEnchants, Talismans, EcoSkills, EcoItems and Actions.
What is stored in worlds and databases is not read, except where the table says so.

| From | To |
|---|---|
| `plugins/EcoEnchants/enchants/` | `plugins/souleco/enchants/enchants/` |
| `plugins/Talismans/talismans/` | `plugins/souleco/talismans/talismans/` |
| `plugins/EcoSkills/{skills,stats,effects,magic_types}/` | `plugins/souleco/skills/...` |
| `plugins/EcoItems/{items,rarities}/` | `plugins/souleco/items/...` |
| `plugins/Actions/actions/` | `plugins/souleco/actions/actions/` |

1. Start the server once with SoulEco, so that the default files appear.
2. Copy your own definitions over them. Do not copy `config.yml` and `lang.yml` of the plugins:
   carry over the settings you changed by hand.
3. Restart and read the console. Every effect, trigger, filter, condition, argument or variable
   SoulEco does not know is listed with file and place. [Effects](effects.md) shows what there is.

SoulEco has its own names for many effects, triggers, conditions and arguments. Configurations
written for libreforge do not run without changes: replace the listed names with those of
[Effects](effects.md).

What works differently is listed in the "Differences" section of each module.
