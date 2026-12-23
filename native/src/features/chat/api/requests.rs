use serde_json::{json, Value};

pub fn chat_action(action: &str, chat_id: i64) -> Option<Value> {
    match action {
        "mute_chat" | "unmute_chat" => Some(json!({
            "@type":"setChatNotificationSettings", "chat_id":chat_id,
            "notification_settings":{"@type":"chatNotificationSettings","use_default_mute_for":false,"mute_for":if action == "mute_chat" { 31_536_000 } else { 0 }}
        })),
        "archive_chat" => Some(
            json!({"@type":"addChatToList","chat_id":chat_id,"chat_list":{"@type":"chatListArchive"}}),
        ),
        "unarchive_chat" => Some(
            json!({"@type":"addChatToList","chat_id":chat_id,"chat_list":{"@type":"chatListMain"}}),
        ),
        "leave_chat" => Some(json!({"@type":"leaveChat","chat_id":chat_id})),
        _ => None,
    }
}
