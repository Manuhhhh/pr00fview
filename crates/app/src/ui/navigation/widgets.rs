use super::*;
use crate::ui::new_terminal::Plus;
use crate::ui::terminals::ABOVE_WORKSPACES;
use crate::ui::theme::ink;
use crate::ui::theme::{self, Face};
use gpui::{AnyElement, relative};

/// One click target for both keys. Keep the normal label for other bindings.
fn quick_open() -> gpui::Stateful<Div> {
    let Some(letter) = keys::quick_letter() else {
        let label = keys::label(Command::GoToFile);
        let label = if label.is_empty() {
            tr("Ir a…", "Go to…").into()
        } else {
            label
        };
        return small_button("quick-open", label, true);
    };
    let keycap = |width| {
        row()
            .justify_center()
            .w(zpx(width))
            .h(zpx(20.))
            .rounded(zpx(4.))
            .border_1()
            .border_color(rgb(ink::border()))
            .bg(rgb(ink::page()))
    };
    let space = div()
        .w(zpx(16.))
        .h(zpx(5.))
        .border_l_1()
        .border_r_1()
        .border_b_1()
        .border_color(rgb(ink::white()));
    row()
        .id("quick-open")
        .flex_none()
        .gap(zpx(3.))
        .p(zpx(2.))
        .rounded(zpx(4.))
        .text_color(rgb(ink::white()))
        .text_size(zpx(11.))
        .line_height(zpx(16.))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(ink::selected())))
        .active(|s| s.bg(rgb(ink::hover_strong())))
        .tooltip(|_, cx| cx.new(|_| Hint(tr("Ir a un archivo", "Go to file"))).into())
        .items_center()
        .child(keycap(30.).child(space))
        .child(div().text_color(rgb(ink::muted())).child("+"))
        .child(keycap(20.).child(letter))
}

/// One line of a patch, colored by its sign; plain when `patch` is off.
pub(super) fn patch_line(line: &SharedString, patch: bool) -> Div {
    let state = match line.chars().next().filter(|_| patch) {
        Some('+') => Some(ink::green()),
        Some('-') => Some(ink::red()),
        Some('@') => Some(ink::blue()),
        _ => None,
    };
    // The signs stay visible on whatever background was chosen.
    let color = state.map_or(theme::editor().text, |color| {
        theme::legible(color, theme::surface(ink::panel()))
    });
    row()
        .min_h(zpx(theme::text_line(21.)))
        .px(zpx(12.))
        .gap(zpx(12.))
        .text_color(rgb(color))
        .child(div().min_w_0().flex_1().child(line.clone()))
}

fn note(message: &str) -> Div {
    div()
        .px(zpx(12.))
        .py(zpx(6.))
        .text_size(zpx(12.))
        .text_color(rgb(ink::muted()))
        .child(message.to_owned())
}

fn quick_path(path: &Path, query: &str) -> gpui::StyledText {
    let label = path.to_string_lossy().replace('\\', "/");
    let spans = files::match_ranges(&label, query).into_iter().map(|range| {
        (
            range,
            gpui::HighlightStyle {
                color: Some(rgb(ink::matched()).into()),
                font_weight: Some(FontWeight::BOLD),
                ..Default::default()
            },
        )
    });
    gpui::StyledText::new(label).with_highlights(spans)
}

/// The file name, then its folder. In little room the folder gives way first; the name is
/// only cut when it does not fit alone.
pub(super) fn path_line(path: &Path) -> Div {
    row()
        .min_w_0()
        .gap(zpx(8.))
        .child(
            div().flex_none().max_w_full().truncate().child(
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            ),
        )
        .when_some(path.parent(), |el, dir| {
            el.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(zpx(11.))
                    .text_color(rgb(ink::muted()))
                    .child(dir.display().to_string()),
            )
        })
}

