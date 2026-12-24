#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Chats,
    Chat,
    Auth,
    Settings,
    Controls,
    Diagnostics,
    Profile,
    Attachments,
    StickerSetViewer,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FullscreenMode {
    #[default]
    Zoom,
    Pan,
    PanX2Speed,
}
