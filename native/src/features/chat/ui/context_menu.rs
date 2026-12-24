#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextMenuItem {
    pub label: String,
    pub action: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContextMenu {
    pub chat_id: Option<i64>,
    pub message_id: Option<i64>,
    pub items: Vec<ContextMenuItem>,
    pub selected: usize,
}

fn item(label: &str, action: &str) -> ContextMenuItem {
    ContextMenuItem {
        label: label.to_owned(),
        action: action.to_owned(),
    }
}

pub fn for_chat(muted: bool, archived: bool, can_leave: bool) -> ContextMenu {
    let mut items = vec![
        item("Profile", "open_profile"),
        item("Chat attachments", "open_attachments"),
        item("Send file", "send_file"),
        item(
            if muted { "Unmute" } else { "Mute" },
            if muted { "unmute_chat" } else { "mute_chat" },
        ),
        item(
            if archived { "Unarchive" } else { "Archive" },
            if archived {
                "unarchive_chat"
            } else {
                "archive_chat"
            },
        ),
    ];
    if can_leave {
        items.push(item("Leave chat", "leave_chat"));
    }
    ContextMenu {
        items,
        ..ContextMenu::default()
    }
}

pub fn for_message(
    is_outgoing: bool,
    is_text: bool,
    is_media: bool,
    is_sticker: bool,
    is_playable: bool,
    is_pinned: bool,
) -> ContextMenu {
    let mut items = vec![item("Reply", "reply")];
    if is_media {
        items.push(item("View fullscreen", "view_fullscreen"));
    }
    if is_playable {
        items.push(item("Play / Stop", "toggle_playback"));
    }
    if is_sticker {
        items.push(item("Sticker pack", "sticker_pack"));
    }
    items.extend([
        item("Copy", "copy"),
        item("Mark read", "mark_read"),
        item("React", "react"),
        item("Forward", "forward"),
        item(
            if is_pinned { "Unpin" } else { "Pin" },
            if is_pinned { "unpin" } else { "pin" },
        ),
        item("Delete for me", "delete"),
        item("Delete for everyone", "delete_all"),
    ]);
    if is_outgoing && is_text {
        items.push(item("Edit", "edit"));
    }
    ContextMenu {
        items,
        ..ContextMenu::default()
    }
}

pub fn reactions() -> Vec<ContextMenuItem> {
    ["👍", "❤️", "😂", "😮", "😢", "🔥", "👏", "🎉", "👎"]
        .into_iter()
        .map(|emoji| item(emoji, &format!("react:{emoji}")))
        .collect()
}