impl ReviewView {
    pub(in crate::ui) fn search_box(
        &self,
        field: Field,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let input = self.nav.field(field);
        let empty = input.read(cx).text().is_empty();
        let focus = input.focus_handle(cx);
        row()
            .id(("search-box", field as usize))
            .min_w_0()
            .flex_1()
            .h(zpx(30.))
            .px(zpx(7.))
            .gap(zpx(6.))
            .border_1()
            .border_color(rgb(ink::border()))
            .rounded(zpx(4.))
            .bg(rgb(ink::page()))
            .cursor_text()
            .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&focus, cx))
            .child(icon(Icon::Search, ink::muted()))
            .child(
                div()
                    .relative()
                    .min_w_0()
                    .flex_1()
                    .h(zpx(20.))
                    .line_height(zpx(20.))
                    .overflow_hidden()
                    .when(empty, |el| {
                        el.child(
                            div()
                                .absolute()
                                .left(zpx(2.))
                                .right_0()
                                .truncate()
                                .text_color(rgb(ink::muted()))
                                .text_size(zpx(12.))
                                .child(label),
                        )
                    })
                    .child(input.clone()),
            )
            .when(!empty, |el| {
                el.child(
                    row()
                        .id(("clear", field as usize))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(ink::selected())))
                        .active(|s| s.bg(rgb(ink::hover_strong())))
                        .on_click(cx.listener(move |v, _, _, cx| v.nav.clear(field, cx)))
                        .child(icon(Icon::Close, ink::text())),
                )
            })
    }

    /// Shows a sidebar panel, or hides it when it is the one shown.
    pub(in crate::ui) fn toggle_panel(
        &mut self,
        panel: Panel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.nav.panel = (self.nav.panel != Some(panel)).then_some(panel);
        window.focus(&self.focus, cx);
        match self.nav.panel {
            Some(Panel::Projects) => self.focus_projects(window, cx),
            Some(Panel::Terminals) => self.place_terminals(cx),
            Some(Panel::Git) => self.open_git(cx),
            Some(Panel::Files) => self.load_other_files(cx),
            Some(Panel::Extension(at)) => self.open_surface(at, cx),
            Some(Panel::Search) => {
                window.focus(&self.nav.field(Field::Code).focus_handle(cx), cx);
                self.search_code(self.nav.query(Field::Code, cx).to_owned(), cx);
            }
            _ => {}
        }
        cx.notify();
    }

    pub(in crate::ui) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.show_settings(cx);
    }

    pub(in crate::ui) fn rail(&self, collapsed: bool, cx: &mut Context<Self>) -> Div {
        div()
            .flex_none()
            .flex()
            .flex_col()
            .w(zpx(layout::RAIL))
            .bg(rgb(ink::panel()))
            .border_r_1()
            .border_color(rgb(ink::line()))
            .children(
                [
                    (Panel::Files, Icon::Files, tr("Explorador", "Explorer")),
                    (Panel::Git, Icon::Git, tr("Cambios de Git", "Git changes")),
                    (
                        Panel::Search,
                        Icon::Search,
                        tr("Buscar en el proyecto", "Search project"),
                    ),
                    (
                        Panel::Extensions,
                        Icon::Extensions,
                        tr("Extensiones", "Extensions"),
                    ),
                ]
                .map(|(panel, glyph, label)| {
                    let active = self.nav.panel == Some(panel);
                    row()
                        .id(label)
                        .h(zpx(44.))
                        .justify_center()
                        .border_l_2()
                        .border_color(rgb(if active { ink::white() } else { ink::panel() }))
                        .when(active, |el| el.bg(rgb(ink::selected())))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(ink::hover())))
                        .active(|s| s.bg(rgb(ink::hover_strong())))
                        .tooltip(move |_, cx| cx.new(|_| Hint(label)).into())
                        .on_click(
                            cx.listener(move |v, _, window, cx| v.toggle_panel(panel, window, cx)),
                        )
                        .child(icon(
                            glyph,
                            if active { ink::white() } else { ink::muted() },
                        ))
                }),
            )
            .children(
                self.surface_rail()
                    .into_iter()
                    .map(|(at, info)| self.surface_button(at, info, cx))
                    .collect::<Vec<_>>(),
            )
            .map(|el| match collapsed || self.side.sliding {
                true => el.child(self.fading_rail(cx)),
                false => el.child(div().flex_1()),
            })
            .child(self.projects_button(cx))
            .when(settings::sessions_view().has_panel(), |el| {
                el.child(self.terminals_button(cx))
            })
            .child(self.settings_button(cx))
    }

    fn projects_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.nav.panel == Some(Panel::Projects);
        row()
            .id("projects-button")
            .size(zpx(40.))
            .flex_none()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::selected())))
            .active(|s| s.bg(rgb(ink::hover_strong())))
            .tooltip(|_, cx| cx.new(|_| Hint(tr("Proyectos", "Projects"))).into())
            .when(active, |el| el.bg(rgb(ink::selected())))
            .on_click(cx.listener(|v, _, w, cx| v.toggle_panel(Panel::Projects, w, cx)))
            .child(icon(Icon::Projects, ink::text()))
    }

    fn terminals_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.nav.panel == Some(Panel::Terminals);
        row()
            .id("terminals-button")
            .size(zpx(40.))
            .flex_none()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::selected())))
            .active(|s| s.bg(rgb(ink::hover_strong())))
            .tooltip(|_, cx| cx.new(|_| Hint(tr("Sesiones", "Sessions"))).into())
            .when(active, |el| el.bg(rgb(ink::selected())))
            .on_click(cx.listener(|v, _, w, cx| v.toggle_panel(Panel::Terminals, w, cx)))
            .child(icon(Icon::Terminal, ink::text()))
    }

    fn settings_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        row()
            .id("settings")
            .size(zpx(40.))
            .flex_none()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::selected())))
            .active(|s| s.bg(rgb(ink::hover_strong())))
            .tooltip(|_, cx| cx.new(|_| Hint(tr("Configuración", "Settings"))).into())
            .when(self.nav.shows(Panel::Settings), |el| {
                el.bg(rgb(ink::selected()))
            })
            .on_click(cx.listener(|v, _, w, cx| {
                w.focus(&v.focus, cx);
                v.toggle_settings(cx);
            }))
            .child(icon(Icon::Settings, ink::text()))
    }

    pub(in crate::ui) fn narrow_sidebar(
        &self,
        width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .absolute()
            .inset_0()
            .left(zpx(layout::RAIL))
            .occlude()
            .flex()
            .child(self.sidebar(width, cx))
            .child(
                div()
                    .id("hide-panel")
                    .flex_1()
                    .bg(rgba(ink::shade_light()))
                    .on_click(cx.listener(|v, _, w, cx| {
                        v.nav.panel = None;
                        w.focus(&v.focus, cx);
                        cx.notify();
                    })),
            )
    }

    pub(in crate::ui) fn sidebar(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let panel = self.nav.panel.or(self.side.panel).unwrap_or(Panel::Files);
        let label: SharedString = match panel {
            Panel::Projects => tr("Proyectos", "Projects").into(),
            Panel::Files => tr("Explorador", "Explorer").into(),
            Panel::Git => tr("Cambios de Git", "Git changes").into(),
            Panel::Search => tr("Buscar", "Search").into(),
            Panel::Extensions => tr("Extensiones", "Extensions").into(),
            Panel::Terminals => tr("Sesiones", "Sessions").into(),
            Panel::Settings => tr("Configuración", "Settings").into(),
            Panel::Extension(at) => self.surface_title(at),
        };
        let own = matches!(panel, Panel::Extension(_));
        div()
            .flex_none()
            .flex()
            .flex_col()
            .w(px(width))
            .overflow_hidden()
            .bg(rgb(ink::panel()))
            .child(
                row()
                    .px(zpx(12.))
                    .flex_none()
                    .h(zpx(44.))
                    .gap(zpx(6.))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(label),
                    )
                    .when(panel == Panel::Files, |el| {
                        el.child(
                            quick_open().on_click(cx.listener(|v, _, w, cx| v.show_picker(w, cx))),
                        )
                    })
                    .when(panel == Panel::Terminals, |el| {
                        el.child(
                            plus_button("panel-new-terminal", tr("Nueva sesión", "New session"))
                                .on_click(cx.listener(|v, e: &gpui::ClickEvent, w, cx| {
                                    v.press_plus(Plus::Session, e.position(), w, cx)
                                })),
                        )
                    })
                    .when(panel == Panel::Settings, |el| {
                        el.child(
                            div()
                                .id("hide-settings-bar")
                                .p(zpx(4.))
                                .rounded(zpx(4.))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(ink::selected())))
                                .tooltip(|_, cx| {
                                    cx.new(|_| Hint(tr("Ocultar barra", "Hide sidebar"))).into()
                                })
                                .child(icon(Icon::Left, ink::muted()))
                                .on_click(cx.listener(|v, _, w, cx| {
                                    w.focus(&v.focus, cx);
                                    v.toggle_settings(cx);
                                })),
                        )
                    })
                    .children(match panel {
                        Panel::Extension(_) => self
                            .spot(pr00fview_core::domain::surface::Place::Side)
                            .map(|spot| self.surface_actions(spot, cx))
                            .unwrap_or_default(),
                        _ => Vec::new(),
                    })
                    .when_some(
                        match panel {
                            Panel::Extension(at) => self.surface_restart(at, cx),
                            _ => None,
                        },
                        |el, button| el.child(button),
                    )
                    .when(
                        !own && !matches!(
                            panel,
                            Panel::Projects | Panel::Files | Panel::Settings | Panel::Terminals
                        ),
                        |el| {
                            // The changes follow the disk by themselves: an icon is enough.
                            let button = match panel {
                                Panel::Git | Panel::Extensions => div()
                                    .id("refresh")
                                    .p(zpx(4.))
                                    .rounded(zpx(4.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(ink::selected())))
                                    .active(|s| s.bg(rgb(ink::hover_strong())))
                                    .when(panel == Panel::Extensions, |el| {
                                        el.tooltip(|_, cx| {
                                            let hint =
                                                tr("Buscar actualizaciones", "Check for updates");
                                            cx.new(|_| Hint(hint)).into()
                                        })
                                    })
                                    .child(icon(Icon::Refresh, ink::muted())),
                                _ => small_button(
                                    "refresh",
                                    tr("Actualizar", "Refresh").into(),
                                    true,
                                ),
                            };
                            el.child(button.on_click(cx.listener(move |v, _, _, cx| {
                                match panel {
                                    Panel::Git => {
                                        v.load_changes(cx);
                                        if v.terminals.shown {
                                            v.load_terminal_diff(cx);
                                        }
                                    }
                                    Panel::Extensions => {
                                        v.load_extension_prefs(cx);
                                        v.check_releases(true, cx);
                                    }
                                    _ => v.index_files(cx),
                                }
                                cx.notify();
                            })))
                        },
                    ),
            )
            .when(
                !own && !matches!(panel, Panel::Projects | Panel::Git),
                |el| {
                    let (field, label) = match panel {
                        Panel::Files => (Field::Files, tr("Buscar archivos", "Find files")),
                        Panel::Extensions => (
                            Field::Extensions,
                            tr("Buscar extensiones", "Search extensions"),
                        ),
                        Panel::Settings => {
                            (Field::Settings, tr("Buscar ajustes", "Search settings"))
                        }
                        Panel::Terminals => {
                            (Field::Terminals, tr("Buscar sesiones", "Search sessions"))
                        }
                        _ => (Field::Code, tr("Buscar en el proyecto", "Search project")),
                    };
                    el.child(
                        row()
                            .flex_none()
                            .px(zpx(10.))
                            .pb(zpx(8.))
                            .child(self.search_box(field, label, cx)),
                    )
                },
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    // The terminals panel has no block below to make way for.
                    .map(|el| match panel {
                        Panel::Terminals => el.min_h_0(),
                        _ => el.min_h(zpx(ABOVE_WORKSPACES)),
                    })
                    .child(match panel {
                        Panel::Projects => self.projects_panel(cx),
                        Panel::Terminals => self.terminals_panel(cx),
                        Panel::Files => self.file_tree(cx),
                        Panel::Git => self.changes(cx),
                        Panel::Search => self.hits(cx),
                        Panel::Extensions => self.extensions_panel(cx),
                        Panel::Settings => self.settings_categories(cx),
                        Panel::Extension(at) => self.surface_panel(at, cx),
                    }),
            )
            // The terminals panel lists them all already.
            .when(
                panel != Panel::Terminals && settings::sessions_view().has_list(),
                |el| el.child(self.terminal_block(cx)),
            )
    }

    fn file_tree(&self, cx: &mut Context<Self>) -> Div {
        if let Some(at) = self.other_tree() {
            return self.other_files(at, cx);
        }
        let verdicts = self
            .session
            .visible(self.activity, self.draft_modified(cx))
            .into_owned();
        let filtered = !self.nav.query(Field::Files, cx).trim().is_empty();
        // Read on every frame, so it follows the content while the tree scrolls.
        let receiver = self
            .nav
            .explorer
            .drag
            .as_ref()
            .filter(|d| d.active)
            .and_then(|_| self.nav.drop_folder_at(self.nav.explorer.drag_at()?));
        let into_root = receiver.as_ref().is_some_and(|f| f.as_os_str().is_empty());
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .track_focus(&self.nav.explorer.focus)
            .border_1()
            .border_color(rgb(if into_root { ink::blue() } else { ink::panel() }))
            .when(into_root, |el| el.bg(rgb(ink::drop_root())))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _, _, _| v.nav.explorer.keep = true),
            )
            .on_mouse_down_out(cx.listener(|v, _, _, _| v.nav.explorer.keep = false))
            // A narrow sidebar hides these events from the window.
            .on_mouse_move(cx.listener(Self::drag_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, e: &gpui::MouseUpEvent, _, cx| v.release_drag(e.position, cx)),
            )
            // Rows stop the press, so this is the empty area: the project root.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|v, e: &gpui::MouseDownEvent, w, cx| {
                    v.open_explorer_menu(None, e.position, w, cx)
                }),
            )
            .when(!self.nav.files_note.is_empty(), |el| {
                el.child(note(&self.nav.files_note))
            })
            .when(self.nav.rows.is_empty() && filtered, |el| {
                el.child(note(tr("Sin coincidencias", "No matches")))
            })
            .child(
                div().flex_1().min_h_0().child(
                    list(
                        self.nav.tree_list.clone(),
                        cx.processor(move |v, i: usize, _, cx| {
                            let Some(item) = v.nav.rows.get(i) else {
                                return div().into_any_element();
                            };
                            let path = item.path.clone();
                            let folder = item.folder;
                            let depth = item.depth;
                            if v.nav
                                .explorer
                                .naming
                                .as_ref()
                                .is_some_and(|n| n.row() == path)
                            {
                                return v.naming_row(depth, folder, cx).into_any_element();
                            }
                            let open = v.nav.expanded.contains(&path);
                            let receives = receiver
                                .as_ref()
                                .is_some_and(|r| !r.as_os_str().is_empty() && path.starts_with(r));
                            let (menu_path, pressed) = (path.clone(), path.clone());
                            let index = v.nav.targets.get(&path).copied();
                            let active = v.editor.as_ref().zip(v.root.as_ref()).is_some_and(
                                |(draft, root)| {
                                    draft.path.strip_prefix(root).ok() == Some(path.as_path())
                                },
                            );
                            let coverage = index
                                .filter(|_| {
                                    has_contracts(&v.targets) && v.native_contracts_enabled()
                                })
                                .and_then(|index| v.row_coverage(index, &verdicts));
                            let action = path.clone();
                            div()
                                .id(("tree", i))
                                .pl(zpx(8. + 13. * depth.min(8) as f32))
                                .pr(zpx(6.))
                                .py(zpx(5.))
                                .when(active, |el| {
                                    el.bg(rgb(ink::selected()))
                                        .text_color(rgb(ink::white()))
                                        .font_weight(FontWeight::SEMIBOLD)
                                })
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(ink::hover_soft())))
                                // The folder that receives stands out from what it holds.
                                .border_l_4()
                                .border_color(gpui::rgba(0))
                                .when(receives, |el| {
                                    el.bg(rgb(ink::drop_over())).border_color(rgb(ink::blue()))
                                })
                                .when(receiver.as_deref() == Some(path.as_path()), |el| {
                                    el.bg(rgb(ink::dragged())).text_color(rgb(ink::white()))
                                })
                                .when(v.dragged().is_some(), |el| {
                                    el.cursor(gpui::CursorStyle::ClosedHand)
                                })
                                .when(v.dragged() == Some(path.as_path()), |el| el.opacity(0.4))
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |v, e: &gpui::MouseDownEvent, w, cx| {
                                        cx.stop_propagation();
                                        let target = Some((menu_path.clone(), folder));
                                        v.open_explorer_menu(target, e.position, w, cx)
                                    }),
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |v, e: &gpui::MouseDownEvent, _, _| {
                                        v.press_row(pressed.clone(), e.position)
                                    }),
                                )
                                .on_click(cx.listener(move |v, _, w, cx| {
                                    // The end of a drag is not a click.
                                    if v.dragging() {
                                        return;
                                    }
                                    if folder {
                                        v.toggle_folder(action.clone(), cx);
                                        w.focus(&v.nav.explorer.focus, cx);
                                    } else {
                                        if w.viewport_size().width < zpx(620.) {
                                            v.nav.panel = None;
                                            // A hidden tree cannot hold the keyboard.
                                            v.nav.explorer.keep = false;
                                        }
                                        v.browse(action.clone(), None, cx);
                                    }
                                }))
                                .child(
                                    row()
                                        .gap(zpx(5.))
                                        .when(folder, |el| {
                                            el.child(icon(
                                                if open { Icon::Next } else { Icon::Closed },
                                                ink::text(),
                                            ))
                                        })
                                        .when(!folder && !filtered, |el| el.pl(zpx(21.)))
                                        .child(if folder {
                                            folder_icon(&path)
                                        } else {
                                            file_icon(&path)
                                        })
                                        .when_some(
                                            coverage.as_ref().and_then(file_tint),
                                            |el, color| el.text_color(rgb(color)),
                                        )
                                        .child(if filtered {
                                            path_line(&path)
                                        } else {
                                            div().min_w_0().truncate().child(
                                                path.file_name()
                                                    .unwrap_or_default()
                                                    .to_string_lossy()
                                                    .into_owned(),
                                            )
                                        }),
                                )
                                .into_any_element()
                        }),
                    )
                    .size_full(),
                ),
            )
    }

    /// The row where a name is typed, with why it was refused below it.
    fn naming_row(&self, depth: usize, folder: bool, cx: &mut Context<Self>) -> Div {
        let error = self
            .nav
            .explorer
            .naming
            .as_ref()
            .and_then(|n| n.error.clone());
        let input = self.nav.explorer.name_input().clone();
        div()
            .w_full()
            .pl(zpx(8. + 13. * depth.min(8) as f32))
            .pr(zpx(6.))
            .child(
                row()
                    .gap(zpx(5.))
                    .child(icon(
                        if folder { Icon::Folder } else { Icon::File },
                        ink::muted(),
                    ))
                    .child(
                        div()
                            .id("explorer-name")
                            .flex_1()
                            .min_w_0()
                            .h(zpx(22.))
                            .line_height(zpx(20.))
                            .overflow_hidden()
                            .border_1()
                            .border_color(rgb(if error.is_some() {
                                ink::red()
                            } else {
                                ink::blue()
                            }))
                            .on_mouse_down_out(cx.listener(|v, _, _, cx| v.cancel_naming(cx)))
                            .child(input),
                    ),
            )
            .when_some(error, |el, error| {
                el.child(
                    div()
                        .text_size(zpx(11.))
                        .text_color(rgb(ink::red()))
                        .child(error),
                )
            })
    }

    pub(in crate::ui) fn init_git_button(
        &self,
        folder: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Div {
        div().px(zpx(12.)).pt(zpx(8.)).flex().child(
            small_button(
                "init-git",
                tr("Inicializar Git", "Initialize Git").into(),
                true,
            )
            .on_click(cx.listener(move |v, _, _, cx| {
                if let Some(folder) = folder.clone() {
                    v.init_git(folder, cx);
                }
            })),
        )
    }

    fn hits(&self, cx: &mut Context<Self>) -> Div {
        let files = self.nav.results.len();
        let matches: usize = self.nav.results.iter().map(|hit| hit.matches.len()).sum();
        let total = localize!(
            "{matches} coincidencias en {files} archivos",
            "{matches} matches in {files} files"
        );
        let status = if self.nav.query(Field::Code, cx).is_empty() {
            tr(
                "Buscá texto en los archivos guardados.",
                "Search text in saved files.",
            )
            .into()
        } else if self.nav.searching && files == 0 {
            tr("Buscando…", "Searching…").into()
        } else if self.nav.searching {
            localize!("{total} · buscando…", "{total} · searching…")
        } else if files == 0 {
            tr("Sin coincidencias", "No matches").into()
        } else {
            total
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(note(&status))
            .child(
                list(
                    self.nav.results_list.clone(),
                    cx.processor(|v, i: usize, _, cx| {
                        let Some(&(file, line)) = v.nav.result_rows.get(i) else {
                            return div().into_any_element();
                        };
                        match (v.nav.results.get(file), line) {
                            (Some(hit), None) => v.hit_row(file, hit, cx),
                            (Some(hit), Some(line)) => v.match_row(file, hit, line, cx),
                            (None, _) => div().into_any_element(),
                        }
                    }),
                )
                .flex_1(),
            )
    }

    /// A file of the search results, with how often it matches. A click lists its lines.
    fn hit_row(&self, file: usize, hit: &Hit, cx: &mut Context<Self>) -> AnyElement {
        let chevron = if self.nav.open_hits.contains(&hit.path) {
            "▾"
        } else {
            "▸"
        };
        row()
            .id(("hit", file))
            .px(zpx(12.))
            .py(zpx(6.))
            .gap(zpx(6.))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::selected())))
            .child(
                div()
                    .flex_none()
                    .w(zpx(10.))
                    .text_color(rgb(ink::muted()))
                    .child(chevron),
            )
            .child(file_icon(&hit.path))
            .child(path_line(&hit.path))
            .child(
                row()
                    .flex_none()
                    .ml_auto()
                    .gap(zpx(4.))
                    .text_size(zpx(12.))
                    .text_color(rgb(ink::muted()))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(ink::amber()))
                            .child(hit.matches.len().to_string()),
                    )
                    .child(if hit.matches.len() == 1 {
                        tr("coincidencia", "match")
                    } else {
                        tr("coincidencias", "matches")
                    }),
            )
            .on_click(cx.listener(move |v, _, _, cx| v.toggle_hit(file, cx)))
            .into_any_element()
    }

    /// One match under its file: its line, then the text with the word marked.
    fn match_row(
        &self,
        file: usize,
        hit: &Hit,
        index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(found) = hit.matches.get(index) else {
            return div().into_any_element();
        };
        let (path, number, column) = (hit.path.clone(), found.number, found.column.clone());
        // Only the word is marked, never the row: filled for the one last opened.
        let chosen = self.nav.chosen_match == Some((file, index));
        let mark = gpui::HighlightStyle {
            color: Some(rgb(if chosen { ink::page() } else { ink::amber() }).into()),
            background_color: chosen.then(|| rgb(ink::amber()).into()),
            font_weight: Some(FontWeight::BOLD),
            ..Default::default()
        };
        let covered = settings::env_hidden() && is_dotenv(&hit.path);
        let (text, at) = match covered {
            true => Match {
                line: mask_fragment(&found.line).into(),
                ..found.clone()
            }
            .snippet(),
            false => found.snippet(),
        };
        let snippet = gpui::StyledText::new(text).with_highlights([(at, mark)]);
        let place = localize!("Línea {number}", "Line {number}");
        div()
            .id(gpui::SharedString::from(format!("hit-{file}-{index}")))
            .pl(zpx(34.))
            .pr(zpx(12.))
            .py(zpx(5.))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::selected())))
            .child(
                div()
                    .text_size(zpx(11.))
                    .text_color(rgb(ink::muted()))
                    .child(place),
            )
            .child(
                div()
                    .truncate()
                    .text_size(zpx(13.))
                    .font_family(self.mono)
                    .child(snippet),
            )
            .on_click(cx.listener(move |v, _, w, cx| {
                v.nav.chosen_match = Some((file, index));
                if w.viewport_size().width < zpx(620.) {
                    v.nav.panel = None;
                }
                v.browse_match(path.clone(), number, column.clone(), cx)
            }))
            .into_any_element()
    }

    pub(in crate::ui) fn navigation_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let overlay = div()
            .id("overlay")
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .bg(rgba(ink::shade()))
            .on_click(cx.listener(|v, _, w, cx| {
                v.nav.preview = None;
                v.nav.quick = None;
                w.focus(&v.focus, cx);
                cx.notify();
            }));
        let surface = div()
            .id("surface")
            .flex()
            .flex_col()
            .bg(rgb(ink::panel()))
            .border_1()
            .border_color(rgb(ink::surface_edge()))
            .rounded(zpx(6.))
            .overflow_hidden()
            .on_click(|_, _, cx| cx.stop_propagation());
        if let Some(paths) = &self.nav.quick {
            return Some(
                overlay
                    .pt(relative(0.08))
                    .child(
                        surface
                            .w(relative(0.9))
                            .max_w(zpx(610.))
                            .h(relative(0.78))
                            .max_h(zpx(400.))
                            .child(row().flex_none().p(zpx(10.)).child(self.search_box(
                                Field::Picker,
                                tr("Buscar por nombre o ruta", "Find by name or path"),
                                cx,
                            )))
                            .when(paths.is_empty(), |el| {
                                el.child(note(tr("Sin coincidencias", "No matches")))
                            })
                            .child(
                                div().flex_1().min_h_0().child(
                                    list(
                                        self.nav.quick_list.clone(),
                                        cx.processor(|v, i: usize, _, cx| {
                                            let Some(path) = v
                                                .nav
                                                .quick
                                                .as_ref()
                                                .and_then(|paths| paths.get(i))
                                                .cloned()
                                            else {
                                                return div().into_any_element();
                                            };
                                            row()
                                                .id(("quick", i))
                                                .gap(zpx(8.))
                                                .px(zpx(14.))
                                                .py(zpx(5.))
                                                .cursor_pointer()
                                                .hover(|s| s.bg(rgb(ink::selected())))
                                                .when(v.nav.chosen == i, |el| {
                                                    el.bg(rgb(ink::active()))
                                                        .text_color(rgb(ink::white()))
                                                })
                                                .w_full()
                                                .child(file_icon(&path))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .font_family(v.mono)
                                                        .child(quick_path(
                                                            &path,
                                                            v.nav.query(Field::Picker, cx),
                                                        )),
                                                )
                                                .on_click(cx.listener(move |v, _, _, cx| {
                                                    v.browse(path.clone(), None, cx)
                                                }))
                                                .into_any_element()
                                        }),
                                    )
                                    .size_full(),
                                ),
                            )
                            .child(note(&localize!(
                                "{} {}     ↑ ↓  Mover     Enter  Abrir     Esc  Cerrar",
                                "{} {}     ↑ ↓  Move     Enter  Open     Esc  Close",
                                paths.len(),
                                if paths.len() == 1 {
                                    tr("archivo", "file")
                                } else {
                                    tr("archivos", "files")
                                }
                            ))),
                    )
                    .into_any_element(),
            );
        }
        let p = self.nav.preview.as_ref()?;
        Some(
            overlay
                .items_center()
                .child(
                    surface
                        .w(relative(0.9))
                        .h(relative(0.88))
                        .child(
                            row()
                                .flex_none()
                                .h(zpx(44.))
                                .px(zpx(14.))
                                .gap(zpx(10.))
                                .border_b_1()
                                .border_color(rgb(ink::line()))
                                .child(file_icon(&p.path))
                                .child(
                                    div()
                                        .flex_1()
                                        .truncate()
                                        .child(p.path.display().to_string()),
                                )
                                .child(note(if p.patch {
                                    tr("Diff de Git", "Git diff")
                                } else {
                                    tr("Solo lectura", "Read only")
                                }))
                                .when(!p.deleted && p.patch, |el| {
                                    let (root, path) = (p.root.clone(), p.path.clone());
                                    el.child(
                                        small_button(
                                            "edit-diff",
                                            tr("Abrir archivo", "Open file").into(),
                                            true,
                                        )
                                        .on_click(
                                            cx.listener(move |v, _, _, cx| {
                                                v.nav.preview = None;
                                                v.open_diff_file(root.clone(), path.clone(), cx);
                                            }),
                                        ),
                                    )
                                })
                                .child(
                                    small_button(
                                        "close-preview",
                                        tr("Cerrar · Esc", "Close · Esc").into(),
                                        true,
                                    )
                                    .on_click(cx.listener(
                                        |v, _, _, cx| {
                                            v.nav.preview = None;
                                            cx.notify();
                                        },
                                    )),
                                ),
                        )
                        .child(
                            self.text_surface(ink::panel(), div().flex_1().min_h_0())
                                .font_family(theme::family(Face::Text, self.mono))
                                .text_size(zpx(theme::text_size(13.)))
                                .line_height(zpx(theme::text_line(20.)))
                                .child(
                                    list(
                                        p.list.clone(),
                                        cx.processor(|v, i: usize, _, _| {
                                            let Some(p) = &v.nav.preview else {
                                                return div().into_any_element();
                                            };
                                            let covered = p.covered.as_ref();
                                            let covered =
                                                covered.filter(|_| settings::env_hidden());
                                            let lines = covered.unwrap_or(&p.lines);
                                            let Some(line) = lines.get(i) else {
                                                return div().into_any_element();
                                            };
                                            patch_line(line, p.patch).into_any_element()
                                        }),
                                    )
                                    .size_full(),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}
