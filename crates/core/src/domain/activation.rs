//! Which extensions are on: nowhere (the default), in one project, or in every one. Those
//! that only bring data are on in every project until they are moved.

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
    /// Data extensions that are no longer on in every project.
    pub withheld: BTreeSet<String>,
}

const DATA: &str = "data:";

/// The id a data extension is moved by. No program can have it, whatever the folder is called.
pub fn data_id(folder: &str) -> String {
    format!("{DATA}{folder}")
}

impl Activation {
    pub fn scope(&self, id: &str) -> Scope {
        if self.global.contains(id) {
            Scope::Global
        } else if self.project.contains(id) {
            Scope::Project
        } else if id.starts_with(DATA) && !self.withheld.contains(id) {
            Scope::Global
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
        self.withheld.remove(id);
        if scope != Scope::Global && id.starts_with(DATA) {
            self.withheld.insert(id.to_owned());
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_data_extension_is_on_everywhere_until_it_is_moved() {
        let (mut here, id) = (Activation::default(), data_id("dotnet"));
        assert_eq!(here.scope(&id), Scope::Global);
        assert_eq!(here.scope("dotnet"), Scope::Off, "a program is not");

        here.set(&id, Scope::Project);
        assert_eq!(here.scope(&id), Scope::Project);
        // Another project shares all but the project's own list.
        let elsewhere = Activation {
            project: BTreeSet::new(),
            ..here.clone()
        };
        assert_eq!(elsewhere.scope(&id), Scope::Off);

        here.set(&id, Scope::Off);
        assert_eq!(here.scope(&id), Scope::Off);
        here.set(&id, Scope::Global);
        assert_eq!(here.scope(&id), Scope::Global);
        assert!(here.withheld.is_empty());
    }
}
