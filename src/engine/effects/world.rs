//! Effects one sees or hears: sounds, particles, glowing blocks, clouds.

use std::f64::consts::TAU;

use soulshale_plugin::abi::players::{ParticleSpec, SoundSpec, sound_source};
use soulshale_plugin::abi::worlds::{Broadcast, explode_flag};
use soulshale_plugin::nbt::Compound;
use soulshale_plugin::prelude::*;
use soulshale_plugin::{BlockBox, BlockState, FakeEntity, WorldHandle, abi, raw, record_size};

use crate::core::lookup::effect_id;
use crate::core::util::{self, FastMap};
use crate::engine::Engine;
use crate::engine::compile::Args;
use crate::engine::effects::{run, ticks};

/// The flags of an explosion.
pub fn explosion_flags(fire: bool, breaks: bool) -> u32 {
    (if fire { explode_flag::FIRE } else { 0 }) | (if breaks { explode_flag::BREAK_BLOCKS } else { 0 })
}

fn everyone() -> Broadcast {
    Broadcast { size: record_size::<Broadcast>(), range: 0.0, except: Uuid::NIL }
}

/// Plays a sound for everyone around.
pub fn play_sound(world: WorldHandle, at: Vec3, sound: &str, volume: f32, pitch: f32) -> Result<()> {
    let spec = SoundSpec {
        size: record_size::<SoundSpec>(),
        sound: abi::Str::new(sound),
        source: sound_source::PLAYER,
        pos: at,
        volume,
        pitch,
        seed: 0,
    };
    raw::worlds::play_sound(world, &spec, &everyone())
}

/// Shows particles to everyone around.
pub fn particles(world: WorldHandle, at: Vec3, particle: &str, count: i32, spread: f64) -> Result<()> {
    let spec = ParticleSpec {
        size: record_size::<ParticleSpec>(),
        particle: abi::Str::new(particle),
        pos: at,
        delta: Vec3 { x: spread, y: spread, z: spread },
        speed: 0.0,
        count,
        force: 0,
    };
    raw::worlds::particles(world, &spec, &everyone())
}

/// The server's name of a sound: `entity.ghast.scream`, or the old spelling with underscores
/// (`ENTITY_GHAST_SCREAM`), which leaves open where the dots are.
pub fn sound_id(name: &str) -> Option<String> {
    let name = name.trim().to_ascii_lowercase();
    if name.contains('.') || name.contains(':') {
        return Some(util::namespaced(&name));
    }
    soulshale_plugin::registry_entries("minecraft:sound_event")
        .ok()?
        .into_iter()
        .find(|id| id.trim_start_matches("minecraft:").replace('.', "_") == name)
}

/// A particle argument, checked against the server's list. Options may follow as SNBT.
fn particle(args: &mut Args<'_, '_>) -> Option<String> {
    let name = args.need_text("particle")?;
    let id = util::namespaced(name.trim());
    let bare = id.split(['{', ' ']).next().unwrap_or_default().to_ascii_lowercase();
    let known = soulshale_plugin::registry_entries("minecraft:particle_type").unwrap_or_default();
    if known.contains(&bare) {
        return Some(format!("{bare}{}", &id[bare.len()..]));
    }
    args.note(format_args!("there is no particle `{name}`"));
    None
}

/// The chat colors by name.
fn color(name: &str) -> Option<i32> {
    let name = name.trim().to_ascii_lowercase();
    if let Some(hex) = name.strip_prefix('#') {
        return i32::from_str_radix(hex, 16).ok().filter(|_| hex.len() == 6);
    }
    Some(match name.as_str() {
        "black" => 0x0000_0000,
        "dark_blue" => 0x0000_00aa,
        "dark_green" => 0x0000_aa00,
        "dark_aqua" => 0x0000_aaaa,
        "dark_red" => 0x00aa_0000,
        "dark_purple" => 0x00aa_00aa,
        "gold" => 0x00ff_aa00,
        "gray" => 0x00aa_aaaa,
        "dark_gray" => 0x0055_5555,
        "blue" => 0x0055_55ff,
        "green" => 0x0055_ff55,
        "aqua" => 0x0055_ffff,
        "red" => 0x00ff_5555,
        "light_purple" => 0x00ff_55ff,
        "yellow" => 0x00ff_ff55,
        "white" => 0x00ff_ffff,
        _ => return None,
    })
}

