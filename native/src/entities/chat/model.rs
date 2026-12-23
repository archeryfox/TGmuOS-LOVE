#[derive(Debug, Clone, Default)]
pub struct ChatSummary {
    pub id: i64,
    pub title: String,
    pub username: String,
    pub last_message_preview: String,
    pub avatar_file_id: Option<i64>,
    pub chat_photo_file_id: Option<i64>,
    pub private_user_id: Option<i64>,
    pub is_muted: bool,
    pub is_archived: bool,
    pub can_leave: bool,
}
