//! Agent settings and preferences for integrated chats.
use super::editor::{Editor, TextChanged};
use super::settings::zpx;
use super::style::{Icon, agent_icon, icon, row, switch};
use super::theme::ink;
use super::{Context, ReviewView, localize, tr};
use gpui::{Div, Entity, Focusable, div, prelude::*, rgb};
pub(super) use pr00fview_core::domain::agent::ORCHESTRATOR_FILE;
pub(super) use pr00fview_core::domain::agent::{AI_PREFERENCE, INSTRUCTIONS_FILE};
use pr00fview_core::domain::agent::{Agent, AiFeature, Experience, MAX_INSTRUCTIONS};
use pr00fview_core::domain::profile::Autocompact;
use std::cell::{Cell, RefCell};

thread_local! {
    /// The stored choices. Read and written on the GPUI thread only.
    static THRESHOLD: Cell<Autocompact> = const { Cell::new(Autocompact::Native) };
    static STORED: RefCell<String> = const { RefCell::new(String::new()) };
}

pub(super) const AUTOCOMPACT: &str = "autocompact";
pub(super) const TOKEN_PRESETS: [u64; 4] = [64_000, 128_000, 200_000, 400_000];

pub(super) fn set_autocompact(stored: &str) {
    let stored = stored.trim();
    let setting = if stored == "max" {
        Some(Autocompact::Max)
    } else if let Some(n) = stored.strip_prefix("tokens:") {
        n.parse().ok().map(Autocompact::Tokens)
    } else {
        // Older versions wrote bare percentages.
        Autocompact::preset(&format!("{stored}%"))
    };
    THRESHOLD.set(setting.unwrap_or(Autocompact::Native));
}

pub(super) fn autocompact() -> Autocompact {
    THRESHOLD.get()
}

pub(super) fn token_count(n: u64) -> String {
    let mut text = n.to_string();
    for at in (1..text.len()).rev().skip(2).step_by(3) {
        text.insert(at, ' ');
    }
    text
}

pub(super) fn limit_label(policy: Autocompact, window: Option<u64>) -> String {
    match policy {
        Autocompact::Native => tr("Desactivada", "Off").into(),
        Autocompact::Max => window.map_or_else(
            || "Max".into(),
            |n| format!("Max · {} tokens", token_count(n)),
        ),
        Autocompact::Tokens(n) => format!("{} tokens", token_count(n.get())),
        Autocompact::Percent(_) => window.and_then(|n| policy.tokens(n)).map_or_else(
            || tr("Según ventana", "Window-based").into(),
            |n| format!("{} tokens · {}", token_count(n), tr("variable", "variable")),
        ),
        Autocompact::Global => "Global".into(),
    }
}

impl ReviewView {
    pub(super) fn compact_window(
        &self,
        setup: Option<&pr00fview_core::domain::profile::Setup>,
    ) -> Option<u64> {
        let (tab, chat) = self.terminals.talks.shown.as_ref()?;
        if let Some(setup) = setup
            && (self.terminals.sessions.integrated_agent(*tab) != Some(setup.agent)
                || setup
                    .tuning
                    .model
                    .as_ref()
                    .is_some_and(|m| Some(m) != chat.options.model.as_ref()))
        {
            return None;
        }
        Some(chat.usage?.window).filter(|n| *n > 0)
    }
}

/// Name under which the agent a new session starts is stored, by its command.
pub(super) const DEFAULT_AGENT: &str = "default-agent";

/// What can open in a new session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Starter {
    /// Typed in the session's shell.
    Terminal(Agent),
    /// A structured conversation with no terminal.
    Integrated(Agent),
}

impl Starter {
    pub(super) fn all() -> impl Iterator<Item = Self> {
        Agent::ALL
            .into_iter()
            .map(Self::Terminal)
            .chain(Agent::ALL.into_iter().map(Self::Integrated))
    }

    pub(super) fn agent(self) -> Agent {
        match self {
            Self::Terminal(agent) | Self::Integrated(agent) => agent,
        }
    }

    pub(super) fn integrated(self) -> bool {
        matches!(self, Self::Integrated(_))
    }

    fn toggle_mode(self) -> Self {
        match self {
            Self::Terminal(agent) => Self::Integrated(agent),
            Self::Integrated(agent) => Self::Terminal(agent),
        }
    }

