//! What the conversation uses of its context and of the account. Only what the agent
//! reports is shown: nothing is estimated.
use super::*;
use pr00fview_core::domain::{
    profile::{self, Autocompact},
    usage::{Breakdown, Compaction, Part, Tokens, compaction},
};

const UNSAID: &str = "—";

/// A count with its thousands apart.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push('\u{202f}');
        }
        out.push(digit);
    }
    out
}

fn part_name(part: Part) -> &'static str {
    match part {
        Part::SystemPrompt => tr("Prompt del sistema", "System prompt"),
        Part::Tools => tr("Herramientas", "Tools"),
        Part::Mcp => "MCP",
        Part::Agents => tr("Agentes", "Agents"),
        Part::Memory => tr("Archivos de memoria", "Memory files"),
        Part::Skills => "Skills",
        Part::Other => tr("Resto del harness", "Other harness"),
        Part::Conversation => tr("Conversación", "Conversation"),
        Part::Reserved => tr("Reserva de compactación", "Compaction buffer"),
        Part::Free => tr("Libre", "Free"),
    }
}

/// The harness in grey, the conversation bright and what is left barely there.
fn part_color(part: Part) -> u32 {
    match part {
        Part::Conversation => ink::white(),
        Part::Reserved => ink::border(),
        Part::Free => ink::selected(),
        Part::SystemPrompt | Part::Memory => ink::muted(),
        _ => ink::disabled(),
    }
}

/// The rows the table of tokens has, each with what the last turn and the session said.
fn token_rows(last: Tokens, session: Tokens) -> Vec<(&'static str, Option<u64>, Option<u64>)> {
    let mut rows = vec![
        (
            tr("Entrada sin caché", "Uncached input"),
            last.input,
            session.input,
        ),
        (
            tr("Leído de caché", "Cache read"),
            last.cache_read,
            session.cache_read,
        ),
        (
            tr("Escrito en caché", "Cache write"),
            last.cache_write,
            session.cache_write,
        ),
        (tr("Salida", "Output"), last.output, session.output),
    ];
    if last.reasoning.or(session.reasoning).is_some() {
        rows.push((
            tr("De ella, razonamiento", "Of which reasoning"),
            last.reasoning,
            session.reasoning,
        ));
    }
    rows
}

/// Arrows for what the last turn sent and got back, as far as it was said.
fn flow(last: Tokens) -> Option<String> {
    let sent = last.sent().map(|n| format!("↑ {}", grouped(n)));
    let got = last.output.map(|n| format!("↓ {}", grouped(n)));
    let said: Vec<_> = [sent, got].into_iter().flatten().collect();
    (!said.is_empty()).then(|| said.join("  "))
}

/// Whether the usage bar has a context group to open the statistics from.
pub(super) fn has_group(c: &Conversation) -> bool {
    c.breakdown.is_some()
        || c.usage
            .is_some_and(|u| u.context > 0 || u.last.said() || u.session.said())
}

