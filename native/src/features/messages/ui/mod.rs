pub fn message_text(message: &crate::entities::message::MessageSummary) -> &str {
    crate::features::messages::model::plain_text(message)
}
