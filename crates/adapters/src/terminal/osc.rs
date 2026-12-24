//! Reads one kind of operating system command from raw output, however it is cut.

#[derive(Default)]
enum State {
    /// How much of the start has matched.
    #[default]
    Outside,
    Start(usize),
    Body,
    /// An ESC inside the body, which `\` turns into the terminator.
    Escape,
}

/// Remembers a sequence cut between two reads; holds at most one body.
pub struct Osc {
    start: &'static [u8],
    longest: usize,
    state: State,
    body: Vec<u8>,
}

impl Osc {
    /// `start` is the ESC, the bracket and what tells this command from the others.
    pub fn new(start: &'static [u8], longest: usize) -> Self {
        Self {
            start,
            longest,
            state: State::default(),
            body: Vec::new(),
        }
    }

    /// The bodies that end inside `bytes`, each with the offset right after it.
    pub fn scan(&mut self, bytes: &[u8]) -> Vec<(usize, Vec<u8>)> {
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
                        if self.body.len() < self.longest {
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
                    self.state = if byte == self.start[matched] {
                        if matched + 1 == self.start.len() {
                            self.body.clear();
                            State::Body
                        } else {
                            State::Start(matched + 1)
                        }
                    } else if byte == self.start[0] {
                        State::Start(1)
                    } else {
                        State::Outside
                    };
                    continue;
                }
            };
            if ended {
                self.state = State::Outside;
                found.push((at + 1, std::mem::take(&mut self.body)));
            }
        }
        found
    }
}
