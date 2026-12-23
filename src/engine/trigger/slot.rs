//! Slots of a player.

/// Where a holder sits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Slot {
    /// Nowhere in particular (skills, actions).
    #[default]
    None,
    /// The main hand.
    MainHand,
    /// The off hand.
    OffHand,
    /// The feet.
    Feet,
    /// The legs.
    Legs,
    /// The chest.
    Chest,
    /// The head.
    Head,
    /// A slot of the inventory (0 to 40).
    Inventory(u8),
}

impl Slot {
    /// The slots that hold equipment, in the server's order.
    pub const EQUIPMENT: [Slot; 6] =
        [Slot::MainHand, Slot::OffHand, Slot::Feet, Slot::Legs, Slot::Chest, Slot::Head];

    /// The equipment slot an inventory number is, with the number of the held one.
    #[must_use]
    pub fn equipment_at(number: u8, held: Option<u32>) -> Option<Slot> {
        match number {
            36 => Some(Slot::Feet),
            37 => Some(Slot::Legs),
            38 => Some(Slot::Chest),
            39 => Some(Slot::Head),
            40 => Some(Slot::OffHand),
            n if held == Some(u32::from(n)) => Some(Slot::MainHand),
            _ => None,
        }
    }

    /// The name the server uses, as in `/item`.
    #[must_use]
    pub fn name(self) -> String {
        match self {
            Slot::None => String::new(),
            Slot::MainHand => "weapon.mainhand".to_owned(),
            Slot::OffHand | Slot::Inventory(40) => "weapon.offhand".to_owned(),
            Slot::Feet | Slot::Inventory(36) => "armor.feet".to_owned(),
            Slot::Legs | Slot::Inventory(37) => "armor.legs".to_owned(),
            Slot::Chest | Slot::Inventory(38) => "armor.chest".to_owned(),
            Slot::Head | Slot::Inventory(39) => "armor.head".to_owned(),
            Slot::Inventory(n) => format!("container.{n}"),
        }
    }
}

/// A set of slots, as `slot: mainhand` or `slot: "9, 10, mainhand"` name it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SlotSet {
    /// Equipment slots, bit i for `Slot::EQUIPMENT[i]`.
    pub equipment: u8,
    /// Inventory slots 0 to 40.
    pub inventory: u64,
}

impl SlotSet {
    /// Parses a slot setting; unknown names give an error.
    pub fn parse(text: &str) -> std::result::Result<SlotSet, String> {
        let mut set = SlotSet::default();
        for name in text.split([',', ' ']).map(str::trim).filter(|n| !n.is_empty()) {
            match name.to_ascii_lowercase().as_str() {
                "mainhand" | "hand" => set.equipment |= 1,
                "offhand" => set.equipment |= 2,
                "hands" => set.equipment |= 3,
                "boots" | "feet" => set.equipment |= 4,
                "leggings" | "legs" => set.equipment |= 8,
                "chestplate" | "chest" => set.equipment |= 16,
                "helmet" | "head" => set.equipment |= 32,
                "armor" => set.equipment |= 60,
                "any" => {
                    set.equipment |= 62;
                    set.inventory |= (1 << 36) - 1;
                }
                other => match other.parse::<u8>() {
                    Ok(n) if n <= 40 => set.inventory |= 1 << n,
                    _ => return Err(format!("`{other}` is no slot")),
                },
            }
        }
        Ok(set)
    }

    /// Whether it has no slot.
    #[must_use]
    pub fn is_empty(self) -> bool {
        self == SlotSet::default()
    }

    /// Whether it has a slot.
    #[must_use]
    pub fn contains(self, slot: Slot) -> bool {
        match slot {
            Slot::None => false,
            Slot::Inventory(n) => n < 64 && self.inventory & (1 << n) != 0,
            other => Slot::EQUIPMENT
                .iter()
                .position(|s| *s == other)
                .is_some_and(|i| self.equipment & (1 << i) != 0),
        }
    }

    /// Both together.
    #[must_use]
    pub fn union(self, other: SlotSet) -> SlotSet {
        SlotSet { equipment: self.equipment | other.equipment, inventory: self.inventory | other.inventory }
    }
}
