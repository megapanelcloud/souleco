//! What a slot of the bag costs.

use super::*;

/// What a slot costs.
pub(super) struct Price {
    pub(super) value: Num,
    pub(super) levels: bool,
    pub(super) currency: String,
    pub(super) display: String,
}

/// `%slot%` in a price.
pub(super) struct SlotNumber(f64);

impl Vars for SlotNumber {
    fn var(&self, _var: Var) -> f64 {
        0.0
    }
    fn placeholder(&self, name: &str) -> f64 {
        if name == "slot" { self.0 } else { 0.0 }
    }
}

impl Price {
    pub(super) fn read(node: &Node) -> Price {
        let kind = node.str_or("type", "coins").trim().to_ascii_lowercase();
        let levels = matches!(kind.as_str(), "l" | "levels" | "xplevels" | "explevels");
        let main = matches!(kind.as_str(), "coins" | "$");
        Price {
            value: node.get("value").text().and_then(|v| Num::parse(&v).ok()).unwrap_or_default(),
            levels,
            currency: if main || levels { String::new() } else { kind },
            display: node.str_or("display", "%value%"),
        }
    }

    /// What is wrong with the configured price.
    pub(super) fn wrong(&self, node: &Node) -> Option<String> {
        if matches!(self.currency.as_str(), "xp" | "exp" | "experience") {
            return Some("bag.upgrade.price: experience points are not supported, use `levels`".into());
        }
        let text = node.get("value").text()?;
        Num::parse(&text).err().map(|e| format!("bag.upgrade.price: `{text}`: {e}"))
    }

    pub(super) fn of(&self, slot: u32) -> f64 {
        self.value.eval(&SlotNumber(f64::from(slot))).max(0.0)
    }

    pub(super) fn show(&self, slot: u32) -> String {
        text::fill_with(&self.display, &[("value", &nice(self.of(slot)))])
    }

    /// Takes the price of a slot; false when the player cannot pay.
    pub(super) fn pay(&self, ctx: &Ctx<'_>, player: Uuid, slot: u32) -> Result<bool> {
        let price = self.of(slot);
        if price <= 0.0 {
            return Ok(true);
        }
        if !self.levels {
            return Ok(Economy::available() && Economy::withdraw(player, &self.currency, price)?.is_done());
        }
        #[allow(clippy::cast_possible_truncation, reason = "saturates")]
        let price = price.ceil() as i64;
        let p = ctx.player(player);
        let left = p.xp_level()?.saturating_sub(price);
        if left < 0 {
            return Ok(false);
        }
        p.set_xp_level(left)?;
        Ok(true)
    }
}
