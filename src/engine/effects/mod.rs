//! The built-in effects, grouped by what they touch.
//!
//! An effect is a small struct with its compiled arguments. To add one, write the struct with
//! [`Effect::run`](crate::engine::holder::Effect::run) and list its builder in the `register`
//! function of its group; `docs/effects.md` lists them all for admins.

pub mod blocks;
mod breaking;
pub mod combat;
pub mod general;
pub mod passive;
pub mod player;
mod repair;
mod space;
mod teleport;
pub mod world;

use std::sync::Arc;

use soulshale_plugin::prelude::*;

use crate::core::expr::Num;
use crate::engine::Engine;
use crate::engine::compile::{Args, Built};
use crate::engine::holder::Effect;
use crate::engine::trigger::Trigger;

/// Adds every built-in effect to the engine.
pub fn register(engine: &Engine) {
    general::register(engine);
    combat::register(engine);
    player::register(engine);
    teleport::register(engine);
    repair::register(engine);
    blocks::register(engine);
    world::register(engine);
    passive::register(engine);
}

/// An effect made of a closure, for effects too small for a struct.
pub struct Run<F>(pub F);

impl<F: Fn(&mut Trigger<'_>) -> Result<bool> + Send + Sync> Effect for Run<F> {
    fn run(&self, t: &mut Trigger<'_>) -> Result<bool> {
        (self.0)(t)
    }
}

/// Builds an effect from a closure.
pub fn run<F>(f: F) -> Option<Built>
where
    F: Fn(&mut Trigger<'_>) -> Result<bool> + Send + Sync + 'static,
{
    Some(Built::Run(Box::new(Run(f))))
}

/// Registers an effect with one number and a closure over it.
fn number(
    engine: &Engine,
    id: &'static str,
    key: &'static str,
    f: fn(&mut Trigger<'_>, f64) -> Result<bool>,
) {
    engine.register_effect(id, move |args| {
        let value: Num = args.need_num(key)?;
        run(move |t| {
            let v = value.eval(t);
            f(t, v)
        })
    });
}

/// Runs something on an entity as soon as the current event is over. Changing an entity that is
/// in the middle of its own damage event would interfere with it.
fn after_event(
    t: &Trigger<'_>,
    entity: Uuid,
    ticks: u64,
    f: impl FnOnce(&Arc<Engine>, &Ctx<'_>) -> Result<()> + Send + 'static,
) -> Result<bool> {
    let engine = Arc::clone(t.engine);
    scheduler::run_on(Owner::of_entity(entity), ticks, move |ctx| f(&engine, ctx))?;
    Ok(true)
}

/// Whole ticks of a number, limited to an hour.
#[allow(clippy::cast_possible_truncation, reason = "clamped")]
fn ticks(value: f64) -> i32 {
    value.clamp(0.0, 72_000.0) as i32
}

/// A number as a count from 0 to a limit.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped")]
fn count(value: f64, max: u32) -> u32 {
    value.clamp(0.0, f64::from(max)) as u32
}

/// A boolean argument that names a target: `apply_to_player: true`.
fn target_player(args: &mut Args<'_, '_>, default: bool) -> bool {
    args.bool("apply_to_player", default)
}
