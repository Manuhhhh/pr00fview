//! The program of an installed panel: lines of JSON over the stdio of a process in its own
//! group. The caller owns permission; a process group is not a sandbox. Everything read is
//! bounded, and a malformed line ends the program with a reported problem.
use std::{
    collections::{BTreeMap, HashSet},
    io::{self, BufRead, BufReader, Read, Write},
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
    },
    thread,
    time::Duration,
};

use pr00fview_core::{
    domain::surface::{
        Action, Block, Button, Creation, Entry, Event, Glyph, Input, Item, Layout, Menu, Place,
        Strokes, Table, Tone, Update, Value as Held, View,
    },
    ports::surface::{PanelSession, Woken},
};
use serde_json::{Map, Value, json};

use crate::{
    lsp::{Process, ServerProcesses, end, lock},
    platform,
};

const PROTOCOL: u64 = 1;
const MAX_LINE: u64 = 8 * 1024 * 1024;
const MAX_BLOCKS: usize = 1_000;
const MAX_ITEMS: usize = 10_000;
const MAX_ROWS: usize = 5_000;
const MAX_COLUMNS: usize = 500;
const MAX_DEPTH: usize = 16;
/// Small buttons of one title or item.
const MAX_ACTIONS: usize = 8;
/// Entries of one menu, and menus of one list.
const MAX_ENTRIES: usize = 40;
/// What this version adds to the first protocol: a program told of none keeps to the rest.
const FEATURES: [&str; 4] = ["menu", "open", "bottom", "header"];
/// Characters of an entry of the menu of the explorer.
pub(crate) const MAX_LABEL: usize = 60;
pub(crate) const MAX_CREATIONS: usize = 8;
const MAX_LINES_SHOWN: usize = 40;
const MAX_NOTICES: usize = 20;
const MAX_ANSWERS: usize = 20;
const STDERR_KEPT: usize = 2 * 1024;
/// Actions waiting to be written: a program that stops reading is not buffered forever.
const OUTBOX: usize = 256;
const GRACE: Duration = Duration::from_millis(100);

/// What waits to be read by the window. A place keeps only its last view.
#[derive(Default)]
pub(crate) struct Mailbox(Mutex<Vec<Update>>);

impl Mailbox {
    pub(crate) fn push(&self, update: Update) {
        self.push_all([update]);
    }

    /// Updates that are read together: no one sees a place without the other.
    pub(crate) fn push_all(&self, updates: impl IntoIterator<Item = Update>) {
        let mut waiting = lock(&self.0);
        for update in updates {
            match &update {
                Update::Frame { .. } => waiting.retain(|u| !matches!(u, Update::Frame { .. })),
                Update::Show(place, _) => {
                    waiting.retain(|u| !matches!(u, Update::Show(p, _) if p == place));
                }
                // One file is in view: the last one asked for.
                Update::Open(..) => waiting.retain(|u| !matches!(u, Update::Open(..))),
                Update::Notice(_) if waiting.len() >= MAX_NOTICES => continue,
                Update::Notice(_) => {}
                // Someone waits for the last one: only older answers make room.
                Update::Created(..) => {
                    let mut answers = waiting.iter().filter(|u| matches!(u, Update::Created(..)));
                    if answers.nth(MAX_ANSWERS - 1).is_some() {
                        let oldest = waiting
                            .iter()
                            .position(|u| matches!(u, Update::Created(..)));
                        oldest.map(|at| waiting.remove(at));
                    }
                }
            }
            waiting.push(update);
        }
    }

    pub(crate) fn take(&self) -> Vec<Update> {
        std::mem::take(&mut *lock(&self.0))
    }
}

/// The drawing of a manifest: lines of points over a 16 by 16 grid.
pub(crate) fn strokes(value: &Value) -> Option<Strokes> {
    let point = |p: &Value| {
        let at = |i: usize| i8::try_from(p[i].as_u64().filter(|n| *n <= 16)?).ok();
        (p.as_array()?.len() == 2).then_some((at(0)?, at(1)?))
    };
    value
        .as_array()
        .filter(|lines| (1..=64).contains(&lines.len()))?
        .iter()
        .map(|line| {
            let points = line.as_array().filter(|l| (2..=64).contains(&l.len()))?;
            points.iter().map(point).collect()
        })
        .collect()
}

