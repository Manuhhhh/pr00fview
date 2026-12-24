//! Extensions installed, changed or removed while the window is open are taken up without
//! starting again. A program that changed loses its permission: it stops, and asks for it.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use gpui::Context;
use pr00fview_core::{
    domain::{
        activation::{Activation, data_id},
        icons::IconSet,
        palette::Palette,
    },
    ports::execution::Execution,
};

use super::{External, ReviewView, appearance, navigation::Panel, style, theme};

/// A number for each extension folder; another one once something in it changes.
pub type Stamp = BTreeMap<PathBuf, u64>;

/// Everything the installed extensions bring.
pub struct LoadedExtensions {
    /// What their folders held before the rest was read.
    pub stamp: Stamp,
    /// The folders of the data extensions left out, as they are not on.
    pub off: BTreeSet<String>,
    pub external: External,
    pub execution: Option<Arc<dyn Execution>>,
    pub palettes: Vec<Palette>,
    pub icons: IconSet,
    /// Puts their grammars in use.
    pub grammars: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// Where the installed extensions are read from. Both functions block and run nothing.
#[derive(Clone)]
pub struct ExtensionSource {
    /// What the window opened with.
    pub seen: Stamp,
    pub off: BTreeSet<String>,
    pub stamp: Arc<dyn Fn() -> Stamp + Send + Sync>,
    pub load: Arc<dyn Fn(&Activation) -> LoadedExtensions + Send + Sync>,
}

/// How often their folders are looked at.
const LOOK_EVERY: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 2_000 });

/// Stands for a folder that was read while something wrote in it: no look finds this number, see `extension_watch`.
const HALF_WRITTEN: u64 = 0;

/// The folders that are not as they were.
fn changed(before: &Stamp, after: &Stamp) -> BTreeSet<PathBuf> {
    let folders = before.keys().chain(after.keys());
    folders
        .filter(|f| before.get(*f) != after.get(*f))
        .cloned()
        .collect()
}

impl ReviewView {
    /// Notices what an agent, a terminal or another window does to the installed extensions.
    pub(super) fn watch_extensions(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.services.extensions.clone() else {
            return;
        };
        (self.ext.seen, self.ext.off) = (source.seen, source.off);
        cx.spawn(async move |this, cx| {
            let mut before: Option<Stamp> = None;
            loop {
                cx.background_executor().timer(LOOK_EVERY).await;
                let look = source.stamp.clone();
                let now = cx.background_executor().spawn(async move { look() }).await;
                // One that is not the same after a while may be half written: it waits, alone.
                let restless = before.as_ref().map(|before| changed(before, &now));
                let open = this.update(cx, |v, cx| {
                    let Some(restless) = restless else {
                        return;
                    };
                    let mut settled = changed(&v.ext.seen, &now).into_iter();
                    let ready = settled.any(|folder| !restless.contains(&folder));
                    v.ext.restless = restless;
                    if ready && !v.ext.reloading {
                        v.reload_extensions(cx);
                    }
                });
                if open.is_err() {
                    return;
                }
                before = Some(now);
            }
        })
        .detach();
    }

    /// Reads the installed extensions again, off the GPUI thread.
    pub(super) fn reload_extensions(&mut self, cx: &mut Context<Self>) {
        let Some(source) = &self.services.extensions else {
            return;
        };
        let (load, activation) = (source.load.clone(), self.ext.activation.clone());
        self.ext.reloading = true;
        self.ext.reload_epoch += 1;
        let epoch = self.ext.reload_epoch;
        let job = cx
            .background_executor()
            .spawn(async move { load(&activation) });
        cx.spawn(async move |this, cx| {
            let loaded = job.await;
            this.update(cx, |v, cx| {
                if v.ext.reload_epoch == epoch {
                    v.ext.reloading = false;
                    v.take_extensions(loaded, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Reads them again when some data extension was turned on or off since.
    pub(super) fn reload_moved(&mut self, cx: &mut Context<Self>) {
        let packs = self.services.external.appearances.iter();
        // As `load` tells them, or it would be asked again without end.
        let off = packs.filter(|p| !self.ext.activation.active(&data_id(&p.folder)));
        let off: BTreeSet<String> = off.map(|p| p.folder.clone()).collect();
        if off != self.ext.off {
            self.reload_extensions(cx);
        }
    }

    fn take_extensions(&mut self, mut loaded: LoadedExtensions, cx: &mut Context<Self>) {
        // One still being written keeps running, and is read again once it settles or is gone.
        let restless = &self.ext.restless;
        // A program goes by the name of its folder.
        let changed: BTreeSet<String> = changed(&self.ext.seen, &loaded.stamp)
            .iter()
            .filter(|folder| !restless.contains(*folder))
            .filter_map(|f| Some(f.file_name()?.to_string_lossy().into_owned()))
            .collect();
        for folder in restless {
            loaded.stamp.insert(folder.clone(), HALF_WRITTEN);
        }
        (self.ext.seen, self.ext.off) = (loaded.stamp, loaded.off);
        self.ext.removed.clear();
        if self
            .ext
            .confirming
            .as_ref()
            .is_some_and(|id| changed.contains(id))
        {
            // The second press would allow something else than the first one showed.
            self.ext.confirming = None;
        }

        // What runs is the old program, and the permission was for its old files.
        for id in &changed {
            self.stop_server(id, cx);
            self.stop_surface(id, cx);
        }
        self.cancel_lint();

        let old = self.services.clone();
        let mut services = (*old).clone();
        services.external = loaded.external;
        services.execution = loaded.execution;
        self.services = Arc::new(services);

        // A panel is known by its place, and the places moved.
        let panels = &self.services.external.panels;
        let moved = |panel: Option<Panel>| match panel {
            Some(Panel::Extension(at)) => {
                let was = old.external.panels.get(at);
                let now = was.and_then(|was| panels.iter().position(|p| p.id == was.id));
                Some(now.map_or(Panel::Files, Panel::Extension))
            }
            other => other,
        };
        self.nav.panel = moved(self.nav.panel);
        self.nav.before_settings = moved(self.nav.before_settings);
        self.side.panel = moved(self.side.panel);
        self.surface_changed(&changed, cx);

        let chosen = theme::palettes().1;
        for problem in theme::set_palettes(loaded.palettes) {
            eprintln!("pr00fview: extension ignored: {problem}");
        }
        appearance::recolor_with(chosen.as_deref());
        style::set_installed_icons(loaded.icons);
        if let Some(put_in_use) = loaded.grammars {
            put_in_use();
        }

        self.lsp_open(cx);
        self.check_tools(cx);
        self.apply_activation(cx);
    }
}
