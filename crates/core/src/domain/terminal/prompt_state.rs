//! What may be in the prompt of a terminal, from what was sent to it and what its agent
//! reported. Pure: the service says when a program asks a question, what the screen of an
//! agent shows and whether it had time to draw it.
use crate::domain::{agent::Activity, keys::KeyPress};

/// What may be in the prompt of a terminal, typed and not yet taken by a turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Draft {
    Unsent,
    /// Only what Pr00fview pasted: the user wrote nothing there.
    Left,
    /// The last thing typed was Enter.
    Submitted,
}

/// The prompt of one terminal. `asking` says that its agent waits for a reply: what is
/// typed then answers it and stays out of the prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptState {
    draft: Option<Draft>,
    /// What the user wrote in the prompt, while every key since it was empty says so
    /// exactly: `None` once something else edited it.
    message: Option<String>,
    /// Something but Enter was typed at a question. It may have been typed after the answer,
    /// with the agent yet to report it, so until the next Enter it may be in the prompt.
    answering: bool,
    /// What was last typed ends in `\`, so an Enter only breaks the line.
    escaped: bool,
    /// A `\` was typed, which moving or erasing may leave right before the cursor.
    backslash: bool,
    /// An Enter may have sent nothing, so only a new turn takes it: an `@` may have opened
    /// a completion, or an edit may have left the cursor after a `\`.
    doubtful: bool,
}

impl Default for PromptState {
    fn default() -> Self {
        Self::new()
    }
}

impl PromptState {
    /// The prompt of a terminal nothing was typed in.
    pub fn new() -> Self {
        Self {
            draft: None,
            message: Some(String::new()),
            answering: false,
            escaped: false,
            backslash: false,
            doubtful: false,
        }
    }

    pub fn draft(&self) -> Option<Draft> {
        self.draft
    }

    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    pub fn escaped(&self) -> bool {
        self.escaped
    }

    pub fn backslash(&self) -> bool {
        self.backslash
    }

    pub fn doubtful(&self) -> bool {
        self.doubtful
    }

    /// Something was typed for its program.
    fn wrote(&mut self, draft: Draft, asking: bool) {
        // Enter where nothing was typed sends nothing, so no turn would follow to clear it.
        let empty = draft == Draft::Submitted && self.draft.is_none() && !self.answering;
        self.answering = asking && draft == Draft::Unsent;
        if !asking && !empty {
            self.draft = Some(draft);
        }
    }

    /// Keeps [`Self::message`] up to date with a key press.
    fn follow_message(&mut self, press: &KeyPress, asking: bool) {
        // An answer to a question is not part of it.
        if asking {
            return;
        }
        let modified = press.control || press.alt || press.platform;
        match press.key.as_str() {
            "enter" if !(modified || press.shift || self.escaped) => {
                self.message = Some(String::new());
            }
            "c" if press.control => self.message = Some(String::new()),
            "backspace" if !modified => {
                if let Some(message) = &mut self.message {
                    message.pop();
                }
            }
            _ => match press.text.as_ref().filter(|_| !modified) {
                Some(text) if !text.chars().any(char::is_control) => {
                    if let Some(message) = &mut self.message {
                        message.push_str(text);
                    }
                }
                _ => self.message = None,
            },
        }
    }

    /// Notes what was typed, for what a later Enter may do with it.
    pub fn typed_text(&mut self, text: &str) {
        self.escaped = text.ends_with('\\');
        self.backslash |= text.contains('\\');
        self.doubtful |= text.contains('@');
    }

    /// A key press reached the program.
    pub fn key(&mut self, press: &KeyPress, asking: bool) {
        self.follow_message(press, asking);
        // With a modifier, Enter only breaks the line.
        let plain = !(press.shift || press.alt || press.control);
        let draft = match press.key.as_str() {
            "enter" if plain => Some(match self.escaped {
                true => Draft::Unsent,
                false => Draft::Submitted,
            }),
            // These move or erase: they leave nothing in a prompt that was empty.
            "left" | "home" | "end" | "pageup" | "pagedown" | "down" | "backspace" | "delete" => {
                None
            }
            // Cycles the mode of an agent; a plain Tab may complete a command.
            "tab" if press.shift => None,
            _ => Some(Draft::Unsent),
        };
        let Some(draft) = draft else {
            // What moving or erasing leaves before the cursor cannot be seen from here.
            self.doubtful |= self.backslash;
            return;
        };
        self.wrote(draft, asking);
        let text = press.text.as_deref().unwrap_or(&press.key);
        self.typed_text(if press.key == "enter" { "" } else { text });
    }