/// The NBT of a glowing copy of a block.
fn glowing(state: BlockState, color: i32) -> Result<Vec<u8>> {
    let mut properties = Compound::new();
    for (name, value) in state.properties()? {
        properties.insert(name, soulshale_plugin::nbt::Nbt::String(value));
    }
    let block = Compound::new()
        .with("Name", soulshale_plugin::nbt::Nbt::String(state.kind()?.name()?))
        .with("Properties", soulshale_plugin::nbt::Nbt::Compound(properties));
    // The outline takes the color; 0 would mean "none", so black gets the darkest one.
    Ok(Compound::new()
        .with("block_state", soulshale_plugin::nbt::Nbt::Compound(block))
        .with("Glowing", soulshale_plugin::nbt::Nbt::Byte(1))
        .with("glow_color_override", soulshale_plugin::nbt::Nbt::Int(color.max(1)))
        .to_bytes())
}

/// How a `particle_animation` moves.
#[derive(Clone, Copy)]
enum Shape {
    Circle,
    GroundSpiral,
    Helix,
    DoubleHelix,
    Rise,
}

impl Shape {
    fn named(name: &str) -> Option<Shape> {
        Some(match name.to_ascii_lowercase().replace('-', "_").as_str() {
            "flat_ring" => Shape::Circle,
            "ground_spiral" | "spiral" => Shape::GroundSpiral,
            "coil" => Shape::Helix,
            "double_coil" => Shape::DoubleHelix,
            "rise" => Shape::Rise,
            _ => return None,
        })
    }

    /// The offsets at a time from 0 (start) to 1 (end), with the step for the angle.
    fn points(self, time: f64, step: f64, radius: f64, height: f64) -> [Option<Vec3>; 2] {
        let on = |angle: f64, r: f64, y: f64| Some(Vec3 { x: angle.cos() * r, y, z: angle.sin() * r });
        match self {
            Shape::Circle => [on(step * 0.4, radius, 0.1), None],
            Shape::GroundSpiral => [on(step * 0.5, radius * time, 0.1), None],
            Shape::Helix => [on(step * 0.5, radius, height * time), None],
            Shape::DoubleHelix => {
                let y = height * time;
                [on(step * 0.5, radius, y), on(step * 0.5 + TAU / 2.0, radius, y)]
            }
            Shape::Rise => [Some(Vec3 { x: 0.0, y: height * time, z: 0.0 }), None],
        }
    }
}

