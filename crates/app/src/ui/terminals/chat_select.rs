//! Selecting what the integrated chat shows, across its paragraphs and messages.

use super::links::existing;
use super::*;
use gpui::{AnyElement, HighlightStyle, MouseButton, StyledText, combine_highlights, img};
use gpui::{Entity, Pixels, Point, SharedString, Stateful};
use pr00fview_core::domain::pointed::{Pointed, pointed};
use std::{cell::RefCell, collections::BTreeMap, ops::Range};

/// A byte of the text painted `nth` in the entry at `place`.
type Spot = (usize, usize, usize);

#[derive(Default)]
pub(in crate::ui) struct Marked {
    /// Where the press was and where the drag is now.
    ends: Option<(Spot, Spot)>,
    /// What was painted last, in the order it reads.
    painted: RefCell<BTreeMap<(usize, usize), SharedString>>,
    dragging: bool,
}

impl Marked {
    /// Forgets the selection, which is of the conversation that was on screen.
    pub(super) fn clear(&mut self) {
        self.ends = None;
        self.dragging = false;
    }

    /// Forgets what was painted, before painting again.
    pub(super) fn repaint(&self) {
        self.painted.borrow_mut().clear();
    }

    /// The bytes of a text that are selected.
    fn within(&self, key: (usize, usize), text: &str) -> Option<Range<usize>> {
        let (anchor, head) = self.ends?;
        let (start, end) = (anchor.min(head), anchor.max(head));
        if key < (start.0, start.1) || key > (end.0, end.1) {
            return None;
        }
        // The text may have changed since: an old offset can fall inside a character.
        let from = match key == (start.0, start.1) {
            true => text.floor_char_boundary(start.2.min(text.len())),
            false => 0,
        };
        let to = match key == (end.0, end.1) {
            true => text.floor_char_boundary(end.2.min(text.len())),
            false => text.len(),
        };
        (from < to).then_some(from..to)
    }

    /// The selected text as it reads on screen.
    pub(in crate::ui) fn text(&self) -> Option<String> {
        let painted = self.painted.borrow();
        let parts: Vec<&str> = painted
            .iter()
            .filter_map(|(&key, text)| Some(&text[self.within(key, text)?]))
            .collect();
        (!parts.is_empty()).then(|| parts.join("\n"))
    }

    fn press(&mut self, key: (usize, usize), at: usize, word: Option<Range<usize>>) {
        let (from, to) = word.map_or((at, at), |word| (word.start, word.end));
        self.ends = Some(((key.0, key.1, from), (key.0, key.1, to)));
        self.dragging = true;
    }

    fn release(&mut self, spot: Spot, links: &[(Range<usize>, String)]) -> Option<Pointed> {
        if !std::mem::take(&mut self.dragging) || self.ends != Some((spot, spot)) {
            return None;
        }
        let (_, link) = links.iter().find(|(range, _)| range.contains(&spot.2))?;
        match link_target(link)? {
            file @ Pointed::Path { .. } => Some(file),
            Pointed::Url(_) => None,
        }
    }

    fn drag(&mut self, key: (usize, usize), at: usize) {
        if let Some((_, head)) = &mut self.ends
            && self.dragging
        {
            *head = (key.0, key.1, at);
        }
    }
}

/// The image under the pointer: its path, and where the pointer met it.
pub(in crate::ui) struct Preview {
    key: (usize, usize),
    said: String,
    at: Point<Pixels>,
    /// Where it is, once the disk has said it is there.
    file: Option<PathBuf>,
}

/// Byte ranges in a sent prompt. Keep quoted targets intact until the click so
/// the ordinary word detector never splits a filename at a space.
pub(super) fn mentions(text: &str) -> Vec<(Range<usize>, String)> {
    let mut links = Vec::new();
    let mut end = 0;
    for (start, _) in text.match_indices('@') {
        if start < end
            || text[..start].ends_with(|c: char| !c.is_whitespace() && !"([{".contains(c))
        {
            continue;
        }
        let rest = &text[start + 1..];
        let (path, target) = if let Some(quoted) = rest.strip_prefix('"') {
            let Some((path, _)) = quoted.lines().next().and_then(|line| line.split_once('"'))
            else {
                continue;
            };
            end = start + path.len() + 3;
            (path, &text[start..end])
        } else {
            let word = rest.split(char::is_whitespace).next().unwrap_or_default();
            let path = word.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}']);
            end = start + 1 + path.len();
            (path, path)
        };
        if !path.trim().is_empty()
            && !path.contains("://")
            && !path.starts_with(['/', '\\', '~'])
            && std::path::Path::new(path).is_relative()
        {
            links.push((start..end, target.to_owned()));
        }
    }
    links
}

