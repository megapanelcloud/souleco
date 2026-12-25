//! What makes effects run: the trigger kinds and the data one occurrence carries.

use std::sync::Arc;

use soulshale_plugin::prelude::*;
use soulshale_plugin::{BlockState, abi};

use crate::core::expr::{Var, Vars};
use crate::core::util;
use crate::engine::Engine;
use crate::engine::drops::DropOp;

mod slot;

pub use slot::Slot;
pub use slot::SlotSet;

macro_rules! triggers {
    ($( $(#[doc = $doc:literal])* $name:ident = $($id:literal)|+; )*) => {
        /// A kind of trigger. Its number is its bit in a [`TriggerMask`].
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[repr(u8)]
        pub enum TriggerKind { $( $(#[doc = $doc])* $name, )* }

        impl TriggerKind {
            /// Every kind with its names in the configuration (the first is the usual one).
            pub const ALL: &'static [(TriggerKind, &'static [&'static str])] =
                &[ $( (TriggerKind::$name, &[$($id),+]), )* ];
        }
    };
}

triggers! {
    /// A player hits an entity in melee. Value: the damage (changeable).
    MeleeAttack = "melee_attack";
    /// A player's arrow hits an entity. Value: the damage (changeable).
    BowAttack = "bow_attack";
    /// A player's thrown trident hits an entity. Value: the damage (changeable).
    TridentAttack = "trident_attack";
    /// A player's arrow hits the head of an entity. Value: the damage (changeable).
    Headshot = "headshot";
    /// A player blocks a hit with a shield. Value: the damage blocked.
    ShieldBlock = "shield_block";
    /// A player takes any damage. Value: the damage (changeable, cancellable).
    TakeDamage = "take_damage";
    /// A player takes damage from an entity. Value: the damage (changeable, cancellable).
    TakeEntityDamage = "take_entity_damage";
    /// A player breaks a block. Value: 1.
    MineBlock = "mine_block" | "break_block";
    /// Blocks that break along with a mined one (sugar cane, bamboo, cactus, chorus). Value: how
    /// many.
    MineBlockCascade = "mine_block_cascade";
    /// A player places a block. Value: 1.
    PlaceBlock = "build_block";
    /// A block a player broke drops items. Value: how many items.
    BlockItemDrop = "block_item_drop";
    /// An entity a player killed drops items. Value: how many items.
    EntityItemDrop = "entity_item_drop";
    /// A player's projectile hits a block or an entity.
    ProjectileHit = "projectile_hit";
    /// A player shoots a bow or crossbow. Value: the force.
    ShootBow = "shoot_bow";
    /// A player right-clicks (with or without a block in reach).
    AltClick = "alt_click";
    /// A player right-clicks a block.
    ClickBlock = "click_block";
    /// A player right-clicks an entity.
    ClickEntity = "interact_entity";
    /// A player catches something fishing. Value: the experience.
    CatchFish = "catch_fish";
    /// A player hooks an entity with a rod and pulls it.
    CatchEntity = "catch_entity";
    /// A player dies.
    Death = "death";
    /// A player kills an entity. Value: the maximum health of the victim.
    Kill = "kill";
    /// An item of a player loses durability. Value: how much (changeable, cancellable).
    DamageItem = "damage_item";
    /// An item of a player breaks.
    BreakItem = "break_item";
    /// A player eats or drinks.
    Consume = "consume";
    /// A player is about to get a status effect (cancellable). Value: the level.
    PotionEffect = "potion_effect";
    /// A player moves. Value: the distance in blocks since the last time.
    Move = "move";
    /// A player jumps.
    Jump = "jump_up";
    /// A player starts or stops sneaking. Value: 1 for start.
    ToggleSneak = "sneak_change";
    /// A player starts or stops sprinting. Value: 1 for start.
    ToggleSprint = "sprint_change";
    /// A potion brewed in a stand a player started. Value: how many potions.
    BrewIngredient = "brew_ingredient";
    /// A player enchants an item at the table. Value: the levels spent.
    EnchantItem = "enchant_item";
    /// A player gets a `special` enchantment from the table. Value: 1.
    EnchantSpecial = "enchant_special";
    /// A player regains health. Value: how much (changeable, cancellable).
    Heal = "regain_health";
    /// A player gains experience. Value: how much (changeable).
    GainXp = "receive_xp";
    /// A player's experience level rises. Value: the new level.
    LevelUpXp = "reach_xp_level";
    /// A player respawns.
    Respawn = "after_respawn";
    /// A player joins.
    Join = "enter_server";
    /// A player changes the world.
    ChangeWorld = "enter_world";
    /// A player crafts an item. Value: how many.
    Craft = "take_crafted";
    /// A player takes a smelted item out. Value: how many.
    Smelt = "take_smelted";
    /// A player trades with a villager.
    Trade = "complete_trade";
    /// A player shears an entity.
    Shear = "use_shears";
    /// A player tames an animal.
    Tame = "tame_mob";
    /// A player breeds animals.
    Breed = "breed_animals";
    /// A player picks an item up. Value: how many.
    PickUpItem = "collect_item";
    /// A player drops an item. Value: how many.
    DropItem = "toss_item";
    /// A player swaps the items of both hands.
    SwapHands = "switch_hands";
    /// A skill of a player gains experience. Value: how much.
    GainSkillXp = "gain_skill_xp";
    /// A skill of a player levels up. Value: the new level.
    LevelUpSkill = "level_up_skill";
    /// Every N ticks (`static_20`).
    Static = "static";
}

/// A set of trigger kinds, one bit each.
pub type TriggerMask = u64;

impl TriggerKind {
    /// Its bit.
    #[must_use]
    pub const fn bit(self) -> TriggerMask {
        1 << self as u8
    }

    /// The kind with a configured name. `static_20` is [`TriggerKind::Static`].
    #[must_use]
    pub fn named(name: &str) -> Option<TriggerKind> {
        let name = name.trim().to_ascii_lowercase().replace('-', "_");
        if name.starts_with("static_") {
            return Some(TriggerKind::Static);
        }
        Self::ALL.iter().find(|(_, ids)| ids.contains(&name.as_str())).map(|(k, _)| *k)
    }

    /// Its usual configured name.
    #[must_use]
    pub fn id(self) -> &'static str {
        Self::ALL[self as usize].1[0]
    }
}

/// A block of a trigger.
#[derive(Clone, Copy, Debug)]
pub struct BlockRef {
    /// Where.
    pub pos: BlockPos,
    /// Its state (before it broke).
    pub state: BlockState,
}

/// What handlers may change about the event; the event handler applies it afterwards.
#[derive(Default)]
pub struct Outcome {
    /// The number of the event: damage, experience, durability, healing.
    pub amount: f64,
    /// Whether the event is cancelled.
    pub cancelled: bool,
    /// The loot of a drop trigger.
    pub drops: Vec<ItemStack>,
    /// What effects changed about the drops, to run again on what really comes into the world.
    pub ops: Vec<DropOp>,
    /// The experience of a drop trigger.
    pub xp: f64,
    /// Whether the drops and experience go to the player once every effect of the drop has run.
    pub collect: bool,
}

/// The data of a trigger that can be kept for later (delays, chains).
#[derive(Clone, Copy, Debug)]
pub struct TriggerData {
    /// What happened.
    pub kind: TriggerKind,
    /// The world.
    pub world: WorldHandle,
    /// The player whose effects run.
    pub player: Uuid,
    /// The other entity, if any: the one hit, the attacker of a hit taken, the one killed.
    pub victim: Option<Uuid>,
    /// Its type.
    pub victim_kind: Option<Key>,
    /// The projectile, if one was involved.
    pub projectile: Option<Uuid>,
    /// The block, if one was involved.
    pub block: Option<BlockRef>,
    /// Where it happened, if not at the player or the victim.
    pub location: Option<Vec3>,
    /// The type of the damage.
    pub damage_type: Option<Key>,
    /// The status effect.
    pub effect: Option<Key>,
    /// What it is about besides that (the skill): a name of [`Engine::intern`], 0 for nothing.
    pub param: u32,
    /// The number of the trigger (`%v%`), before any effect changed it.
    pub value: f64,
    /// Set for a block the plugin itself broke for the player (vein, radius, drill), so that
    /// effects that break blocks do not start again.
    pub synthetic: bool,
}

impl TriggerData {
    /// A trigger with nothing but a player.
    #[must_use]
    pub fn new(kind: TriggerKind, world: WorldHandle, player: Uuid) -> TriggerData {
        TriggerData {
            kind,
            world,
            player,
            victim: None,
            victim_kind: None,
            projectile: None,
            block: None,
            location: None,
            damage_type: None,
            effect: None,
            param: 0,
            value: 1.0,
            synthetic: false,
        }
    }

    /// With a value.
    #[must_use]
    pub fn value(mut self, value: f64) -> TriggerData {
        self.value = value;
        self
    }

    /// With another entity.
    #[must_use]
    pub fn victim(mut self, victim: Option<Uuid>, kind: Option<Key>) -> TriggerData {
        self.victim = victim;
        self.victim_kind = kind;
        self
    }

    /// With a block.
    #[must_use]
    pub fn block(mut self, pos: BlockPos, state: BlockState) -> TriggerData {
        self.block = Some(BlockRef { pos, state });
        self
    }

    /// With a place.
    #[must_use]
    pub fn at(mut self, location: Vec3) -> TriggerData {
        self.location = Some(location);
        self
    }
}

/// One occurrence of a trigger while its effects run.
pub struct Trigger<'a> {
    /// The engine.
    pub engine: &'a Arc<Engine>,
    /// The server context of the event.
    pub ctx: &'a Ctx<'a>,
    /// What happened.
    pub data: TriggerData,
    /// The item involved, lent for the call: the tool, bow, consumed or damaged item.
    pub item: Option<abi::ItemStack>,
    /// What may be changed.
    pub out: Outcome,
    /// The level of the holder whose effects run now.
    pub level: f64,
    /// The slot that provides the running holder.
    pub slot: Slot,
    /// How many chains are running inside each other.
    pub depth: u32,
}

impl<'a> Trigger<'a> {
    /// A trigger to dispatch. `out.amount` starts at the value.
    #[must_use]
    pub fn new(engine: &'a Arc<Engine>, ctx: &'a Ctx<'a>, data: TriggerData) -> Trigger<'a> {
        Trigger {
            engine,
            ctx,
            out: Outcome { amount: data.value, ..Outcome::default() },
            data,
            item: None,
            level: 1.0,
            slot: Slot::None,
            depth: 0,
        }
    }

    /// With an item.
    #[must_use]
    pub fn item(mut self, item: abi::ItemStack) -> Trigger<'a> {
        self.item = (item != abi::item_stack::EMPTY).then_some(item);
        self
    }

    /// Changes the drops now and notes the change for when they come into the world; whether it
    /// changed anything.
    pub fn change_drops(&mut self, op: DropOp) -> Result<bool> {
        let (changed, xp) = op.apply(self.engine, &mut self.out.drops)?;
        self.out.xp += xp;
        self.out.ops.push(op);
        Ok(changed)
    }

    /// The player.
    #[must_use]
    pub fn player(&self) -> soulshale_plugin::PlayerMut<'_> {
        self.ctx.player(self.data.player)
    }

    /// Where it happened: the given place, the block, the victim or the player.
    pub fn location(&self) -> Result<Vec3> {
        if let Some(at) = self.data.location {
            return Ok(at);
        }
        if let Some(block) = self.data.block {
            return Ok(util::center(block.pos));
        }
        let entity = self.data.victim.unwrap_or(self.data.player);
        Ok(self.ctx.entity(entity).location()?.pos)
    }
}

impl Vars for Trigger<'_> {
    #[allow(clippy::cast_precision_loss, reason = "levels are small")]
    fn var(&self, var: Var) -> f64 {
        let me = || self.ctx.player(self.data.player);
        let victim = || self.data.victim.map(|v| self.ctx.entity(v));
        match var {
            Var::Level => self.level,
            Var::Value => self.data.value,
            Var::VictimHealth => victim().and_then(|v| v.health().ok()).unwrap_or(0.0),
            Var::VictimMaxHealth => victim().and_then(|v| v.max_health().ok()).unwrap_or(0.0),
            Var::VictimLevel => {
                self.data.victim.and_then(|v| self.ctx.player(v).xp_level().ok()).map_or(0.0, |v| v as f64)
            }
            Var::PlayerHealth => me().health().unwrap_or(0.0),
            Var::PlayerMaxHealth => me().max_health().unwrap_or(0.0),
            Var::PlayerLevel => me().xp_level().map_or(0.0, |v| v as f64),
            Var::PlayerFood => me().food().map_or(0.0, |v| v as f64),
            Var::Distance => {
                let Some(victim) = self.data.victim else {
                    return 0.0;
                };
                let a = self.ctx.entity(self.data.player).location();
                let b = self.ctx.entity(victim).location();
                match (a, b) {
                    (Ok(a), Ok(b)) => util::distance(a.pos, b.pos),
                    _ => 0.0,
                }
            }
        }
    }

    fn placeholder(&self, name: &str) -> f64 {
        self.engine.placeholder(self.data.player, name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_bits() {
        assert!(TriggerKind::ALL.len() <= 64);
        for (i, (kind, ids)) in TriggerKind::ALL.iter().enumerate() {
            assert_eq!(*kind as usize, i);
            for id in *ids {
                assert_eq!(TriggerKind::named(id), Some(*kind), "{id}");
            }
        }
        assert_eq!(TriggerKind::named("static_40"), Some(TriggerKind::Static));
        assert_eq!(TriggerKind::named("Melee-Attack"), Some(TriggerKind::MeleeAttack));
        assert_eq!(TriggerKind::named("nope"), None);
    }

    #[test]
    fn slots() {
        assert_eq!(Slot::equipment_at(3, Some(3)), Some(Slot::MainHand));
        assert_eq!(Slot::equipment_at(3, Some(4)), None);
        assert_eq!(Slot::equipment_at(39, Some(3)), Some(Slot::Head));
        assert_eq!(Slot::Inventory(12).name(), "container.12");
        assert_eq!(Slot::Inventory(40).name(), "weapon.offhand");
        assert!(SlotSet::default().is_empty() && !SlotSet::parse("hands").unwrap().is_empty());
        let s = SlotSet::parse("9, 10, mainhand").unwrap();
        assert!(s.contains(Slot::Inventory(9)) && s.contains(Slot::MainHand));
        assert!(!s.contains(Slot::Inventory(11)) && !s.contains(Slot::OffHand));
        assert!(SlotSet::parse("armor").unwrap().contains(Slot::Feet));
        assert!(!SlotSet::parse("armor").unwrap().contains(Slot::OffHand));
        assert!(SlotSet::parse("elbow").is_err());
        let any = SlotSet::parse("any").unwrap();
        // The selected hotbar slot counts once, as its inventory slot.
        assert!(any.contains(Slot::Inventory(0)) && !any.contains(Slot::MainHand));
    }
}
