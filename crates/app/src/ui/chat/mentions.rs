//! A file mention edits only the draft. The navigation service lists names off-thread.
use super::*;
use crate::ui::steps::step_around;
use gpui::{App, MouseButton};
use std::ops::Range;

fn punctuation(c: char) -> bool {
    matches!(c, ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '…')
}

fn token(text: &str, caret: usize) -> Option<Range<usize>> {
    let before = text.get(..caret)?;
    let start = before.rfind('@')?;
    if before[..start].ends_with(|c: char| !c.is_whitespace()) {
        return None;
    }
    let rest = &text[start + 1..];
    let end = if let Some(quoted) = rest.strip_prefix('"') {
        let stop = quoted.find(['"', '\n']).unwrap_or(quoted.len());
        let close = quoted[stop..].starts_with('"');
        let end = start + 2 + stop;
        if caret > end {
            return None;
        }
        if close { end + 1 } else { caret }
    } else {
        // Keep punctuation following the word, including a sentence-ending period.
        // A dot inside a filename still belongs to the token.
        let word = rest
            .split(|c: char| c.is_whitespace() || punctuation(c))
            .next()?;
        let end = start + 1 + word.len();
        let trimmed = start + 1 + word.trim_end_matches('.').len();
        end.min(trimmed.max(caret))
    };
    (caret <= end).then_some(start..end)
}

fn mention(path: &str) -> String {
    if path.contains(char::is_whitespace) {
        format!("@\"{path}\"")
    } else {
        format!("@{path}")
    }
}

struct File {
    name: String,
    lower: String,
}

fn files(paths: Vec<PathBuf>) -> Vec<File> {
    paths
        .into_iter()
        .filter_map(|path| {
            if !path
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
            {
                return None;
            }
            let name = path.to_str()?.replace(std::path::MAIN_SEPARATOR, "/");
            if name.is_empty() || name.contains('"') || name.contains(char::is_control) {
                return None;
            }
            Some(File {
                lower: name.to_lowercase(),
                name,
            })
        })
        .collect()
}

pub(super) struct Mentions {
    input: gpui::EntityId,
    root: PathBuf,
    files: Vec<File>,
    rows: Vec<usize>,
    chosen: usize,
    range: Range<usize>,
    caret: usize,
    query: String,
    // Dropping this token cancels delivery of its directory listing.
    _loading: gpui::Task<()>,
}

impl Mentions {
    fn filter(&mut self) {
        self.rows = self
            .files
            .iter()
            .enumerate()
            .filter(|(_, file)| file.lower.contains(&self.query))
            .map(|(i, _)| i)
            .take(6)
            .collect();
        self.chosen = 0;
    }

    fn current(&self, input: &Entity<Editor>, cx: &App) -> bool {
        let editor = input.read(cx);
        self.input == input.entity_id()
            && !editor.has_selection()
            && self.caret == editor.cursor()
            && token(editor.text(), self.caret) == Some(self.range.clone())
    }
}

impl ReviewView {
    pub(in crate::ui) fn update_mentions(
        &mut self,
        input: &Entity<Editor>,
        root: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        let editor = input.read(cx);
        let caret = editor.cursor();
        let Some((range, root)) = token(editor.text(), caret).zip(root) else {
            if self
                .chat
                .mentions
                .as_ref()
                .is_some_and(|m| m.input == input.entity_id())
            {
                self.chat.mentions = None;
            }
            return;
        };
        let query = editor.text()[range.start + 1..caret]
            .trim_start_matches('"')
            .to_lowercase();
        if let Some(m) = &mut self.chat.mentions
            && m.input == input.entity_id()
            && m.root == root
        {
            m.range = range;
            m.caret = caret;
            m.query = query;
            m.filter();
            return;
        }
        let id = input.entity_id();

        let service = self.services.navigation.clone();
        let folder = root.clone();
        let job = cx
            .background_executor()
            .spawn(async move { files(service.files(&folder).unwrap_or_default()) });
        let loading = cx.spawn(async move |this, cx| {
            let names = job.await;
            this.update(cx, |v, cx| {
                if let Some(m) = &mut v.chat.mentions
                    && m.input == id
                {
                    m.files = names;
                    m.filter();
                    cx.notify();
                }
            })
            .ok();
        });
        self.chat.mentions = Some(Mentions {
            input: id,
            root,
            files: vec![],
            rows: vec![],
            chosen: 0,
            range,
            caret,
            query,
            _loading: loading,
        });
    }

    fn accept_mention(&mut self, input: &Entity<Editor>, at: usize, cx: &mut Context<Self>) {
        let Some(m) = self.chat.mentions.as_ref().filter(|m| m.current(input, cx)) else {
            return;
        };
        let Some(&index) = m.rows.get(at) else { return };
        let mut text = mention(&m.files[index].name);
        let after = input.read(cx).text()[m.range.end..].chars().next();
        if after.is_none() {
            text.push(' ');
        }
        let range = m.range.clone();
        self.chat.mentions = None;
        input.update(cx, |editor, cx| {
            editor.select_range(range, cx);
            editor.type_text(&text, cx);
            if let Some(separator) =
                after.filter(|c| c.is_whitespace() || punctuation(*c) || *c == '.')
            {
                let next = editor.cursor() + separator.len_utf8();
                editor.select_range(next..next, cx);
            }
        });
        cx.notify();
    }

    pub(in crate::ui) fn mention_key(
        &mut self,
        input: &Entity<Editor>,
        key: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(m) = self.chat.mentions.as_mut().filter(|m| m.current(input, cx)) else {
            return false;
        };
        let count = m.rows.len();
        let chosen = m.chosen;
        match key {
            "escape" => self.chat.mentions = None,
            _ if count == 0 => return false,
            "up" => m.chosen = step_around(chosen, -1, count),
            "down" => m.chosen = step_around(chosen, 1, count),
            "enter" | "tab" => self.accept_mention(input, chosen, cx),
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(in crate::ui) fn mention_list(
        &self,
        input: &Entity<Editor>,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let m = self
            .chat
            .mentions
            .as_ref()
            .filter(|m| !m.rows.is_empty() && m.current(input, cx))?;
        let rows = m.rows.iter().enumerate().map(|(at, &index)| {
            let input = input.clone();
            let name = &m.files[index].name;
            row()
                .id(("mention", at))
                .px(zpx(10.))
                .py(zpx(4.))
                .gap(zpx(8.))
                .cursor_pointer()
                .rounded(zpx(6.))
                .when(at == m.chosen, |el| el.bg(rgb(ink::selected())))
                .hover(|s| s.bg(rgb(ink::hover())))
                .child(file_icon(name.as_ref()).flex_none())
                .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                .on_click(cx.listener(move |v, _, w, cx| {
                    v.accept_mention(&input, at, cx);
                    w.focus(&input.focus_handle(cx), cx);
                }))
        });
        let list = div()
            .w_full()
            .p(zpx(4.))
            .bg(rgb(ink::panel()))
            .border_1()
            .border_color(rgb(ink::border()))
            .rounded(zpx(8.))
            .children(rows);
        Some(
            row()
                .absolute()
                .bottom(gpui::relative(1.))
                .left_0()
                .right_0()
                .pb(zpx(6.))
                .child(gpui::deferred(list.occlude())),
        )
    }
}

#[cfg(test)]
mod tests;
