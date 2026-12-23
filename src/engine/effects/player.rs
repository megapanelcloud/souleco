//! Effects on the player: health, experience, money, items, movement, messages.

use soulshale_plugin::prelude::*;
use soulshale_plugin::services::Economy;
use soulshale_plugin::{Sender, abi};

use crate::core::lookup::{ItemSpec, effect_id};
use crate::core::{inv, text, util};
use crate::engine::Engine;
use crate::engine::compile::Args;
use crate::engine::effects::{after_event, count, number, run, target_player, ticks};
use crate::engine::trigger::{Slot, Trigger};

/// Experience points from one level to the next, as the game counts them.
fn points_for_level(level: i64) -> i64 {
    match level {
        ..=14 => 2 * level.max(0) + 7,
        15..=29 => 5 * level - 38,
        _ => 9 * level - 158,
    }
}

/// The level and progress after gaining points.
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation, reason = "small numbers")]
fn add_points(level: i64, progress: f64, points: i64) -> (i64, f64) {
    let mut level = level.max(0);
    let mut have = (progress.clamp(0.0, 1.0) * points_for_level(level) as f64).round() as i64;
    have += points;
    while have < 0 && level > 0 {
        level -= 1;
        have += points_for_level(level);
    }
    have = have.max(0);
    while have >= points_for_level(level) && level < 1_000_000 {
        have -= points_for_level(level);
        level += 1;
    }
    (level, have as f64 / points_for_level(level) as f64)
}

/// Gives experience points.
pub fn give_xp(ctx: &Ctx<'_>, player: Uuid, points: i64) -> Result<()> {
    let p = ctx.player(player);
    let before = p.xp_level()?;
    let (level, progress) = add_points(before, p.xp_progress()?, points.clamp(-1_000_000, 1_000_000));
    if level != before {
        p.set_xp_level(level)?;
    }
    p.set_xp_progress(progress)
}

/// Where a filled text goes. Anyone can name a mob with a name tag, so its name must not bring
/// commands, tags or placeholders along.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Goes {
    /// Shown to players.
    Chat,
    /// Run as a command.
    Command,
}

/// The name of the victim: of a player their name, of another entity the one it was given (only
/// shown, never run) or its type.
fn victim_name(t: &Trigger<'_>, goes: Goes) -> String {
    let Some(victim) = t.data.victim else {
        return String::new();
    };
    if t.data.victim_kind == Some(t.engine.keys.player) {
        return Player::new(victim).name().unwrap_or_default();
    }
    if goes == Goes::Chat {
        let name = t.ctx.entity(victim).name().map(|n| text::literal(&n)).unwrap_or_default();
        if !name.is_empty() {
            return name;
        }
    }
    let kind = t.data.victim_kind.and_then(|k| k.name().ok()).unwrap_or_default();
    kind.trim_start_matches("minecraft:").replace('_', " ")
}

/// Fills the placeholders of a text an effect shows or runs. `None` when another plugin answers
/// with something that must not be part of a command.
fn fill(t: &Trigger<'_>, template: &str, goes: Goes) -> Option<String> {
    if !template.contains('%') {
        return Some(template.to_owned());
    }
    let name = Player::new(t.data.player).name().unwrap_or_default();
    let victim = if template.contains("%victim%") { victim_name(t, goes) } else { String::new() };
    let filled = text::fill_with(
        template,
        &[
            ("player", &name),
            ("victim", &victim),
            ("level", &util::nice(t.level)),
            ("value", &util::nice(t.data.value)),
            ("v", &util::nice(t.data.value)),
        ],
    );
    let clean = match goes {
        Goes::Chat => text::no_tags,
        Goes::Command => text::one_word,
    };
    text::external_cleaned(Some(t.data.player), &filled, clean)
}

/// An effect that shows a text.
fn message(engine: &Engine, id: &'static str, show: fn(Player, soulshale_plugin::Text) -> Result<()>) {
    engine.register_effect(id, move |args| {
        let template = args.need_text("message")?;
        run(move |t| {
            show(
                Player::new(t.data.player),
                text::colored(&fill(t, &template, Goes::Chat).unwrap_or_default()),
            )?;
            Ok(true)
        })
    });
}

fn status_effect(args: &mut Args<'_, '_>) -> Option<Key> {
    let name = args.need_text("effect")?;
    match Key::of(&effect_id(&name)) {
        Ok(key) => Some(key),
        Err(e) => {
            args.note(format_args!("`{name}`: {e}"));
            None
        }
    }
}

/// The slot whose item an effect on "the item" means.
fn item_slot(t: &Trigger<'_>) -> Slot {
    if t.slot == Slot::None { Slot::MainHand } else { t.slot }
}