/// The kinds of file a manifest offers to create; `None` when they are not well written.
pub(crate) fn creations(value: &Value) -> Option<Vec<Creation>> {
    if value.is_null() {
        return Some(Vec::new());
    }
    let mut seen = HashSet::new();
    let label = |value: &Value| {
        let label = value.as_str()?.trim();
        let fits = (1..=MAX_LABEL).contains(&label.chars().count());
        (fits && !label.chars().any(char::is_control)).then(|| label.to_owned())
    };
    let creation = |value: &Value| {
        let id = value["id"].as_str().filter(|id| !id.is_empty())?;
        let endings = match &value["beside"] {
            Value::Null => Vec::new(),
            endings => endings
                .as_array()?
                .iter()
                .map(label)
                .collect::<Option<_>>()?,
        };
        Some(Creation {
            id: seen.insert(id.to_owned()).then(|| id.to_owned())?,
            label: label(&value["label"])?,
            spanish: match &value["label_es"] {
                Value::Null => None,
                spanish => Some(label(spanish)?),
            },
            beside: endings,
        })
    };
    let all = value.as_array().filter(|all| all.len() <= MAX_CREATIONS)?;
    all.iter().map(creation).collect()
}

pub(crate) struct Launch {
    pub file: Option<String>,
    pub name: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub workspace: PathBuf,
    pub language: String,
}

struct Shared {
    name: String,
    mailbox: Mailbox,
    problem: Mutex<Option<String>>,
    stopped: AtomicBool,
    stderr: Mutex<Vec<u8>>,
    child: Process,
    woken: Woken,
}

impl Shared {
    fn fail(&self, why: &str) {
        if self.stopped.load(Ordering::Acquire) {
            return;
        }
        let said = String::from_utf8_lossy(&lock(&self.stderr))
            .trim()
            .to_owned();
        let mut problem = lock(&self.problem);
        if problem.is_none() {
            let mut text = format!("{}: {why}", self.name);
            if !said.is_empty() {
                let skip = said.chars().count().saturating_sub(300);
                text.push_str(" — ");
                text.extend(said.chars().skip(skip));
            }
            *problem = Some(text);
        }
        drop(problem);
        end(&self.child);
        (self.woken)();
    }
}

pub(crate) struct Session {
    shared: Arc<Shared>,
    outbox: SyncSender<Vec<u8>>,
}

fn line_of(message: &Value) -> Vec<u8> {
    let mut line = message.to_string().into_bytes();
    line.push(b'\n');
    line
}

impl Session {
    pub(crate) fn start(
        launch: Launch,
        processes: &ServerProcesses,
        woken: Woken,
    ) -> Result<Self, String> {
        let name = launch.name;
        let failed = |e: io::Error| format!("{name} could not start: {e}");
        let mut command = platform::program(&launch.program);
        command
            .args(&launch.args)
            .current_dir(&launch.workspace)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let (pipes, child) = processes.spawn(&mut command).map_err(failed)?;
        let (outbox, queued) = mpsc::sync_channel::<Vec<u8>>(OUTBOX);
        let shared = Arc::new(Shared {
            name: name.clone(),
            mailbox: Mailbox::default(),
            problem: Mutex::default(),
            stopped: AtomicBool::new(false),
            stderr: Mutex::default(),
            child,
            woken,
        });
        // From here on dropping the session kills what was started.
        let session = Self { shared, outbox };
        let (Some(mut input), Some(output), Some(mut errors)) = pipes else {
            return Err(format!("{name} could not start: no pipes"));
        };
        let mut opened = json!({
            "protocol": PROTOCOL,
            "type": "open",
            "workspace": launch.workspace,
            "language": launch.language,
            "features": FEATURES,
        });
        let viewer = launch.file.is_some();
        if let Some(path) = launch.file {
            opened["path"] = path.into();
            opened["features"] = json!(["frame", "drag", "scroll", "reset"]);
        }
        session.outbox.try_send(line_of(&opened)).ok();
        let (output_ended, ended) = mpsc::sync_channel(1);
        let writer = session.shared.clone();
        thread::Builder::new()
            .spawn(move || {
                for line in queued {
                    if let Err(error) = input.write_all(&line).and_then(|()| input.flush()) {
                        // If the process exited, let the reader report its final diagnostics.
                        if ended.recv_timeout(GRACE).is_err() {
                            writer.fail(&format!("could not write to panel: {error}"));
                        }
                        break;
                    }
                }
            })
            .map_err(failed)?;
        let (drained, said_all) = mpsc::sync_channel::<()>(1);
        let kept = session.shared.clone();
        thread::Builder::new()
            .spawn(move || {
                let mut chunk = [0; 1024];
                while let Ok(read @ 1..) = errors.read(&mut chunk) {
                    let mut tail = lock(&kept.stderr);
                    tail.extend_from_slice(&chunk[..read]);
                    let extra = tail.len().saturating_sub(STDERR_KEPT);
                    tail.drain(..extra);
                }
                drained.send(()).ok();
            })
            .map_err(failed)?;
        let reader = session.shared.clone();
        thread::Builder::new()
            .spawn(move || {
                let mut output = BufReader::new(output);
                let why = loop {
                    let mut line = Vec::new();
                    match output.by_ref().take(MAX_LINE).read_until(b'\n', &mut line) {
                        Ok(0) => break "it exited".to_owned(),
                        Err(e) => break e.to_string(),
                        Ok(_) if !line.ends_with(b"\n") => {
                            break "invalid message: a line too long or cut".into();
                        }
                        Ok(_) => {}
                    }
                    if line.trim_ascii().is_empty() {
                        continue;
                    }
                    match read(&line, viewer) {
                        Ok(update) => {
                            reader.mailbox.push(update);
                            (reader.woken)();
                        }
                        Err(why) => break format!("invalid message: {why}"),
                    }
                };
                output_ended.send(()).ok();
                said_all.recv_timeout(GRACE).ok();
                reader.fail(&why);
            })
            .map_err(failed)?;
        Ok(session)
    }
}

