//! Effects that know about enchantments themselves.

use std::cell::RefCell;
use std::sync::{Arc, Weak};

use crate::core::inv;
use crate::core::util::random_index;
use crate::enchants::{Enchants, item};
use crate::engine::effects::run;
use crate::engine::trigger::Slot;

thread_local! {
    /// The enchantment whose effects are compiled now, for `remove_this_enchant`.
    static CURRENT: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Notes the enchantment whose effects are compiled next; an empty key for none.
pub fn compiling(key: &str) {
    CURRENT.with(|c| key.clone_into(&mut c.borrow_mut()));
}

/// Registers this group.
pub fn register(enchants: &Arc<Enchants>) {
    let engine = &enchants.engine;
    // Takes the enchantment that has this effect off its item: for those that work once.
    engine.register_effect("remove_this_enchant", |args| {
        let key = CURRENT.with(|c| c.borrow().clone());
        if key.is_empty() {
            args.note("this works only in an enchantment");
            return None;
        }
        run(move |t| {
            if t.slot == Slot::None {
                return Ok(false);
            }
            let stack = inv::get(t.ctx, t.data.player, t.slot)?;
            let mut list = item::read(&stack);
            let before = list.len();
            item::set(&mut list, &key, 0);
            if list.len() == before {
                return Ok(false);
            }
            item::write(&stack, &list)?;
            inv::set(t.ctx, t.data.player, t.slot, &stack)?;
            Ok(true)
        })
    });
    // Puts a random enchantment on the held item.
    let module: Weak<Enchants> = Arc::downgrade(enchants);
    engine.register_effect("apply_random_enchant", move |args| {
        let mut names = |key| {
            let list = args.node(key).strings();
            list.iter().map(|n| n.to_ascii_lowercase()).collect::<Vec<_>>()
        };
        let (kinds, rarities, ids) = (names("types"), names("rarities"), names("enchants"));
        let unsafely = args.bool("allow_unsafe", false);
        let module = module.clone();
        run(move |t| {
            let Some(module) = module.upgrade() else {
                return Ok(false);
            };
            let live = module.live();
            let stack = inv::get(t.ctx, t.data.player, Slot::MainHand)?;
            if stack.is_empty() {
                return Ok(false);
            }
            let has = item::read(&stack);
            let among = |list: &[String], id: &str| list.is_empty() || list.iter().any(|n| n == id);
            let possible: Vec<_> = live
                .book
                .all
                .iter()
                .filter(|e| among(&kinds, &e.kind.id) && among(&rarities, &e.rarity.id) && among(&ids, &e.id))
                .filter(|e| live.knows(e) && (unsafely || live.applies(e, &stack, &has)))
                .collect();
            let Some(e) = possible.get(random_index(possible.len())) else {
                return Ok(false);
            };
            let level = 1 + random_index(live.max_level(e) as usize);
            let mut list = has;
            list.retain(|(k, _)| !e.required.iter().any(|r| r.remove && r.key == *k));
            item::set(&mut list, &e.key, u32::try_from(level).unwrap_or(1));
            item::write(&stack, &list)?;
            inv::set(t.ctx, t.data.player, Slot::MainHand, &stack)?;
            Ok(true)
        })
    });
}
