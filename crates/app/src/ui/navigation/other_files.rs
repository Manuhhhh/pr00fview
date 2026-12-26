//! The explorer while a terminal of another worktree is shown: its files, to read.
use super::files::{Row, Tree, ranked};
use super::*;

#[derive(Default)]
pub(super) struct OtherFiles {
    /// The worktree the listing belongs to.
    folder: Option<PathBuf>,
    /// `None` until read.
    files: Option<Result<Vec<PathBuf>, String>>,
    tree: Tree,
    expanded: HashSet<PathBuf>,
    rows: Vec<Row>,
    list: gpui::UniformListScrollHandle,
    query: String,
    /// The folder being read: a slow read is waited for rather than joined by another.
    reading: Option<PathBuf>,
}

impl OtherFiles {
    pub(super) fn rebuild(&mut self, query: &str) {
        self.query = query.to_owned();
        self.rows.clear();
        let files = self.files.as_ref().and_then(|f| f.as_ref().ok());
        if query.trim().is_empty() {
            self.tree.rows(&self.expanded, 0, &mut self.rows);
        } else if let Some(files) = files {
            self.rows = ranked(files, query)
                .into_iter()
                .map(|path| Row {
                    path,
                    depth: 0,
                    folder: false,
                })
                .collect();
        }
    }
}

impl Navigator {
    /// The worktree listed by the explorer beside a terminal of another one.
    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::ui) fn other_listing(&self) -> Option<(&Path, &[PathBuf])> {
        let files = self.other.files.as_ref()?.as_ref().ok()?;
        Some((self.other.folder.as_deref()?, files))
    }
}

impl ReviewView {
    /// Reads the files of the other worktree while the explorer shows them.
    pub(in crate::ui) fn load_other_files(&mut self, cx: &mut Context<Self>) {
        if !self.nav.shows(Panel::Files) || self.other_tree().is_none() {
            return;
        }
        let Some(folder) = self.terminal_folder().map(Path::to_owned) else {
            return;
        };
        if self.nav.other.reading.as_ref() == Some(&folder) {
            return;
        }
        self.nav.other.reading = Some(folder.clone());
        let service = self.services.navigation.clone();
        let read = folder.clone();
        let job = cx
            .background_executor()
            .spawn(async move { service.files(&read).map_err(|e| e.to_string()) });
        cx.spawn(async move |this, cx| {
            let files = job.await;
            this.update(cx, |v, cx| {
                let other = &mut v.nav.other;
                // Another worktree was shown meanwhile.
                if other.reading.as_ref() != Some(&folder) {
                    return;
                }
                other.reading = None;
                let same = other.folder.as_ref() == Some(&folder);
                if same && other.files.as_ref() == Some(&files) {
                    return;
                }
                if !same {
                    other.expanded.clear();
                    other.list = Default::default();
                }
                other.tree = Tree::new(files.as_deref().unwrap_or_default());
                other.folder = Some(folder);
                other.files = Some(files);
                let query = other.query.clone();
                other.rebuild(&query);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Nothing here writes: editing needs that worktree open.
    pub(super) fn other_files(&self, at: usize, cx: &mut Context<Self>) -> Div {
        let other = &self.nav.other;
        // What was read of another folder is never listed under this name.
        let read = other.folder.as_deref() == self.terminal_folder();
        let message = match &other.files {
            Some(Err(e)) if read => Some(localize!(
                "No se pudieron leer los archivos: {e}",
                "Could not read the files: {e}"
            )),
            Some(Ok(_)) if read && other.rows.is_empty() && !other.query.trim().is_empty() => {
                Some(tr("Sin coincidencias", "No matches").to_string())
            }
            Some(Ok(_)) if read => None,
            _ => Some(tr("Leyendo archivos…", "Reading files…").to_string()),
        };
        let name = self.selector.trees.get(at).map(Self::tree_name);
        let count = if read { other.rows.len() } else { 0 };
        let line = |text: String| {
            div()
                .px(zpx(12.))
                .py(zpx(4.))
                .text_color(rgb(ink::muted()))
                .child(text)
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .text_size(zpx(12.))
            .child(line(localize!(
                "Archivos del worktree {}, solo lectura",
                "Files of worktree {}, read-only",
                name.unwrap_or_default()
            )))
            .children(message.map(line))
            .child(
                div().flex_1().min_h_0().child(
                    gpui::uniform_list(
                        "other-files",
                        count,
                        cx.processor(|v, range: std::ops::Range<usize>, _, cx| {
                            range.filter_map(|i| v.other_file_row(i, cx)).collect()
                        }),
                    )
                    .track_scroll(&other.list)
                    .size_full(),
                ),
            )
            .child(
                menu_entry(
                    "other-files-open",
                    tr("Abrir este worktree", "Open this worktree"),
                    true,
                )
                .on_click(cx.listener(move |v, _, _, cx| v.choose_worktree(at, cx))),
            )
    }

    fn other_file_row(&self, index: usize, cx: &mut Context<Self>) -> Option<gpui::Stateful<Div>> {
        let other = &self.nav.other;
        let item = other.rows.get(index)?;
        let (path, folder) = (item.path.clone(), item.folder);
        // A search lists whole paths, the tree only names.
        let name = match other.query.trim().is_empty() {
            true => path.file_name().unwrap_or(path.as_os_str()),
            false => path.as_os_str(),
        };
        let name = name.to_string_lossy().into_owned();
        let mark = match (folder, other.expanded.contains(&path)) {
            (false, _) => "",
            (true, true) => "▾",
            (true, false) => "▸",
        };
        Some(
            row()
                .id(("other-file", index))
                .w_full()
                .h(zpx(22.))
                .pl(zpx(12. + 12. * item.depth as f32))
                .pr(zpx(12.))
                .gap(zpx(4.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ink::selected())))
                .child(div().flex_none().w(zpx(10.)).child(mark))
                .child(div().flex_1().min_w_0().truncate().child(name))
                .on_click(cx.listener(move |v, _, _, cx| {
                    let other = &mut v.nav.other;
                    if folder {
                        if !other.expanded.remove(&path) {
                            other.expanded.insert(path.clone());
                        }
                        let query = other.query.clone();
                        other.rebuild(&query);
                        cx.notify();
                    } else if let Some(root) = other.folder.clone() {
                        v.open_diff_file(root, path.clone(), cx);
                    }
                })),
        )
    }
}