impl PanelSession for Session {
    fn send(&self, event: Event) -> Result<(), String> {
        self.outbox
            .try_send(line_of(&written(event)))
            .map_err(|_| format!("{} is not reading", self.shared.name))
    }

    fn poll(&self) -> Vec<Update> {
        self.shared.mailbox.take()
    }

    fn problem(&self) -> Option<String> {
        lock(&self.shared.problem).clone()
    }

    fn stop(&self) {
        self.shared.stopped.store(true, Ordering::Release);
        end(&self.shared.child);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}

fn written(event: Event) -> Value {
    let mut out = json!({
        "type": "event",
        "place": match event.place {
            Place::Side => "side",
            Place::Main => "main",
            Place::Bottom => "bottom",
            Place::Header => "header",
        },
        "revision": event.revision,
        "id": event.id,
    });
    out["action"] = match event.action {
        Action::Drag { dx, dy } => {
            out["dx"] = dx.into();
            out["dy"] = dy.into();
            "drag"
        }
        Action::Scroll(dy) => {
            out["dy"] = dy.into();
            "scroll"
        }
        Action::Reset => "reset",
        Action::Press => "press",
        Action::Submit => "submit",
        Action::Choose(value) => {
            out["value"] = value.into();
            "choose"
        }
        Action::Turn(on) => {
            out["value"] = on.into();
            "turn"
        }
        Action::Item(item) => {
            out["item"] = item.into();
            "item"
        }
        Action::Cell { row, column } => {
            out["row"] = row.into();
            out["column"] = column.into();
            "cell"
        }
        Action::Column(column) => {
            out["column"] = column.into();
            "column"
        }
        Action::Close => "close",
        Action::Menu { item, entry } => {
            if let Some(item) = item {
                out["item"] = item.into();
            }
            out["entry"] = entry.into();
            "menu"
        }
        Action::Create { folder, name } => {
            out["folder"] = folder.into();
            out["name"] = name.into();
            "create"
        }
    }
    .into();
    let fields = event.fields.into_iter().map(|(id, value)| {
        let value = match value {
            Held::Text(text) => Value::String(text),
            Held::On(on) => Value::Bool(on),
        };
        (id, value)
    });
    out["fields"] = Value::Object(fields.collect::<Map<_, _>>());
    out
}

fn frame(value: &Value) -> Result<Update, String> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    let side = |key: &str| {
        value[key]
            .as_u64()
            .filter(|n| (1..=4096).contains(n))
            .map(|n| n as u32)
            .ok_or("invalid frame dimensions")
    };
    let (width, height) = (side("width")?, side("height")?);
    let data = value["bgra"].as_str().ok_or("missing bgra")?;
    let size = (width * height * 4) as usize;
    if data.len() != size.div_ceil(3) * 4 {
        return Err("wrong frame size".into());
    }
    let bgra = STANDARD.decode(data).map_err(|_| "invalid base64 frame")?;
    if bgra.len() != size {
        return Err("wrong frame size".into());
    }
    Ok(Update::Frame {
        width,
        height,
        bgra,
    })
}

