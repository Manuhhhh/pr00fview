//! The commands that keys run, and which keys the user chose for them. Pure rules.
use std::{collections::BTreeMap, fmt};

/// The key of a chord that stands for any digit from 1 to 9.
pub const DIGIT: &str = "digit";
const AFTER_SPACE: &str = "space ";

/// Keys pressed together.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Chord {
    /// Pressed while Space is held, which starts it.
    pub after_space: bool,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub platform: bool,
    /// Lowercase name, such as `a`, `up` or `f5`.
    pub key: String,
}

impl Chord {
    /// Reads `ctrl-shift-t` or `space e`, as [`Chord`] is written.
    pub fn parse(text: &str) -> Option<Self> {
        let mut chord = Self::default();
        let mut rest = text;
        if let Some(key) = rest.strip_prefix(AFTER_SPACE) {
            chord.after_space = true;
            rest = key;
        }
        while let Some((held, key)) = rest.split_once('-').filter(|(_, key)| !key.is_empty()) {
            let held = match held {
                "ctrl" => &mut chord.control,
                "alt" => &mut chord.alt,
                "shift" => &mut chord.shift,
                "cmd" => &mut chord.platform,
                _ => return None,
            };
            if std::mem::replace(held, true) {
                return None;
            }
            rest = key;
        }
        let name = rest.chars().count() == 1 || rest.chars().all(|c| c.is_ascii_alphanumeric());
        if rest.is_empty() || !name || rest.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return None;
        }
        chord.key = rest.to_lowercase();
        Some(chord)
    }

    /// Whether a press of one is a press of the other. The shift that a symbol takes depends
    /// on the keyboard, so it does not count.
    pub fn meets(&self, other: &Self) -> bool {
        let digit = |a: &Self, b: &Self| a.key == DIGIT && b.digit().is_some();
        (self.after_space, self.control, self.alt, self.platform)
            == (other.after_space, other.control, other.alt, other.platform)
            && (self.shift == other.shift || self.is_symbol())
            && (self.key == other.key || digit(self, other) || digit(other, self))
    }

    /// The digit from 1 to 9 it is made with.
    pub fn digit(&self) -> Option<usize> {
        self.key.parse().ok().filter(|n| (1..=9).contains(n))
    }

    fn is_symbol(&self) -> bool {
        let mut chars = self.key.chars();
        chars.next().is_some_and(|c| !c.is_alphanumeric()) && chars.next().is_none()
    }

    fn held(&self) -> bool {
        self.control || self.alt || self.platform
    }

    /// Whether it writes something where text is typed.
    fn types(&self) -> bool {
        !self.held() && (self.key.chars().count() == 1 || [DIGIT, "space"].contains(&&*self.key))
    }

    fn is_function_key(&self) -> bool {
        let number = self
            .key
            .strip_prefix('f')
            .and_then(|n| n.parse::<u8>().ok());
        number.is_some()
    }
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, text) in [
            (self.after_space, AFTER_SPACE),
            (self.control, "ctrl-"),
            (self.alt, "alt-"),
            (self.shift, "shift-"),
            (self.platform, "cmd-"),
        ] {
            if on {
                f.write_str(text)?;
            }
        }
        f.write_str(&self.key)
    }
}

/// Where a command listens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// The whole window, terminals included.
    Everywhere,
    /// The window while no terminal has the keyboard.
    Code,
    /// The text being written.
    Editor,
    Terminal,
    /// The prompt of an integrated agent.
    Chat,
    /// The review, while nothing is being written.
    Review,
    /// The tree of files.
    Explorer,
    /// Menus, dialogs, lists and fields. The usual keys always work there, so that nobody is
    /// locked in one: a chosen key is one more.
    Dialogs,
}

impl Scope {
    pub const ALL: [Self; 8] = [
        Self::Everywhere,
        Self::Code,
        Self::Editor,
        Self::Terminal,
        Self::Chat,
        Self::Review,
        Self::Explorer,
        Self::Dialogs,
    ];

