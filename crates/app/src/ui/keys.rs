//! The keys of each command: what the handlers ask, and the page that changes them.
use super::navigation::Field;
use super::settings::zpx;
use super::style::{Hint, row, small_button};
use super::theme::ink;
use super::{Context, ReviewView, editor, localize, tr};
use gpui::{Div, FontWeight, Keystroke, Modifiers, Window, div, prelude::*, rgb};
use pr00fview_core::domain::keymap::{Chord, Command, DIGIT, Keymap, Refusal, Scope};
use std::cell::RefCell;

/// The stored preference.
pub(super) const KEYS: &str = "keys";

thread_local! {
    /// Read and written on the GPUI thread only.
    static KEYMAP: RefCell<Keymap> = RefCell::default();
}

pub(super) fn set_stored(stored: &str) {
    KEYMAP.set(Keymap::from_stored(stored));
}

/// The chord of a key press. The keypad's `add` and `subtract` are the signs they write.
fn chord(key: &str, held: &Modifiers) -> Chord {
    Chord {
        after_space: false,
        control: held.control,
        alt: held.alt,
        shift: held.shift,
        platform: held.platform,
        key: match key {
            "add" => "+".into(),
            "subtract" => "-".into(),
            key => key.to_lowercase(),
        },
    }
}

pub(super) fn runs(command: Command, key: &str, held: &Modifiers) -> bool {
    runs_chord(command, &chord(key, held))
}

pub(super) fn pressed(command: Command, stroke: &Keystroke) -> bool {
    runs(command, &stroke.key, &stroke.modifiers)
}

pub(super) fn runs_chord(command: Command, chord: &Chord) -> bool {
    KEYMAP.with_borrow(|map| map.runs(command, chord))
}

pub(super) fn chords(command: Command) -> Vec<Chord> {
    KEYMAP.with_borrow(|map| map.chords(command))
}

/// The keycap after the space bar in the Files sidebar.
pub(super) fn quick_letter() -> Option<String> {
    let chord = chords(Command::GoToFile).into_iter().next()?;
    (chord.after_space && chord.key.chars().count() == 1).then(|| chord.key.to_uppercase())
}

/// Whether Space followed by a key goes to a file, so that Space waits for it.
pub(super) fn space_waits() -> bool {
    chords(Command::GoToFile).iter().any(|c| c.after_space)
}

/// Whether `stroke` goes to a file while Space is held.
pub(super) fn after_space(stroke: &Keystroke) -> bool {
    let typed = Chord {
        after_space: true,
        ..chord(&stroke.key, &stroke.modifiers)
    };
    runs_chord(Command::GoToFile, &typed)
}

/// The usual key of the dialog command that `stroke` was chosen for; any other key as it is.
pub(super) fn usual(stroke: &Keystroke, only: Option<Command>) -> Keystroke {
    let typed = chord(&stroke.key, &stroke.modifiers);
    let found = Command::ALL.iter().copied().find(|&command| {
        // These are asked for by the search bar and the panels themselves.
        let own = [Command::FindNext, Command::FindPrevious, Command::Submit];
        command.scope() == Scope::Dialogs
            && !own.contains(&command)
            && only.is_none_or(|only| only == command)
            && KEYMAP.with_borrow(|map| map.is_changed(command) && map.runs(command, &typed))
    });
    let Some(usual) = found.and_then(|command| command.defaults().into_iter().next()) else {
        return stroke.clone();
    };
    Keystroke {
        modifiers: Modifiers {
            control: usual.control,
            alt: usual.alt,
            shift: usual.shift,
            platform: usual.platform,
            function: false,
        },
        key: usual.key,
        key_char: None,
    }
}