    /// Keep the original -acp suffix in saved preferences even for native providers.
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Terminal(agent) => agent.command(),
            Self::Integrated(agent) => match agent {
                Agent::OpenCode => "opencode-acp",
                Agent::ClaudeCode => "claude-acp",
                Agent::Antigravity => "agy-acp",
                Agent::Codex => "codex-acp",
                Agent::Pi => "pi-acp",
            },
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Terminal(agent) => agent.name(),
            Self::Integrated(agent) => match agent {
                Agent::OpenCode => tr("OpenCode (integrado)", "OpenCode (integrated)"),
                Agent::ClaudeCode => tr("Claude Code (integrado)", "Claude Code (integrated)"),
                Agent::Antigravity => tr("Antigravity (integrado)", "Antigravity (integrated)"),
                Agent::Codex => tr("Codex (integrado)", "Codex (integrated)"),
                Agent::Pi => tr("Pi (integrado)", "Pi (integrated)"),
            },
        }
    }
}

/// What to store, and what follows once told whether it was stored.
pub(super) type AiWrite = (
    Vec<(AiFeature, bool)>,
    Box<dyn FnOnce(&mut ReviewView, bool, &mut Context<ReviewView>)>,
);

thread_local! {
    /// Closed once the last change of the AI choices asked for is done.
    static LAST_CHANGE: RefCell<Option<smol::channel::Receiver<()>>> = const { RefCell::new(None) };
    static CHOSEN_AGENT: Cell<Option<Starter>> = const { Cell::new(None) };
}

/// Anything that is not the id of a starter leaves the shell alone.
pub(super) fn set_default_agent(stored: &str) {
    CHOSEN_AGENT.set(Starter::all().find(|s| s.id() == stored.trim()));
}

/// The agent a new session starts, none with AI off.
pub(super) fn default_agent() -> Option<Starter> {
    CHOSEN_AGENT.get().filter(|_| enabled(AiFeature::Agents))
}

pub(super) fn set_stored(stored: &str) {
    STORED.set(stored.into());
}

/// The level of AI the stored choices amount to.
pub(super) fn level(agents_in_front: bool) -> Experience {
    STORED.with_borrow(|stored| Experience::of(stored, agents_in_front))
}

pub(super) fn enabled(feature: AiFeature) -> bool {
    STORED.with_borrow(|stored| feature.enabled(stored))
}

/// Whom a box of instructions is for.
#[derive(Clone, Copy)]
pub(super) enum For {
    Workers,
    Orchestrators,
}

/// The box of the instructions for workers or for orchestrators.
#[derive(Default)]
pub(super) struct Instructions {
    /// Made once the file was read: what was not understood is never written over.
    input: Option<Entity<Editor>>,
    /// What the file holds.
    saved: String,
    error: Option<String>,
}

impl ReviewView {
    pub(super) fn feature_switch(&self, feature: AiFeature, cx: &mut Context<Self>) -> Div {
        let id = match feature {
            AiFeature::Agents => "ai-agents",
            AiFeature::Spawn => "ai-spawn",
            AiFeature::Close => "ai-close",
            AiFeature::Notify => "ai-notify",
            AiFeature::Instructions => "ai-instructions",
            AiFeature::OrchestratorInstructions => "ai-orchestrator-instructions",
            AiFeature::Commands => "ai-commands",
        };
        let on = enabled(feature);
        row().flex_none().child(
            switch(id.into(), on)
                .on_click(cx.listener(move |v, _, _, cx| v.toggle_feature(feature, cx))),
        )
    }

    /// Only the explicit terminal option clears the starter.
    pub(super) fn default_agent_choice(&self, cx: &mut Context<Self>) -> Div {
        let chosen = default_agent();
        let integrated = chosen.is_some_and(Starter::integrated);
        let agents = Agent::ALL.into_iter().map(Some).chain([None]).map(|agent| {
            let selected = chosen.map(Starter::agent) == agent;
            let (id, glyph, label) = match agent {
                Some(agent) => (agent.command(), agent_icon(agent), agent.name()),
                None => (
                    "terminal-only",
                    Icon::Terminal,
                    tr("Solo terminal", "Terminal only"),
                ),
            };
            let color = if selected { ink::white() } else { ink::text() };
            row()
                .id(id)
                .flex_none()
                .max_w_full()
                .gap(zpx(7.))
                .px(zpx(10.))
                .py(zpx(6.))
                .rounded(zpx(5.))
                .border_1()
                .border_color(rgb(if selected { ink::blue() } else { ink::border() }))
                .text_color(rgb(color))
                .cursor_pointer()
                .when(selected, |el| el.bg(rgb(ink::active())))
                .when(!selected, |el| el.hover(|s| s.bg(rgb(ink::selected()))))
                .child(icon(glyph, color))
                .child(div().min_w_0().child(label))
                .on_click(cx.listener(move |v, _, _, cx| match agent {
                    Some(agent) => v.pick_default_agent(agent, cx),
                    None => v.choose_default_agent(None, cx),
                }))
        });
        let mode = switch("default-agent-integrated".into(), integrated)
            .when(chosen.is_some(), |el| {
                el.on_click(cx.listener(move |v, _, _, cx| v.toggle_agent_mode(cx)))
            })
            .when(chosen.is_none(), |el| {
                el.opacity(0.45).cursor(gpui::CursorStyle::Arrow)
            });
        row()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(zpx(6.))
            .children(agents)
            .child(
                row()
                    .w_full()
                    .min_w_0()
                    .mt(zpx(6.))
                    .gap(zpx(8.))
                    .child(mode)
                    .child(div().min_w_0().flex_1().child(tr(
                        "Usar el modo integrado (recomendado)",
                        "Use integrated mode (recommended)",
                    ))),
            )
    }