    /// Whether one press could reach both.
    fn overlaps(self, other: Self) -> bool {
        use Scope::*;
        let one_way = |a, b| match a {
            Everywhere => true,
            Code => b != Terminal,
            Editor => b == Dialogs,
            Chat => matches!(b, Editor | Terminal | Dialogs),
            Review => b == Explorer,
            _ => false,
        };
        self == other || one_way(self, other) || one_way(other, self)
    }
}

macro_rules! commands {
    ($($command:ident, $id:literal, $scope:ident, [$($key:literal),*];)+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub enum Command { $($command),+ }

        impl Command {
            pub const ALL: &'static [Self] = &[$(Self::$command),+];

            /// Its name in the stored choice.
            pub fn id(self) -> &'static str {
                match self { $(Self::$command => $id),+ }
            }

            pub fn scope(self) -> Scope {
                match self { $(Self::$command => Scope::$scope),+ }
            }

            fn keys(self) -> &'static [&'static str] {
                match self { $(Self::$command => &[$($key),*]),+ }
            }
        }
    };
}

commands! {
    GoToFile, "go-to-file", Everywhere, ["space e"];
    NewTab, "new-tab", Everywhere, ["ctrl-t"];
    NewTerminal, "new-terminal", Everywhere, ["ctrl-shift-t"];
    NewOrchestrator, "new-orchestrator", Everywhere, ["ctrl-shift-o"];
    NewAgent, "new-agent", Everywhere, ["ctrl-shift-a"];
    NewAgentTab, "new-agent-tab", Everywhere, [];
    CloseWindow, "close-window", Everywhere, ["ctrl-w"];
    RenameTab, "rename-tab", Everywhere, ["alt-r"];
    RenameTerminal, "rename-terminal", Everywhere, ["alt-shift-r"];
    PickFile, "pick-file", Everywhere, ["ctrl-digit"];
    PreviousFile, "previous-file", Everywhere, ["ctrl-left"];
    NextFile, "next-file", Everywhere, ["ctrl-right"];
    SwapFile, "swap-file", Everywhere, ["ctrl-shift-digit"];
    MoveFileLeft, "move-file-left", Everywhere, ["ctrl-shift-left"];
    MoveFileRight, "move-file-right", Everywhere, ["ctrl-shift-right"];
    PickTab, "pick-tab", Everywhere, ["alt-digit"];
    PreviousTab, "previous-tab", Everywhere, ["alt-left"];
    NextTab, "next-tab", Everywhere, ["alt-right"];
    SwapTab, "swap-tab", Everywhere, ["alt-shift-digit"];
    MoveTabLeft, "move-tab-left", Everywhere, ["alt-shift-left"];
    MoveTabRight, "move-tab-right", Everywhere, ["alt-shift-right"];
    AddNote, "add-note", Everywhere, ["ctrl-shift-n"];
    ZoomIn, "zoom-in", Everywhere, ["ctrl-+", "ctrl-="];
    ZoomOut, "zoom-out", Everywhere, ["ctrl--"];
    ZoomReset, "zoom-reset", Everywhere, ["ctrl-0"];

    Menu, "menu", Code, ["f10"];
    Save, "save", Code, ["ctrl-s", "cmd-s"];
    Find, "find", Code, ["ctrl-f"];
    GoToDefinition, "go-to-definition", Code, ["f12"];

    Undo, "undo", Editor, ["ctrl-z", "cmd-z"];
    Redo, "redo", Editor, ["ctrl-shift-z", "ctrl-y", "cmd-shift-z"];
    Cut, "cut", Editor, ["ctrl-x", "cmd-x"];
    Copy, "copy", Editor, ["ctrl-c", "cmd-c"];
    Paste, "paste", Editor, ["ctrl-v", "cmd-v"];
    SelectAll, "select-all", Editor, ["ctrl-a", "cmd-a"];
    Complete, "complete", Editor, ["ctrl-space"];
    MoveLinesUp, "move-lines-up", Editor, ["alt-up"];
    MoveLinesDown, "move-lines-down", Editor, ["alt-down"];
    Left, "left", Editor, ["left"];
    Right, "right", Editor, ["right"];
    Up, "up", Editor, ["up"];
    Down, "down", Editor, ["down"];
    WordLeft, "word-left", Editor, ["ctrl-left"];
    WordRight, "word-right", Editor, ["ctrl-right"];
    Home, "home", Editor, ["home"];
    End, "end", Editor, ["end"];
    SelectLeft, "select-left", Editor, ["shift-left"];
    SelectRight, "select-right", Editor, ["shift-right"];
    SelectUp, "select-up", Editor, ["shift-up"];
    SelectDown, "select-down", Editor, ["shift-down"];
    SelectWordLeft, "select-word-left", Editor, ["ctrl-shift-left"];
    SelectWordRight, "select-word-right", Editor, ["ctrl-shift-right"];
    SelectHome, "select-home", Editor, ["shift-home"];
    SelectEnd, "select-end", Editor, ["shift-end"];
    Backspace, "backspace", Editor, ["backspace", "shift-backspace"];
    Delete, "delete", Editor, ["delete"];
    DeleteWordBackward, "delete-word-backward", Editor, ["ctrl-backspace"];
    DeleteWordForward, "delete-word-forward", Editor, ["ctrl-delete"];
    Enter, "enter", Editor, ["enter"];
    Tab, "tab", Editor, ["tab"];

    ResetChat, "reset-chat", Chat, [];
    ResumeChat, "resume-chat", Chat, [];
    UndoMessage, "undo-message", Chat, [];
    CompactChat, "compact-chat", Chat, [];
    TerminalCopy, "terminal-copy", Terminal, ["ctrl-shift-c"];
    TerminalPaste, "terminal-paste", Terminal, ["ctrl-shift-v"];

    PreviousTheorem, "previous-theorem", Review, ["up"];
    NextTheorem, "next-theorem", Review, ["down"];
    Verify, "verify", Review, ["v"];
    Accept, "accept", Review, ["a"];
    UndoAccept, "undo-accept", Review, ["z"];
    ViewCode, "view-code", Review, ["1"];
    ViewBoth, "view-both", Review, ["2"];
    ViewChecks, "view-checks", Review, ["3"];

    UndoFile, "undo-file", Explorer, ["ctrl-z", "cmd-z"];

    Confirm, "confirm", Dialogs, ["enter"];
    Cancel, "cancel", Dialogs, ["escape"];
    OpenBeside, "open-beside", Dialogs, ["shift-enter"];
    Previous, "previous", Dialogs, ["up"];
    Next, "next", Dialogs, ["down"];
    PreviousMenu, "previous-menu", Dialogs, ["left"];
    NextMenu, "next-menu", Dialogs, ["right"];
    NextField, "next-field", Dialogs, ["tab"];
    PreviousField, "previous-field", Dialogs, ["shift-tab"];
    FindNext, "find-next", Dialogs, ["enter"];
    FindPrevious, "find-previous", Dialogs, ["shift-enter"];
    Submit, "submit", Dialogs, ["ctrl-enter"];
}

