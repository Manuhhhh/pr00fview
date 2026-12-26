//! Settings of what agents may do through Pr00fview. The window only stores the choices:
//! the service and `pr00fview --agents` are what obey them.
use super::editor::{Editor, TextChanged};
use super::preferences_view::{segment, segments};
use super::settings::zpx;
use super::style::{row, switch};
use super::theme::ink;
use super::{Context, ReviewView, localize, tr};
use gpui::{Div, Entity, Focusable, div, prelude::*, rgb};
pub(super) use pr00fview_core::domain::agent::{AI_PREFERENCE, INSTRUCTIONS_FILE};
use pr00fview_core::domain::agent::{Agent, AiFeature, Experience, MAX_INSTRUCTIONS};
use std::cell::{Cell, RefCell};

thread_local! {
    /// The stored choices. Read and written on the GPUI thread only.
    static STORED: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Name under which the agent a new session starts is stored, by its command.
pub(super) const DEFAULT_AGENT: &str = "default-agent";

/// What can open in a new session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Starter {
    /// Typed in the session's shell.
    Terminal(Agent),
    /// An ACP session with no terminal.
    Integrated(Agent),
}

impl Starter {
    pub(super) fn all() -> impl Iterator<Item = Self> {
        Agent::ALL
            .into_iter()
            .map(Self::Terminal)
            .chain(Agent::ALL.into_iter().map(Self::Integrated))
    }

    /// How it is stored, also the id of its buttons.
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

thread_local! {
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

/// The box of the instructions for workers.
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
            AiFeature::Commands => "ai-commands",
        };
        let on = enabled(feature);
        row().flex_none().child(
            switch(id.into(), on)
                .on_click(cx.listener(move |v, _, _, cx| v.toggle_feature(feature, cx))),
        )
    }

    /// The buttons that choose the agent a new session starts, or none.
    pub(super) fn default_agent_choice(&self, cx: &mut Context<Self>) -> Div {
        let chosen = default_agent();
        let agents = std::iter::once(None).chain(Starter::all().map(Some));
        let segments = segments(
            agents
                .map(|agent| {
                    let id = agent.map_or("default-shell", Starter::id);
                    let name = agent.map_or(tr("Ninguno", "None"), Starter::name);
                    segment(id, name, chosen == agent)
                        .on_click(cx.listener(move |v, _, _, cx| v.choose_default_agent(agent, cx)))
                })
                .collect(),
        );
        div().flex().child(segments.flex_wrap())
    }

    fn choose_default_agent(&mut self, agent: Option<Starter>, cx: &mut Context<Self>) {
        let stored = agent.map_or("", Starter::id);
        set_default_agent(stored);
        self.persist(DEFAULT_AGENT, stored.into(), cx);
        cx.notify();
    }

    pub(super) fn toggle_feature(&mut self, feature: AiFeature, cx: &mut Context<Self>) {
        // Written at once rather than queued: a small file, and what the other windows
        // chose has to be read in the same step.
        match (self.services.ai_choices)(Some((feature, !enabled(feature)))) {
            Ok(stored) => set_stored(&stored),
            Err(e) => {
                self.notice = Some(localize!(
                    "No se pudo guardar la preferencia: {e}",
                    "Could not save preference: {e}"
                ));
            }
        }
        cx.notify();
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn instructions_text(&self, cx: &Context<Self>) -> Option<String> {
        let input = self.nav.instructions.input.as_ref()?;
        Some(input.read(cx).text().into())
    }

    /// Types at the end of the box.
    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn type_instructions(&mut self, text: &str, cx: &mut Context<Self>) {
        let input = self.nav.instructions.input.clone().unwrap();
        input.update(cx, |input, cx| {
            let end = input.text().len();
            input.select_range(end..end, cx);
            input.type_text(text, cx);
        });
    }

    /// Shows what is stored now, as another window may have changed it.
    pub(super) fn load_ai_choices(&mut self) {
        if let Ok(stored) = (self.services.ai_choices)(None) {
            set_stored(&stored);
        }
    }

    /// Reads the instructions again, as the file may have been edited outside.
    pub(super) fn load_instructions(&mut self, cx: &mut Context<Self>) {
        let read = self.services.worker_instructions;
        let job = cx.background_executor().spawn(async move { read() });
        cx.spawn(async move |this, cx| {
            let found = job.await;
            this.update(cx, |v, cx| v.show_instructions(found, cx)).ok();
        })
        .detach();
    }

    fn show_instructions(
        &mut self,
        found: std::io::Result<Option<String>>,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        // What is on its way to the file is newer than what was read.
        if self.persisting && self.nav.instructions.input.is_some() {
            return;
        }
        let text = match found {
            Ok(text) => text.unwrap_or_default(),
            Err(e) => {
                self.nav.instructions = Instructions {
                    error: Some(localize!(
                        "No se pudieron leer las instrucciones: {e}",
                        "Cannot read the instructions: {e}"
                    )),
                    ..Instructions::default()
                };
                return;
            }
        };
        let shown = &self.nav.instructions;
        if let Some(input) = &shown.input
            && input.read(cx).text().trim() == text
        {
            return;
        }
        let input = cx.new(Editor::text_box);
        input.update(cx, |input, cx| input.reset(&text, cx));
        cx.subscribe(&input, |v, input, _: &TextChanged, cx| {
            let text = input.read(cx).text().to_owned();
            v.instructions_edited(text, cx);
        })
        .detach();
        self.nav.instructions = Instructions {
            input: Some(input),
            saved: text,
            error: None,
        };
    }

    fn instructions_edited(&mut self, text: String, cx: &mut Context<Self>) {
        cx.notify();
        // The file ends in a new line of its own.
        if text.len() >= MAX_INSTRUCTIONS {
            self.nav.instructions.error = Some(
                tr(
                    "No se guardó: el máximo son 16 KiB.",
                    "Not saved: the most is 16 KiB.",
                )
                .into(),
            );
            return;
        }
        self.nav.instructions.error = None;
        if text != self.nav.instructions.saved {
            self.nav.instructions.saved.clone_from(&text);
            self.persist(INSTRUCTIONS_FILE, text, cx);
        }
    }

    pub(super) fn instructions_settings(&self, cx: &mut Context<Self>) -> Div {
        let shown = &self.nav.instructions;
        let body = div()
            .flex()
            .flex_col()
            .gap(zpx(8.))
            .child(self.feature_switch(AiFeature::Instructions, cx));
        let body = body.when_some(shown.input.as_ref(), |body, input| {
            let focus = input.focus_handle(cx);
            let empty = input.read(cx).text().is_empty();
            body.child(
                div()
                    .id("worker-instructions")
                    .relative()
                    .h(zpx(180.))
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
                                .child(tr(
                                    "Por ejemplo: No corras la suite completa.",
                                    "For example: Do not run the whole test suite.",
                                )),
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