    pub(super) fn step_agent(&mut self, forward: bool, cx: &mut Context<Self>) {
        let current = default_agent().map(Starter::agent);
        let agents = Agent::ALL;
        let i = agents
            .iter()
            .position(|&a| Some(a) == current)
            .unwrap_or(agents.len());
        let next = if forward { i + 1 } else { i.saturating_sub(1) };
        if let Some(&agent) = agents.get(next) {
            self.pick_default_agent(agent, cx);
        } else {
            self.choose_default_agent(None, cx);
        }
    }

    pub(super) fn toggle_agent_mode(&mut self, cx: &mut Context<Self>) {
        self.choose_default_agent(default_agent().map(Starter::toggle_mode), cx);
    }

    fn pick_default_agent(&mut self, agent: Agent, cx: &mut Context<Self>) {
        let next = match default_agent() {
            Some(current) if current.agent() == agent => return,
            Some(Starter::Integrated(_)) => Some(Starter::Integrated(agent)),
            _ => Some(Starter::Terminal(agent)),
        };
        self.choose_default_agent(next, cx);
    }

    fn choose_default_agent(&mut self, agent: Option<Starter>, cx: &mut Context<Self>) {
        if agent == default_agent() {
            return;
        }
        let stored = agent.map_or("", Starter::id);
        set_default_agent(stored);
        self.persist(DEFAULT_AGENT, stored.into(), cx);
        cx.notify();
    }

    pub(super) fn toggle_feature(&mut self, feature: AiFeature, cx: &mut Context<Self>) {
        self.change_ai(cx, move |_, _| {
            let then = |v: &mut Self, stored: bool, cx: &mut Context<Self>| {
                if stored && !enabled(AiFeature::Commands) {
                    v.end_commands(cx);
                }
            };
            Some((vec![(feature, !enabled(feature))], Box::new(then)))
        });
    }

