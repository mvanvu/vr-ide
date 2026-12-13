//! Saved SSH connections: the data model, the store, the secret store and the connection
//! lifecycle. Each submodule is filled by its own task; `model` is the contract the rest builds on.

pub mod actions;
pub mod askpass;
pub mod askpass_child;
pub mod attempt;
pub mod connector;
pub mod lifecycle;
pub mod model;
pub mod registry;
pub mod secret_store;
pub mod store;

#[cfg(test)]
mod flow_err_tests;
#[cfg(test)]
mod flow_form_tests;
#[cfg(test)]
mod flow_tab_tests;

use std::time::Instant;

use crate::app::App;

/// The window's saved-connection state (filled by the registry and attempt modules).
#[derive(Debug, Default)]
pub struct Ssh {
    pub registry: registry::Registry,
    /// The add / edit connection form and its requests to the owner (UI spec S3).
    pub form: crate::commands::ssh_form::FormState,
    /// The SSH dialogs' answers and the dialogs waiting for the screen (S4, S5, S7, S8, S9).
    pub dialogs: crate::commands::ssh_dialogs::State,
    /// What the actions keep between passes: the store read, the tests, the questions asked.
    pub actions: actions::Work,
}

/// One pass of the background loop for saved connections.
pub fn tick(app: &mut App, now: Instant) {
    registry::tick(app, now);
    lifecycle::tick(app, now);
    actions::tick(app, now);
}
