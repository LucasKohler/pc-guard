pub mod parser;
pub mod reader;

#[cfg(windows)]
pub mod windows_log;

pub use parser::{
    parse_events, parse_events_tolerant, parse_power_events, ParseError, POWER_EVENT_IDS,
};
pub use reader::{PowerEventReader, RawEventLog};

#[cfg(windows)]
pub use windows_log::WindowsEventLog;
