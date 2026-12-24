//! OSC 7501, the Program Status Protocol, read from a terminal's raw output, which the
//! emulator drops. Only the record id and state are taken: messages and titles are not kept.

use pr00fview_core::domain::agent::{Report, ReportState};

const START: &[u8] = b"\x1b]7501;";
/// The longest sequence the protocol allows, without its frame.
const MAX_BODY: usize = 4096 - START.len() - 2;
const MAX_ID: usize = 263;

/// The answer to «do you speak it?», without which programs may stay silent.
pub const QUERY_REPLY: &str = "\x1b]7501;?:states=idle,working,done,blocked,error\
    :kinds=permission,question,auth\x1b\\";

#[derive(Debug, PartialEq)]
pub enum Found {
    Query,
    Report(Report),
}

#[derive(Default)]
enum State {
    /// How much of [`START`] has matched.
    #[default]
    Outside,
    Start(usize),
    Body,
    /// An ESC inside the body, which `\` turns into the terminator.
    Escape,
}

/// Remembers a sequence cut between two reads; holds at most one body.
#[derive(Default)]
pub struct Scanner {
    state: State,
    body: Vec<u8>,
}

fn parse(body: &[u8]) -> Option<Found> {
    if body == b"?" {
        return Some(Found::Query);
    }
    let (mut id, mut state) = ("", None);
    for pair in std::str::from_utf8(body).ok()?.split(':') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        match key.trim() {
            "state" => state = Some(value.trim()),
            "id" => {
                id = value.trim();
                let valid = id.len() <= MAX_ID
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_.+-/".contains(&b));
                // A bad id must not fall back to the program's own record.
                if !valid {
                    return None;
                }
            }
            _ => {}
        }
    }
    let state = match state? {
        "idle" => Some(ReportState::Idle),
        "working" => Some(ReportState::Working),
        "done" => Some(ReportState::Done),
        "blocked" => Some(ReportState::Blocked),
        "error" => Some(ReportState::Error),
        "clear" => None,
        // A state added later must not turn into something else.
        _ => return None,
    };
    Some(Found::Report(Report {
        id: id.into(),
        state,
    }))
}

impl Scanner {
    /// What ends inside `bytes`, each with the offset right after it.
    pub fn scan(&mut self, bytes: &[u8]) -> Vec<(usize, Found)> {
        let mut found = Vec::new();
        for (at, byte) in bytes.iter().copied().enumerate() {
            let ended = match self.state {
                State::Body => match byte {
                    0x07 => true,
                    0x1b => {
                        self.state = State::Escape;
                        continue;
                    }
                    // Cancel and substitute abort a sequence.
                    0x18 | 0x1a => {
                        self.state = State::Outside;
                        continue;
                    }
                    _ => {
                        if self.body.len() < MAX_BODY {
                            self.body.push(byte);
                        } else {
                            self.state = State::Outside;
                        }
                        continue;
                    }
                },
                State::Escape if byte == b'\\' => true,
                State::Outside | State::Start(_) | State::Escape => {
                    let matched = match self.state {
                        State::Start(matched) => matched,
                        // The ESC that broke a body may start the next sequence.
                        State::Escape => 1,
                        _ => 0,
                    };
                    self.state = if byte == START[matched] {
                        if matched + 1 == START.len() {
                            self.body.clear();
                            State::Body
                        } else {
                            State::Start(matched + 1)
                        }
                    } else if byte == START[0] {
                        State::Start(1)
                    } else {
                        State::Outside
                    };
                    continue;
                }
            };
            if ended {
                self.state = State::Outside;
                if let Some(what) = parse(&self.body) {
                    found.push((at + 1, what));
                }
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(id: &str, state: Option<ReportState>) -> Found {
        Found::Report(Report {
            id: id.into(),
            state,
        })
    }

    fn all(chunks: &[&[u8]]) -> Vec<Found> {
        let mut scanner = Scanner::default();
        chunks
            .iter()
            .flat_map(|c| scanner.scan(c))
            .map(|(_, found)| found)
            .collect()
    }

    #[test]
    fn reports_and_queries_are_read_with_either_terminator() {
        assert_eq!(
            all(&[b"a\x1b]7501;?\x1b\\b\x1b]7501;state=blocked:kind=question:id=a/b:msg=aGk=\x07"]),
            [Found::Query, report("a/b", Some(ReportState::Blocked))]
        );
        assert_eq!(all(&[b"\x1b]7501;state=clear\x1b\\"]), [report("", None)]);
    }

    /// As sent by OpenCode 2.6.7 and Antigravity CLI 1.6.3 on their start screens.
    #[test]
    fn what_opencode_and_antigravity_send_is_read() {
        assert_eq!(
            all(&[b"\x1b]7501;state=idle:app=opencode\x1b\\"]),
            [report("", Some(ReportState::Idle))]
        );
        let sign_in = b"\x1b]7501;state=blocked:kind=auth:app=antigravity\
            :msg=U2lnbiBpbiByZXF1aXJlZA==\x1b\\";
        assert_eq!(all(&[sign_in]), [report("", Some(ReportState::Blocked))]);
    }

    #[test]
    fn a_sequence_cut_anywhere_is_still_read_and_offsets_point_past_it() {
        let text = b"x\x1b]7501;state=working\x1b\\tail";
        for cut in 0..text.len() {
            let (a, b) = text.split_at(cut);
            assert_eq!(
                all(&[a, b]),
                [report("", Some(ReportState::Working))],
                "{cut}"
            );
        }
        assert_eq!(Scanner::default().scan(text)[0].0, text.len() - 4);
    }

    #[test]
    fn malformed_unknown_and_oversized_reports_are_dropped() {
        let long = [
            b"\x1b]7501;state=done:x=".as_slice(),
            &[b'a'; 5000],
            b"\x07",
        ]
        .concat();
        for bytes in [
            b"\x1b]7501;state=paused\x07".as_slice(),
            b"\x1b]7501;id=a b:state=done\x07",
            b"\x1b]7501;msg=aGk=\x07",
            b"\x1b]7501;state=done\x18\x07",
            b"\x1b]7502;state=done\x07",
            b"7501;state=done\x07",
            &long,
        ] {
            assert_eq!(all(&[bytes]), [], "{}", bytes.len());
        }
        // An unfinished one does not hide the next.
        assert_eq!(
            all(&[b"\x1b]7501;state=working\x1b]7501;state=error\x07"]),
            [report("", Some(ReportState::Error))]
        );
    }
}
