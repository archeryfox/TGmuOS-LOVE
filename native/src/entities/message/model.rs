#[derive(Debug, Clone, Default)]
pub struct MessageSummary {
    pub id: i64,
    pub is_outgoing: bool,
    pub text: String,
    pub is_pinned: bool,
    pub forwarded_from: String,
    pub forwarded_from_chat_id: Option<i64>,
    pub is_photo: bool,
    pub photo_file_id: Option<i64>,
    pub photo_sizes: Vec<i64>,
    pub is_animation: bool,
    pub animation_file_id: Option<i64>,
    pub is_sticker: bool,
    pub sticker_file_id: Option<i64>,
    pub thumbnail_file_id: Option<i64>,
    pub sticker_format: StickerFormat,
    pub sticker_emoji: String,
    pub sticker_set_id: Option<i64>,
    pub is_video: bool,
    pub video_file_id: Option<i64>,
    pub video_duration: Option<i64>,
    pub is_video_note: bool,
    pub video_note_file_id: Option<i64>,
    pub video_note_duration: Option<i64>,
    pub is_voice: bool,
    pub voice_file_id: Option<i64>,
    pub voice_duration: Option<i64>,
    pub is_audio: bool,
    pub audio_file_id: Option<i64>,
    pub audio_duration: Option<i64>,
    pub audio_title: String,
    pub reaction_emoji: String,
    pub document_file_id: Option<i64>,
    pub inline_buttons: Vec<InlineButton>,
}

#[derive(Debug, Clone, Default)]
pub struct InlineButton {
    pub text: String,
    pub callback_data: String,
    pub url: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MessageHitbox {
    pub message_id: i64,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub circle: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MessagePosition {
    pub top: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StickerFormat {
    Webp,
    Tgs,
    Webm,
    Gif,
    #[default]
    Unknown,
}