fn link_target(link: &str) -> Option<Pointed> {
    if let Some(path) = link.strip_prefix("@\"").and_then(|s| s.strip_suffix('"')) {
        return Some(Pointed::Path {
            path: path.into(),
            line: None,
        });
    }
    pointed_in(link, 0)
}

/// The path or address at the byte `at` of a text.
fn pointed_in(text: &str, at: usize) -> Option<Pointed> {
    let at = text.floor_char_boundary(at.min(text.len()));
    let cells: Vec<char> = text.chars().collect();
    pointed(&cells, text[..at].chars().count())
}

/// The path of an image at the byte `at` of a text.
fn image_at(text: &str, at: usize) -> Option<String> {
    let Some(Pointed::Path { path, .. }) = pointed_in(text, at) else {
        return None;
    };
    let suffix = path.rsplit_once('.')?.1.to_ascii_lowercase();
    ["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg"]
        .contains(&suffix.as_str())
        .then_some(path)
}

/// The word around the byte `at`, which a double press takes.
fn word(text: &str, at: usize) -> Range<usize> {
    let part = |c: char| c.is_alphanumeric() || c == '_';
    let at = text.floor_char_boundary(at.min(text.len()));
    let start = text[..at].rfind(|c| !part(c));
    let start = start.map_or(0, |i| {
        i + text[i..].chars().next().map_or(1, char::len_utf8)
    });
    let end = text[at..].find(|c| !part(c)).map_or(text.len(), |i| at + i);
    start..end.max(start)
}