/// How a chord is shown: `Ctrl+Shift+T`.
fn shown(chord: &Chord) -> String {
    let mut text = String::new();
    if chord.after_space {
        text.push_str(tr("Espacio ", "Space "));
    }
    let system = if cfg!(target_os = "macos") {
        "Cmd+"
    } else {
        "Super+"
    };
    for (held, name) in [
        (chord.control, "Ctrl+"),
        (chord.alt, "Alt+"),
        (chord.shift, "Shift+"),
        (chord.platform, system),
    ] {
        if held {
            text.push_str(name);
        }
    }
    let key = match chord.key.as_str() {
        "up" => "↑",
        "down" => "↓",
        "left" => "←",
        "right" => "→",
        "enter" => "Enter",
        "escape" => "Esc",
        "space" => tr("Espacio", "Space"),
        "tab" => "Tab",
        "home" => tr("Inicio", "Home"),
        "end" => tr("Fin", "End"),
        "pageup" => tr("Re Pág", "Page Up"),
        "pagedown" => tr("Av Pág", "Page Down"),
        "backspace" => tr("Retroceso", "Backspace"),
        "delete" => tr("Supr", "Delete"),
        DIGIT => "1…9",
        // A lone letter stays as it is typed.
        key if text.is_empty() && key.chars().count() == 1 => key,
        key => return text + &key.to_uppercase(),
    };
    text + key
}

/// The first key of `command`, for menus; empty when it has none.
pub(super) fn label(command: Command) -> String {
    chords(command).first().map(shown).unwrap_or_default()
}

/// The same after a name, as ` (Ctrl+Z)`.
pub(super) fn hint(command: Command) -> String {
    match label(command) {
        label if label.is_empty() => label,
        label => format!(" ({label})"),
    }
}

fn scope_title(scope: Scope) -> &'static str {
    match scope {
        Scope::Everywhere => tr("En toda la ventana", "Everywhere"),
        Scope::Code => tr("Archivos y menús", "Files and menus"),
        Scope::Editor => tr("Editor", "Editor"),
        Scope::Chat => tr("Chat integrado", "Integrated chat"),
        Scope::Terminal => tr("Terminal", "Terminal"),
        Scope::Review => tr("Revisión", "Review"),
        Scope::Explorer => tr("Explorador", "Explorer"),
        Scope::Dialogs => tr("Menús, diálogos y campos", "Menus, dialogs and fields"),
    }
}

