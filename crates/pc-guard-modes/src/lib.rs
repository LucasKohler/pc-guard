//! Lógica portátil dos modos trabalho/jogo/parsec e do mudo do Discord.

pub mod display;
pub mod engine;
pub mod matcher;
pub mod mic;
pub mod parsec;
pub mod session;
#[cfg(windows)]
pub mod windows;

pub use display::{is_parsec_resolution, refresh_compatible, restore_mode, DisplaySample};
pub use engine::{ModeEngine, ModeHost, ModeOutcome, ProcessInfo};
pub use matcher::{descendants, glob_match, matching_pids, preserved_pids, ProcessSnapshot};
pub use mic::{evaluate_mic_usage, MicAppMatch, MicKeyState};
pub use parsec::{
    guests_from_log_files, guests_from_log_texts, parse_parsec_line, rotated_parsec_log_path,
    ParsecLogCursor, ParsecLogEvent, ParsecWatchState, ParsecWatchTick,
};
pub use session::{SessionJob, SessionJobKind, SessionJobResult};