impl ReviewView {
    /// The context and the last turn in the usage bar; a press shows the rest.
    pub(super) fn context_group(&self, c: &Conversation, cx: &mut Context<Self>) -> Option<Div> {
        if !has_group(c) {
            return None;
        }
        let usage = c.usage.unwrap_or_default();
        let percent = (usage.context > 0)
            .then(|| (usage.context.saturating_mul(100)).checked_div(usage.window))
            .flatten();
        let label = tr("Contexto", "Context");
        let context = match percent {
            Some(percent) => {
                let about = localize!(
                    "Contexto usado: {percent}%. Pulsa para ver el detalle",
                    "Context used: {percent}%. Click for details"
                );
                let tokens = context_tokens(usage.context, usage.window);
                let about = format!("{about} · {tokens}");
                meter("usage-context-meter", label, percent, about).into_any_element()
            }
            None if usage.context > 0 => {
                let tokens = grouped(usage.context);
                note(format!("{label} {tokens}"), ink::muted()).into_any_element()
            }
            None => note(label, ink::muted()).into_any_element(),
        };
        let button = row()
            .id("usage-context")
            .gap(zpx(10.))
            .px(zpx(6.))
            .rounded(zpx(4.))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::selected())))
            .child(context)
            .children(flow(usage.last).map(|said| note(said, ink::muted())))
            .on_click(cx.listener(|v, _, _, cx| v.chat_menu(Menu::Context, cx)));
        let panel = self.stats_open(cx).then(|| self.stats_panel(cx));
        let panel = panel.flatten().map(|panel| {
            popup(
                gpui::Anchor::BottomRight,
                div().pb(zpx(6.)).child(panel.occlude()),
            )
        });
        Some(div().relative().flex_none().child(button).children(panel))
    }

    pub(super) fn stats_open(&self, cx: &Context<Self>) -> bool {
        self.chat_talk().is_some_and(|(tab, _, input)| {
            self.chat_opened(tab, input.read(cx).text()) == Some(Menu::Context)
        })
    }

    /// The statistics: how full the context is, until when, the tokens and what fills it.
    pub(super) fn stats_panel(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (tab, c, _) = self.chat_talk()?;
        let agent = self.terminals.sessions.integrated_agent(tab)?;
        let usage = c.usage.unwrap_or_default();
        let window = match usage.window {
            0 => c.breakdown.as_ref().map_or(0, |b| b.window),
            window => window,
        };
        // The limit the profile of this chat, or else the setting, has Pr00fview compact at.
        let policy = self
            .chat_limit(tab, &c)
            .filter(|_| compact::supports(agent, &c))
            .and_then(|limit| match limit.policy {
                Autocompact::Global => crate::ui::ai::autocompact().tokens(window),
                policy => policy.tokens(window),
            });
        let native = profile::native_tokens(agent, window);
        let until = compaction(usage.context, window, policy, usage.limit, native);
        let mono = theme::family(Face::Text, self.mono);
        let model = c.model_in_use().map(|m| m.name.clone());
        let used = match (usage.context, window) {
            (0, 0) => tr("Contexto sin informar", "Context not reported").to_owned(),
            (0, window) => {
                format!("{UNSAID} / {}", grouped(window))
            }
            (context, 0) => grouped(context),
            (context, window) => {
                let percent = u128::from(context) * 100 / u128::from(window);
                format!("{} / {} · {percent}%", grouped(context), grouped(window))
            }
        };
        let heading = row()
            .gap(zpx(12.))
            .justify_between()
            .child(
                note(
                    model.unwrap_or_else(|| tr("Contexto", "Context").into()),
                    ink::white(),
                )
                .truncate(),
            )
            .child(
                note(used, ink::text())
                    .flex_none()
                    .font_family(mono.clone()),
            );
        let panel = div()
            .id("agent-menu")
            .on_mouse_down_out(cx.listener(|v, _, window, cx| v.dismiss_chat_list(window, cx)))
            .flex()
            .flex_col()
            .w(zpx(380.))
            .max_h(self.nav.look.window.height * 0.7)
            .overflow_y_scroll()
            .border_1()
            .border_color(rgb(ink::border()))
            .rounded(zpx(10.))
            .bg(rgb(ink::panel()))
            .child(
                section()
                    .border_t_0()
                    .child(heading)
                    .child(context_bar(usage.context, window, c.breakdown.as_ref()))
                    .children(until_lines(until, mono.clone())),
            )
            .child(token_table(usage.last, usage.session, mono.clone()))
            .child(breakdown_list(c.breakdown.as_ref(), agent, window, mono));
        Some(panel)
    }
}

/// A part of the panel, ruled off from the one above.
fn section() -> Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(zpx(4.))
        .px(zpx(12.))
        .py(zpx(10.))
        .border_t_1()
        .border_color(rgb(ink::line()))
}

/// The window as one bar, split by what fills it when the agent says.
fn context_bar(context: u64, window: u64, breakdown: Option<&Breakdown>) -> Div {
    let track = div()
        .flex()
        .w_full()
        .h(zpx(8.))
        .my(zpx(4.))
        .rounded_full()
        .overflow_hidden()
        .bg(rgb(ink::selected()));
    let share = |tokens: u64, of: u64| {
        div()
            .h_full()
            .flex_none()
            .w(gpui::relative((tokens as f64 / of as f64).min(1.) as f32))
    };
    match breakdown.filter(|b| b.window > 0) {
        Some(b) => track.children(
            b.parts()
                .iter()
                .filter(|(part, _)| *part != Part::Free)
                .map(|&(part, n)| share(n, b.window).bg(rgb(part_color(part)))),
        ),
        None if window > 0 => {
            let full = u128::from(context) * 100 >= u128::from(window) * 80;
            let color = if full { ink::amber() } else { ink::muted() };
            track.child(share(context, window).bg(rgb(color)))
        }
        None => track,
    }
}

/// A name and its figure, the figure against the right edge.
fn line(name: impl Into<gpui::SharedString>, figure: String, mono: gpui::SharedString) -> Div {
    row()
        .gap(zpx(8.))
        .justify_between()
        .child(note(name, ink::muted()))
        .child(note(figure, ink::text()).flex_none().font_family(mono))
}

fn until_lines(until: Option<Compaction>, mono: gpui::SharedString) -> Vec<Div> {
    let Some(until) = until else {
        let unsaid = tr(
            "El agente no informa cuándo compacta",
            "The agent does not report when it compacts",
        );
        return vec![note(unsaid, ink::muted())];
    };
    let about = if until.approximate { "≈ " } else { "" };
    let remaining = until.remaining.map(|n| {
        let name = tr("Restan hasta compactar", "Left until compaction");
        line(name, format!("{about}{}", grouped(n)), mono.clone())
    });
    let name = tr("Compacta al llegar a", "Compacts at");
    let limit = line(name, format!("{about}{}", grouped(until.limit)), mono);
    remaining.into_iter().chain([limit]).collect()
}

