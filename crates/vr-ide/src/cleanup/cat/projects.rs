//! Build output of the user's projects (02_plan-cleanup.md §2 rows `cargo_targets` and
//! `node_modules`). Row DC5 fills this in; until then it lists nothing and cleans nothing.

use super::{Category, Cx, Item, Listing, Outcome};
use crate::cleanup::log::Log;
use crate::cleanup::throttle::Throttle;

/// The project categories.
pub struct Projects;

/// The ids this module owns, in the registry's order.
pub const IDS: [&str; 2] = ["cargo_targets", "node_modules"];

impl Category for Projects {
    fn ids(&self) -> &'static [&'static str] {
        &IDS
    }

    fn scan(&self, _: &Cx, _: &mut Throttle, _: &mut Log) -> Vec<Listing> {
        Vec::new()
    }

    fn clean(&self, _: &Cx, _: &Item, _: &mut Throttle, _: &mut Log) -> Outcome {
        Outcome::Refused("project build output is not cleaned yet".into())
    }
}
