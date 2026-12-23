mod config;
mod ffi;
pub mod worker;

pub use config::TelegramConfig;
pub use ffi::TdClient;
pub use worker::{TdEvent, WorkerHandle};
