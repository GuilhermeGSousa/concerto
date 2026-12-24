//! Worlds written in [Lorewright](https://github.com/ABostrom/lorewright) as an asset a game can query.
//!
//! [`LoreImporter`] turns the `.lore` file of `lorewright export concerto` into one
//! [`LoreDatabase`], which holds every note with its traits, fields, links and text. A
//! [`LoreQuery`], built in Rust or parsed from Lorewright's own query text, finds notes in it.

mod database;
mod importer;
mod parse;
mod plugin;
mod query;
mod select;

pub use database::{LoreAudience, LoreDatabase, LoreNote};
pub use importer::LoreImporter;
pub use parse::LoreQueryError;
pub use plugin::LorewrightPlugin;
pub use query::LoreQuery;
