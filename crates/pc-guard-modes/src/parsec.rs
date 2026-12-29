use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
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

/// `log.txt` rotacionado pelo Parsec vira `log.txt.1`.
pub fn rotated_parsec_log_path(log_path: &Path) -> PathBuf {
    let mut rotated = log_path.as_os_str().to_os_string();
    rotated.push(".1");
    PathBuf::from(rotated)
}

/// Reconstrói o conjunto atual de convidados a partir de `log.txt.1` e `log.txt`.
///
/// A linha de conexão pode ter ido para o arquivo rotacionado antes do worker
/// subir; ler só `log.txt` perderia o convidado ainda ativo.
pub fn guests_from_log_files(log_path: &Path) -> Vec<String> {
    let rotated = rotated_parsec_log_path(log_path);
    let mut texts = Vec::new();
    if let Ok(text) = fs::read_to_string(&rotated) {
        texts.push(text);
    }
    if let Ok(text) = fs::read_to_string(log_path) {
        texts.push(text);
    }
    guests_from_log_texts(texts.iter().map(String::as_str))
}

pub fn guests_from_log_texts<'a>(texts: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut guests = HashSet::new();
    for text in texts {
        for line in text.lines() {
            match parse_parsec_line(line) {
                Some(ParsecLogEvent::Connected { guest }) => {
                    guests.insert(guest);
                }
                Some(ParsecLogEvent::Disconnected { guest }) => {
                    guests.remove(&guest);
                }
                None => {}
            }
        }
    }
    let mut list: Vec<String> = guests.into_iter().collect();
    list.sort();
    list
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