impl ReviewView {
    /// A text of the conversation that can be selected. `styles` are its own, `wrap` is
    /// what draws it.
    pub(in crate::ui) fn selectable(
        &self,
        view: &Entity<ReviewView>,
        key: (usize, usize),
        content: SharedString,
        styles: Vec<(Range<usize>, HighlightStyle)>,
        links: Vec<(Range<usize>, String)>,
        wrap: impl FnOnce(StyledText) -> AnyElement,
    ) -> Stateful<Div> {
        let marked = &self.terminals.talks.marked;
        marked.painted.borrow_mut().insert(key, content.clone());
        let styles = match marked.within(key, &content) {
            Some(range) => {
                let selected = HighlightStyle {
                    background_color: Some(rgb(theme::editor().diff_selection).into()),
                    ..Default::default()
                };
                combine_highlights(styles, [(range, selected)]).collect()
            }
            None => styles,
        };
        let text = StyledText::new(content.clone()).with_highlights(styles);
        let (pressed, dragged) = (text.layout().clone(), text.layout().clone());
        let (down, moved, up) = (view.clone(), view.clone(), view.clone());
        let released = text.layout().clone();
        let targets = std::rc::Rc::new(links);
        let links = targets.clone();
        let dragging = view.clone();
        let (out, left) = (view.clone(), view.clone());
        let (hovered, shown) = (text.layout().clone(), content.clone());
        div()
            .id(("chat-text", (key.0 << 20) | key.1))
            .w_full()
            .min_w_0()
            .cursor_text()
            .on_mouse_down(MouseButton::Left, move |e, window, cx| {
                // The keys stay with the box of the prompt, which also copies this.
                window.prevent_default();
                let open = e.modifiers.control || e.modifiers.platform;
                if (open || e.modifiers.alt)
                    && let Ok(at) = pressed.index_for_position(e.position)
                {
                    let link = links.iter().find(|l| l.0.contains(&at));
                    let link = link.map(|l| l.1.as_str());
                    let followed =
                        down.update(cx, |v, cx| v.follow_chat_text(&content, at, link, open, cx));
                    if followed {
                        return;
                    }
                }
                let at = pressed.index_for_position(e.position);
                let at = at.unwrap_or_else(|nearest| nearest);
                let taken = (e.click_count > 1).then(|| word(&content, at));
                down.update(cx, |v, cx| {
                    v.terminals.talks.marked.press(key, at, taken);
                    cx.notify();
                });
            })
            .on_mouse_move(move |e, _, cx| {
                if e.pressed_button.is_none() {
                    let at = hovered.index_for_position(e.position).ok();
                    let image = at.and_then(|at| image_at(&shown, at));
                    moved.update(cx, |v, cx| v.hover_image(key, image, e.position, cx));
                }
                if e.pressed_button == Some(MouseButton::Left) {
                    let at = dragged.index_for_position(e.position);
                    let at = at.unwrap_or_else(|nearest| nearest);
                    dragging.update(cx, |v, cx| {
                        v.terminals.talks.marked.drag(key, at);
                        cx.notify();
                    });
                }
            })
            .on_mouse_up(MouseButton::Left, move |e, _, cx| {
                up.update(cx, |v, cx| {
                    let marked = &mut v.terminals.talks.marked;
                    let held = e.modifiers;
                    if !held.control
                        && !held.platform
                        && !held.alt
                        && e.click_count == 1
                        && let Ok(at) = released.index_for_position(e.position)
                        && let Some(Pointed::Path { path, line }) =
                            marked.release((key.0, key.1, at), &targets)
                    {
                        v.open_chat_file(path, line, cx);
                    } else {
                        marked.dragging = false;
                    }
                });
            })
            // A release away from any text ends the drag too.
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                out.update(cx, |v, _| {
                    let marked = &mut v.terminals.talks.marked;
                    // Every other paragraph also gets this event before mouse-up.
                    if marked
                        .ends
                        .is_some_and(|(start, _)| (start.0, start.1) == key)
                    {
                        marked.dragging = false;
                    }
                });
            })
            .on_hover(move |over, _, cx| {
                if !over {
                    left.update(cx, |v, cx| v.hover_image(key, None, Default::default(), cx));
                }
            })
            .child(wrap(text))
    }

    /// The folder the chat on screen works in, which its relative paths start from.
    fn chat_folder(&self) -> Option<PathBuf> {
        let tab = self.terminals.current_tab()?;
        let mut all = self.terminals.sessions.all().iter();
        let session = all.find(|s| s.tabs.iter().any(|t| t.id == tab.id))?;
        Some(session.cwd.clone())
    }

    fn open_chat_file(&mut self, path: String, line: Option<usize>, cx: &mut Context<Self>) {
        let Some(folder) = self.chat_folder() else {
            return;
        };
        let tab = self.terminals.current_tab().map(|tab| tab.id);
        let job = cx
            .background_executor()
            .spawn(async move { existing(&path, Some(&folder)).filter(|file| file.is_file()) });
        cx.spawn(async move |this, cx| {
            if let Some(file) = job.await {
                this.update(cx, |v, cx| {
                    if v.terminals.current_tab().map(|t| t.id) == tab {
                        v.open_linked(file, line, cx);
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    /// Ctrl+press opens the path or address under the pointer and Alt+press shows where a
    /// path is. False when there is none, so the press goes on as usual.
    fn follow_chat_text(
        &mut self,
        content: &str,
        at: usize,
        link: Option<&str>,
        open: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let pointed = match link {
            Some(link) => link_target(link),
            None => pointed_in(content, at),
        };
        match pointed {
            // A web link opens by itself.
            Some(Pointed::Url(_)) if link.is_some() => false,
            Some(pointed) => {
                let folder = self.chat_folder();
                self.follow_pointed(pointed, folder.as_deref(), open, cx)
            }
            None => false,
        }
    }

    /// Shows the image whose path the pointer is over, or stops showing it.
    fn hover_image(
        &mut self,
        key: (usize, usize),
        path: Option<String>,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let preview = &mut self.terminals.talks.preview;
        let Some(said) = path else {
            if preview.as_ref().is_some_and(|p| p.key == key) {
                *preview = None;
                cx.notify();
            }
            return;
        };
        if preview.as_ref().is_some_and(|p| p.said == said) {
            return;
        }
        *preview = Some(Preview {
            key,
            said: said.clone(),
            at,
            file: None,
        });
        cx.notify();
        let folder = self.chat_folder();
        let looked = said.clone();
        // Asking the disk can take long, on a slow mount for one.
        let job = cx
            .background_executor()
            .spawn(async move { existing(&looked, folder.as_deref()) });
        cx.spawn(async move |this, cx| {
            let file = job.await;
            this.update(cx, |v, cx| {
                if let Some(preview) = &mut v.terminals.talks.preview
                    && preview.said == said
                {
                    preview.file = file.filter(|f| f.is_file());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The image the pointer is over, beside it.
    pub(super) fn chat_preview(&self) -> Option<impl IntoElement + use<>> {
        let preview = self.terminals.talks.preview.as_ref()?;
        let file = preview.file.clone()?;
        let panel = div()
            .p(zpx(4.))
            .border_1()
            .border_color(rgb(ink::border()))
            .rounded(zpx(8.))
            .bg(rgb(ink::panel()))
            .child(img(file).max_w(zpx(320.)).max_h(zpx(240.)));
        let beside = preview.at + gpui::point(zpx(14.), zpx(18.));
        Some(context_menu(beside, panel))
    }

    /// Copies what is selected in the conversation on screen; false when nothing is.
    pub(in crate::ui) fn chat_copy(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((.., input)) = self.chat_talk() else {
            return false;
        };
        // What is selected in the box is copied by the box.
        if input.read(cx).has_selection() {
            return false;
        }
        let Some(text) = self.terminals.talks.marked.text() else {
            return false;
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn painted() -> Marked {
        let marked = Marked::default();
        marked.painted.borrow_mut().extend([
            ((0, 0), SharedString::from("first one")),
            ((1, 0), SharedString::from("then this")),
            ((1, 1), SharedString::from("and last")),
        ]);
        marked
    }

    #[test]
    fn a_drag_across_messages_reads_in_order_whichever_way_it_went() {
        let mut marked = painted();
        assert_eq!(marked.text(), None);
        marked.press((1, 1), 3, None);
        marked.drag((0, 0), 6);
        assert_eq!(marked.text().as_deref(), Some("one\nthen this\nand"));
    }

    #[test]
    fn a_plain_click_follows_a_file_citation_but_selecting_text_does_not() {
        let mut marked = painted();
        let links = [(0..5, "odd/tasks/extensions-audit.md:12".into())];
        marked.press((0, 0), 2, None);
        assert_eq!(
            marked.release((0, 0, 2), &links),
            Some(Pointed::Path {
                path: "odd/tasks/extensions-audit.md".into(),
                line: Some(12),
            })
        );
        marked.press((0, 0), 2, None);
        marked.drag((0, 0), 4);
        assert_eq!(marked.release((0, 0, 4), &links), None);
        assert_eq!(marked.text().as_deref(), Some("rs"));
        marked.press((0, 0), 6, None);
        assert_eq!(marked.release((0, 0, 6), &links), None);
        marked.press((0, 0), 2, None);
        let web = [(0..5, "https://example.org".into())];
        assert_eq!(marked.release((0, 0, 2), &web), None);
    }

    #[test]
    fn sent_mentions_open_the_whole_relative_path_on_a_click() {
        let text = r#"Mirá @src/main.rs, y @"mis notas/día uno.md"."#;
        let links = mentions(text);
        assert_eq!(links.len(), 2);
        assert_eq!(&text[links[0].0.clone()], "@src/main.rs");
        assert_eq!(&text[links[1].0.clone()], r#"@"mis notas/día uno.md""#);
        let mut marked = painted();
        for ((range, _), path) in links.iter().zip(["src/main.rs", "mis notas/día uno.md"]) {
            for at in range.clone().filter(|&at| text.is_char_boundary(at)) {
                marked.press((0, 0), at, None);
                assert_eq!(
                    marked.release((0, 0, at), &links),
                    Some(Pointed::Path {
                        path: path.into(),
                        line: None,
                    })
                );
            }
        }
    }

    #[test]
    fn mentions_leave_email_and_web_addresses_alone() {
        let text = r#"me@example.org https://example.org/@src/a.rs @"" @"unfinished path"#;
        assert!(mentions(text).is_empty());
    }

    #[test]
    fn a_path_is_found_where_the_pointer_is_in_any_text() {
        let text = "Año: see src/main.rs:3 and shots/a.PNG.";
        let at = text.find("main").unwrap();
        assert!(matches!(pointed_in(text, at),
            Some(Pointed::Path { path, line: Some(3) }) if path == "src/main.rs"));
        assert_eq!(image_at(text, at), None);
        let shot = text.find("shots").unwrap();
        assert_eq!(image_at(text, shot).as_deref(), Some("shots/a.PNG"));
    }

    #[test]
    fn a_double_press_takes_the_word_and_a_single_one_selects_nothing() {
        let mut marked = painted();
        marked.press((1, 0), 6, None);
        assert_eq!(marked.text(), None);
        marked.press((1, 0), 6, Some(word("then this", 6)));
        assert_eq!(marked.text().as_deref(), Some("this"));
        assert_eq!(word("año nuevo", 2), 0..4);
    }
}