/// Registers this group.
pub fn register(engine: &Engine) {
    amounts(engine);
    states(engine);
    movement(engine);
    messages(engine);
}

/// Health, food, experience, air and money.
fn amounts(engine: &Engine) {
    number(engine, "give_health", "amount", |t, v| {
        let p = t.player();
        let (health, max) = (p.health()?, p.max_health()?);
        if health <= 0.0 || (v > 0.0 && health >= max) {
            return Ok(false);
        }
        p.set_health((health + v).clamp(0.0, max))?;
        Ok(true)
    });
    number(engine, "restore_food", "amount", |t, v| {
        let p = t.player();
        p.set_food((p.food()? + util::round_random(v)).clamp(0, 20))?;
        Ok(true)
    });
    number(engine, "restore_saturation", "amount", |t, v| {
        let p = t.player();
        #[allow(clippy::cast_precision_loss, reason = "0 to 20")]
        let max = p.food()? as f64;
        p.set_saturation((p.saturation()? + v).clamp(0.0, max))?;
        Ok(true)
    });
    number(engine, "give_xp", "amount", |t, v| {
        give_xp(t.ctx, t.data.player, util::round_random(v))?;
        Ok(true)
    });
    number(engine, "restore_air", "amount", |t, v| {
        let p = t.player();
        p.set_air((p.air()? + i64::from(ticks(v))).clamp(0, 300))?;
        Ok(true)
    });
    number(engine, "give_money", "amount", |t, v| {
        if v <= 0.0 || !Economy::available() {
            return Ok(false);
        }
        Ok(Economy::deposit(t.data.player, "", v)?.is_done())
    });
    number(engine, "charge_money", "amount", |t, v| {
        if v <= 0.0 || !Economy::available() {
            return Ok(false);
        }
        Ok(Economy::withdraw(t.data.player, "", v)?.is_done())
    });
    engine.register_effect("put_out_fire", |_| {
        run(|t| {
            t.player().set_fire_ticks(0)?;
            Ok(true)
        })
    });
}

/// Status effects, the hotbar and teleporting.
fn states(engine: &Engine) {
    engine.register_effect("potion_effect", |args| {
        let effect = status_effect(args)?;
        let (level, duration) = (args.num("level", 1.0), args.need_num("duration")?);
        let to_player = target_player(args, true);
        run(move |t| {
            let target = if to_player { Some(t.data.player) } else { t.data.victim };
            let Some(target) = target else {
                return Ok(false);
            };
            let amplifier = ticks(level.eval(t)).clamp(1, 256) - 1;
            t.ctx.entity(target).add_effect(effect, ticks(duration.eval(t)), amplifier, 0)?;
            Ok(true)
        })
    });
    engine.register_effect("end_potion_effect", |args| {
        let effect = status_effect(args)?;
        let to_player = target_player(args, true);
        run(move |t| {
            let target = if to_player { Some(t.data.player) } else { t.data.victim };
            let Some(target) = target else {
                return Ok(false);
            };
            t.ctx.entity(target).remove_effect(effect)?;
            Ok(true)
        })
    });
    // Mixes the hotbar of the player that was hit.
    engine.register_effect("shuffle_hotbar", |_| {
        run(|t| {
            let Some(victim) = t.data.victim.filter(|v| t.engine.player(*v).is_some()) else {
                return Ok(false);
            };
            after_event(t, victim, 0, move |_, ctx| {
                let mut stacks = inv::all(ctx, victim, 9)?;
                for i in (1..stacks.len()).rev() {
                    stacks.swap(i, util::random_index(i + 1));
                }
                for (slot, stack) in (0..).map(Slot::Inventory).zip(&stacks) {
                    inv::set(ctx, victim, slot, stack)?;
                }
                Ok(())
            })
        })
    });
    engine.register_effect("teleport", |_| {
        run(|t| {
            let to = t.location()?;
            teleport(t, to)
        })
    });
}

