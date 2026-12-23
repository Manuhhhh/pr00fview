//! Which extensions are on: nowhere (the default), in one project, or in every one.

use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Off,
    Project,
    Global,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Activation {
    /// On in every project.
    pub global: BTreeSet<String>,
    /// On in the open one.
    pub project: BTreeSet<String>,
}

impl Activation {
    pub fn scope(&self, id: &str) -> Scope {
        if self.global.contains(id) {
            Scope::Global
        } else if self.project.contains(id) {
            Scope::Project
        } else {
            Scope::Off
        }
    }

    pub fn active(&self, id: &str) -> bool {
        self.scope(id) != Scope::Off
    }

    /// Moves `id` to one scope, leaving the other.
    pub fn set(&mut self, id: &str, scope: Scope) {
        self.global.remove(id);
        self.project.remove(id);
        match scope {
            Scope::Off => {}
            Scope::Project => {
                self.project.insert(id.to_owned());
            }
            Scope::Global => {
                self.global.insert(id.to_owned());
            }
        }
    }
}