/// The tokens of the last turn beside those of the session.
fn token_table(last: Tokens, session: Tokens, mono: gpui::SharedString) -> Div {
    if !last.said() && !session.said() {
        let unsaid = tr(
            "El agente no informa tokens",
            "The agent does not report token figures",
        );
        return section().child(note(unsaid, ink::muted()));
    }
    let cell = |text: String, color: u32, mono: gpui::SharedString| {
        note(text, color)
            .w(zpx(88.))
            .flex_none()
            .flex()
            .justify_end()
            .font_family(mono)
    };
    let figure = |n: Option<u64>| n.map_or_else(|| UNSAID.to_owned(), grouped);
    let head = |text: &str| {
        note(text.to_owned(), ink::muted())
            .w(zpx(88.))
            .flex_none()
            .flex()
            .justify_end()
    };
    let rows = token_rows(last, session);
    let unsaid = rows.iter().any(|(_, a, b)| a.is_none() || b.is_none());
    section()
        .child(
            row()
                .gap(zpx(8.))
                .child(note("Tokens", ink::white()).flex_1())
                .child(head(tr("Último turno", "Last turn")))
                .child(head(tr("Sesión", "Session"))),
        )
        .children(rows.into_iter().map(|(name, turn, total)| {
            row()
                .gap(zpx(8.))
                .child(note(name, ink::muted()).flex_1())
                .child(cell(figure(turn), ink::text(), mono.clone()))
                .child(cell(figure(total), ink::text(), mono.clone()))
        }))
        .children(unsaid.then(|| {
            let about = tr("— el agente no lo informa", "— not reported by the agent");
            note(about, ink::muted())
        }))
}

/// What fills the context, one part per row, the harness ones added up.
fn breakdown_list(
    breakdown: Option<&Breakdown>,
    agent: Agent,
    window: u64,
    mono: gpui::SharedString,
) -> Div {
    let Some(breakdown) = breakdown else {
        let name = agent.name();
        let unsaid = match agent {
            Agent::ClaudeCode => tr(
                "El desglose del contexto aún no llegó",
                "The context breakdown has not arrived yet",
            )
            .to_owned(),
            _ => localize!(
                "{name} no informa un desglose del contexto",
                "{name} does not report a context breakdown"
            ),
        };
        return section().child(note(unsaid, ink::muted()));
    };
    let part = |&(part, n): &(Part, u64)| {
        row()
            .gap(zpx(8.))
            .child(
                div()
                    .flex_none()
                    .size(zpx(8.))
                    .rounded(zpx(2.))
                    .bg(rgb(part_color(part))),
            )
            .child(note(part_name(part), ink::muted()).flex_1())
            .child(
                note(grouped(n), ink::text())
                    .flex_none()
                    .font_family(mono.clone()),
            )
    };
    let (harness, rest): (Vec<_>, Vec<_>) = breakdown
        .parts()
        .iter()
        .partition(|(part, _)| part.harness());
    let total = breakdown.harness();
    let figure = match u128::from(total) * 100 / u128::from(window.max(1)) {
        _ if window == 0 => grouped(total),
        percent => format!("{} · {percent}%", grouped(total)),
    };
    section()
        .child(note(tr("En el contexto", "In the context"), ink::white()))
        .children(harness.iter().copied().map(part))
        .child(
            row()
                .justify_between()
                .pl(zpx(16.))
                .pb(zpx(4.))
                .child(note("Harness", ink::white()))
                .child(
                    note(figure, ink::white())
                        .flex_none()
                        .font_family(mono.clone()),
                ),
        )
        .children(rest.iter().copied().map(part))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_are_grouped_by_thousands() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(101_840), "101\u{202f}840");
        assert_eq!(grouped(1_000_000), "1\u{202f}000\u{202f}000");
    }

    #[test]
    fn the_bar_shows_only_the_directions_the_agent_reported() {
        let last = Tokens {
            input: Some(2),
            cache_read: Some(100),
            output: Some(7),
            ..Tokens::default()
        };
        assert_eq!(flow(last).as_deref(), Some("↑ 102  ↓ 7"));
        assert_eq!(
            flow(Tokens {
                input: None,
                ..last
            })
            .as_deref(),
            Some("↓ 7")
        );
        assert_eq!(flow(Tokens::default()), None);
    }

    #[test]
    fn reasoning_has_a_row_only_when_reported() {
        let none = Tokens::default();
        assert_eq!(token_rows(none, none).len(), 4);
        let reasoned = Tokens {
            reasoning: Some(1),
            ..none
        };
        assert_eq!(token_rows(none, reasoned).len(), 5);
    }
}