/// Moving the player and giving items.
fn movement(engine: &Engine) {
    // Teleports forward, but never into a block.
    number(engine, "transmission", "distance", |t, distance| {
        let distance = distance.clamp(0.0, 128.0);
        let at = t.player().location()?;
        let look = util::direction(at.yaw, at.pitch);
        let eye = Vec3 { y: at.pos.y + 1.5, ..at.pos };
        let end = |d: f64| Vec3 { x: eye.x + look.x * d, y: eye.y + look.y * d, z: eye.z + look.z * d };
        let hit = t.ctx.world(at.world).raytrace(
            eye,
            end(distance),
            abi::worlds::raytrace_flag::BLOCKS,
            t.data.player,
        )?;
        let free = if hit.kind == abi::worlds::ray_hit::MISS {
            distance
        } else {
            util::distance(eye, hit.pos) - 0.6
        };
        if free < 1.0 {
            return Ok(false);
        }
        let to = end(free);
        teleport(t, Vec3 { y: to.y - 1.5, ..to })
    });
    engine.register_effect("set_motion", |args| {
        let (x, y, z) = (args.num("x", 0.0), args.num("y", 0.0), args.num("z", 0.0));
        run(move |t| {
            let v = Vec3 { x: x.eval(t), y: y.eval(t), z: z.eval(t) };
            t.ctx.entity(t.data.player).set_velocity(v)?;
            Ok(true)
        })
    });
    // Throws the player where they look.
    number(engine, "launch", "velocity", |t, v| {
        let at = t.player().location()?;
        let look = util::direction(at.yaw, at.pitch);
        let v = v.clamp(-10.0, 10.0);
        t.ctx.entity(t.data.player).set_velocity(Vec3 { x: look.x * v, y: look.y * v, z: look.z * v })?;
        Ok(true)
    });
    engine.register_effect("hand_out_item", |args| {
        let text = args.need_text("item")?;
        let spec = match ItemSpec::parse(&text) {
            Ok(spec) => spec,
            Err(e) => {
                args.note(e);
                return None;
            }
        };
        run(move |t| {
            let Some(stack) = spec.build(&t.engine.items) else {
                return Ok(false);
            };
            t.player().give(&stack)?;
            Ok(true)
        })
    });
}

/// Messages, titles, commands and cooldowns.
fn messages(engine: &Engine) {
    message(engine, "send_message", |p, text| p.send(text));
    message(engine, "send_action_bar", |p, text| p.action_bar(text));
    message(engine, "announce", |_, text| {
        for p in Player::online()? {
            p.send(text.clone())?;
        }
        Ok(())
    });
    engine.register_effect("show_title", |args| {
        let (title, subtitle) = (args.text("title", ""), args.text("subtitle", ""));
        let times = [args.num("fade_in", 10.0), args.num("stay", 70.0), args.num("fade_out", 20.0)];
        run(move |t| {
            let [fade_in, stay, fade_out] = times.each_ref().map(|n| ticks(n.eval(t)));
            Player::new(t.data.player).title(
                &text::colored(&fill(t, &title, Goes::Chat).unwrap_or_default()),
                &text::colored(&fill(t, &subtitle, Goes::Chat).unwrap_or_default()),
                fade_in,
                stay,
                fade_out,
            )?;
            Ok(true)
        })
    });
    for (id, console) in [("run_command", true), ("command_as_player", false)] {
        engine.register_effect(id, move |args| {
            let command = args.need_text("command")?;
            run(move |t| {
                let Some(line) = fill(t, &command, Goes::Command) else {
                    soulshale_plugin::warn!("`{command}` was not run: a placeholder is not one word");
                    return Ok(false);
                };
                let line = line.trim_start_matches('/').to_owned();
                let (player, world) = (t.data.player, t.data.world);
                after_event(t, player, 0, move |_, ctx| {
                    let sender = if console { Sender::Console } else { Sender::Player(player) };
                    ctx.world(world).run_command(sender, &line).map(|_| ())
                })
            })
        });
    }
    // Makes the held item unusable for a while, as an ender pearl is.
    engine.register_effect("item_cooldown", |args| {
        let duration = args.need_num("ticks")?;
        run(move |t| {
            let stack = inv::get(t.ctx, t.data.player, item_slot(t))?;
            if stack.is_empty() {
                return Ok(false);
            }
            let group = stack.kind()?.name()?;
            let ticks = i32::try_from(count(duration.eval(t), 72_000)).unwrap_or(0);
            soulshale_plugin::raw::players::set_cooldown(t.ctx, t.data.player, &group, ticks)?;
            Ok(true)
        })
    });
}

fn teleport(t: &Trigger<'_>, to: Vec3) -> Result<bool> {
    let at = t.player().location()?;
    let to = Location { pos: to, ..at };
    let player = t.data.player;
    after_event(t, player, 0, move |_, ctx| ctx.entity(player).teleport(&to))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn experience_points() {
        assert_eq!(points_for_level(0), 7);
        assert_eq!(points_for_level(15), 37);
        assert_eq!(points_for_level(30), 112);
        assert_eq!(add_points(0, 0.0, 7), (1, 0.0));
        let (level, progress) = add_points(0, 0.0, 10);
        assert!(level == 1 && (progress - 3.0 / 9.0).abs() < 1e-9);
        assert_eq!(add_points(1, 0.0, -7), (0, 0.0));
        assert_eq!(add_points(0, 0.0, -50), (0, 0.0));
    }
}
