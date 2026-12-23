#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatAttachmentView {
    PhotosAndVideo,
    Files,
    VoiceAndAudio,
}

impl ChatAttachmentView {
    pub fn index(self) -> usize {
        match self {
            Self::PhotosAndVideo => 0,
            Self::Files => 1,
            Self::VoiceAndAudio => 2,
        }
    }

    pub fn filter(self) -> &'static str {
        match self {
            Self::PhotosAndVideo => "searchMessagesFilterPhotoAndVideo",
            Self::Files => "searchMessagesFilterDocument",
            Self::VoiceAndAudio => "searchMessagesFilterVoiceAndVideoNote",
        }
    }

    pub fn next(self, direction: i8) -> Self {
        let index = match self {
            Self::PhotosAndVideo => 0,
            Self::Files => 1,
            Self::VoiceAndAudio => 2,
        };
        match (index as i8 + direction).rem_euclid(3) {
            0 => Self::PhotosAndVideo,
            1 => Self::Files,
            _ => Self::VoiceAndAudio,
        }
    }
}
