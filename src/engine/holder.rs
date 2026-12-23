//! Holders: compiled sets of effects with their conditions (one per enchantment, talisman, stat,
//! item, ...), and the set of holders active for one player.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use soulshale_plugin::Result;

use crate::core::expr::Num;
use crate::engine::attributes::Attribute;
use crate::engine::trigger::{Slot, Trigger, TriggerKind, TriggerMask};

/// An effect that runs on triggers.
pub trait Effect: Send + Sync {
    /// Runs it. `Ok(true)` when it did something; a cooldown only starts then.
    fn run(&self, t: &mut Trigger<'_>) -> Result<bool>;
}

/// A test of the moment (`conditions:`) or of the trigger (`filters:`).
pub trait Check: Send + Sync {
    /// Whether it holds.
    fn holds(&self, t: &Trigger<'_>) -> bool;
    /// How expensive it is, to run cheap ones first: 0 compares numbers, 1 asks the server
    /// once, 2 and more reads several things.
    fn cost(&self) -> u8 {
        1
    }
}

/// A check with its negation.
pub struct Test {
    /// What is tested.
    pub check: Box<dyn Check>,
    /// Whether the result is turned around (`not_blocks`, `inverse: true`).
    pub inverse: bool,
}

impl Test {
    /// Whether it passes.
    #[must_use]
    pub fn passes(&self, t: &Trigger<'_>) -> bool {
        self.check.holds(t) != self.inverse
    }
}

/// Changes who or where an effect applies to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mutator {
    /// The victim takes the player's place, if it is a player.
    VictimAsPlayer,
    /// The player takes the victim's place.
    PlayerAsVictim,
    /// Both swap places.
    SwapPlayerAndVictim,
    /// It happens at the victim.
    LocationToVictim,
    /// It happens at the player.
    LocationToPlayer,
    /// It happens at the block.
    LocationToBlock,
    /// It happens at the projectile.
    LocationToProjectile,
}

/// What an effect block does once its gates let it through.
pub enum Body {
    /// One effect.
    One(Box<dyn Effect>),
    /// Several in order, each with its own gates.
    Chain(Box<[Block]>),
    /// One of several at random.
    Random(Box<[Block]>),
}

/// One entry of an `effects` list.
pub struct Block {
    /// The triggers it reacts to.
    pub triggers: TriggerMask,
    /// The period of `static_N`, 0 without one.
    pub period: u32,
    /// Tests of the trigger, cheapest first.
    pub filters: Box<[Test]>,
    /// Tests of the moment, cheapest first.
    pub conditions: Box<[Test]>,
    /// Who and where.
    pub mutators: Arc<[Mutator]>,
    /// The chance in percent.
    pub chance: Num,
    /// Seconds before it runs again.
    pub cooldown: Num,
    /// Whether the player is told about a running cooldown.
    pub cooldown_message: bool,
    /// Ticks before it runs.
    pub delay: Num,
    /// Runs only every n-th time.
    pub every: u32,
    /// Runs only when this is not 0.
    pub require: Option<Num>,
    /// What it costs each time it runs: `<currency>_cost` arguments, by interned name.
    pub costs: Box<[(u32, Num)]>,
    /// What it does.
    pub body: Arc<Body>,
}

/// What a permanent effect changes. Modules and event handlers ask for the total with
/// [`Engine::multiplier`](crate::engine::Engine::multiplier) or
/// [`Engine::total`](crate::engine::Engine::total).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Passive {
    /// Multiplies the hunger lost.
    Hunger,
    /// Multiplies the food gained from eating.
    Food,
    /// Multiplies experience gained.
    Xp,
    /// Multiplies health regained.
    Regen,
    /// Multiplies the time brewing takes.
    BrewTime,
    /// Multiplies how fast fish bite.
    ReelSpeed,
    /// Multiplies the duration of potions drunk.
    PotionDuration,
    /// Chance in percent that a firework is not used up while gliding.
    ElytraBoostSave,
    /// Chance in percent that enchanting costs no levels.
    DontConsumeXp,
    /// Chance in percent that enchanting costs no lapis.
    DontConsumeLapis,
    /// Percent by which bows shoot faster.
    RapidBows,
    /// Does not trample farmland.
    FeatherStep,
    /// Adds to the level of a stat (parameter: the stat).
    AddStat,
    /// Multiplies the level of a stat (parameter: the stat).
    MultiplyStat,
    /// Multiplies the level of every stat.
    MultiplyAllStats,
    /// Multiplies the experience of a skill (parameter: the skill, 0 for all).
    SkillXp,
    /// Multiplies durability lost.
    Durability,
    /// Multiplies the regeneration of a magic type (parameter: the type, 0 for all).
    MagicRegen,
    /// The item that provides it stays with the player on death.
    KeepItem,
}

/// A permanent effect that changes a number.
pub struct PassiveEntry {
    /// What it changes.
    pub kind: Passive,
    /// Of which stat, skill, ...: an interned name, 0 for none.
    pub param: u32,
    /// By how much.
    pub value: Num,
    /// When.
    pub conditions: Box<[Test]>,
}

/// A permanent effect on an attribute of the player.
pub struct AttributeEntry {
    /// The attribute and how it changes.
    pub attribute: Attribute,
    /// Added, or multiplied with (1 changes nothing).
    pub value: Num,
    /// When.
    pub conditions: Box<[Test]>,
}

/// A permanent effect given to every player around.
pub struct AuraEntry {
    /// How far in blocks.
    pub radius: Num,
    /// What they get while they are near.
    pub holder: Arc<Holder>,
    /// When.
    pub conditions: Box<[Test]>,
}

