//! Language tool caches (02_plan-cleanup.md §2 rows `cargo_registry` .. `yarn_cache`), each
//! cleaned only through the tool's own command. Row DC4 fills this in; until then it lists
//! nothing and cleans nothing.

use super::{Category, Cx, Item, Listing, Outcome};
use crate::cleanup::log::Log;
use crate::cleanup::throttle::Throttle;

/// The tool cache categories.
pub struct Tools;

/// The ids this module owns, in the registry's order.
pub const IDS: [&str; 7] = [
    "cargo_registry",
    "gradle",
    "go_cache",
    "pip_cache",
    "npm_cache",
    "pnpm_store",
    "yarn_cache",
];

impl Category for Tools {
    fn ids(&self) -> &'static [&'static str] {
        &IDS
    }

    fn scan(&self, _: &Cx, _: &mut Throttle, _: &mut Log) -> Vec<Listing> {
        Vec::new()
    }

    fn clean(&self, _: &Cx, _: &Item, _: &mut Throttle, _: &mut Log) -> Outcome {
        Outcome::Refused("tool caches are not cleaned yet".into())
    }
}
