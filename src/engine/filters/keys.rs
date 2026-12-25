//! Registry keys the filters need.

use super::*;

/// The registry keys filters and conditions compare with, resolved once.
pub struct Keys {
    /// `player`.
    pub player: Key,
    /// `water`.
    pub water: Key,
    /// `item`: an item lying in the world.
    pub item: Key,
    /// `trident`.
    pub trident: Key,
    /// `arrow`, `spectral_arrow`.
    pub arrows: [Key; 2],
    /// `bow`.
    pub bow: Key,
    /// `shield`.
    pub shield: Key,
    /// `farmland`.
    pub farmland: Key,
    /// The damage type `thorns`.
    pub thorns: Key,
    /// Plants that fall when the block below breaks.
    pub falling: [Key; 7],
    pub(super) air: [Key; 3],
    pub(super) bosses: [Key; 4],
    pub(super) monsters: std::sync::OnceLock<(FastSet<Key>, FastSet<Key>)>,
    pub(super) unblockable: std::sync::OnceLock<FastSet<Key>>,
    pub(super) ages: Vec<(Key, u8)>,
}

impl Keys {
    /// Resolves the names; works in `load`.
    pub fn resolve() -> Result<Keys> {
        let key = |n: &str| Key::of(&format!("minecraft:{n}"));
        let mut ages = Vec::new();
        for (name, age) in [
            ("wheat", 7u8),
            ("carrots", 7),
            ("potatoes", 7),
            ("beetroots", 3),
            ("nether_wart", 3),
            ("cocoa", 2),
            ("sweet_berry_bush", 3),
            ("torchflower_crop", 1),
            ("pitcher_crop", 4),
            ("chorus_flower", 5),
        ] {
            ages.push((key(name)?, age));
        }
        Ok(Keys {
            player: key("player")?,
            water: key("water")?,
            item: key("item")?,
            trident: key("trident")?,
            arrows: [key("arrow")?, key("spectral_arrow")?],
            bow: key("bow")?,
            shield: key("shield")?,
            farmland: key("farmland")?,
            thorns: key("thorns")?,
            falling: [
                key("sugar_cane")?,
                key("bamboo")?,
                key("cactus")?,
                key("kelp_plant")?,
                key("chorus_plant")?,
                key("twisting_vines_plant")?,
                key("weeping_vines_plant")?,
            ],
            air: [key("air")?, key("cave_air")?, key("void_air")?],
            bosses: [key("ender_dragon")?, key("wither")?, key("elder_guardian")?, key("warden")?],
            monsters: std::sync::OnceLock::new(),
            unblockable: std::sync::OnceLock::new(),
            ages,
        })
    }

    /// Whether a block is air.
    #[must_use]
    pub fn is_air(&self, block: Key) -> bool {
        self.air.contains(&block)
    }

    /// Whether an entity type counts as a boss.
    #[must_use]
    pub fn is_boss(&self, kind: Key) -> bool {
        self.bosses.contains(&kind)
    }

    /// The last growth stage of a crop.
    #[must_use]
    pub fn max_age(&self, block: Key) -> Option<u8> {
        self.ages.iter().find(|(k, _)| *k == block).map(|(_, a)| *a)
    }

    /// Whether no shield helps against a damage type.
    #[must_use]
    pub fn bypasses_shield(&self, damage: Key) -> bool {
        let tag = || crate::core::lookup::tag_keys("minecraft:damage_type", "bypasses_shield");
        self.unblockable.get_or_init(|| tag().unwrap_or_default().into_iter().collect()).contains(&damage)
    }

    pub(super) fn groups(&self) -> &(FastSet<Key>, FastSet<Key>) {
        self.monsters.get_or_init(|| {
            let mut monsters = FastSet::default();
            let mut animals = FastSet::default();
            for name in soulshale_plugin::registry_entries("minecraft:entity_type").unwrap_or_default() {
                let Ok(key) = Key::of(&name) else {
                    continue;
                };
                match soulshale_plugin::raw::data::entity_type(key.raw()).map(|i| i.category) {
                    Ok(soulshale_plugin::abi::data::mob_category::MONSTER) => {
                        monsters.insert(key);
                    }
                    Ok(soulshale_plugin::abi::data::mob_category::CREATURE) => {
                        animals.insert(key);
                    }
                    _ => {}
                }
            }
            (monsters, animals)
        })
    }

    /// Whether an entity type is a monster.
    #[must_use]
    pub fn is_monster(&self, kind: Key) -> bool {
        self.groups().0.contains(&kind)
    }

    /// Whether an entity type is an animal.
    #[must_use]
    pub fn is_animal(&self, kind: Key) -> bool {
        self.groups().1.contains(&kind)
    }
}

/// The blocks named by `blocks` filters next to a `player_placed` filter: only those are worth
/// remembering when a player places them. A `player_placed` filter without `blocks` asks about
/// any block, so then all of them are.
#[must_use]
pub fn tracked_blocks(node: &Node) -> Tracked {
    let mut out = Tracked::default();
    collect_tracked(node, &mut out);
    out
}

pub(super) fn collect_tracked(node: &Node, out: &mut Tracked) {
    match node {
        Node::List(entries) => entries.iter().for_each(|n| collect_tracked(n, out)),
        Node::Map(entries) => {
            for key in ["filters", "filter"] {
                let filters = node.get(key);
                if filters.has("player_placed") || filters.has("not_player_placed") {
                    let blocks = filters.get("blocks").strings();
                    out.all |= blocks.is_empty();
                    for name in blocks {
                        if let Some(tag) = name.strip_prefix('#') {
                            let tag = tag.strip_prefix("blocks_").unwrap_or(tag);
                            out.blocks.extend(tag_keys("minecraft:block", tag).unwrap_or_default());
                        } else {
                            out.blocks.extend(Key::of(&namespaced(name.trim_start_matches('*'))).ok());
                        }
                    }
                }
            }
            entries.iter().for_each(|(_, n)| collect_tracked(n, out));
        }
        _ => {}
    }
}
