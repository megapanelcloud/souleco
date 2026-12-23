//! Sounds, boss bars and titles.

use super::*;

/// A configured sound.
#[derive(Clone, Debug, Default)]
pub struct Sound {
    pub(super) id: String,
    pub(super) source: u32,
    pub(super) volume: f32,
    pub(super) pitch: f32,
}

impl Sound {
    #[allow(clippy::cast_possible_truncation, reason = "clamped")]
    pub(super) fn parse(node: &Node, at: &str, notes: &mut Vec<String>) -> Option<Sound> {
        if !node.bool_or("enabled", true) {
            return None;
        }
        let name = node.str_or("sound", "");
        let Some(id) = sound_id(&name) else {
            notes.push(format!("{at}: there is no sound `{name}`"));
            return None;
        };
        let source = match node.str_or("category", "player").to_ascii_lowercase().as_str() {
            "master" => sound_source::MASTER,
            "music" => sound_source::MUSIC,
            "record" | "records" => sound_source::RECORD,
            "weather" => sound_source::WEATHER,
            "block" | "blocks" => sound_source::BLOCK,
            "hostile" => sound_source::HOSTILE,
            "neutral" => sound_source::NEUTRAL,
            _ => sound_source::PLAYER,
        };
        Some(Sound {
            id,
            source,
            volume: node.f64_or("volume", 1.0).clamp(0.0, 16.0) as f32,
            pitch: node.f64_or("pitch", 1.0).clamp(0.5, 2.0) as f32,
        })
    }

    /// Plays it for one player.
    pub fn play(&self, player: soulshale_plugin::Player) {
        if let Ok(at) = player.position() {
            let _ = player.sound(&self.id, self.source, at.pos, self.volume, self.pitch);
        }
    }
}

/// The boss bar of gained experience.
#[derive(Clone, Debug)]
pub struct Bar {
    /// Its text.
    pub format: String,
    /// Its color.
    pub color: BarColor,
    /// Its style.
    pub style: BarStyle,
    /// How long it stays, in ticks.
    pub ticks: u64,
}

impl Bar {
    pub(super) fn parse(node: &Node, notes: &mut Vec<String>) -> Option<Bar> {
        if !node.bool_or("enabled", false) {
            return None;
        }
        let at = "skills/config.yml, skills.gain-xp.boss-bar";
        let color = match node.str_or("color", "blue").to_ascii_lowercase().as_str() {
            "pink" => BarColor::Pink,
            "blue" => BarColor::Blue,
            "red" => BarColor::Red,
            "green" => BarColor::Green,
            "yellow" => BarColor::Yellow,
            "purple" => BarColor::Purple,
            "white" => BarColor::White,
            other => {
                notes.push(format!("{at}: `{other}` is no color of a boss bar"));
                BarColor::Blue
            }
        };
        let style = match node.str_or("style", "solid").to_ascii_lowercase().as_str() {
            "solid" | "progress" => BarStyle::Progress,
            "segmented_6" | "notched_6" => BarStyle::Notched6,
            "segmented_10" | "notched_10" => BarStyle::Notched10,
            "segmented_12" | "notched_12" => BarStyle::Notched12,
            "segmented_20" | "notched_20" => BarStyle::Notched20,
            other => {
                notes.push(format!("{at}: `{other}` is no style of a boss bar"));
                BarStyle::Progress
            }
        };
        let ticks = u64::try_from(node.i64_or("duration", 2500) / 50).unwrap_or(0);
        Some(Bar { format: node.str_or("format", ""), color, style, ticks: ticks.clamp(1, 1200) })
    }
}

/// The title of a new level.
#[derive(Clone, Debug)]
pub struct Title {
    /// The big line.
    pub title: String,
    /// The small line.
    pub subtitle: String,
    /// Ticks to fade in, stay and fade out.
    pub times: [i32; 3],
}

/// The permanent action bar.
#[derive(Default)]
pub struct Hud {
    /// Its text.
    pub format: String,
    /// Whether players need a permission to see it.
    pub permission: bool,
    /// Where it is off.
    pub off: Worlds,
}