fn read(line: &[u8], viewer: bool) -> Result<Update, String> {
    let value: Value = serde_json::from_slice(line).map_err(|e| e.to_string())?;
    match value["type"].as_str() {
        Some("frame") if viewer => frame(&value),
        Some("notice") => Ok(Update::Notice(needed(&value, "text")?)),
        _ if viewer => Err("expected a viewer frame or notice".into()),
        Some("created") => {
            let revision = value["revision"].as_u64();
            let revision = revision.ok_or("revision is missing")?;
            if !value["problem"].is_null() {
                return Ok(Update::Created(revision, Err(needed(&value, "problem")?)));
            }
            Ok(Update::Created(revision, Ok(project_file(&value)?)))
        }
        Some("open") => {
            let counted = |field: &str| match &value[field] {
                Value::Null => Ok(None),
                number => {
                    let number = number.as_u64().and_then(|n| usize::try_from(n).ok());
                    let number = number.filter(|n| *n > 0);
                    let wrong = || format!("{field} must be a number from 1");
                    number.map(Some).ok_or_else(wrong)
                }
            };
            let (line, column) = (counted("line")?, counted("column")?);
            let at = line.map(|line| (line, column.unwrap_or(1)));
            Ok(Update::Open(project_file(&value)?, at))
        }
        Some("render") => {
            let place = match value["place"].as_str() {
                Some("side") => Place::Side,
                Some("main") => Place::Main,
                Some("bottom") => Place::Bottom,
                Some("header") => Place::Header,
                _ => return Err("place must be side, main, bottom or header".into()),
            };
            if value["blocks"].is_null() {
                return Ok(Update::Show(place, None));
            }
            let mut seen = HashSet::new();
            let mut left = MAX_BLOCKS;
            let inside = match place {
                Place::Header => Inside::Header,
                _ => Inside::View,
            };
            let blocks = blocks(&value["blocks"], inside, &mut seen, &mut left)?;
            let actions = actions(&value, &mut seen)?;
            Ok(Update::Show(
                place,
                Some(View {
                    title: optional(&value, "title"),
                    actions,
                    revision: value["revision"].as_u64().unwrap_or(0),
                    blocks,
                }),
            ))
        }
        _ => Err("type must be render, notice, open or created".into()),
    }
}

/// The path of a message. It is opened: only a file of the project can be named.
fn project_file(value: &Value) -> Result<String, String> {
    let path = needed(value, "path")?;
    let inside = |part| matches!(part, Component::Normal(_));
    match !path.is_empty() && Path::new(&path).components().all(inside) {
        true => Ok(path),
        false => Err("path must be a file inside the project".into()),
    }
}

fn optional(value: &Value, field: &str) -> String {
    value[field].as_str().unwrap_or_default().to_owned()
}

fn needed(value: &Value, field: &str) -> Result<String, String> {
    let text = value[field]
        .as_str()
        .ok_or_else(|| format!("{field} is missing"))?;
    Ok(text.to_owned())
}

fn listed<'a>(value: &'a Value, field: &str, most: usize) -> Result<&'a Vec<Value>, String> {
    let list = value[field]
        .as_array()
        .ok_or_else(|| format!("{field} is missing"))?;
    match list.len() <= most {
        true => Ok(list),
        false => Err(format!("more than {most} {field}")),
    }
}

/// The id of a block or button: one of each in a view.
fn named(value: &Value, seen: &mut HashSet<String>) -> Result<String, String> {
    let id = needed(value, "id")?;
    match !id.is_empty() && seen.insert(id.clone()) {
        true => Ok(id),
        false => Err(format!("the id {id:?} is empty or repeated")),
    }
}

fn glyph(value: &Value) -> Result<Option<Glyph>, String> {
    let name = value["icon"].as_str();
    name.map(|name| Glyph::named(name).ok_or_else(|| format!("unknown icon {name:?}")))
        .transpose()
}