fn title(command: Command) -> &'static str {
    use Command::*;
    match command {
        GoToFile => tr("Ir a un archivo", "Go to file"),
        NewTab => tr("Nueva pestaña de terminal", "New terminal tab"),
        NewTerminal => tr("Nueva terminal", "New terminal"),
        NewOrchestrator => tr("Nuevo orquestador", "New orchestrator"),
        NewAgentTab => tr("Abrir agente en otra pestaña", "Open agent in new tab"),
        ResetChat => tr("Reiniciar conversación", "Reset conversation"),
        ResumeChat => tr(
            "Retomar conversación de Claude Code (/resume)",
            "Resume Claude Code conversation (/resume)",
        ),
        UndoMessage => tr("Deshacer mensajes", "Undo messages"),
        CompactChat => tr("Compactar conversación", "Compact conversation"),
        NewAgent => tr("Nuevo agente", "New agent"),
        CloseWindow => tr("Cerrar el archivo o la pestaña", "Close the file or tab"),
        RenameTab => tr("Renombrar la pestaña", "Rename the tab"),
        RenameTerminal => tr("Renombrar la terminal", "Rename the terminal"),
        PickFile => tr("Mostrar el archivo número…", "Show file number…"),
        PreviousFile => tr("Archivo anterior", "Previous file"),
        NextFile => tr("Archivo siguiente", "Next file"),
        SwapFile => tr("Mover el archivo al lugar…", "Move the file to place…"),
        MoveFileLeft => tr("Mover el archivo a la izquierda", "Move the file left"),
        MoveFileRight => tr("Mover el archivo a la derecha", "Move the file right"),
        PickTab => tr("Mostrar la pestaña número…", "Show tab number…"),
        PreviousTab => tr("Pestaña anterior", "Previous tab"),
        NextTab => tr("Pestaña siguiente", "Next tab"),
        SwapTab => tr("Mover la pestaña al lugar…", "Move the tab to place…"),
        MoveTabLeft => tr("Mover la pestaña a la izquierda", "Move the tab left"),
        MoveTabRight => tr("Mover la pestaña a la derecha", "Move the tab right"),
        ZoomIn => tr("Agrandar todo", "Zoom in"),
        ZoomOut => tr("Achicar todo", "Zoom out"),
        ZoomReset => tr("Tamaño normal", "Reset zoom"),
        Menu => tr("Abrir la barra de menús", "Open the menu bar"),
        Save => tr("Guardar", "Save"),
        Find => tr("Buscar en el archivo", "Find in the file"),
        GoToDefinition => tr("Ir a la definición", "Go to definition"),
        Undo => tr("Deshacer", "Undo"),
        Redo => tr("Rehacer", "Redo"),
        Cut => tr("Cortar", "Cut"),
        Copy => tr("Copiar", "Copy"),
        Paste => tr("Pegar", "Paste"),
        SelectAll => tr("Seleccionar todo", "Select all"),
        Complete => tr("Sugerencias", "Suggestions"),
        MoveLinesUp => tr("Subir las líneas", "Move lines up"),
        MoveLinesDown => tr("Bajar las líneas", "Move lines down"),
        Left => tr("Cursor a la izquierda", "Cursor left"),
        Right => tr("Cursor a la derecha", "Cursor right"),
        Up => tr("Cursor arriba", "Cursor up"),
        Down => tr("Cursor abajo", "Cursor down"),
        WordLeft => tr("Palabra anterior", "Previous word"),
        WordRight => tr("Palabra siguiente", "Next word"),
        Home => tr("Principio de la línea", "Start of the line"),
        End => tr("Fin de la línea", "End of the line"),
        SelectLeft => tr("Seleccionar a la izquierda", "Select left"),
        SelectRight => tr("Seleccionar a la derecha", "Select right"),
        SelectUp => tr("Seleccionar hacia arriba", "Select up"),
        SelectDown => tr("Seleccionar hacia abajo", "Select down"),
        SelectWordLeft => tr(
            "Seleccionar la palabra anterior",
            "Select the previous word",
        ),
        SelectWordRight => tr("Seleccionar la palabra siguiente", "Select the next word"),
        SelectHome => tr("Seleccionar hasta el principio", "Select to the start"),
        SelectEnd => tr("Seleccionar hasta el fin", "Select to the end"),
        Backspace => tr("Borrar hacia atrás", "Delete backward"),
        Delete => tr("Borrar hacia adelante", "Delete forward"),
        DeleteWordBackward => tr("Borrar la palabra anterior", "Delete the previous word"),
        DeleteWordForward => tr("Borrar la palabra siguiente", "Delete the next word"),
        Enter => tr("Línea nueva", "New line"),
        Tab => tr(
            "Sangría o aceptar la sugerencia",
            "Indent or take the suggestion",
        ),
        AddNote => tr(
            "Nota sobre las líneas del diff",
            "Note on the lines of the diff",
        ),
        TerminalCopy => tr("Copiar de la terminal", "Copy from the terminal"),
        TerminalPaste => tr("Pegar en la terminal", "Paste into the terminal"),
        PreviousTheorem => tr("Teorema anterior", "Previous theorem"),
        NextTheorem => tr("Teorema siguiente", "Next theorem"),
        Verify => tr("Verificar", "Verify"),
        Accept => tr("Aceptar los enunciados", "Accept the statements"),
        UndoAccept => tr("Deshacer la aceptación", "Undo the acceptance"),
        ViewCode => tr("Ver el código", "Show the code"),
        ViewBoth => tr("Ver ambos", "Show both"),
        ViewChecks => tr("Ver los chequeos", "Show the checks"),
        UndoFile => tr(
            "Deshacer la operación de archivos",
            "Undo the file operation",
        ),
        Confirm => tr("Aceptar o abrir", "Confirm or open"),
        Cancel => tr("Cancelar o cerrar", "Cancel or close"),
        OpenBeside => tr("Abrir en otra ventana", "Open in another window"),
        Previous => tr("Opción anterior", "Previous option"),
        Next => tr("Opción siguiente", "Next option"),
        PreviousMenu => tr("Menú anterior", "Previous menu"),
        NextMenu => tr("Menú siguiente", "Next menu"),
        NextField => tr("Campo siguiente", "Next field"),
        PreviousField => tr("Campo anterior", "Previous field"),
        FindNext => tr("Coincidencia siguiente", "Next match"),
        FindPrevious => tr("Coincidencia anterior", "Previous match"),
        Submit => tr("Ejecutar la consulta o el campo", "Run the query or field"),
    }
}

