pub mod credentials;
pub mod error;
pub mod notifier;
mod queue;

pub use credentials::{resolve_credentials, TelegramCredentials};
pub use error::NotifyError;
pub use notifier::{DrainReport, NotifierSettings, SendOutcome, TelegramNotifier};
