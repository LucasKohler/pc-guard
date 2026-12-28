use std::collections::HashSet;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsecLogEvent {
    Connected { guest: String },
    Disconnected { guest: String },
}

pub fn parse_parsec_line(line: &str) -> Option<ParsecLogEvent> {
    let trimmed = line.trim_end();
    let rest = trimmed
        .strip_prefix('[')
        .and_then(|value| value.split_once(']'))
        .map(|(_, rest)| rest.trim_start())?;
    let rest = rest
        .strip_prefix('[')
        .and_then(|value| value.split_once(']'))
        .map(|(_, rest)| rest.trim_start())?;

    if let Some(guest) = rest.strip_suffix(" disconnected.") {
        let guest = guest.trim();
        if guest.is_empty() {
            return None;
        }
        return Some(ParsecLogEvent::Disconnected {
            guest: guest.to_string(),
        });
    }
    if let Some(guest) = rest.strip_suffix(" connected.") {
        let guest = guest.trim();
        if guest.is_empty() || guest.ends_with(" disconnected") {
            return None;
        }
        return Some(ParsecLogEvent::Connected {
            guest: guest.to_string(),
        });
    }
    None
}

#[derive(Debug, Default, Clone)]
pub struct ParsecLogCursor {
    pub offset: u64,
    pending: String,
}

impl ParsecLogCursor {
    pub fn ingest(&mut self, file_len: u64, chunk: &str) -> Vec<ParsecLogEvent> {
        if file_len < self.offset {
            self.offset = 0;
            self.pending.clear();
        }
        self.pending.push_str(chunk);
        let mut events = Vec::new();
        while let Some(index) = self.pending.find('\n') {
            let mut line = self.pending[..index].to_string();
            if line.ends_with('\r') {
                line.pop();
            }
            self.pending.drain(..=index);
            self.offset = self.offset.saturating_add((index as u64) + 1);
            if let Some(event) = parse_parsec_line(&line) {
                events.push(event);
            }
        }
        events
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParsecWatchTick {
    None,
    EnterParsec,
    LeaveParsec,
}

#[derive(Debug, Clone)]
pub struct ParsecWatchState {
    guests: HashSet<String>,
    auto_parsec: bool,
    empty_since: Option<Instant>,
    grace: Duration,
    primed: bool,
}

impl ParsecWatchState {
    pub fn new(grace: Duration) -> Self {
        Self {
            guests: HashSet::new(),
            auto_parsec: false,
            empty_since: None,
            grace,
            primed: false,
        }
    }

    pub fn guests(&self) -> &HashSet<String> {
        &self.guests
    }

    pub fn apply_event(&mut self, event: ParsecLogEvent) {
        match event {
            ParsecLogEvent::Connected { guest } => {
                self.guests.insert(guest);
            }
            ParsecLogEvent::Disconnected { guest } => {
                self.guests.remove(&guest);
            }
        }
    }

    pub fn prime_from_events(&mut self, events: impl IntoIterator<Item = ParsecLogEvent>) {
        for event in events {
            self.apply_event(event);
        }
        self.auto_parsec = !self.guests.is_empty();
        self.empty_since = None;
        self.primed = true;
    }

    pub fn tick(&mut self, now: Instant) -> ParsecWatchTick {
        if !self.primed {
            self.auto_parsec = !self.guests.is_empty();
            self.primed = true;
            return ParsecWatchTick::None;
        }
        if !self.guests.is_empty() {
            self.empty_since = None;
            if !self.auto_parsec {
                self.auto_parsec = true;
                return ParsecWatchTick::EnterParsec;
            }
            return ParsecWatchTick::None;
        }
        if self.auto_parsec {
            match self.empty_since {
                None => {
                    self.empty_since = Some(now);
                    ParsecWatchTick::None
                }
                Some(since) if now.duration_since(since) >= self.grace => {
                    self.auto_parsec = false;
                    self.empty_since = None;
                    ParsecWatchTick::LeaveParsec
                }
                Some(_) => ParsecWatchTick::None,
            }
        } else {
            ParsecWatchTick::None
        }
    }
}
