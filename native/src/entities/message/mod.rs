pub mod model;

pub use model::{InlineButton, MessageHitbox, MessagePosition, MessageSummary, StickerFormat};

#[derive(Debug, Clone, Default)]
pub struct AccountSummary {
    pub key: String,
    pub title: String,
    pub authorized: bool,
    pub active: bool,
}