/// What starts a search by the keys assigned instead of by name.
const BY_KEY: &str = "key:";

/// The commands `query` finds: by the words of their name, or after `key:` by one of their keys.
pub(super) fn listed(query: &str) -> Vec<Command> {
    let query = query.trim().to_lowercase();
    let keys = query.strip_prefix(BY_KEY).map(key_words);
    Command::ALL
        .iter()
        .copied()
        .filter(|&command| match &keys {
            Some(wanted) => {
                wanted.is_empty() || chords(command).iter().any(|c| has_keys(c, wanted))
            }
            None => {
                let name = title(command).to_lowercase();
                query.split_whitespace().all(|word| name.contains(word))
            }
        })
        .collect()
}

/// The keys named in `text`, apart: `ctrl+shift-a` is three.
fn key_words(text: &str) -> Vec<&str> {
    let mut words = Vec::new();
    for mut word in text.split_whitespace() {
        // A `+` or `-` with something on both sides joins keys; elsewhere it is one.
        while let Some((held, key)) = word
            .split_once(['+', '-'])
            .filter(|(held, key)| !held.is_empty() && !key.is_empty())
        {
            words.push(held);
            word = key;
        }
        // One just typed waits for the next key.
        let typed = word.strip_suffix(['+', '-']).filter(|w| !w.is_empty());
        words.push(typed.unwrap_or(word));
    }
    words
}

/// Whether every word is a whole key of `chord`, as stored or as shown.
fn has_keys(chord: &Chord, words: &[&str]) -> bool {
    let key = Chord {
        key: chord.key.clone(),
        ..Chord::default()
    };
    let name = shown(&key).to_lowercase();
    words.iter().all(|&word| {
        let held = match word {
            "ctrl" => chord.control,
            "alt" => chord.alt,
            "shift" => chord.shift,
            "cmd" | "super" => chord.platform,
            "space" | "espacio" => chord.after_space,
            _ => false,
        };
        let digit = chord.key == DIGIT && word.parse().is_ok_and(|n: u8| (1..=9).contains(&n));
        held || digit || word == chord.key || word == name
    })
}

fn refused(refusal: Refusal) -> String {
    match refusal {
        Refusal::Taken(other) => {
            let (name, place) = (title(other), scope_title(other.scope()));
            localize!(
                "Ya la usa «{name}» ({place}).",
                "Already used by “{name}” ({place})."
            )
        }
        Refusal::Needed => tr(
            "Esa tecla hace falta para otra cosa ahí: sumale Ctrl o Alt.",
            "That key is needed for something else there: add Ctrl or Alt.",
        )
        .into(),
    }
}

/// The command whose new keys are awaited, and what was wrong with the last ones.
#[derive(Default)]
pub(super) struct KeySettings {
    awaited: Option<Command>,
    /// Space was pressed, for a command that can follow it.
    after_space: bool,
    problem: Option<(Command, String)>,
}

