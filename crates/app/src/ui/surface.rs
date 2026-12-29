//! Panels and file viewers share permission checks, process lifetime and event delivery.
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::Range,
    path::Path,
    rc::Rc,
    sync::Arc,
};

use crate::ui::keys;
use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, Entity, Focusable as _, FontWeight,
    KeystrokeEvent, ListSizingBehavior, Modifiers, MouseButton, MouseDownEvent, Render,
    ScrollHandle, SharedString, Stateful, UniformListScrollHandle, Window, div, point, prelude::*,
    px, rgb, uniform_list,
};
use pr00fview_core::domain::keymap::Command;
use pr00fview_core::{
    domain::surface::{
        Action, Block, Button, Creation, Event, Glyph, Input, Item, Layout, Place, Strokes, Table,
        Tone, Update, Value, View, column_widths, matching, row_text,
    },
    ports::surface::{PanelProgram, PanelSession},
};

mod around;
mod blocks;
mod input;
mod lifecycle;
mod lists;
mod state;
#[cfg(all(test, target_os = "linux"))]
mod tests;
mod viewer;
pub use viewer::ViewerInfo;

use blocks::*;
use state::*;

use super::{
    ReviewView,
    editor::{Editor, Pan, TextChanged},
    extensions::Runs,
    navigation::Panel,
    scrollbar::{Scrolled, scrollbar, sideways},
    settings::{zf, zpx},
    style::*,
    theme::ink,
};
use crate::language::{Language, localize, tr};

/// An extension with a panel of its own.
#[derive(Clone)]
pub struct PanelInfo {
    pub id: String,
    pub name: String,
    pub icon: Strokes,
    /// What it offers to create in the menu of the explorer.
    pub creates: Vec<Creation>,
    /// It fills part of the bar at the top, so it starts with the project.
    pub header: bool,
    /// Shipped with Pr00fview: it asks for no permission and needs no project.
    pub built_in: bool,
}

/// Bind a panel or a viewer. Only a viewer takes a project-relative file.
pub type BindPanel =
    Arc<dyn Fn(Option<&Path>, &str, Option<&Path>) -> Option<Box<dyn PanelProgram>> + Send + Sync>;

const ROW: f32 = 24.;
/// Height of an item of a list.
const ITEM: f32 = 26.;
/// Rows a long list keeps in view when there is little room.
const LEAST_ROWS: f32 = 7.;
/// Width of a character of a table, which is in the font of the code.
const CHARACTER: f32 = 7.4;

#[derive(Default)]
pub(super) struct Surfaces {
    open: HashMap<String, Surface>,
    viewer: Option<viewer::Viewer>,
    /// Starts so far: what an older one says is dropped.
    runs: usize,
    /// The main place covers the code. Opening a file takes it away; acting on the panel
    /// brings it back.
    front: bool,
    /// The field that takes the keyboard when it is drawn.
    focus: Option<Entity<Editor>>,
    /// Fields that left with another in their place, which keeps the keyboard they had.
    replaced: Vec<Replaced>,
    /// What is under the code, and the menu that is open.
    around: around::Around,
}

/// A place of one panel, known by its number among the panels.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Spot {
    panel: usize,
    place: Place,
}

/// The beginning of the names of what is drawn there.
impl std::fmt::Debug for Spot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}{}", self.place, self.panel)
    }
}

/// A field that left and the one in its place.
type Replaced = (Entity<Editor>, Entity<Editor>);

impl ReviewView {
    fn panel_info(&self, at: usize) -> Option<&PanelInfo> {
        self.services.external.panels.get(at)
    }

    /// The extension whose panel is in the side bar.
    fn surface_id(&self) -> Option<&str> {
        match self.nav.open_panel() {
            Some(Panel::Extension(at)) => self.panel_info(at).map(|p| p.id.as_str()),
            _ => None,
        }
    }

    fn surface(&self) -> Option<&Surface> {
        self.surfaces.open.get(self.surface_id()?)
    }

    fn surface_of(&self, panel: usize) -> Option<&Surface> {
        self.surfaces.open.get(&self.panel_info(panel)?.id)
    }

    fn surface_at(&mut self, panel: usize) -> Option<&mut Surface> {
        let id = self.panel_info(panel)?.id.clone();
        self.surfaces.open.get_mut(&id)
    }

    /// A place of the panel in the side bar.
    pub(super) fn spot(&self, place: Place) -> Option<Spot> {
        match self.nav.open_panel() {
            Some(Panel::Extension(panel)) => Some(Spot { panel, place }),
            _ => None,
        }
    }

    /// The main place of an extension covers the code.
    pub(super) fn surface_shown(&self) -> bool {
        self.surfaces.viewer.is_some()
            || self.surfaces.front && self.surface().is_some_and(|s| s.main.is_some())
    }

    /// Something else covers the code: its shortcuts and its bars are not on screen.
    pub(super) fn code_covered(&self) -> bool {
        self.git_view_shown() || self.surface_shown() || self.media_shown()
    }

    /// The draft is not on screen: nothing typed or saved may reach it.
    pub(super) fn draft_hidden(&self) -> bool {
        self.code_covered() && !self.git_edits_draft()
    }

    /// The code comes back. The panel stays, and what it showed too.
    pub(super) fn surface_behind(&mut self, cx: &mut Context<Self>) {
        self.close_media(cx);
        self.close_viewer(cx);
        self.surfaces.front = false;
    }

    /// The buttons of the side bar for the extensions that are on.
    pub(super) fn surface_rail(&self) -> Vec<(usize, &PanelInfo)> {
        let panels = self.services.external.panels.iter().enumerate();
        panels.filter(|(_, p)| self.active(&p.id)).collect()
    }
}
