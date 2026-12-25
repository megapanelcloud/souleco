//! `SoulEco`: enchantments, talismans, skills, items and actions for Soulshale servers, with one
//! shared effects engine.
//!
//! * [`core`] reads configuration, texts, items and menus.
//! * [`engine`] compiles and runs effects.
//! * [`module`] is what every module implements, [`plugin`] ties them to the server.
//! * [`actions`] and its siblings are the modules.
//! * [`tools`] offers functions to AI agents.

pub mod actions;
pub mod core;
pub mod enchants;
pub mod engine;
pub mod items;
pub mod module;
pub mod plugin;
pub mod skills;
pub mod talismans;
pub mod tools;

soulshale_plugin::export_plugin!(concurrent plugin::SoulEco);