fn tone(value: &Value) -> Result<Tone, String> {
    Ok(match value["tone"].as_str() {
        None | Some("normal") => Tone::Normal,
        Some("muted") => Tone::Muted,
        Some("good") => Tone::Good,
        Some("warning") => Tone::Warning,
        Some("bad") => Tone::Bad,
        Some(other) => return Err(format!("unknown tone {other:?}")),
    })
}

fn button(value: &Value, seen: &mut HashSet<String>) -> Result<Button, String> {
    let flag = |field: &str| value[field].as_bool().unwrap_or(false);
    let icon = glyph(value)?;
    Ok(Button {
        id: named(value, seen)?,
        label: needed(value, "label")?,
        enabled: value["enabled"].as_bool().unwrap_or(true),
        primary: flag("primary"),
        confirm: value["confirm"].as_str().map(str::to_owned),
        icon,
        compact: flag("compact") && icon.is_some(),
        on: flag("on"),
    })
}

/// The small buttons of a view or an item, which show only their icon.
fn actions(value: &Value, seen: &mut HashSet<String>) -> Result<Vec<Button>, String> {
    if value["actions"].is_null() {
        return Ok(Vec::new());
    }
    let list = listed(value, "actions", MAX_ACTIONS)?;
    let made = list.iter().map(|value| match button(value, seen)? {
        Button { icon: None, .. } => Err("an action without icon".to_owned()),
        button => Ok(button),
    });
    made.collect()
}

/// The groups of a menu, whose entries have an id of their own in it.
fn menu(value: &Value) -> Result<Menu, String> {
    let groups = value.as_array().ok_or("a menu must be a list of groups")?;
    let (mut seen, mut left) = (HashSet::new(), MAX_ENTRIES);
    let groups = groups.iter().map(|group| {
        let entries = group.as_array().ok_or("a group of a menu must be a list")?;
        left = left
            .checked_sub(entries.len().max(1))
            .ok_or_else(|| format!("more than {MAX_ENTRIES} entries in a menu"))?;
        let entries = entries.iter().map(|value| {
            Ok(Entry {
                id: named(value, &mut seen)?,
                label: needed(value, "label")?,
                enabled: value["enabled"].as_bool().unwrap_or(true),
                confirm: value["confirm"].as_str().map(str::to_owned),
            })
        });
        entries.collect::<Result<Vec<_>, String>>()
    });
    groups.collect()
}

/// The menus of a list, by the name its items call them.
fn menus(value: &Value) -> Result<BTreeMap<String, Menu>, String> {
    let named = match &value["menus"] {
        Value::Null => return Ok(BTreeMap::new()),
        named => named.as_object().ok_or("menus must be an object")?,
    };
    if named.len() > MAX_ENTRIES {
        return Err(format!("more than {MAX_ENTRIES} menus"));
    }
    let each = named.iter();
    each.map(|(name, value)| Ok((name.clone(), menu(value)?)))
        .collect()
}

/// Where a block is: a row holds no other, and a center only rows. The header is one row.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Inside {
    View,
    Header,
    Center,
    Row,
}

fn blocks(
    value: &Value,
    inside: Inside,
    seen: &mut HashSet<String>,
    left: &mut usize,
) -> Result<Vec<Block>, String> {
    let list = value.as_array().ok_or("blocks must be a list")?;
    list.iter()
        .map(|value| {
            *left = left
                .checked_sub(1)
                .ok_or_else(|| format!("more than {MAX_BLOCKS} blocks"))?;
            block(value, inside, seen, left)
        })
        .collect()
}

