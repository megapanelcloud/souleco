//! Damage.

use super::*;

/// How the attacker dealt the damage.
pub(super) fn attack_kind(
    engine: &Engine,
    ctx: &Ctx<'_>,
    e: &event::EntityDamageEvent<'_>,
) -> Option<TriggerKind> {
    let (attacker, direct) = (some(e.attacker())?, some(e.direct())?);
    if util::is(attacker, direct) {
        // Thorns also names its wearer as the direct cause, but nobody struck.
        return (e.damage_type() != engine.keys.thorns.raw()).then_some(TriggerKind::MeleeAttack);
    }
    let kind = ctx.entity(direct).kind().ok()?;
    if kind == engine.keys.trident {
        Some(TriggerKind::TridentAttack)
    } else if engine.keys.arrows.contains(&kind) {
        Some(TriggerKind::BowAttack)
    } else {
        None
    }
}

/// Whether a projectile is at the head of its target.
pub(super) fn hits_head(ctx: &Ctx<'_>, projectile: Uuid, victim: Uuid) -> bool {
    let place = |u| ctx.entity(u).location().map(|l| l.pos.y).ok();
    let (Some(arrow), Some(feet)) = (place(projectile), place(victim)) else {
        return false;
    };
    ctx.entity(victim).height().is_ok_and(|h| arrow >= feet + h * 0.8)
}

/// Whether a raised shield is about to take the damage. The game decides it after the event.
pub(super) fn is_blocked(engine: &Engine, ctx: &Ctx<'_>, e: &event::EntityDamageEvent<'_>) -> Result<bool> {
    // How long a shield can be held up, and how long it takes to raise it.
    const LONGEST: i64 = 72_000;
    const RAISE: i64 = 5;
    let Some(from) = some(e.direct()) else {
        return Ok(false);
    };
    let player = ctx.entity(e.entity());
    let slot = match player.item_use_hand()? {
        0 => Slot::MainHand,
        1 => Slot::OffHand,
        _ => return Ok(false),
    };
    if LONGEST - player.item_use_remaining()? < RAISE
        || engine.keys.bypasses_shield(Key::from_raw(e.damage_type()))
        || inv::get(ctx, e.entity(), slot)?.kind()? != engine.keys.shield
    {
        return Ok(false);
    }
    let (at, from) = (player.location()?, ctx.entity(from).location()?.pos);
    let look = util::direction(at.yaw, 0.0);
    Ok(look.x * (from.x - at.pos.x) + look.z * (from.z - at.pos.z) >= 0.0)
}

pub(super) fn damage(engine: &Arc<Engine>, ctx: &Ctx<'_>, e: &mut event::EntityDamageEvent<'_>) {
    const ATTACKS: TriggerMask = TriggerKind::MeleeAttack.bit()
        | TriggerKind::BowAttack.bit()
        | TriggerKind::TridentAttack.bit()
        | TriggerKind::Headshot.bit();
    const HITS: TriggerMask =
        TriggerKind::TakeDamage.bit() | TriggerKind::TakeEntityDamage.bit() | TriggerKind::ShieldBlock.bit();
    let (world, victim, kind) = (e.world(), e.entity(), Key::from_raw(e.kind()));
    let mut amount = f64::from(e.amount());
    let before = amount;
    let mut cancelled = false;
    let hurt = if kind == engine.keys.player { engine.player(victim) } else { None };
    if hurt.as_ref().is_some_and(|p| p.is_repeated(ctx, e.amount())) {
        e.cancel();
        return;
    }
    if let Some(attacker) = some(e.attacker()).filter(|a| !util::is(*a, victim))
        && let Some(set) = engine.wants_of(attacker, e.direct(), ATTACKS)
        && let Some(attack) = attack_kind(engine, ctx, e)
    {
        let mut data =
            TriggerData::new(attack, world, attacker).value(amount).victim(Some(victim), Some(kind));
        data.damage_type = Some(Key::from_raw(e.damage_type()));
        if attack != TriggerKind::MeleeAttack {
            data.projectile = some(e.direct());
        }
        let hand = inv::get(ctx, attacker, Slot::MainHand).ok();
        let handle = hand.as_ref().map_or(item_stack::EMPTY, ItemStack::handle);
        let mut t = Trigger::new(engine, ctx, data).item(handle);
        engine.run(&set, &mut t);
        if attack != TriggerKind::MeleeAttack
            && set.mask & TriggerKind::Headshot.bit() != 0
            && hits_head(ctx, e.direct(), victim)
        {
            t.data.kind = TriggerKind::Headshot;
            engine.run(&set, &mut t);
        }
        amount = t.out.amount;
        cancelled = t.out.cancelled;
    }
    if !cancelled
        && kind == engine.keys.player
        && let Some(set) = engine.wants(victim, HITS)
    {
        let attacker = some(e.attacker()).filter(|a| !util::is(*a, victim));
        let attacker_kind = attacker.and_then(|a| ctx.entity(a).kind().ok());
        let mut data = TriggerData::new(TriggerKind::TakeDamage, world, victim)
            .value(amount)
            .victim(attacker, attacker_kind);
        data.damage_type = Some(Key::from_raw(e.damage_type()));
        data.projectile = some(e.direct()).filter(|d| !attacker.is_some_and(|a| util::is(a, *d)));
        let mut t = Trigger::new(engine, ctx, data);
        engine.run(&set, &mut t);
        if attacker.is_some() && !t.out.cancelled {
            t.data.kind = TriggerKind::TakeEntityDamage;
            engine.run(&set, &mut t);
        }
        if set.mask & TriggerKind::ShieldBlock.bit() != 0
            && !t.out.cancelled
            && is_blocked(engine, ctx, e).unwrap_or(false)
        {
            t.data.kind = TriggerKind::ShieldBlock;
            engine.run(&set, &mut t);
        }
        amount = t.out.amount;
        cancelled = t.out.cancelled;
    }
    if cancelled {
        e.cancel();
        return;
    }
    let dealt = e.amount();
    if (amount - before).abs() > 1e-9 {
        #[allow(clippy::cast_possible_truncation, reason = "damage is a small number")]
        e.set_amount(amount.clamp(0.0, 1e9) as f32);
    }
    if let Some(hurt) = hurt {
        hurt.note_hit(dealt, e.amount());
    }
}