impl Command {
    pub fn defaults(self) -> Vec<Chord> {
        self.keys().iter().filter_map(|k| Chord::parse(k)).collect()
    }

    /// Whether it is given with one of nine digits.
    pub fn takes_digit(self) -> bool {
        self.keys().iter().any(|key| key.ends_with(DIGIT))
    }

    /// Whether its usual keys work whatever is chosen.
    pub fn keeps_defaults(self) -> bool {
        self.scope() == Scope::Dialogs
    }

    /// Whether `chord` would take a key that is needed for something else where it listens.
    fn refuses(self, chord: &Chord) -> bool {
        if chord.after_space {
            return self != Self::GoToFile || chord.held() || chord.key == "space";
        }
        if self.takes_digit() != (chord.key == DIGIT) {
            return true;
        }
        match self.scope() {
            Scope::Everywhere | Scope::Code | Scope::Terminal | Scope::Chat => {
                !chord.held() && !chord.is_function_key()
            }
            Scope::Editor | Scope::Dialogs => chord.types(),
            // Space starts a chord of its own.
            Scope::Review | Scope::Explorer => !chord.held() && chord.key == "space",
        }
    }
}

/// Why a chord cannot be given to a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// It runs another command that listens in the same place.
    Taken(Command),
    /// It is needed to write, or to use a terminal.
    Needed,
}