fn block(
    value: &Value,
    inside: Inside,
    seen: &mut HashSet<String>,
    left: &mut usize,
) -> Result<Block, String> {
    let kind = value["kind"].as_str().ok_or("a block without kind")?;
    let flag = |field: &str| value[field].as_bool().unwrap_or(false);
    let fits = matches!(kind, "menu" | "select" | "button" | "text");
    if inside == Inside::Header && !fits {
        return Err(format!("the header holds no {kind:?}"));
    }
    Ok(match kind {
        "menu" if inside == Inside::Header => Block::Menu {
            id: named(value, seen)?,
            label: needed(value, "label")?,
            menu: menu(&value["menu"])?,
        },
        "menu" => return Err("a menu goes in the header or in a list".into()),
        "heading" => Block::Heading(needed(value, "text")?),
        "text" => Block::Text {
            text: needed(value, "text")?,
            tone: tone(value)?,
            code: flag("code"),
        },
        "input" => Block::Input(Input {
            id: named(value, seen)?,
            label: optional(value, "label"),
            value: optional(value, "value"),
            placeholder: optional(value, "placeholder"),
            secret: flag("secret"),
            filters: optional(value, "filters"),
            lines: usize::try_from(value["lines"].as_u64().unwrap_or(1))
                .map_or(MAX_LINES_SHOWN, |n| n.clamp(1, MAX_LINES_SHOWN)),
        }),
        "toggle" => Block::Toggle {
            id: named(value, seen)?,
            label: optional(value, "label"),
            on: flag("on"),
        },
        "select" => Block::Select {
            id: named(value, seen)?,
            label: optional(value, "label"),
            options: listed(value, "options", MAX_BLOCKS)?
                .iter()
                .map(|o| {
                    let value = needed(o, "value")?;
                    let label = o["label"].as_str().unwrap_or(&value).to_owned();
                    Ok((value, label))
                })
                .collect::<Result<_, String>>()?,
            value: optional(value, "value"),
        },
        "button" => Block::Button(button(value, seen)?),
        "row" if inside != Inside::Row => {
            let inside = blocks(&value["blocks"], Inside::Row, seen, left)?;
            match value["layout"].as_str() {
                None => Block::Row(inside),
                Some(name) => {
                    let layout = Layout::named(name);
                    Block::Group(
                        layout.ok_or_else(|| format!("unknown layout {name:?}"))?,
                        inside,
                    )
                }
            }
        }
        "center" if inside == Inside::View => {
            Block::Center(blocks(&value["blocks"], Inside::Center, seen, left)?)
        }
        "row" => return Err("a row inside a row".into()),
        "center" => return Err("a center inside another block".into()),
        "list" => {
            let id = named(value, seen)?;
            let menus = menus(value)?;
            let item = |item: &Value| {
                let menu = item["menu"].as_str().map(str::to_owned);
                if let Some(name) = menu.as_ref().filter(|name| !menus.contains_key(*name)) {
                    return Err(format!("unknown menu {name:?}"));
                }
                Ok(Item {
                    icon: glyph(item)?,
                    tone: tone(item)?,
                    dim: item["dim"].as_bool().unwrap_or(false),
                    strong: item["strong"].as_bool().unwrap_or(false),
                    menu,
                    actions: actions(item, seen)?,
                    id: needed(item, "id")?,
                    label: needed(item, "label")?,
                    detail: optional(item, "detail"),
                    depth: usize::try_from(item["depth"].as_u64().unwrap_or(0))
                        .map_or(MAX_DEPTH, |n| n.min(MAX_DEPTH)),
                    open: item["open"].as_bool(),
                    selected: item["selected"].as_bool().unwrap_or(false),
                })
            };
            let items = listed(value, "items", MAX_ITEMS)?.iter().map(item);
            let items = items.collect::<Result<_, String>>()?;
            Block::List { id, items, menus }
        }
        "table" => {
            let columns = listed(value, "columns", MAX_COLUMNS)?;
            let columns: Vec<String> = columns
                .iter()
                .map(|c| c.as_str().map(str::to_owned).ok_or("columns must be text"))
                .collect::<Result<_, _>>()?;
            let cell = |cell: &Value| match cell {
                Value::Null => Ok(None),
                Value::String(text) => Ok(Some(text.clone())),
                _ => Err("a cell must be text or null".to_owned()),
            };
            let rows: Vec<Vec<Option<String>>> = listed(value, "rows", MAX_ROWS)?
                .iter()
                .map(|row| {
                    let row = row.as_array().filter(|r| r.len() == columns.len());
                    let row = row.ok_or("a row must have a cell per column")?;
                    row.iter().map(cell).collect()
                })
                .collect::<Result<_, String>>()?;
            let selected = value["selected"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok());
            Block::Table(Table {
                id: named(value, seen)?,
                selected: selected.filter(|n| *n < rows.len()),
                columns,
                rows,
            })
        }
        other => return Err(format!("unknown block {other:?}")),
    })
}
