use super::*;
use crate::ui::theme::ink;
use crate::ui::theme::{self, Face};
use crate::ui::windows::WindowRef;
use gpui::{AnyElement, relative};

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
            Some(Panel::Git) => self.open_git(cx),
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
        self.show_settings_window(cx);
        self.nav.font_list = None;
        self.nav.look.close();
        self.confirm_clear = false;
        cx.notify();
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
            .map(|el| match collapsed || self.side.sliding {
                true => el.child(self.fading_rail(cx)),
                false => el.child(div().flex_1()),
            })
            .child(self.settings_button(cx))
    }

    fn settings_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        row()
            .id("settings")
            .size(zpx(40.))
            .flex_none()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::selected())))
            .tooltip(|_, cx| cx.new(|_| Hint(tr("Configuración", "Settings"))).into())
            .on_click(cx.listener(|v, _, w, cx| v.open_settings(w, cx)))
            .child(icon(Icon::Settings, ink::text()))
    }

    /// Settings, where a file would be.
    pub(in crate::ui) fn settings_view(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        div()
            .id("settings-scroll")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div().flex().justify_center().child(
                    div()
                        .w_full()
                        .max_w(zpx(720.))
                        .child(self.language_settings(cx)),
                ),
            )
            .into_any_element()
    }

    fn language_settings(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .p(zpx(18.))
            .gap(zpx(20.))
            .child(
                row()
                    .gap(zpx(10.))
                    .child(icon(Icon::Settings, ink::text()))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr("Configuración", "Settings")),
                    )
                    .child(
                        row()
                            .id("close-settings")
                            .size(zpx(24.))
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(ink::selected())))
                            .on_click(cx.listener(|v, _, w, cx| {
                                v.close_file(WindowRef::Settings, cx);
                                v.close_color_input(w, cx);
                            }))
                            .child(icon(Icon::Close, ink::muted())),
                    ),
            )
            .child(
                row()
                    .gap(zpx(12.))
                    .child(div().flex_1().child(tr("Idioma", "Language")))
                    .child(
                        row()
                            .p(zpx(3.))
                            .bg(rgb(ink::page()))
                            .rounded(zpx(5.))
                            .children(
                                [
                                    (Language::Spanish, "Español"),
                                    (Language::English, "English"),
                                ]
                                .map(|(lang, name)| {
                                    let selected = Language::current() == lang;
                                    div()
                                        .id(lang.code())
                                        .px(zpx(12.))
                                        .line_height(zpx(28.))
                                        .rounded(zpx(4.))
                                        .when(selected, |el| {
                                            el.bg(rgb(ink::active())).text_color(rgb(ink::white()))
                                        })
                                        .when(!selected && !self.saving_language, |el| {
                                            el.cursor_pointer()
                                                .hover(|s| s.bg(rgb(ink::selected())))
                                                .on_click(cx.listener(move |v, _, _, cx| {
                                                    v.choose_language(lang, cx)
                                                }))
                                        })
                                        .child(name)
                                }),
                            ),
                    ),
            )
            .child(
                row()
                    .gap(zpx(12.))
                    .child(div().flex_1().child(tr("Líneas largas", "Long lines")))
                    .child(
                        row()
                            .p(zpx(3.))
                            .bg(rgb(ink::page()))
                            .rounded(zpx(5.))
                            .children(
                                [
                                    (false, "lines-scroll", tr("Desplazar", "Scroll")),
                                    (true, "lines-wrap", tr("Ajustar", "Wrap")),
                                ]
                                .map(|(wrap, id, name)| {
                                    let selected = settings::wrapped() == wrap;
                                    div()
                                        .id(id)
                                        .px(zpx(12.))
                                        .line_height(zpx(28.))
                                        .rounded(zpx(4.))
                                        .when(selected, |el| {
                                            el.bg(rgb(ink::active())).text_color(rgb(ink::white()))
                                        })
                                        .when(!selected, |el| {
                                            el.cursor_pointer()
                                                .hover(|s| s.bg(rgb(ink::selected())))
                                                .on_click(cx.listener(move |v, _, _, cx| {
                                                    v.choose_wrap(wrap, cx)
                                                }))
                                        })
                                        .child(name)
                                }),
                            ),
                    ),
            )
            .child(
                row()
                    .gap(zpx(12.))
                    .child(div().flex_1().child(tr("Archivos ocultos", "Hidden files")))
                    .child(
                        row()
                            .p(zpx(3.))
                            .bg(rgb(ink::page()))
                            .rounded(zpx(5.))
                            .children(
                                [
                                    (false, "hidden-hide", tr("Ocultar", "Hide")),
                                    (true, "hidden-show", tr("Mostrar", "Show")),
                                ]
                                .map(|(show, id, name)| {
                                    let selected = settings::hidden_files() == show;
                                    div()
                                        .id(id)
                                        .px(zpx(12.))
                                        .line_height(zpx(28.))
                                        .rounded(zpx(4.))
                                        .when(selected, |el| {
                                            el.bg(rgb(ink::active())).text_color(rgb(ink::white()))
                                        })
                                        .when(!selected, |el| {
                                            el.cursor_pointer()
                                                .hover(|s| s.bg(rgb(ink::selected())))
                                                .on_click(cx.listener(move |v, _, _, cx| {
                                                    v.choose_hidden_files(show, cx)
                                                }))
                                        })
                                        .child(name)
                                }),
                            ),
                    ),
            )
            .child(self.font_settings(cx))
            .child(self.palette_settings(cx))
            .child(self.color_settings(cx))
            .child(self.sound_settings(cx))
            .children(self.extensions_section(cx))
    }

    fn choose_language(&mut self, lang: Language, cx: &mut Context<Self>) {
        lang.select();
        self.remeasure_theorems();
        self.saving_language = true;
        let save = self.services.save_language;
        let job = cx
            .background_executor()
            .spawn(async move { save(lang.code()) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |v, cx| {
                v.saving_language = false;
                if let Err(e) = result {
                    v.notice = Some(localize!(
                        "No se pudo guardar el idioma: {e}",
                        "Could not save language: {e}"
                    ));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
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
        let label = match panel {
            Panel::Files => tr("Explorador", "Explorer"),
            Panel::Git => tr("Cambios de Git", "Git changes"),
            Panel::Search => tr("Buscar", "Search"),
            Panel::Extensions => tr("Extensiones", "Extensions"),
        };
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
                            small_button("quick-open", tr("Espacio + E", "Space + E").into(), true)
                                .on_click(cx.listener(|v, _, w, cx| v.show_picker(w, cx))),
                        )
                    })
                    .when(panel != Panel::Files, |el| {
                        // The changes follow the disk by themselves: an icon is enough.
                        let button = match panel {
                            Panel::Git | Panel::Extensions => div()
                                .id("refresh")
                                .p(zpx(4.))
                                .rounded(zpx(4.))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(ink::selected())))
                                .child(icon(Icon::Refresh, ink::muted())),
                            _ => small_button("refresh", tr("Actualizar", "Refresh").into(), true),
                        };
                        el.child(button.on_click(cx.listener(move |v, _, _, cx| {
                            match panel {
                                Panel::Git => v.load_changes(cx),
                                Panel::Extensions => v.load_extension_prefs(cx),
                                _ => v.index_files(cx),
                            }
                            cx.notify();
                        })))
                    }),
            )
            .when(panel != Panel::Git, |el| {
                let (field, label) = match panel {
                    Panel::Files => (Field::Files, tr("Buscar archivos", "Find files")),
                    Panel::Extensions => (
                        Field::Extensions,
                        tr("Buscar extensiones", "Search extensions"),
                    ),
                    _ => (Field::Code, tr("Buscar en el proyecto", "Search project")),
                };
                el.child(
                    row()
                        .flex_none()
                        .px(zpx(10.))
                        .pb(zpx(8.))
                        .child(self.search_box(field, label, cx)),
                )
            })
            .child(match panel {
                Panel::Files => self.file_tree(cx),
                Panel::Git => self.changes(cx),
                Panel::Search => self.hits(cx),
                Panel::Extensions => self.extensions_panel(cx),
            })
            .child(self.terminal_block(cx))
    }

    fn file_tree(&self, cx: &mut Context<Self>) -> Div {
        let verdicts = self
            .evidence
            .visible(self.activity, self.draft_modified(cx), self.review_outdated)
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
        let (text, at) = found.snippet();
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
                                            let Some(line) = p.lines.get(i) else {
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