/// A compiled set of effects.
pub struct Holder {
    /// Unique per compiled holder, so cooldowns start anew after a reload.
    pub uid: u32,
    /// The configured id, for messages and conditions.
    pub id: Box<str>,
    /// What runs on triggers.
    pub blocks: Box<[Block]>,
    /// What changes numbers.
    pub passives: Box<[PassiveEntry]>,
    /// What changes attributes.
    pub attributes: Box<[AttributeEntry]>,
    /// What players around get.
    pub auras: Box<[AuraEntry]>,
    /// When any of it works.
    pub conditions: Box<[Test]>,
}

static NEXT_UID: AtomicU32 = AtomicU32::new(1);

impl Holder {
    /// The next unique id.
    pub fn next_uid() -> u32 {
        NEXT_UID.fetch_add(1, Ordering::Relaxed)
    }

    /// Whether it has no effect at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
            && self.passives.is_empty()
            && self.attributes.is_empty()
            && self.auras.is_empty()
    }

    /// The triggers it reacts to.
    #[must_use]
    pub fn mask(&self) -> TriggerMask {
        self.blocks.iter().fold(0, |m, b| m | b.triggers)
    }

    /// Whether a permanent effect can start or stop working while the holder stays active.
    #[must_use]
    pub fn needs_polling(&self) -> bool {
        let permanent = !self.attributes.is_empty()
            || !self.auras.is_empty()
            || self.passives.iter().any(|p| {
                matches!(p.kind, Passive::AddStat | Passive::MultiplyStat | Passive::MultiplyAllStats)
            });
        !self.auras.is_empty()
            || (permanent && !self.conditions.is_empty())
            || self.attributes.iter().any(|a| !a.conditions.is_empty() || a.value.is_dynamic())
            || (permanent && self.passives.iter().any(|p| !p.conditions.is_empty() || p.value.is_dynamic()))
    }
}

/// An active holder of a player.
#[derive(Clone)]
pub struct Active {
    /// Its effects.
    pub holder: Arc<Holder>,
    /// Its level (`%level%`).
    pub level: f64,
    /// Where it sits.
    pub slot: Slot,
}

impl Active {
    fn same(&self, other: &Active) -> bool {
        self.holder.uid == other.holder.uid
            && self.level.to_bits() == other.level.to_bits()
            && self.slot == other.slot
    }
}

/// Whether two lists hold the same holders in the same order.
#[must_use]
pub fn same(a: &[Active], b: &[Active]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.same(b))
}

/// Everything active for a player, indexed for quick answers.
#[derive(Default)]
pub struct ActiveSet {
    /// The holders.
    pub holders: Vec<Active>,
    /// The triggers any of them reacts to.
    pub mask: TriggerMask,
    /// Trigger, holder and block, sorted by trigger.
    index: Vec<(u8, u16, u16)>,
    /// Kind, parameter, holder and entry, sorted by kind.
    passives: Vec<(Passive, u32, u16, u16)>,
    /// The periods of `static_N` triggers.
    pub periods: Vec<u32>,
    /// Whether permanent effects must be checked again from time to time.
    pub poll: bool,
}

#[allow(clippy::cast_possible_truncation, reason = "bounded by MAX_HOLDERS and the block limit")]
impl ActiveSet {
    /// More holders than this are left out; no player has that many.
    const MAX_HOLDERS: usize = 2048;

    /// Indexes a list of holders.
    #[must_use]
    pub fn new(mut holders: Vec<Active>) -> ActiveSet {
        holders.truncate(Self::MAX_HOLDERS);
        let mut set = ActiveSet::default();
        for (h, active) in holders.iter().enumerate() {
            set.poll |= active.holder.needs_polling();
            for (b, block) in active.holder.blocks.iter().enumerate().take(usize::from(u16::MAX)) {
                set.mask |= block.triggers;
                let mut left = block.triggers;
                while left != 0 {
                    let bit = left.trailing_zeros();
                    left &= left - 1;
                    set.index.push((bit as u8, h as u16, b as u16));
                }
                if block.period > 0 && !set.periods.contains(&block.period) {
                    set.periods.push(block.period);
                }
            }
            for (p, entry) in active.holder.passives.iter().enumerate() {
                set.passives.push((entry.kind, entry.param, h as u16, p as u16));
            }
        }
        set.index.sort_unstable();
        set.passives.sort_unstable();
        set.periods.sort_unstable();
        set.holders = holders;
        set.holders.shrink_to_fit();
        set.index.shrink_to_fit();
        set.passives.shrink_to_fit();
        set
    }

    /// The blocks that react to a trigger, in configuration order.
    pub fn blocks(&self, kind: TriggerKind) -> impl Iterator<Item = (&Active, usize, &Block)> {
        let kind = kind as u8;
        let start = self.index.partition_point(|(k, ..)| *k < kind);
        self.index[start..].iter().take_while(move |(k, ..)| *k == kind).filter_map(|(_, h, b)| {
            let active = self.holders.get(usize::from(*h))?;
            let index = usize::from(*b);
            Some((active, index, active.holder.blocks.get(index)?))
        })
    }

    /// The permanent effects of a kind.
    pub fn passives(&self, kind: Passive) -> impl Iterator<Item = (&Active, &PassiveEntry)> {
        let start = self.passives.partition_point(|(k, ..)| *k < kind);
        self.passives[start..].iter().take_while(move |(k, ..)| *k == kind).filter_map(|(_, _, h, p)| {
            let active = self.holders.get(usize::from(*h))?;
            Some((active, active.holder.passives.get(usize::from(*p))?))
        })
    }

    /// Whether any permanent effect of a kind is there.
    #[must_use]
    pub fn has_passive(&self, kind: Passive) -> bool {
        self.passives(kind).next().is_some()
    }
}
