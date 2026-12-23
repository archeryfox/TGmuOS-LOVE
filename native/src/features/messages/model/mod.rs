pub use crate::entities::message::MessageSummary;

pub fn plain_text(message: &MessageSummary) -> &str {
    &message.text
}