    /// Changes AI choices with the write off the UI thread. One change runs at a time: `decide`
    /// is called once the ones asked for before are stored, at once when there is none.
    pub(super) fn change_ai(
        &mut self,
        cx: &mut Context<Self>,
        decide: impl FnOnce(&mut Self, &mut Context<Self>) -> Option<AiWrite> + 'static,
    ) {
        let save = self.services.ai_choices;
        let (done, next) = smol::channel::bounded::<()>(1);
        let before = LAST_CHANGE.replace(Some(next));
        let step = match before.filter(|before| !before.is_closed()) {
            Some(before) => Err((before, decide)),
            None => match decide(self, cx) {
                Some(write) => Ok(write),
                None => return,
            },
        };
        cx.spawn(async move |this, cx| {
            // Dropped on every way out, which lets the next change start.
            let _done = done;
            let (changes, then) = match step {
                Ok(write) => write,
                Err((before, decide)) => {
                    // Nothing is sent: it ends when the change before drops its end.
                    before.recv().await.ok();
                    match this.update(cx, decide) {
                        Ok(Some(write)) => write,
                        _ => return,
                    }
                }
            };
            let control = match changes.as_slice() {
                [(feature, _)] => super::preferences_view::Setting::for_feature(*feature),
                _ => super::preferences_view::Setting::Experience,
            };
            let saved = cx
                .background_executor()
                .spawn(async move { save(&changes) })
                .await;
            this.update(cx, |v, cx| {
                v.nav
                    .preferences
                    .record(control, saved.as_ref().err().map(ToString::to_string));
                match &saved {
                    Ok(stored) => set_stored(stored),
                    Err(e) => {
                        v.notice = Some(localize!(
                            "No se pudo guardar la preferencia: {e}",
                            "Could not save preference: {e}"
                        ));
                    }
                }
                then(v, saved.is_ok(), cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn instructions_text(&self, whom: For, cx: &Context<Self>) -> Option<String> {
        let input = self.nav.instructions[whom as usize].input.as_ref()?;
        Some(input.read(cx).text().into())
    }

    /// Types at the end of the box.
    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn type_instructions(&mut self, whom: For, text: &str, cx: &mut Context<Self>) {
        let input = self.nav.instructions[whom as usize].input.clone().unwrap();
        input.update(cx, |input, cx| {
            let end = input.text().len();
            input.select_range(end..end, cx);
            input.type_text(text, cx);
        });
    }

    /// Shows what is stored now, as another window may have changed it.
    pub(super) fn load_ai_choices(&mut self) {
        if let Ok(stored) = (self.services.ai_choices)(&[]) {
            set_stored(&stored);
        }
    }

    /// Reads the instructions again, as the file may have been edited outside.
    pub(super) fn load_instructions(&mut self, cx: &mut Context<Self>) {
        for (whom, read) in [
            (For::Workers, self.services.worker_instructions),
            (For::Orchestrators, self.services.orchestrator_instructions),
        ] {
            let job = cx.background_executor().spawn(async move { read() });
            cx.spawn(async move |this, cx| {
                let found = job.await;
                this.update(cx, |v, cx| v.show_instructions(whom, found, cx))
                    .ok();
            })
            .detach();
        }
    }

    fn show_instructions(
        &mut self,
        whom: For,
        found: std::io::Result<Option<String>>,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        // What is on its way to the file is newer than what was read.
        if self.persisting && self.nav.instructions[whom as usize].input.is_some() {
            return;
        }
        let text = match found {
            Ok(text) => text.unwrap_or_default(),
            Err(e) => {
                self.nav.instructions[whom as usize] = Instructions {
                    error: Some(localize!(
                        "No se pudieron leer las instrucciones: {e}",
                        "Cannot read the instructions: {e}"
                    )),
                    ..Instructions::default()
                };
                return;
            }
        };
        let shown = &self.nav.instructions[whom as usize];
        if let Some(input) = &shown.input
            && input.read(cx).text().trim() == text
        {
            return;
        }
        let input = cx.new(Editor::text_box);
        input.update(cx, |input, cx| input.reset(&text, cx));
        cx.subscribe(&input, move |v, input, _: &TextChanged, cx| {
            let text = input.read(cx).text().to_owned();
            v.instructions_edited(whom, text, cx);
        })
        .detach();
        self.nav.instructions[whom as usize] = Instructions {
            input: Some(input),
            saved: text,
            error: None,
        };
    }

    fn instructions_edited(&mut self, whom: For, text: String, cx: &mut Context<Self>) {
        cx.notify();
        let file = match whom {
            For::Workers => INSTRUCTIONS_FILE,
            For::Orchestrators => ORCHESTRATOR_FILE,
        };
        let shown = &mut self.nav.instructions[whom as usize];
        // The file ends in a new line of its own.
        if text.len() >= MAX_INSTRUCTIONS {
            shown.error = Some(
                tr(
                    "No se guardó: el máximo son 16 KiB.",
                    "Not saved: the most is 16 KiB.",
                )
                .into(),
            );
            return;
        }
        shown.error = None;
        if text != shown.saved {
            shown.saved.clone_from(&text);
            self.persist(file, text, cx);
        }
    }

    pub(super) fn instructions_settings(&self, whom: For, cx: &mut Context<Self>) -> Div {
        let shown = &self.nav.instructions[whom as usize];
        let (feature, id, example) = match whom {
            For::Workers => (
                AiFeature::Instructions,
                "worker-instructions",
                tr(
                    "Por ejemplo: No corras la suite completa.",
                    "For example: Do not run the whole test suite.",
                ),
            ),
            For::Orchestrators => (
                AiFeature::OrchestratorInstructions,
                "orchestrator-instructions",
                tr(
                    "Por ejemplo: Pregúntame antes de fusionar.",
                    "For example: Ask me before merging.",
                ),
            ),
        };
        let body = div()
            .flex()
            .flex_col()
            .gap(zpx(8.))
            .child(self.feature_switch(feature, cx));
        // Reserve the editor while reading so later search targets stay in view.
        let height = zpx(180.);
        let body = body.when(shown.input.is_none() && shown.error.is_none(), |body| {
            body.child(
                div()
                    .h(height)
                    .text_color(rgb(ink::muted()))
                    .child(tr("Cargando instrucciones…", "Loading instructions…")),
            )
        });
        let body = body.when_some(shown.input.as_ref(), |body, input| {
            let focus = input.focus_handle(cx);
            let empty = input.read(cx).text().is_empty();
            body.child(
                div()
                    .id(id)
                    .relative()
                    .h(height)
                    .px(zpx(8.))
                    .py(zpx(4.))
                    .line_height(zpx(20.))
                    .overflow_hidden()
                    .border_1()
                    .border_color(rgb(ink::border()))
                    .rounded(zpx(4.))
                    .bg(rgb(ink::page()))
                    .cursor_text()
                    .on_mouse_down(gpui::MouseButton::Left, move |_, w, cx| w.focus(&focus, cx))
                    .when(empty, |el| {
                        el.child(
                            div()
                                .absolute()
                                .left(zpx(10.))
                                .text_color(rgb(ink::muted()))
                                .child(example),
                        )
                    })
                    .child(input.clone()),
            )
        });
        body.when_some(shown.error.clone(), |body, error| {
            body.child(div().text_color(rgb(ink::red())).child(error))
        })
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::ui::editor_regressions::plain_view;
    use gpui::{AppContext, Bounds, Pixels, Render, Window, px};
    use std::{path::Path, rc::Rc};

    #[test]
    fn autocompact_reads_token_counts_and_keeps_old_limits_relative() {
        assert_eq!(autocompact(), Autocompact::Native);
        for percent in [70, 80, 90, 95] {
            set_autocompact(&percent.to_string());
            assert_eq!(autocompact().tokens(1000), Some(percent * 10));
        }
        set_autocompact("max");
        assert_eq!(autocompact().tokens(123456), Some(123456));
        for n in TOKEN_PRESETS {
            set_autocompact(&format!("tokens:{n}"));
            assert_eq!(autocompact().tokens(1_000_000), Some(n));
        }
        assert_eq!(token_count(1_234_567), "1 234 567");
        for stored in ["0", "", "invalid", "101", "80%", "tokens:0"] {
            set_autocompact(stored);
            assert_eq!(autocompact(), Autocompact::Native);
        }
    }

    struct Narrow {
        view: Entity<ReviewView>,
        seen: Rc<RefCell<Vec<Bounds<Pixels>>>>,
    }

    impl Render for Narrow {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let seen = self.seen.clone();
            let picker = self.view.update(cx, |v, cx| v.default_agent_choice(cx));
            div().flex().flex_col().w(px(310.)).child(
                picker.on_children_prepainted(move |bounds, _, _| *seen.borrow_mut() = bounds),
            )
        }
    }

    #[test]
    fn the_default_agent_picker_preserves_mode_and_can_return_to_a_shell() {
        gpui_platform::headless().run(|cx| {
            let view = cx.new(|cx| plain_view(Path::new("agents"), "", cx));
            view.update(cx, |v, cx| {
                set_default_agent("codex");
                let codex = default_agent().unwrap();
                v.choose_default_agent(Some(codex.toggle_mode()), cx);
                assert_eq!(default_agent().unwrap().id(), "codex-acp");
                v.pick_default_agent(Agent::ClaudeCode, cx);
                assert_eq!(default_agent().unwrap().id(), "claude-acp");
                v.choose_default_agent(default_agent().map(Starter::toggle_mode), cx);
                assert_eq!(default_agent().unwrap().id(), "claude");
                v.pick_default_agent(Agent::ClaudeCode, cx);
                assert_eq!(default_agent(), Some(Starter::Terminal(Agent::ClaudeCode)));
                v.choose_default_agent(None, cx);
                assert_eq!(default_agent(), None);
                v.pick_default_agent(Agent::Pi, cx);
                assert_eq!(default_agent(), Some(Starter::Terminal(Agent::Pi)));
            });
            cx.spawn(async move |cx| cx.update(|cx| cx.quit())).detach();
        });
    }

    #[test]
    fn the_default_agent_picker_wraps_inside_a_narrow_card() {
        let seen = Rc::<RefCell<Vec<_>>>::default();
        let drawn = seen.clone();
        gpui_platform::headless().run(move |cx| {
            let view = cx.new(|cx| plain_view(Path::new("agents"), "", cx));
            set_default_agent("codex");
            crate::ui::settings::set_zoom(125);
            let open = cx.open_window(Default::default(), move |_, cx| {
                cx.new(|_| Narrow { view, seen: drawn })
            });
            cx.spawn(async move |cx| {
                open.await.expect("window");
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        let bounds = seen.borrow();
        assert!(bounds.iter().all(|b| b.right() <= px(310.)), "{bounds:?}");
        assert_eq!(
            bounds.len(),
            Agent::ALL.len() + 2,
            "agent buttons, terminal only and mode"
        );
        assert!(bounds.last().unwrap().top() >= bounds[Agent::ALL.len()].bottom());
    }
}