/// The keys of every command: the usual ones but for those that were changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Keymap {
    /// `None` leaves the command without keys.
    chosen: BTreeMap<Command, Option<Chord>>,
}

impl Keymap {
    pub fn chords(&self, command: Command) -> Vec<Chord> {
        match self.chosen.get(&command) {
            None => command.defaults(),
            Some(chosen) => {
                let mut all: Vec<_> = chosen.iter().cloned().collect();
                if command.keeps_defaults() {
                    all.extend(command.defaults());
                }
                all
            }
        }
    }

    pub fn runs(&self, command: Command, pressed: &Chord) -> bool {
        self.chords(command)
            .iter()
            .any(|chord| chord.meets(pressed))
    }

    pub fn is_changed(&self, command: Command) -> bool {
        self.chosen.contains_key(&command)
    }

    pub fn any_changed(&self) -> bool {
        !self.chosen.is_empty()
    }

    /// Gives `chord` to `command`, in the place of the keys it had; `None` leaves it without.
    pub fn choose(&mut self, command: Command, chord: Option<Chord>) -> Result<(), Refusal> {
        if chord.as_ref().is_some_and(|c| command.refuses(c)) {
            return Err(Refusal::Needed);
        }
        if chord.is_none() && (command.keeps_defaults() || command.keys().is_empty()) {
            return self.reset(command);
        }
        if chord
            .as_ref()
            .is_some_and(|c| command.defaults() == [c.clone()])
        {
            return self.reset(command);
        }
        self.replace(command, Some(chord))
    }

    /// Gives back to `command` its usual keys.
    pub fn reset(&mut self, command: Command) -> Result<(), Refusal> {
        self.replace(command, None)
    }

    /// Changes nothing when it is refused.
    fn replace(&mut self, command: Command, to: Option<Option<Chord>>) -> Result<(), Refusal> {
        let mut next = self.clone();
        match to {
            Some(chord) => next.chosen.insert(command, chord),
            None => next.chosen.remove(&command),
        };
        if let Some(other) = next.rival(command) {
            return Err(Refusal::Taken(other));
        }
        *self = next;
        Ok(())
    }

    /// Another command that a key of `command` would also run. The usual keys share some on
    /// purpose, told apart by what is on screen.
    fn rival(&self, command: Command) -> Option<Command> {
        let own = self.chords(command);
        let usual = command.defaults();
        Command::ALL.iter().copied().find(|&other| {
            let theirs = other.defaults();
            other != command
                && command.scope().overlaps(other.scope())
                && self.chords(other).iter().any(|b| {
                    own.iter()
                        .any(|a| a.meets(b) && !(usual.contains(a) && theirs.contains(b)))
                })
        })
    }

    /// Reads `id=chord` lines. What cannot be read, or runs two commands, keeps its usual keys.
    pub fn from_stored(stored: &str) -> Self {
        let mut map = Self::default();
        for (id, chord) in stored.lines().filter_map(|line| line.split_once('=')) {
            let Some(&command) = Command::ALL.iter().find(|c| c.id() == id) else {
                continue;
            };
            let chord = match chord {
                "" => None,
                text => match Chord::parse(text).filter(|c| !command.refuses(c)) {
                    Some(chord) => Some(chord),
                    None => continue,
                },
            };
            map.chosen.insert(command, chord);
        }
        while let Some(command) = map.chosen.keys().copied().find(|c| map.rival(*c).is_some()) {
            map.chosen.remove(&command);
        }
        map
    }

    pub fn to_stored(&self) -> String {
        let line = |(command, chord): (&Command, &Option<Chord>)| {
            let chord = chord.as_ref().map(Chord::to_string).unwrap_or_default();
            format!("{}={chord}", command.id())
        };
        self.chosen.iter().map(line).collect::<Vec<_>>().join("\n")
    }
}
