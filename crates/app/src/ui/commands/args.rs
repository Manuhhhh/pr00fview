use super::*;
use pr00fview_core::domain::commands::valid_args;

pub(super) fn warning() -> Div {
    div().text_size(zpx(11.)).text_color(rgb(ink::amber())).child(tr(
        "Los agentes podrán agregar argumentos arbitrarios sin otra aprobación, incluso para ejecutar código.",
        "Agents can append arbitrary arguments without further approval. This may allow code execution.",
    ))
}

pub(super) fn detail(entry: &CommandEntry) -> Option<String> {
    let d = &entry.declaration;
    if d.args.is_empty() {
        return None;
    }
    let label = if entry.run.is_some() {
        tr("Argumentos", "Current args")
    } else {
        tr("Últimos argumentos", "Last args")
    };
    Some(format!("{label}: {:?}", d.args))
}

/// Split words without interpreting shell operators or expanding variables.
/// Keep literal backslashes in paths unless escaping a quote, space or backslash.
fn split(input: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word = None::<String>;
    let mut quote = None;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if Some(c) == quote {
            quote = None;
        } else if quote.is_none() && c == ' ' {
            if let Some(value) = word.take() {
                words.push(value);
            }
        } else {
            let value = word.get_or_insert_with(String::new);
            if quote.is_none() && matches!(c, '\'' | '"') {
                quote = Some(c);
            } else if c == '\\'
                && match quote {
                    Some('\'') => false,
                    Some(_) => matches!(chars.peek(), Some('\\' | '"')),
                    None => matches!(chars.peek(), Some('\\' | '"' | ' ' | '\'')),
                }
            {
                value.push(chars.next()?);
            } else {
                value.push(c);
            }
        }
    }
    words.extend(word);
    (quote.is_none() && !words.is_empty() && valid_args(&words)).then_some(words)
}

impl ReviewView {
    pub(super) fn can_submit_args(&self, entry: &CommandEntry, shown: &Declaration) -> bool {
        let d = &entry.declaration;
        entry.run.is_none()
            && d.allow_args
            && self.may_run(d)
            && d.id == shown.id
            && d.folder == shown.folder
            && d.label == shown.label
            && d.command == shown.command
    }

    pub(super) fn args_button(
        &self,
        declared: &Declaration,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let shown = declared.clone();
        small_button(
            SharedString::from(format!("watch-args-{}", shown.id)),
            "Args".into(),
            true,
        )
        .on_click(cx.listener(move |v, _, window, cx| {
            v.terminals.args_for = Some(shown.clone());
            let input = &v.terminals.command_args;
            input.update(cx, |input, cx| input.clear_query(cx));
            window.focus(&input.focus_handle(cx), cx);
            cx.notify();
        }))
    }

    pub(super) fn args_form(&self, cx: &mut Context<Self>) -> Div {
        let input = &self.terminals.command_args;
        let text = input.read(cx).text();
        let ready = split(text).is_some();
        let invalid = !ready && !text.trim().is_empty();
        let submit = small_reply_button(
            "run-with-args",
            tr("Ejecutar con args", "Run with args").into(),
            Reply::Accept,
            ready,
        )
        .on_click(cx.listener(|v, _, window, cx| {
            if v.submit_args(cx) {
                v.focus_after_list_input(window, cx);
            }
        }));
        let cancel = small_reply_button(
            "cancel-args",
            tr("Cancelar", "Cancel").into(),
            Reply::Cancel,
            true,
        )
        .on_click(cx.listener(|v, _, window, cx| {
            v.terminals.args_for = None;
            v.focus_after_list_input(window, cx);
            cx.notify();
        }));
        div().flex().flex_col().gap(zpx(4.))
            .child(command_field(tr(r#"Argumentos · --nombre "dos palabras""#, r#"Arguments · --name "two words""#), input))
            .when(invalid, |el| el.child(div().text_color(rgb(ink::amber())).child(tr(
                "Revisá las comillas y el texto (128 argumentos, 1024 caracteres visibles como máximo).",
                "Check quotes and input (up to 128 arguments, 1024 visible characters total).",
            ))))
            .child(row().gap(zpx(6.)).child(submit).child(cancel))
    }

    pub(in crate::ui) fn submit_args(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(shown) = &self.terminals.args_for else {
            return false;
        };
        if !self
            .terminals
            .commands
            .iter()
            .any(|entry| self.can_submit_args(entry, shown))
        {
            return false;
        }
        let Some(args) = split(self.terminals.command_args.read(cx).text()) else {
            return false;
        };
        let action = CommandAction::RunWithArgs {
            folder: shown.folder.clone(),
            label: shown.label.clone(),
            command: shown.command.clone(),
            args,
        };
        self.terminals.args_for = None;
        self.ask_commands(action, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_group_words_but_shell_syntax_stays_literal() {
        assert_eq!(
            split(r#" --filter="two words"  '' 'a b' -- $HOME ; a\ b "a\"b" C:\src "#).unwrap(),
            [
                "--filter=two words",
                "",
                "a b",
                "--",
                "$HOME",
                ";",
                "a b",
                "a\"b",
                "C:\\src"
            ]
        );
    }

    #[test]
    fn invalid_arguments_never_turn_into_plain_runs() {
        for bad in [
            "  ",
            "'open",
            "a \"b",
            "a\nb",
            &"x".repeat(1025),
            &"x ".repeat(129),
        ] {
            assert_eq!(split(bad), None);
        }
    }
}
