//! A conversation read a stretch at a time: how much one read takes
//! (`Most`), what it hands over (`Stretch`), and the count that stops it
//! (`Taken`). A transcript grows for months; no read of one holds more than a
//! stretch or two of it, plus the record it is on (pty/probe.rs `RECORD_MAX`).

use super::Message;

/// Where a read of a conversation stops, at the end of a line: once its
/// messages come to `bytes` or are `messages` many, or at byte `to` of the file.
#[derive(Clone, Copy, Debug)]
pub struct Most {
    pub bytes: usize,
    pub messages: usize,
    pub to: u64,
}

impl Most {
    pub const ALL: Most = Most { bytes: usize::MAX, messages: usize::MAX, to: u64::MAX };

    pub fn bytes(bytes: usize) -> Most {
        Most { bytes, ..Most::ALL }
    }

    pub fn messages(messages: usize) -> Most {
        Most { messages, ..Most::ALL }
    }
}

/// What one read of a conversation found.
#[derive(Default, Debug)]
pub struct Stretch {
    pub messages: Vec<Message>,
    /// Where the next read goes on: the end of the last line taken.
    pub cursor: u64,
    /// It stopped at its `Most`: there may be more past the cursor.
    pub more: bool,
    /// Records too long to read, passed over: a message among them is missing.
    pub passed_over: usize,
}

/// What a message counts for beside its text.
const BESIDE: usize = 64;

pub(super) fn weight(message: &Message) -> usize {
    message.text.len() + BESIDE
}

/// How far a read has got.
pub struct Taken {
    most: Most,
    bytes: usize,
    counted: usize,
    pub cursor: u64,
    more: bool,
    passed_over: usize,
}

impl Taken {
    pub fn new(from: u64, most: Most) -> Self {
        Taken { most, bytes: 0, counted: 0, cursor: from, more: false, passed_over: 0 }
    }

    /// The line ending at `end` was read: whether to go on. `messages`: all the
    /// read has so far, `beside` that many more it keeps elsewhere.
    pub fn on(&mut self, end: u64, passed_over: bool, messages: &[Message], beside: usize) -> bool {
        self.cursor = end;
        self.passed_over += usize::from(passed_over);
        self.bytes += messages[self.counted.min(messages.len())..].iter().map(weight).sum::<usize>();
        self.counted = messages.len();
        self.more = self.bytes >= self.most.bytes || messages.len() + beside >= self.most.messages || end >= self.most.to;
        !self.more
    }

    pub fn stretch(self, messages: Vec<Message>) -> Stretch {
        Stretch { messages, cursor: self.cursor, more: self.more, passed_over: self.passed_over }
    }
}