    /// A paste reached the program. A message longer than `limit` bytes is not kept.
    pub fn pasted(&mut self, text: &str, limit: usize, asking: bool) {
        self.wrote(Draft::Unsent, asking);
        self.typed_text(text);
        if let Some(message) = &mut self.message {
            message.push_str(&text.replace("\r\n", "\n").replace('\r', "\n"));
            if message.len() > limit {
                self.message = None;
            }
        }
    }

    /// The wheel reached the program, as `arrows` or as a report, going `up` or down.
    pub fn wheeled(&mut self, arrows: bool, up: bool, asking: bool) {
        // Arrows may bring back an old prompt, though not downwards from an empty one.
        if arrows && (up || self.draft.is_some()) {
            self.wrote(Draft::Unsent, asking);
        }
        self.message = None;
    }

    /// A mouse report reached the program, which can move the insertion point without a
    /// key press.
    pub fn moved(&mut self) {
        self.message = None;
        self.doubtful |= self.backslash;
    }

    /// `message` was pasted by Pr00fview and waits there, unsent.
    pub fn left(&mut self, message: &str, asking: bool) {
        let untouched = self.draft != Some(Draft::Unsent);
        self.wrote(Draft::Unsent, asking);
        if untouched && self.draft == Some(Draft::Unsent) {
            self.draft = Some(Draft::Left);
        }
        self.typed_text(message);
    }

    /// A line was pasted and submitted by Pr00fview.
    pub fn submitted(&mut self) {
        self.draft = Some(Draft::Submitted);
    }

    /// The message was erased from the prompt.
    pub fn erased(&mut self) {
        self.draft = None;
        self.message = Some(String::new());
    }

    /// The agent reports other than it did: it was doing `before` and now does `now`.
    pub fn agent_moved(&mut self, before: Option<Activity>, now: Option<Activity>) {
        // A new turn takes what was submitted. One that only resumes after a question, or
        // starts by itself over an unsent draft, leaves the prompt as it was.
        // The end of a turn releases an Enter pressed during it: the agent may take what
        // it queued without starting another one.
        let began = now == Some(Activity::Working) && before != Some(Activity::AwaitingReply);
        let ended = matches!(now, Some(Activity::Done | Activity::Error))
            && matches!(before, Some(Activity::Working | Activity::AwaitingReply));
        if now != before
            && (began || ended && !self.doubtful)
            && self.draft == Some(Draft::Submitted)
        {
            self.draft = None;
            self.backslash = false;
            self.doubtful = false;
        }
        // A question may be what took that Enter, pressed before the agent said it was
        // asking: the draft may still be in the prompt, so no end of turn releases it.
        if now == Some(Activity::AwaitingReply) && self.draft == Some(Draft::Submitted) {
            self.draft = Some(Draft::Unsent);
        }
    }

    /// Whether Enter would send a message the user wrote. `shown_empty` says that the screen,
    /// drawn since the last input, shows an empty prompt.
    pub fn holds_message(&self, shown_empty: bool) -> bool {
        !self.answering
            // A `\` before Enter only breaks the line.
            && !self.escaped
            && matches!(self.draft, Some(Draft::Unsent | Draft::Left))
            && !shown_empty
    }

    /// Whether a paste and Enter would send the paste alone. The screen of an agent whose
    /// prompt is known says so (`shown_empty`), however the keys went, once it is `settled`;
    /// of others, only what was typed does.
    pub fn free(&self, shown_empty: Option<bool>, settled: impl FnOnce() -> bool) -> bool {
        match shown_empty {
            Some(empty) => empty && settled(),
            None => self.draft.is_none() && !self.answering,
        }
    }

    /// Whether a paste nobody asked for now would land in a prompt the user is not writing.
    /// Without this it goes in the middle of their message. Arguments as for [`Self::free`].
    pub fn unwritten(&self, shown_empty: Option<bool>, settled: impl FnOnce() -> bool) -> bool {
        (self.draft != Some(Draft::Unsent) && !self.answering)
            || shown_empty == Some(true) && self.free(shown_empty, settled)
    }
}