impl KeySettings {
    pub(super) fn close(&mut self) {
        *self = Self::default();
    }
}

impl ReviewView {
    /// The next keys pressed are for `command`.
    pub(super) fn await_keys(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.nav.keys.close();
        self.nav.keys.awaited = Some(command);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Takes every key while a command waits for its new ones. False when none does.
    pub(super) fn record_key(
        &mut self,
        stroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(command) = self.nav.keys.awaited else {
            return false;
        };
        if !self.settings_shown() || self.terminals.shown {
            self.nav.keys.close();
            return false;
        }
        self.record(
            command,
            stroke,
            cx.keyboard_layout().name().contains("US"),
            cx,
        );
        // The keys of the page never write in a field.
        window.focus(&self.focus, cx);
        true
    }

    /// `us` tells which digit a symbol is on, as for the windows.
    fn record(&mut self, command: Command, stroke: &Keystroke, us: bool, cx: &mut Context<Self>) {
        cx.notify();
        let mut typed = chord(&stroke.key, &stroke.modifiers);
        let modifier = [
            "", "shift", "control", "ctrl", "alt", "platform", "super", "function",
        ];
        if modifier.contains(&&*typed.key) {
            return;
        }
        if stroke.key == "escape" && !stroke.modifiers.modified() {
            self.nav.keys.close();
            return;
        }
        if command == Command::GoToFile && stroke.key == "space" && !stroke.modifiers.modified() {
            self.nav.keys.after_space = true;
            return;
        }
        if command.takes_digit()
            && let Some((_, shift)) = super::windows::digit(stroke, us)
        {
            typed.key = DIGIT.into();
            typed.shift = shift;
        }
        typed.after_space = std::mem::take(&mut self.nav.keys.after_space);
        self.change_keys(command, |map| map.choose(command, Some(typed)), cx);
    }

    /// Applies and stores a change, or says why it cannot be.
    fn change_keys(
        &mut self,
        command: Command,
        change: impl FnOnce(&mut Keymap) -> Result<(), Refusal>,
        cx: &mut Context<Self>,
    ) {
        match KEYMAP.with_borrow_mut(change) {
            Ok(()) => {
                self.nav.keys.close();
                self.store_keys(cx);
            }
            Err(why) => self.nav.keys.problem = Some((command, refused(why))),
        }
        cx.notify();
    }

    fn store_keys(&mut self, cx: &mut Context<Self>) {
        editor::bind_keys(cx);
        let stored = KEYMAP.with_borrow(Keymap::to_stored);
        self.persist(KEYS, stored, cx);
    }

    /// Every command under the place where it listens.
    pub(super) fn key_settings(&self, cx: &mut Context<Self>) -> Div {
        let any = KEYMAP.with_borrow(Keymap::any_changed);
        let all = small_button(
            "keys-reset",
            tr("Restablecer todos", "Reset all").into(),
            any,
        )
        .when(any, |el| {
            el.on_click(cx.listener(|v, _, _, cx| {
                KEYMAP.take();
                v.nav.keys.close();
                v.store_keys(cx);
                cx.notify();
            }))
        });
        let found = listed(self.nav.field(Field::KeySearch).read(cx).text());
        let search = row().flex_none().child(self.search_box(
            Field::KeySearch,
            tr(
                "Buscar por nombre, o key:ctrl+t",
                "Search by name, or key:ctrl+t",
            ),
            cx,
        ));
        let groups = Scope::ALL
            .into_iter()
            .filter(|scope| found.iter().any(|c| c.scope() == *scope))
            .map(|scope| {
                let commands = found.iter().filter(|c| c.scope() == scope);
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .pt(zpx(20.))
                            .pb(zpx(6.))
                            .text_size(zpx(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(scope_title(scope)),
                    )
                    .when(scope == Scope::Dialogs, |el| {
                        el.child(div().text_size(zpx(12.)).text_color(rgb(ink::muted())).child(tr(
                        "Las teclas de siempre siguen andando acá: la que elijas se suma.",
                        "The usual keys keep working here: the one you choose is added.",
                    )))
                    })
                    .children(commands.map(|&command| self.key_row(command, cx)))
            });
        div()
            .flex()
            .flex_col()
            .gap(zpx(8.))
            .child(search)
            .child(row().child(all))
            .when(found.is_empty(), |el| {
                el.child(
                    div()
                        .text_color(rgb(ink::muted()))
                        .child(tr("Sin resultados.", "No results.")),
                )
            })
            .children(groups)
    }

    fn key_row(&self, command: Command, cx: &mut Context<Self>) -> Div {
        let at = command as usize;
        let changed = KEYMAP.with_borrow(|map| map.is_changed(command));
        let own = chords(command);
        let awaited = self.nav.keys.awaited == Some(command);
        let keys = if awaited && self.nav.keys.after_space {
            tr("Espacio y…", "Space and…").into()
        } else if awaited {
            tr(
                "Apretá las teclas (Esc cancela)",
                "Press the keys (Esc cancels)",
            )
            .into()
        } else if own.is_empty() {
            tr("Sin atajo", "No shortcut").into()
        } else {
            own.iter().map(shown).collect::<Vec<_>>().join(" · ")
        };
        let (color, border) = match (awaited, own.is_empty()) {
            (true, _) => (ink::amber(), ink::amber()),
            (_, true) => (ink::muted(), ink::line()),
            _ => (ink::white(), ink::line()),
        };
        let hint = tr("Clic para cambiar las teclas", "Click to change the keys");
        let keys = div()
            .id(("key-change", at))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .min_w(zpx(170.))
            .h(zpx(32.))
            .px(zpx(14.))
            .rounded(zpx(6.))
            .border_1()
            .border_color(rgb(border))
            .bg(rgb(ink::selected()))
            .text_color(rgb(color))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(ink::active())))
            .when(!awaited, |el| {
                el.tooltip(move |_, cx| cx.new(|_| Hint(hint)).into())
            })
            .on_click(cx.listener(move |v, _, window, cx| match awaited {
                true => {
                    v.nav.keys.close();
                    cx.notify();
                }
                false => v.await_keys(command, window, cx),
            }))
            .child(keys);
        let reset =
            small_button(
                ("key-reset", at),
                tr("Restablecer", "Reset").into(),
                changed,
            )
            .px(zpx(12.))
            .line_height(zpx(30.))
            .when(changed, |el| {
                el.on_click(cx.listener(move |v, _, _, cx| {
                    v.change_keys(command, |map| map.reset(command), cx)
                }))
            });
        let clears = if command.keeps_defaults() {
            changed
        } else {
            !own.is_empty()
        };
        let clear = small_button(("key-clear", at), tr("Quitar", "Unbind").into(), clears)
            .px(zpx(12.))
            .line_height(zpx(30.))
            .when(clears, |el| {
                el.on_click(cx.listener(move |v, _, _, cx| {
                    v.change_keys(command, |map| map.choose(command, None), cx)
                }))
            });
        let problem = self.nav.keys.problem.as_ref();
        let problem = problem.filter(|(of, _)| *of == command).map(|(_, why)| {
            div()
                .pt(zpx(6.))
                .text_size(zpx(12.))
                .text_color(rgb(ink::red()))
                .child(why.clone())
        });
        div()
            .py(zpx(8.))
            .border_b_1()
            .border_color(rgb(ink::line()))
            .child(
                row()
                    .flex_wrap()
                    .gap(zpx(12.))
                    .child(div().flex_1().min_w(zpx(180.)).child(title(command)))
                    .child(keys)
                    .child(clear)
                    .child(reset),
            )
            .children(problem)
    }
}