fn particle_animation(engine: &Engine) {
    engine.register_effect("particle_animation", |args| {
        let particle = particle(args)?;
        let name = args.text("animation", "flat_ring");
        let Some(shape) = Shape::named(&name) else {
            args.note(format_args!(
                "`{name}` is no animation (flat_ring, ground_spiral, coil, double_coil, rise)"
            ));
            return None;
        };
        let amount = args.num("particle_amount", 5.0);
        let speed = args.num("tick_multiplier", 1.0);
        let on_victim = args.text("entity", "player") == "victim";
        let eyes = args.bool("use_eye_location", false);
        let options = args.node("particle_args");
        let radius =
            options.f64_or("radius", options.f64_or("scalar", 5.0) * options.f64_or("distance-scalar", 0.3));
        let duration = options.f64_or("duration", 25.0).clamp(1.0, 200.0);
        let height = options.f64_or("height", 2.0);
        run(move |t| {
            let entity = if on_victim { t.data.victim } else { Some(t.data.player) };
            let mut at = match (t.data.location, entity) {
                (Some(at), _) => at,
                (None, Some(entity)) => t.ctx.entity(entity).location()?.pos,
                (None, None) => return Ok(false),
            };
            if eyes {
                at.y += 1.5;
            }
            let count = ticks(amount.eval(t)).clamp(1, 100);
            // Several steps in one tick when it should run faster.
            let steps = speed.eval(t).clamp(0.1, 10.0);
            let (world, particle) = (t.data.world, particle.clone());
            let step = std::sync::Mutex::new(0.0_f64);
            let task = std::sync::Arc::new(std::sync::OnceLock::<scheduler::TaskId>::new());
            let own = std::sync::Arc::clone(&task);
            let id = scheduler::every(Owner::of_entity(t.data.player), 0, 1, move |_| {
                let mut step = util::lock(&step);
                let end = (*step + steps).min(duration);
                while *step < end {
                    let points = shape.points(*step / duration, *step, radius, height);
                    for p in points.into_iter().flatten() {
                        let pos = Vec3 { x: at.x + p.x, y: at.y + p.y, z: at.z + p.z };
                        particles(world, pos, &particle, count, 0.05)?;
                    }
                    *step += 1.0;
                }
                if *step >= duration
                    && let Some(id) = own.get()
                {
                    id.cancel()?;
                }
                Ok(())
            })?;
            let _ = task.set(id);
            Ok(true)
        })
    });
}

fn glow_nearby_blocks(engine: &Engine) {
    engine.register_effect("glow_nearby_blocks", |args| {
        let (radius, duration) = (args.need_num("radius")?, args.need_num("duration")?);
        let mut colors: FastMap<Key, i32> = FastMap::default();
        for (block, name) in args.node("colors").map() {
            let name = name.text().unwrap_or_default();
            match (color(&name), Key::of(&util::namespaced(block))) {
                (Some(color), Ok(key)) => {
                    colors.insert(key, color);
                }
                (None, _) => args.note(format_args!("`{name}` is no color")),
                (_, Err(e)) => args.note(format_args!("`{block}`: {e}")),
            }
        }
        run(move |t| {
            const MOST: usize = 256;
            let r = ticks(radius.eval(t)).clamp(1, 20);
            let at = t.player().location()?;
            let center = util::block_at(at.pos);
            let corner = |d: i32| BlockPos { x: center.x + d, y: center.y + d, z: center.z + d };
            let area = BlockBox { min: corner(-r), max: corner(r) };
            // Few states occur; each is looked up once.
            let mut known: FastMap<u32, Option<i32>> = FastMap::default();
            let mut found = Vec::new();
            let states = t.ctx.world(at.world).blocks(area)?;
            for (pos, state) in util::positions(area.min, area.max).zip(states) {
                let color = known
                    .entry(state)
                    .or_insert_with(|| BlockState(state).kind().ok().and_then(|k| colors.get(&k).copied()));
                if let Some(color) = color {
                    found.push((pos, BlockState(state), *color));
                }
            }
            found.sort_by_key(|(p, ..)| {
                (p.x - center.x).pow(2) + (p.y - center.y).pow(2) + (p.z - center.z).pow(2)
            });
            found.truncate(MOST);
            let view = Player::new(t.data.player).view();
            let display = Key::of("minecraft:block_display")?;
            let mut shown: Vec<FakeEntity> = Vec::with_capacity(found.len());
            for (pos, state, color) in found {
                #[allow(clippy::cast_lossless, reason = "i32 fits")]
                let pos = Vec3 { x: pos.x as f64, y: pos.y as f64, z: pos.z as f64 };
                let place = Location { world: at.world, pos, yaw: 0.0, pitch: 0.0 };
                let entity = FakeEntity::builder(display, place).nbt(&glowing(state, color)?).spawn()?;
                entity.show(&view)?;
                shown.push(entity);
            }
            if shown.is_empty() {
                return Ok(false);
            }
            let ticks = u64::try_from(ticks(duration.eval(t))).unwrap_or(0);
            // Dropping them takes them away again.
            scheduler::run_on(Owner::of_entity(t.data.player), ticks, move |_| {
                drop(shown);
                Ok(())
            })?;
            Ok(true)
        })
    });
}

