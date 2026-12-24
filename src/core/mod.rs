//! Building blocks every module shares: configuration ([`yaml`], [`files`]), expressions
//! ([`expr`]), texts ([`text`]), item strings ([`lookup`]), menus ([`gui`]) and small helpers.

pub mod expr;
pub mod files;
pub mod gui;
pub mod i18n;
pub mod inv;
pub mod lang;
pub mod lent;
pub mod lookup;
pub mod recipes;
pub mod rest;
pub mod snbt;
pub mod text;
pub mod util;
pub mod yaml;
