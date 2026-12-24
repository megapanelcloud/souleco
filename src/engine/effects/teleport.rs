//! Effects that teleport the player: never into or through anything solid.

use soulshale_plugin::abi;
use soulshale_plugin::prelude::*;

use crate::core::util;
use crate::engine::Engine;
use crate::engine::effects::{after_event, number, run, space};
use crate::engine::trigger::Trigger;

/// Registers this group.
pub fn register(engine: &Engine) {
    engine.register_effect("teleport", |_| {
        run(|t| {
            let to = t.location()?;
            teleport(t, to)
        })
    });
    // Teleports forward, to the farthest place the body can be moved to.
    number(engine, "transmission", "distance", |t, distance| {
        let distance = distance.clamp(0.0, 128.0);
        let at = t.player().location()?;
        let look = util::direction(at.yaw, at.pitch);
        let eye = Vec3 { y: at.pos.y + 1.5, ..at.pos };
        let end = |d: f64| Vec3 { x: eye.x + look.x * d, y: eye.y + look.y * d, z: eye.z + look.z * d };
        let world = t.ctx.world(at.world);
        let hit = world.raytrace(eye, end(distance), abi::worlds::raytrace_flag::BLOCKS, t.data.player)?;
        let reach = if hit.kind == abi::worlds::ray_hit::MISS {
            distance
        } else {
            util::distance(eye, hit.pos) - 0.6
        };
        let Some(to) = space::destination(&mut solid(t, at.world), at.pos, look, reach)? else {
            return Ok(false);
        };
        move_to(t, Location { pos: to, ..at })
    });
}

/// Asks the world whether something solid lies between two points.
fn solid<'a>(t: &'a Trigger<'_>, world: WorldHandle) -> impl space::Ray + 'a {
    let (world, player) = (t.ctx.world(world), t.data.player);
    move |from, to| {
        let hit = world.raytrace(from, to, abi::worlds::raytrace_flag::BLOCKS, player)?;
        Ok(hit.kind != abi::worlds::ray_hit::MISS)
    }
}

/// Teleports to a place, if the whole body fits there.
fn teleport(t: &Trigger<'_>, to: Vec3) -> Result<bool> {
    let at = t.player().location()?;
    if !space::fits(&mut solid(t, at.world), to)? {
        return Ok(false);
    }
    move_to(t, Location { pos: to, ..at })
}

fn move_to(t: &Trigger<'_>, to: Location) -> Result<bool> {
    let player = t.data.player;
    after_event(t, player, 0, move |_, ctx| ctx.entity(player).teleport(&to))
}