/// Registers this group.
pub fn register(engine: &Engine) {
    engine.register_effect("play_sound", |args| {
        let name = args.need_text("sound")?;
        let Some(sound) = sound_id(&name) else {
            args.note(format_args!("there is no sound `{name}`"));
            return None;
        };
        let (volume, pitch) = (args.num("volume", 1.0), args.num("pitch", 1.0));
        run(move |t| {
            #[allow(clippy::cast_possible_truncation, reason = "clamped")]
            let (volume, pitch) =
                (volume.eval(t).clamp(0.0, 16.0) as f32, pitch.eval(t).clamp(0.5, 2.0) as f32);
            let at = match t.data.location {
                Some(at) => at,
                None => t.player().location()?.pos,
            };
            play_sound(t.data.world, at, &sound, volume, pitch)?;
            Ok(true)
        })
    });
    engine.register_effect("show_particles", |args| {
        let particle = particle(args)?;
        let (amount, spread) = (args.num("amount", 10.0), args.num("scatter", 0.3));
        run(move |t| {
            let count = ticks(amount.eval(t)).clamp(0, 500);
            particles(t.data.world, t.location()?, &particle, count, spread.eval(t).clamp(0.0, 16.0))?;
            Ok(true)
        })
    });
    engine.register_effect("spawn_potion_cloud", |args| {
        let name = args.need_text("effect")?;
        let effect = effect_id(&name);
        if Key::of(&effect).is_err() {
            args.note(format_args!("there is no effect `{name}`"));
            return None;
        }
        let (level, duration) = (args.num("level", 1.0), args.need_num("duration")?);
        let radius = args.num("radius", 3.0);
        run(move |t| {
            let amplifier = ticks(level.eval(t)).clamp(1, 128) - 1;
            let ticks = ticks(duration.eval(t)).max(1);
            let nbt = format!(
                "{{Radius:{:.2}f,Duration:{ticks},WaitTime:0,ReapplicationDelay:20,potion_contents:{{custom_effects:[{{id:\"{effect}\",amplifier:{amplifier}b,duration:{ticks}}}]}},Owner:{}}}",
                radius.eval(t).clamp(0.5, 16.0),
                uuid_ints(t.data.player),
            );
            let cloud = Key::of("minecraft:area_effect_cloud")?;
            t.ctx.world(t.data.world).spawn(cloud, t.location()?, 0.0, 0.0, &nbt)?;
            Ok(true)
        })
    });
    particle_animation(engine);
    glow_nearby_blocks(engine);
}

/// A UUID as the four numbers NBT stores.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap, reason = "takes 32 bits each")]
fn uuid_ints(uuid: Uuid) -> String {
    let n = uuid.to_u128();
    let part = |shift: u32| (n >> shift) as u32 as i32;
    format!("[I;{},{},{},{}]", part(96), part(64), part(32), part(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_and_uuids() {
        assert_eq!(color("RED"), Some(0xff_5555));
        assert_eq!(color("#010203"), Some(0x01_0203));
        assert_eq!(color("nope"), None);
        assert_eq!(uuid_ints(Uuid::from_u128(1)), "[I;0,0,0,1]");
        assert_eq!(uuid_ints(Uuid::from_u128(u128::MAX)), "[I;-1,-1,-1,-1]");
    }

    #[test]
    fn shapes_stay_in_reach() {
        for name in ["flat_ring", "ground_spiral", "coil", "double_coil", "rise"] {
            let shape = Shape::named(name).unwrap();
            for i in 0..=20 {
                for p in shape.points(f64::from(i) / 20.0, f64::from(i), 2.0, 3.0).into_iter().flatten() {
                    assert!(p.x.hypot(p.z) <= 2.001 && (0.0..=3.0).contains(&p.y));
                }
            }
        }
    }
}
