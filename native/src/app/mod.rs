pub use crate::features::auth::model::AuthPrompt;
pub use crate::features::chat::ui::controller_layout;
pub use crate::shared::system::input::Input;
pub use state::{FullscreenMode, Screen};
pub mod state;
pub mod ui;

pub use crate::entities::chat::ChatSummary;
use crate::entities::message::{
    AccountSummary, InlineButton, MessageHitbox, MessagePosition, MessageSummary, StickerFormat,
};

use serde_json::json;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Instant;

use crate::features::chat::api::requests::chat_action;
use crate::features::chat::model::ChatAttachmentView;
use crate::features::chat::ui::context_menu::{self, ContextMenu};
use crate::features::messages::api::history::{HistoryPagination, HISTORY_PAGE_SIZE};
use crate::shared::api::telegram::{TdEvent, TelegramConfig, WorkerHandle};
use crate::shared::media::animation_cache::AnimationCache;
use crate::shared::media::photo_cache::PhotoCache;
use crate::shared::system::debug;
use crate::shared::system::renderer::Rect;
use crate::shared::ui::keyboard::{Key, VirtualKeyboard};
use qrcode::{EcLevel, QrCode};

fn tdlib_parameters_request(config: &TelegramConfig, db: &PathBuf, files: &PathBuf) -> Value {
    json!({
        "@type": "setTdlibParameters",
        "database_directory": db,
        "files_directory": files,
        "use_test_dc": config.is_test_dc(),
        "use_message_database": true,
        "use_file_database": true,
        "use_chat_info_database": true,
        "use_secret_chats": false,
        "api_id": config.api_id,
        "api_hash": config.api_hash,
        "system_language_code": "ru",
        "device_model": "Anbernic RG35XX",
        "system_version": "muOS",
        "application_version": "0.1",
        "enable_storage_optimizer": true,
        "ignore_file_names": false
    })
}

fn authentication_request(prompt: AuthPrompt, value: &str) -> Option<Value> {
    match prompt {
        AuthPrompt::Phone if !value.trim().is_empty() => Some(json!({
            "@type": "setAuthenticationPhoneNumber",
            "phone_number": value.trim(),
            "settings": {
                "@type": "phoneNumberAuthenticationSettings",
                "allow_flash_call": false,
                "allow_missed_call": false,
                "is_current_phone_number": false,
                "allow_sms_retriever_api": false,
                "authentication_tokens": []
            }
        })),
        AuthPrompt::Code if !value.trim().is_empty() => Some(json!({
            "@type": "checkAuthenticationCode",
            "code": value.trim()
        })),
        AuthPrompt::Password if !value.is_empty() => Some(json!({
            "@type": "checkAuthenticationPassword",
            "password": value
        })),
        _ => None,
    }
}

fn load_or_create_database_key(path: &Path) -> Result<String, String> {
    let parent = path
        .parent()
        .ok_or_else(|| "TDLib key path has no parent directory".to_owned())?;
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    fs::set_permissions(parent, fs::Permissions::from_mode(0o700))
        .map_err(|error| error.to_string())?;

    match fs::read_to_string(path) {
        Ok(key) => {
            let key = key.trim().to_owned();
            if key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                fs::set_permissions(path, fs::Permissions::from_mode(0o600))
                    .map_err(|error| error.to_string())?;
                return Ok(key);
            }
            return Err("TDLib database key file is invalid".to_owned());
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }

    let database_directory = parent.join("tdlib");
    if database_directory.is_dir()
        && database_directory
            .read_dir()
            .map_err(|error| error.to_string())?
            .next()
            .is_some()
    {
        return Err(
            "existing TDLib database has no key file; refusing to replace or guess it".to_owned(),
        );
    }

    let mut random = [0u8; 32];
    File::open("/dev/urandom")
        .and_then(|mut source| source.read_exact(&mut random))
        .map_err(|error| format!("cannot generate TDLib database key: {error}"))?;
    let key = random
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let mut file = match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return load_or_create_database_key(path);
        }
        Err(error) => return Err(error.to_string()),
    };
    file.write_all(key.as_bytes())
        .and_then(|_| file.sync_all())
        .map_err(|error| error.to_string())?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .map_err(|error| error.to_string())?;
    Ok(key)
}

fn start_telegram_worker(
    config: &TelegramConfig,
    library_path: String,
) -> Result<(WorkerHandle, String), String> {
    let base = native_data_directory();
    let db = base.join("tdlib");
    let files = base.join("tdlib-files");
    fs::create_dir_all(&db).map_err(|error| error.to_string())?;
    fs::create_dir_all(&files).map_err(|error| error.to_string())?;
    for path in [&base, &db, &files] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .map_err(|error| error.to_string())?;
    }
    let database_key = load_or_create_database_key(&base.join("tdlib.key"))?;
    let worker = WorkerHandle::start(config, library_path)?;
    worker.send(tdlib_parameters_request(config, &db, &files))?;
    Ok((worker, database_key))
}

fn native_data_directory() -> PathBuf {
    env::var_os("TG_NATIVE_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_default()
                .join(".local/share/tgmuos-native-v2")
        })
}

struct DisplayPreferences {
    fps: u32,
    autoplay_animated_stickers: bool,
    autoplay_videos: bool,
    autoplay_images: bool,
    autoplay_circles: bool,
    autoplay_animated: bool,
    autoload: bool,
    vsync: bool,
    show_mouse_cursor: bool,
    abxy_layout: String,
    performance_mode: String,
    theme: String,
    wallpaper: String,
    vpn_enabled: bool,
}

fn load_display_preferences() -> DisplayPreferences {
    let path = native_data_directory().join("display.conf");
    let Ok(data) = fs::read_to_string(path) else {
        return DisplayPreferences {
            fps: 30,
            autoplay_animated_stickers: true,
            autoplay_videos: false,
            autoplay_images: true,
            autoplay_circles: true,
            autoplay_animated: true,
            autoload: true,
            vsync: true,
            show_mouse_cursor: false,
            abxy_layout: "modern".to_owned(),
            performance_mode: "balance".to_owned(),
            theme: "dark".to_owned(),
            wallpaper: "none".to_owned(),
            vpn_enabled: false,
        };
    };
    let mut fps = 30;
    let mut autoplay_animated_stickers = true;
    let mut autoplay_videos = false;
    let mut autoplay_images = true;
    let mut autoplay_circles = true;
    let mut autoplay_animated = true;
    let mut autoload = true;
    let mut vsync = true;
    let mut show_mouse_cursor = false;
    let mut abxy_layout = "modern".to_owned();
    let mut performance_mode = "balance".to_owned();
    let mut theme = "dark".to_owned();
    let mut wallpaper = "none".to_owned();
    let mut vpn_enabled = false;
    for line in data.lines() {
        if let Some(value) = line.strip_prefix("fps=") {
            fps = if value.trim() == "60" { 60 } else { 30 };
        } else if let Some(value) = line.strip_prefix("autoplay_stickers=") {
            autoplay_animated_stickers = value.trim() == "1";
        } else if let Some(value) = line.strip_prefix("autoplay_videos=") {
            autoplay_videos = value.trim() == "1";
        } else if let Some(value) = line.strip_prefix("autoplay_images=") {
            autoplay_images = value.trim() == "1";
        } else if let Some(value) = line.strip_prefix("autoplay_circles=") {
            autoplay_circles = value.trim() == "1";
        } else if let Some(value) = line.strip_prefix("autoplay_animated=") {
            autoplay_animated = value.trim() == "1";
        } else if let Some(value) = line.strip_prefix("autoload=") {
            autoload = value.trim() == "1";
        } else if let Some(value) = line.strip_prefix("vsync=") {
            vsync = value.trim() == "1";
        } else if let Some(value) = line.strip_prefix("show_mouse=") {
            show_mouse_cursor = value.trim() == "1";
        } else if let Some(value) = line.strip_prefix("abxy=") {
            abxy_layout = value.trim().to_owned();
        } else if let Some(value) = line.strip_prefix("performance=") {
            performance_mode = value.trim().to_owned();
        } else if let Some(value) = line.strip_prefix("theme=") {
            theme = value.trim().to_owned();
        } else if let Some(value) = line.strip_prefix("wallpaper=") {
            wallpaper = value.trim().to_owned();
        } else if let Some(value) = line.strip_prefix("vpn=") {
            vpn_enabled = value.trim() == "1";
        }
    }
    DisplayPreferences {
        fps,
        autoplay_animated_stickers,
        autoplay_videos,
        autoplay_images,
        autoplay_circles,
        autoplay_animated,
        autoload,
        vsync,
        show_mouse_cursor,
        abxy_layout,
        performance_mode,
        theme,
        wallpaper,
        vpn_enabled,
    }
}

fn save_display_preferences(
    fps: u32,
    autoplay_stickers: bool,
    autoplay_videos: bool,
    autoplay_images: bool,
    autoplay_circles: bool,
    autoplay_animated: bool,
    autoload: bool,
    vsync: bool,
    show_mouse: bool,
    abxy_layout: &str,
    performance_mode: &str,
    theme: &str,
    wallpaper: &str,
    vpn_enabled: bool,
) {
    let directory = native_data_directory();
    if fs::create_dir_all(&directory).is_err() {
        return;
    }
    let data = format!(
        "fps={}\nautoplay_stickers={}\nautoplay_videos={}\nautoplay_images={}\nautoplay_circles={}\nautoplay_animated={}\nautoload={}\nvsync={}\nshow_mouse={}\nabxy={}\nperformance={}\ntheme={}\nwallpaper={}\nvpn={}\n",
        if fps == 60 { 60 } else { 30 },
        u8::from(autoplay_stickers),
        u8::from(autoplay_videos),
        u8::from(autoplay_images),
        u8::from(autoplay_circles),
        u8::from(autoplay_animated),
        u8::from(autoload),
        u8::from(vsync),
        u8::from(show_mouse),
        abxy_layout,
        performance_mode,
        theme,
        wallpaper,
        u8::from(vpn_enabled)
    );
    let _ = fs::write(directory.join("display.conf"), data);
}

pub const CHAT_LIST_HEADER_HEIGHT: f32 = 56.0;
pub const CHAT_LIST_ROW_HEIGHT: f32 = 68.0;

fn message_from_tdlib(value: &Value) -> Option<MessageSummary> {
    let id = value["id"].as_i64()?;
    let content = &value["content"];
    let content_type = content["@type"].as_str().unwrap_or_default();
    let mut message = MessageSummary {
        id,
        is_outgoing: value["is_outgoing"].as_bool().unwrap_or(false),
        is_pinned: value["is_pinned"].as_bool().unwrap_or(false),
        ..MessageSummary::default()
    };

    if let Some(origin) = value["forward_info"]["origin"].as_object() {
        match origin
            .get("@type")
            .and_then(Value::as_str)
            .unwrap_or_default()
        {
            "messageOriginChannel" => {
                message.forwarded_from_chat_id = origin.get("chat_id").and_then(Value::as_i64);
                message.forwarded_from = origin
                    .get("author_signature")
                    .and_then(Value::as_str)
                    .filter(|signature| !signature.is_empty())
                    .map(|signature| format!("Переслано · {signature}"))
                    .unwrap_or_else(|| "Переслано из канала".to_owned());
            }
            "messageOriginChat" => message.forwarded_from = "Переслано из чата".to_owned(),
            "messageOriginUser" => message.forwarded_from = "Переслано от пользователя".to_owned(),
            "messageOriginHiddenUser" => {
                let name = origin
                    .get("sender_name")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                message.forwarded_from = if name.is_empty() {
                    "Переслано".to_owned()
                } else {
                    format!("Переслано от {name}")
                };
            }
            _ => {}
        }
    }

    match content_type {
        "messageText" => {
            message.text = content["text"]["text"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
        }
        "messagePhoto" => {
            message.is_photo = true;
            message.text = content["caption"]["text"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let sizes = content["photo"]["sizes"].as_array().cloned().unwrap_or_default();
            for size in sizes {
                let file = &size["photo"];
                if let Some(file_id) = file["id"].as_i64() {
                    message.photo_sizes.push(file_id);
                }
            }
            message.photo_file_id = best_photo_file(content).and_then(|file| file["id"].as_i64());
        }
        "messageAnimation" => {
            message.is_animation = true;
            message.animation_file_id = content["animation"]["animation"]["id"].as_i64();
            message.thumbnail_file_id =
                media_thumbnail_file(&content["animation"]).and_then(|file| file["id"].as_i64());
            let caption = content["caption"]["text"].as_str().unwrap_or_default();
            message.text = if caption.is_empty() {
                String::new()
            } else {
                caption.to_owned()
            };
        }
        "messageSticker" | "messageAnimatedEmoji" => {
            let sticker = &content["sticker"];
            message.is_sticker = true;
            message.sticker_format = sticker_format(sticker);
            message.sticker_emoji = sticker["emoji"]
                .as_str()
                .or_else(|| content["emoji"].as_str())
                .unwrap_or_default()
                .to_owned();
            message.sticker_file_id = sticker["sticker"]["id"].as_i64();
            message.sticker_set_id = sticker["set_id"].as_i64();
            message.thumbnail_file_id =
                media_thumbnail_file(sticker).and_then(|file| file["id"].as_i64());
        }
        "messageVideo" => {
            message.is_video = true;
            let caption = content["caption"]["text"].as_str().unwrap_or_default();
            message.text = if caption.is_empty() {
                "[Video]".to_owned()
            } else {
                format!("[Video] {caption}")
            };
            message.video_file_id = content["video"]["video"]["id"].as_i64();
            message.video_duration = content["video"]["duration"].as_i64();
            message.thumbnail_file_id =
                media_thumbnail_file(&content["video"]).and_then(|file| file["id"].as_i64());
        }
        "messageVideoNote" => {
            message.is_video_note = true;
            message.text = "[Video note]".to_owned();
            message.video_note_file_id = content["video_note"]["video"]["id"].as_i64();
            message.video_note_duration = content["video_note"]["duration"].as_i64();
            message.thumbnail_file_id =
                media_thumbnail_file(&content["video_note"]).and_then(|file| file["id"].as_i64());
        }
        "messageVoiceNote" => {
            message.is_voice = true;
            message.voice_file_id = content["voice_note"]["voice"]["id"].as_i64();
            message.voice_duration = content["voice_note"]["duration"].as_i64();
            message.text = format!(
                "Voice message · {}:{:02}",
                message.voice_duration.unwrap_or(0) / 60,
                message.voice_duration.unwrap_or(0) % 60
            );
        }
        "messageAudio" => {
            message.is_audio = true;
            message.audio_file_id = content["audio"]["audio"]["id"].as_i64();
            message.audio_duration = content["audio"]["duration"].as_i64();
            message.audio_title = content["audio"]["title"]
                .as_str()
                .filter(|title| !title.is_empty())
                .or_else(|| content["audio"]["file_name"].as_str())
                .unwrap_or("Audio")
                .to_owned();
            message.text = format!(
                "{} · {}:{:02}",
                message.audio_title,
                message.audio_duration.unwrap_or(0) / 60,
                message.audio_duration.unwrap_or(0) % 60
            );
        }
        "messageDocument" => {
            message.text = content["caption"]["text"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            if message.text.is_empty() {
                let file_name = content["document"]["file_name"]
                    .as_str()
                    .unwrap_or("Document");
                let mime_type = content["document"]["mime_type"]
                    .as_str()
                    .unwrap_or("");
                message.text = format!("📄 {file_name} ({mime_type})");
            }
            message.document_file_id = content["document"]["document"]["id"].as_i64();
        }
        _ => {
            let label = message_content_label(content_type);
            let caption = content["caption"]["text"].as_str().unwrap_or_default();
            message.text = if caption.is_empty() {
                format!("[{label}]")
            } else {
                format!("[{label}] {caption}")
            };
        }
    }

    // Parse reaction emoji from TDLib message reactions
    if let Some(reactions) = value["reactions"].as_array() {
        for reaction in reactions {
            if let Some(reaction_type) = reaction["type"].as_object() {
                if let Some(emoji) = reaction_type["emoji"].as_str() {
                    message.reaction_emoji = emoji.to_owned();
                    break;
                }
            }
        }
    }

    // Parse inline keyboard buttons from reply_markup
    if let Some(reply_markup) = value["reply_markup"].as_object() {
        if let Some(rows) = reply_markup["rows"].as_array() {
            for row in rows {
                if let Some(buttons) = row["buttons"].as_array() {
                    for button in buttons {
                        let btn_type = button["@type"].as_str().unwrap_or_default();
                        let text = button["text"].as_str().unwrap_or_default().to_owned();
                        let mut callback_data = String::new();
                        let mut url = String::new();
                        if btn_type == "inlineKeyboardButtonCallback" {
                            callback_data = button["callback_data"].as_str().unwrap_or_default().to_owned();
                        } else if btn_type == "inlineKeyboardButtonUrl" {
                            url = button["url"].as_str().unwrap_or_default().to_owned();
                        }
                        message.inline_buttons.push(InlineButton {
                            text,
                            callback_data,
                            url,
                        });
                    }
                }
            }
        }
    }

    Some(message)
}

fn message_preview_from_tdlib(value: &Value) -> Option<String> {
    let message = message_from_tdlib(value)?;
    if !message.forwarded_from.is_empty() {
        return Some(format!("{}: {}", message.forwarded_from, message.text));
    }
    if message.is_sticker {
        return Some(
            if message.sticker_emoji.is_empty() {
                "Sticker"
            } else {
                &message.sticker_emoji
            }
            .to_owned(),
        );
    }
    let content_type = value["content"]["@type"].as_str().unwrap_or_default();
    let preview = if content_type == "messagePhoto" && message.text.is_empty() {
        "Photo".to_owned()
    } else {
        message.text
    };
    let preview = preview.split_whitespace().collect::<Vec<_>>().join(" ");
    (!preview.is_empty()).then_some(preview)
}

fn sticker_format(sticker: &Value) -> StickerFormat {
    match sticker["format"]["@type"].as_str() {
        Some("stickerFormatWebp") => StickerFormat::Webp,
        Some("stickerFormatTgs") => StickerFormat::Tgs,
        Some("stickerFormatWebm") => StickerFormat::Webm,
        _ => StickerFormat::Unknown,
    }
}

fn media_thumbnail_file(sticker: &Value) -> Option<&Value> {
    let candidates = [
        &sticker["thumbnail"]["file"],
        &sticker["thumbnail"]["photo"]["file"],
        &sticker["thumbnail"]["photo"],
    ];
    candidates
        .into_iter()
        .find(|file| file["id"].as_i64().is_some())
}

fn sticker_file_from_message(message: &Value) -> Option<&Value> {
    let content = &message["content"];
    match content["@type"].as_str()? {
        "messageSticker" | "messageAnimatedEmoji" => {
            Some(&content["sticker"]["sticker"]).filter(|file| file["id"].as_i64().is_some())
        }
        _ => None,
    }
}

fn media_thumbnail_from_message(message: &Value) -> Option<&Value> {
    let content = &message["content"];
    match content["@type"].as_str()? {
        "messageSticker" | "messageAnimatedEmoji" => media_thumbnail_file(&content["sticker"]),
        "messageVideo" => media_thumbnail_file(&content["video"]),
        "messageVideoNote" => media_thumbnail_file(&content["video_note"]),
        "messageAnimation" => media_thumbnail_file(&content["animation"]),
        _ => None,
    }
}

fn video_file_from_message(message: &Value) -> Option<&Value> {
    let content = &message["content"];
    match content["@type"].as_str()? {
        "messageVideo" => {
            Some(&content["video"]["video"]).filter(|file| file["id"].as_i64().is_some())
        }
        "messageVideoNote" => {
            Some(&content["video_note"]["video"]).filter(|file| file["id"].as_i64().is_some())
        }
        "messageAnimation" => {
            Some(&content["animation"]["animation"]).filter(|file| file["id"].as_i64().is_some())
        }
        "messageVoiceNote" => {
            Some(&content["voice_note"]["voice"]).filter(|file| file["id"].as_i64().is_some())
        }
        "messageAudio" => {
            Some(&content["audio"]["audio"]).filter(|file| file["id"].as_i64().is_some())
        }
        _ => None,
    }
}

fn message_content_label(content_type: &str) -> String {
    let name = content_type
        .strip_prefix("message")
        .filter(|name| !name.is_empty())
        .unwrap_or("Message");
    let mut label = String::with_capacity(name.len() + 8);
    for character in name.chars() {
        if character.is_ascii_uppercase() && !label.is_empty() {
            label.push(' ');
        }
        label.push(character);
    }
    label
}

fn avatar_file(photo: &Value) -> Option<&Value> {
    ["big", "small"]
        .into_iter()
        .map(|size| &photo[size])
        .find(|file| file["id"].as_i64().is_some())
}

fn private_chat_user_id(chat: &Value) -> Option<i64> {
    match chat["type"]["@type"].as_str() {
        Some("chatTypePrivate" | "chatTypeSecret") => chat["type"]["user_id"].as_i64(),
        _ => None,
    }
}

fn chat_summary_from_tdlib(
    chat: &Value,
    user_avatar_file_ids: &BTreeMap<i64, i64>,
) -> Option<ChatSummary> {
    let id = chat["id"].as_i64()?;
    let title = chat["title"].as_str()?.to_owned();
    let chat_photo_file_id = avatar_file(&chat["photo"]).and_then(|file| file["id"].as_i64());
    let private_user_id = private_chat_user_id(chat);
    let avatar_file_id = chat_photo_file_id.or_else(|| {
        private_user_id.and_then(|user_id| user_avatar_file_ids.get(&user_id).copied())
    });
    let last_message = &chat["last_message"];
    let positions = chat["positions"].as_array().cloned().unwrap_or_default();
    let is_archived = positions
        .iter()
        .any(|position| position["list"]["@type"].as_str() == Some("chatListArchive"));
    let is_muted = chat["notification_settings"]["mute_for"]
        .as_i64()
        .unwrap_or_default()
        > 0;
    let chat_type = chat["type"]["@type"].as_str().unwrap_or_default();
    Some(ChatSummary {
        id,
        title,
        username: String::new(),
        last_message_preview: message_preview_from_tdlib(last_message).unwrap_or_default(),
        avatar_file_id,
        chat_photo_file_id,
        private_user_id,
        is_muted,
        is_archived,
        can_leave: !matches!(chat_type, "chatTypePrivate" | "chatTypeSecret"),
    })
}

fn best_photo_file(content: &Value) -> Option<&Value> {
    if content["@type"].as_str() != Some("messagePhoto") {
        return None;
    }
    let sizes = content["photo"]["sizes"].as_array()?;
    let mut best = None;
    let mut best_distance = i64::MAX;
    for size in sizes {
        let width = size["width"].as_i64().unwrap_or_default();
        let file = &size["photo"];
        if width <= 0 || file["id"].as_i64().is_none() {
            continue;
        }
        let distance = (width - 320).abs();
        if distance < best_distance {
            best = Some(file);
            best_distance = distance;
        }
    }
    best
}

fn completed_local_photo_path(file: &Value) -> Option<PathBuf> {
    let local = &file["local"];
    if !local["is_downloading_completed"].as_bool().unwrap_or(false) {
        return None;
    }
    local["path"]
        .as_str()
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

fn mark_photo_download_requested(requested: &mut BTreeSet<i64>, file_id: i64) -> bool {
    requested.insert(file_id)
}

fn record_completed_image_file(
    file_id: i64,
    file: &Value,
    photo_file_ids: &BTreeSet<i64>,
    photo_paths: &mut BTreeMap<i64, PathBuf>,
    requested: &mut BTreeSet<i64>,
) -> bool {
    if !photo_file_ids.contains(&file_id) {
        return false;
    }
    let Some(path) = completed_local_photo_path(file) else {
        return false;
    };
    photo_paths.insert(file_id, path);
    requested.remove(&file_id);
    true
}

fn merge_messages(
    existing: &[MessageSummary],
    incoming: impl IntoIterator<Item = MessageSummary>,
) -> (Vec<MessageSummary>, usize) {
    let mut by_id = BTreeMap::new();
    for message in existing {
        by_id.insert(message.id, message.clone());
    }

    let mut new_ids = std::collections::BTreeSet::new();
    for message in incoming {
        if !by_id.contains_key(&message.id) {
            new_ids.insert(message.id);
        }
        by_id.insert(message.id, message);
    }
    (by_id.into_values().collect(), new_ids.len())
}

fn response_kind_and_payload(value: &serde_json::Value) -> Option<(&str, &serde_json::Value)> {
    if value["@type"].as_str() == Some("updateAuthorizationState") {
        let state = &value["authorization_state"];
        Some((state["@type"].as_str()?, state))
    } else {
        Some((value["@type"].as_str()?, value))
    }
}

#[derive(Debug)]
pub struct Metrics {
    started_at: Instant,
    frame_time_seconds: f32,
    update_and_draw_seconds: f64,
    frames: u64,
    fps_window_started: Instant,
    measured_fps: u32,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            started_at: Instant::now(),
            frame_time_seconds: 0.0,
            update_and_draw_seconds: 0.0,
            frames: 0,
            fps_window_started: Instant::now(),
            measured_fps: 0,
        }
    }
}

impl Metrics {
    pub fn record(&mut self, frame_time_seconds: f32, work_seconds: f64) {
        self.frame_time_seconds = frame_time_seconds;
        self.update_and_draw_seconds = work_seconds;
        self.frames += 1;

        let elapsed = self.fps_window_started.elapsed().as_secs_f32();
        if elapsed >= 1.0 {
            self.measured_fps = (self.frames as f32 / elapsed).round() as u32;
            self.frames = 0;
            self.fps_window_started = Instant::now();
        }
    }

    pub fn fps(&self) -> u32 {
        self.measured_fps
    }

    pub fn frame_time_ms(&self) -> f32 {
        self.frame_time_seconds * 1000.0
    }

    pub fn work_time_ms(&self) -> f64 {
        self.update_and_draw_seconds * 1000.0
    }

    pub fn uptime_seconds(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }
}

#[derive(Debug)]
pub struct App {
    pub screen: Screen,
    pub debug_controller_visible: bool,
    pub composer_focused: bool,
    pub selected_chat: usize,
    pub chat_count: usize,
    pub metrics: Metrics,
    pub worker_status: String,
    pub auth_hint: String,
    pub auth_prompt: AuthPrompt,
    pub auth_input: String,
    database_key: String,
    pub message_draft: String,
    pub keyboard: VirtualKeyboard,
    pub chat_search_query: String,
    pub chat_search_active: bool,
    pub qr_link: String,
    pub qr_width: usize,
    pub qr_colors: Vec<bool>,
    pub settings_selected: usize,
    pub restart_requested: bool,
    pub quit_requested: bool,
    pub focused_message_id: Option<i64>,
    pub fullscreen_media_id: Option<i64>,
    pub fullscreen_zoom: f32,
    pub fullscreen_zoom_target: f32,
    pub fullscreen_mode: FullscreenMode,
    pub fullscreen_pan: (f32, f32),
    pub fullscreen_pan_target: (f32, f32),
    pub video_position: f32,
    pub audio_position: f32,
    pub fullscreen_high_quality_photo: Option<i64>,
    pub context_menu: Option<ContextMenu>,
    pub reply_to_message_id: Option<i64>,
    pub edit_message_id: Option<i64>,
    pub forwarding_message_id: Option<i64>,
    pub forwarding_chat_id: Option<i64>,
    pub copy_buffer: String,
    pub notice: String,
    pub file_send_pending: bool,
    pub profile_chat_id: Option<i64>,
    pub sticker_set_viewer: Option<StickerSetViewer>,
    overlay_return_screen: Screen,
    pub displayed_message_cursor_id: Option<i64>,
    pub(crate) message_cursor_target_id: Option<i64>,
    pub selected_message_ids: BTreeSet<i64>,
    pub message_hitboxes: Vec<MessageHitbox>,
    pub(crate) history_scroll_offset: f32,
    pub(crate) history_scroll_target: f32,
    pub(crate) history_max_scroll: f32,
    pub(crate) message_positions: BTreeMap<i64, MessagePosition>,
    pub media_playback_overrides: BTreeMap<i64, bool>,
    pub autoplay_animated_stickers: bool,
    pub autoplay_videos: bool,
    pub autoplay_images: bool,
    pub autoplay_circles: bool,
    pub autoplay_animated: bool,
    pub autoload: bool,
    pub vsync: bool,
    pub show_mouse_cursor: bool,
    pub abxy_layout: String,
    pub performance_mode: String,
    pub theme: String,
    pub wallpaper: String,
    pub vpn_enabled: bool,
    pub accounts: Vec<AccountSummary>,
    pub active_account_key: Option<String>,
    pub target_fps: u32,
    pub chats: Vec<ChatSummary>,
    pub messages: Vec<MessageSummary>,
    pub photo_cache: PhotoCache,
    pub photo_paths: BTreeMap<i64, PathBuf>,
    pub media_paths: BTreeMap<i64, PathBuf>,
    pub media_thumbnail_paths: BTreeMap<i64, PathBuf>,
    pub sticker_animation_cache: AnimationCache,
    pub avatar_paths: BTreeMap<i64, PathBuf>,
    pub profile_category: String,
    pub profile_media_scroll: usize,
    pub profile_media_messages: Vec<MessageSummary>,
    pub current_chat_id: i64,
    pending_open_chat_id: Option<i64>,
    pub chats_loading: bool,
    pub attachment_filter: ChatAttachmentView,
    pub attachment_selected: usize,
    pub attachment_messages: Vec<MessageSummary>,
    audio_processes: BTreeMap<i64, Child>,
    pending_audio_files: BTreeSet<i64>,
    pub(crate) history_messages: Vec<MessageSummary>,
    history: HistoryPagination,
    history_older_from_top: bool,
    history_stick_to_top: bool,
    history_new_page_oldest_id: Option<i64>,
    photo_file_ids: BTreeSet<i64>,
    photo_downloads_requested: BTreeSet<i64>,
    media_file_ids: BTreeSet<i64>,
    media_thumbnail_file_ids: BTreeSet<i64>,
    media_downloads_requested: BTreeSet<i64>,
    forward_source_requests: BTreeSet<i64>,
    avatar_file_ids: BTreeSet<i64>,
    avatar_downloads_requested: BTreeSet<i64>,
    requested_user_ids: BTreeSet<i64>,
    resolved_user_ids: BTreeSet<i64>,
    user_avatar_file_ids: BTreeMap<i64, i64>,
    user_names: BTreeMap<i64, String>,
    qr_requested: bool,
    worker: Option<WorkerHandle>,
    last_update: Instant,
}

#[derive(Debug, Clone, Default)]
pub struct StickerSetViewer {
    pub set_id: i64,
    pub title: String,
    pub stickers: Vec<StickerSetItem>,
    pub focus: usize,
    pub scroll: usize,
}

#[derive(Debug, Clone)]
pub struct StickerSetItem {
    pub file_id: i64,
    pub emoji: String,
}

impl App {
    pub fn new() -> Self {
        let (worker_status, auth_hint, worker, database_key) = match TelegramConfig::load() {
            Ok(config) => {
                let path = env::var("TG_TDLIB_LIBRARY")
                    .unwrap_or_else(|_| "../lib/libtdjson.so".to_owned());
                let result = if cfg!(test) {
                    Err("TDLib startup is disabled in unit tests".to_owned())
                } else {
                    start_telegram_worker(&config, path)
                };
                match result {
                    Ok((worker, database_key)) => (
                        "TDLib worker starting".to_owned(),
                        "Waiting for authorization state".to_owned(),
                        Some(worker),
                        database_key,
                    ),
                    Err(error) => ("TDLib unavailable".to_owned(), error, None, String::new()),
                }
            }
            Err(error) => (
                "Credentials unavailable".to_owned(),
                error,
                None,
                String::new(),
            ),
        };
        let prefs = if cfg!(test) {
            DisplayPreferences {
                fps: 30,
                autoplay_animated_stickers: true,
                autoplay_videos: false,
                autoplay_images: true,
                autoplay_circles: true,
                autoplay_animated: true,
                autoload: true,
                vsync: true,
                show_mouse_cursor: false,
                abxy_layout: "modern".to_owned(),
                performance_mode: "balance".to_owned(),
                theme: "dark".to_owned(),
                wallpaper: "none".to_owned(),
                vpn_enabled: false,
            }
        } else {
            load_display_preferences()
        };
        Self {
            screen: Screen::Auth,
            debug_controller_visible: false,
            composer_focused: false,
            selected_chat: 0,
            // A deliberately synthetic list used to stress-test scrolling and
            // rendering before TDLib is connected.
            chat_count: 500,
            metrics: Metrics::default(),
            worker_status,
            auth_hint,
            auth_prompt: AuthPrompt::None,
            auth_input: String::new(),
            database_key,
            message_draft: String::new(),
            keyboard: VirtualKeyboard::new(),
            chat_search_query: String::new(),
            chat_search_active: false,
            qr_link: String::new(),
            qr_width: 0,
            qr_colors: Vec::new(),
            settings_selected: 0,
            restart_requested: false,
            quit_requested: false,
            focused_message_id: None,
            fullscreen_media_id: None,
            fullscreen_zoom: 1.0,
            fullscreen_zoom_target: 1.0,
            fullscreen_mode: FullscreenMode::Zoom,
            fullscreen_pan: (0.0, 0.0),
            fullscreen_pan_target: (0.0, 0.0),
            video_position: 0.0,
            audio_position: 0.0,
            fullscreen_high_quality_photo: None,
            context_menu: None,
            reply_to_message_id: None,
            edit_message_id: None,
            forwarding_message_id: None,
            forwarding_chat_id: None,
            copy_buffer: String::new(),
            notice: String::new(),
            file_send_pending: false,
            profile_chat_id: None,
            sticker_set_viewer: None,
            overlay_return_screen: Screen::Chats,
            displayed_message_cursor_id: None,
            message_cursor_target_id: None,
            selected_message_ids: BTreeSet::new(),
            message_hitboxes: Vec::new(),
            history_scroll_offset: 0.0,
            history_scroll_target: 0.0,
            history_max_scroll: 0.0,
            message_positions: BTreeMap::new(),
            media_playback_overrides: BTreeMap::new(),
            autoplay_animated_stickers: prefs.autoplay_animated_stickers,
            autoplay_videos: prefs.autoplay_videos,
            autoplay_images: prefs.autoplay_images,
            autoplay_circles: prefs.autoplay_circles,
            autoplay_animated: prefs.autoplay_animated,
            autoload: prefs.autoload,
            vsync: prefs.vsync,
            show_mouse_cursor: prefs.show_mouse_cursor,
            abxy_layout: prefs.abxy_layout,
            performance_mode: prefs.performance_mode,
            theme: prefs.theme,
            wallpaper: prefs.wallpaper,
            vpn_enabled: prefs.vpn_enabled,
            accounts: Vec::new(),
            active_account_key: None,
            profile_category: "photos".to_owned(),
            profile_media_scroll: 0,
            profile_media_messages: Vec::new(),
            target_fps: prefs.fps,
            chats: Vec::new(),
            messages: Vec::new(),
            photo_cache: PhotoCache::default(),
            photo_paths: BTreeMap::new(),
            media_paths: BTreeMap::new(),
            media_thumbnail_paths: BTreeMap::new(),
            sticker_animation_cache: AnimationCache::new(),
            avatar_paths: BTreeMap::new(),
            current_chat_id: 0,
            pending_open_chat_id: None,
            chats_loading: false,
            attachment_filter: ChatAttachmentView::PhotosAndVideo,
            attachment_selected: 0,
            attachment_messages: Vec::new(),
            audio_processes: BTreeMap::new(),
            pending_audio_files: BTreeSet::new(),
            history_messages: Vec::new(),
            history: HistoryPagination::default(),
            history_older_from_top: false,
            history_stick_to_top: false,
            history_new_page_oldest_id: None,
            photo_file_ids: BTreeSet::new(),
            photo_downloads_requested: BTreeSet::new(),
            media_file_ids: BTreeSet::new(),
            media_thumbnail_file_ids: BTreeSet::new(),
            media_downloads_requested: BTreeSet::new(),
            forward_source_requests: BTreeSet::new(),
            avatar_file_ids: BTreeSet::new(),
            avatar_downloads_requested: BTreeSet::new(),
            requested_user_ids: BTreeSet::new(),
            resolved_user_ids: BTreeSet::new(),
            user_avatar_file_ids: BTreeMap::new(),
            user_names: BTreeMap::new(),
            qr_requested: false,
            worker,
            last_update: Instant::now(),
        }
    }

    pub fn update(&mut self, input: Input) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_update).as_secs_f32().min(0.1);
        self.last_update = now;
        self.animate_history_scroll(dt);
        self.fullscreen_zoom +=
            (self.fullscreen_zoom_target - self.fullscreen_zoom) * (1.0 - (-14.0 * dt).exp());
        let pan_blend = 1.0 - (-18.0 * dt).exp();
        self.fullscreen_pan.0 += (self.fullscreen_pan_target.0 - self.fullscreen_pan.0) * pan_blend;
        self.fullscreen_pan.1 += (self.fullscreen_pan_target.1 - self.fullscreen_pan.1) * pan_blend;
        let mut input = input;
        self.poll_worker();
        self.start_pending_audio_files();
        if self.fullscreen_media_id.is_some() {
            if input.back || input.chat_menu {
                self.stop_fullscreen_playback();
                self.fullscreen_media_id = None;
                self.fullscreen_mode = FullscreenMode::Zoom;
                return;
            }
            if input.toggle_fullscreen_mode {
                self.fullscreen_mode = match self.fullscreen_mode {
                    FullscreenMode::Zoom => FullscreenMode::Pan,
                    FullscreenMode::Pan => FullscreenMode::PanX2Speed,
                    FullscreenMode::PanX2Speed => FullscreenMode::Zoom,
                };
            }
            match self.fullscreen_mode {
                FullscreenMode::Zoom => {
                    if input.up {
                        self.fullscreen_zoom_target = (self.fullscreen_zoom_target + 0.25).min(6.0);
                    }
                    if input.down {
                        self.fullscreen_zoom_target = (self.fullscreen_zoom_target - 0.25).max(0.5);
                    }
                    if input.left || input.keyboard_page_previous {
                        self.switch_fullscreen_media(-1);
                    }
                    if input.right || input.keyboard_page_next {
                        self.switch_fullscreen_media(1);
                    }
                }
                FullscreenMode::Pan | FullscreenMode::PanX2Speed => {
                    let speed = if self.fullscreen_mode == FullscreenMode::PanX2Speed {
                        48.0
                    } else {
                        24.0
                    };
                    let max_x = 320.0 * (self.fullscreen_zoom_target - 1.0).max(0.0);
                    let max_y = 240.0 * (self.fullscreen_zoom_target - 1.0).max(0.0);
                    if input.up {
                        self.fullscreen_pan_target.1 =
                            (self.fullscreen_pan_target.1 + speed).clamp(-max_y, max_y);
                    }
                    if input.down {
                        self.fullscreen_pan_target.1 =
                            (self.fullscreen_pan_target.1 - speed).clamp(-max_y, max_y);
                    }
                    if input.left {
                        self.fullscreen_pan_target.0 =
                            (self.fullscreen_pan_target.0 + speed).clamp(-max_x, max_x);
                    }
                    if input.right {
                        self.fullscreen_pan_target.0 =
                            (self.fullscreen_pan_target.0 - speed).clamp(-max_x, max_x);
                    }
                }
            }
            if input.select {
                if let Some(message) = self
                    .history_messages
                    .iter()
                    .find(|m| Some(m.id) == self.fullscreen_media_id)
                    .cloned()
                {
                    if let Some(file_id) = message
                        .video_file_id
                        .or(message.video_note_file_id)
                        .or(message.sticker_file_id)
                        .or(message.animation_file_id)
                    {
                        let playing = self
                            .media_playback_overrides
                            .get(&file_id)
                            .copied()
                            .unwrap_or_else(|| {
                                (message.is_video || message.is_video_note) && self.autoplay_videos
                                    || message.is_sticker
                                    || message.is_animation
                            });
                        let next_playing = !playing;
                        if message.is_video || message.is_video_note {
                            self.toggle_audio_playback(file_id);
                        }
                        self.media_playback_overrides.insert(file_id, next_playing);
                        self.sticker_animation_cache
                            .set_playing(file_id, next_playing);
                    }
                    if message.is_photo {
                        if let Some(&largest_id) = message.photo_sizes.last() {
                            if largest_id != message.photo_file_id.unwrap_or(0) {
                                self.fullscreen_high_quality_photo = Some(largest_id);
                                self.request_file_download(largest_id, "photo_download:hq");
                            }
                        }
                    }
                }
            }

            // Video progress tracking and seeking
            if let Some(message) = self
                .history_messages
                .iter()
                .find(|m| Some(m.id) == self.fullscreen_media_id)
            {
                let is_video = message.is_video || message.is_video_note;
                let duration = message.video_duration.or(message.video_note_duration);
                let file_id = message
                    .video_file_id
                    .or(message.video_note_file_id)
                    .or(message.sticker_file_id)
                    .or(message.animation_file_id);
                let playing = file_id
                    .map(|id| self.media_playback_overrides.get(&id).copied().unwrap_or(false))
                    .unwrap_or(false);
                if is_video && playing {
                    if let Some(d) = duration {
                        self.video_position = (self.video_position + dt).min(d as f32);
                    }
                }
            }

            // Audio progress tracking (voice/audio messages)
            if let Some(message) = self
                .history_messages
                .iter()
                .find(|m| Some(m.id) == self.fullscreen_media_id)
            {
                let is_audio = message.is_voice || message.is_audio;
                let duration = message.voice_duration.or(message.audio_duration);
                let file_id = message
                    .voice_file_id
                    .or(message.audio_file_id);
                let playing = file_id
                    .map(|id| self.audio_processes.contains_key(&id))
                    .unwrap_or(false);
                if is_audio && playing {
                    if let Some(d) = duration {
                        self.audio_position = (self.audio_position + dt).min(d as f32);
                    }
                }
            }
            return;
        }
        if self.context_menu.is_some() {
            if input.back || input.chat_menu {
                self.context_menu = None;
            } else if input.up {
                let menu = self.context_menu.as_mut().expect("context menu is open");
                menu.selected = menu.selected.saturating_sub(1);
            } else if input.down {
                let menu = self.context_menu.as_mut().expect("context menu is open");
                menu.selected = (menu.selected + 1).min(menu.items.len().saturating_sub(1));
            } else if input.select {
                self.activate_context_menu();
            }
            return;
        }
        self.request_visible_chat_avatars();
        if input.toggle_controller_debug {
            self.debug_controller_visible = !self.debug_controller_visible;
        }
        let mouse_open_chat = self.handle_mouse_input(&mut input);
        if self.screen == Screen::Chats && self.chat_search_active {
            self.chat_search_query.push_str(&input.text);
        } else if self.screen == Screen::Auth && self.auth_prompt != AuthPrompt::None {
            self.auth_input.push_str(&input.text);
        } else if !input.text.is_empty() {
            self.message_draft.push_str(&input.text);
        }
        if input.backspace && self.screen == Screen::Chats && self.chat_search_active {
            pop_last_char(&mut self.chat_search_query);
        } else if input.backspace && self.screen == Screen::Auth {
            pop_last_char(&mut self.auth_input);
        } else if input.backspace && self.screen == Screen::Chat && self.composer_focused {
            pop_last_char(&mut self.message_draft);
        }
        if self.screen == Screen::Chats {
            let visible_count = self.navigation_chat_count();
            self.selected_chat = self.selected_chat.min(visible_count.saturating_sub(1));
        }
        if input.chat_menu && self.keyboard.open {
            self.keyboard.cycle_layout();
            return;
        }
        if input.toggle_keyboard_layout && self.keyboard.open {
            self.keyboard.cycle_layout();
            return;
        }
        if input.controls {
            if self.keyboard_target_available() {
                self.keyboard.open = !self.keyboard.open;
                return;
            }
            self.screen = match self.screen {
                Screen::Controls => Screen::Chats,
                _ => Screen::Controls,
            };
            return;
        }
        if self.keyboard.open {
            if input.back {
                self.keyboard.open = false;
                return;
            }
            if input.up {
                self.keyboard.move_by(0, -1);
            }
            if input.down {
                self.keyboard.move_by(0, 1);
            }
            let emoji_page_changed = self.keyboard.layout
                == crate::shared::ui::keyboard::KeyboardLayout::Emoji
                && (input.keyboard_page_previous || input.keyboard_page_next);
            if input.keyboard_page_previous {
                self.keyboard.cycle_emoji_page(-1);
            }
            if input.keyboard_page_next {
                self.keyboard.cycle_emoji_page(1);
            }
            if input.left && !emoji_page_changed {
                self.keyboard.move_by(-1, 0);
            }
            if input.right && !emoji_page_changed {
                self.keyboard.move_by(1, 0);
            }
            if input.select {
                self.activate_keyboard_key();
            }
            return;
        }
        if input.chat_menu && self.screen == Screen::Auth && self.auth_prompt == AuthPrompt::Phone {
            self.request_qr_authentication();
            return;
        }
        if input.settings {
            self.screen = Screen::Settings;
            return;
        }
        if input.toggle_diagnostics {
            self.screen = match self.screen {
                Screen::Diagnostics => Screen::Chats,
                _ => Screen::Diagnostics,
            };
            return;
        }
        if input.back {
            if self.screen == Screen::Chats && self.chat_search_active {
                self.chat_search_active = false;
                self.chat_search_query.clear();
                self.selected_chat = 0;
                return;
            }
            if self.screen == Screen::Chat {
                if self.stop_focused_playback() {
                    return;
                }
                self.current_chat_id = 0;
                self.messages.clear();
                self.history_messages.clear();
                self.focused_message_id = None;
                self.displayed_message_cursor_id = None;
                self.pending_open_chat_id = None;
            }
            self.screen = match self.screen {
                Screen::Profile | Screen::Attachments | Screen::StickerSetViewer => {
                    self.overlay_return_screen
                }
                Screen::Chat | Screen::Settings | Screen::Controls | Screen::Auth => {
                    Screen::Chats
                }
                Screen::Diagnostics => Screen::Chats,
                Screen::Chats => Screen::Chats,
            };
            return;
        }
        if input.chat_menu && self.screen == Screen::Chats {
            self.chat_search_active = !self.chat_search_active;
            if !self.chat_search_active {
                self.chat_search_query.clear();
                self.selected_chat = 0;
            }
            return;
        }
        if input.toggle_keyboard_layout && self.screen == Screen::Chats {
            self.open_chat_context_menu();
            return;
        }
        if input.chat_menu && self.screen == Screen::Chat {
            self.open_message_context_menu();
            return;
        }
        if input.select && self.screen == Screen::Chats && self.forwarding_message_id.is_some() {
            self.forward_message_to_selected_chat();
            return;
        }
        if input.select && (self.screen == Screen::Chats || mouse_open_chat) {
            if let Some(chat) = self
                .visible_chat_indices()
                .get(self.selected_chat)
                .and_then(|index| self.chats.get(*index))
                .cloned()
            {
                self.current_chat_id = chat.id;
                self.messages.clear();
                self.history_messages.clear();
                self.focused_message_id = None;
                self.message_hitboxes.clear();
                self.screen = Screen::Chat;
                self.pending_open_chat_id = Some(chat.id);
                let sent = self.worker.as_ref().is_some_and(|worker| {
                    worker
                        .send(json!({
                            "@type": "openChat",
                            "chat_id": chat.id,
                            "@extra": "open_chat"
                        }))
                        .is_ok()
                });
                if !sent {
                    self.pending_open_chat_id = None;
                    self.notice = "Не удалось открыть чат".to_owned();
                }
            }
            return;
        }
        if input.send && self.screen == Screen::Chat {
            let text = self.message_draft.trim().to_owned();
            if self.file_send_pending && !text.is_empty() {
                if let Some(worker) = self.worker.as_ref() {
                    let _ = worker.send(json!({
                        "@type":"sendMessage",
                        "chat_id":self.current_chat_id,
                        "input_message_content":{"@type":"inputMessageDocument","document":{"@type":"inputFileLocal","path":text},"caption":{"@type":"formattedText","text":"","entities":[]}}
                    }));
                }
                self.file_send_pending = false;
                self.message_draft.clear();
            } else if self.edit_message_id.is_some() && !text.is_empty() {
                if let Some(worker) = self.worker.as_ref() {
                    let _ = worker.send(json!({
                        "@type": "editMessageText",
                        "chat_id": self.current_chat_id,
                        "message_id": self.edit_message_id,
                        "input_message_content": {"@type":"inputMessageText","text":{"@type":"formattedText","text":text,"entities":[]}}
                    }));
                }
                self.edit_message_id = None;
                self.message_draft.clear();
            } else if text.is_empty() {
                self.activate_focused_message();
            } else if self.current_chat_id != 0 {
                if let Some(worker) = self.worker.as_ref() {
                    let _ = worker.send(json!({
                        "@type": "sendMessage",
                        "chat_id": self.current_chat_id,
                        "reply_to_message_id": self.reply_to_message_id.unwrap_or(0),
                        "input_message_content": {
                            "@type": "inputMessageText",
                            "text": {
                                "@type": "formattedText",
                                "text": text,
                                "entities": []
                            }
                        },
                        "@extra": "send_message"
                    }));
                }
                self.message_draft.clear();
                self.reply_to_message_id = None;
            }
            self.composer_focused = false;
            return;
        }
        if input.send && self.screen == Screen::Auth {
            self.submit_authentication();
            return;
        }
        if input.select && self.screen == Screen::Chat {
            self.activate_focused_message();
            return;
        }
        if input.select && self.screen == Screen::Auth {
            self.submit_authentication();
            return;
        }
        if input.select && self.screen == Screen::Settings {
            match self.settings_selected {
                0 => self.quit_requested = true,
                1 => self.open_profile(),
                2 => {
                    self.theme = if self.theme == "dark" {
                        "light".to_owned()
                    } else {
                        "dark".to_owned()
                    }
                }
                3 => {
                    self.wallpaper = if self.wallpaper == "none" {
                        "default".to_owned()
                    } else {
                        "none".to_owned()
                    }
                }
                4 => self.minimize_app(),
                5 => {
                    self.performance_mode = match self.performance_mode.as_str() {
                        "minimum" => "balance".to_owned(),
                        "balance" => "performance".to_owned(),
                        "performance" => "maximum".to_owned(),
                        _ => "minimum".to_owned(),
                    }
                }
                6 => self.autoplay_videos = !self.autoplay_videos,
                7 => self.autoplay_animated_stickers = !self.autoplay_animated_stickers,
                8 => self.autoplay_animated = !self.autoplay_animated,
                9 => self.autoplay_images = !self.autoplay_images,
                10 => self.autoplay_circles = !self.autoplay_circles,
                11 => self.autoload = !self.autoload,
                12 => self.vsync = !self.vsync,
                13 => self.show_mouse_cursor = !self.show_mouse_cursor,
                14 => {
                    self.abxy_layout = if self.abxy_layout == "modern" {
                        "retro".to_owned()
                    } else {
                        "modern".to_owned()
                    }
                }
                15 => self.vpn_enabled = !self.vpn_enabled,
                16 => self.refresh_messages(),
                17 => self.add_account(),
                18 => self.update_from_github(),
                19 => self.logout(),
                20 => self.delete_account(),
                _ => {}
            }
            save_display_preferences(
                self.target_fps,
                self.autoplay_animated_stickers,
                self.autoplay_videos,
                self.autoplay_images,
                self.autoplay_circles,
                self.autoplay_animated,
                self.autoload,
                self.vsync,
                self.show_mouse_cursor,
                &self.abxy_layout,
                &self.performance_mode,
                &self.theme,
                &self.wallpaper,
                self.vpn_enabled,
            );
            return;
        }
        if self.screen == Screen::Attachments {
            if input.left || input.right {
                self.attachment_filter =
                    self.attachment_filter
                        .next(if input.right { 1 } else { -1 });
                self.attachment_messages.clear();
                self.attachment_selected = 0;
                self.request_chat_attachments();
            } else if input.up && !self.attachment_messages.is_empty() {
                self.attachment_selected = self.attachment_selected.saturating_sub(1);
            } else if input.down && !self.attachment_messages.is_empty() {
                self.attachment_selected = (self.attachment_selected + 1)
                    .min(self.attachment_messages.len().saturating_sub(1));
            } else if input.select {
                if self.attachment_messages.is_empty() {
                    self.request_chat_attachments();
                } else if let Some(message) = self
                    .attachment_messages
                    .get(self.attachment_selected)
                    .cloned()
                {
                    self.focused_message_id = Some(message.id);
                    if message.is_photo || message.is_video || message.is_video_note {
                        self.fullscreen_media_id = Some(message.id);
                        self.fullscreen_zoom = 0.5;
                        self.fullscreen_zoom_target = 1.0;
                    } else if let Some(file_id) = message
                        .voice_file_id
                        .or(message.audio_file_id)
                        .or(message.animation_file_id)
                        .or(message.sticker_file_id)
                    {
                        self.toggle_media_playback(file_id, true);
                    }
                }
            }
            return;
        }
        if self.screen == Screen::Profile {
            let categories = ["photos", "videos", "files", "links", "music", "voice"];
            if input.left {
                let idx = categories.iter().position(|c| *c == self.profile_category).unwrap_or(0);
                let new_idx = if idx == 0 { categories.len() - 1 } else { idx - 1 };
                self.profile_category = categories[new_idx].to_owned();
                self.profile_media_scroll = 0;
                self.request_profile_media();
            }
            if input.right {
                let idx = categories.iter().position(|c| *c == self.profile_category).unwrap_or(0);
                let new_idx = (idx + 1) % categories.len();
                self.profile_category = categories[new_idx].to_owned();
                self.profile_media_scroll = 0;
                self.request_profile_media();
            }
            if input.up && self.profile_media_scroll > 0 {
                self.profile_media_scroll -= 1;
            }
            if input.down {
                let visible = 8;
                if self.profile_media_scroll + visible < self.profile_media_messages.len() {
                    self.profile_media_scroll += 1;
                }
            }
            return;
        }
        if self.screen == Screen::StickerSetViewer {
            let Some(viewer) = self.sticker_set_viewer.as_mut() else {
                return;
            };
            let columns = 4;
            if input.up && viewer.focus >= columns {
                viewer.focus -= columns;
            }
            if input.down && viewer.focus + columns < viewer.stickers.len() {
                viewer.focus += columns;
            }
            if input.left && viewer.focus > 0 {
                viewer.focus -= 1;
            }
            if input.right && viewer.focus + 1 < viewer.stickers.len() {
                viewer.focus += 1;
            }
            if input.select || input.send {
                if let Some(sticker) = viewer.stickers.get(viewer.focus).cloned() {
                    self.send_sticker_from_viewer(sticker.file_id, &sticker.emoji);
                    self.screen = self.overlay_return_screen;
                    self.sticker_set_viewer = None;
                }
                return;
            }
            if input.back || input.chat_menu {
                self.screen = self.overlay_return_screen;
                self.sticker_set_viewer = None;
                return;
            }
            return;
        }
        if self.screen == Screen::Settings {
            if input.up {
                self.settings_selected = self.settings_selected.saturating_sub(1);
            }
            if input.down {
                self.settings_selected = self.settings_selected.saturating_add(1);
            }
            self.settings_selected = self.settings_selected.clamp(0, 20);
            if input.left || input.right {
                match self.settings_selected {
                    2 => self.theme = if self.theme == "dark" { "light".to_owned() } else { "dark".to_owned() },
                    3 => self.wallpaper = if self.wallpaper == "none" { "default".to_owned() } else { "none".to_owned() },
                    5 => self.performance_mode = match self.performance_mode.as_str() {
                        "minimum" => "balance".to_owned(),
                        "balance" => "performance".to_owned(),
                        "performance" => "maximum".to_owned(),
                        _ => "minimum".to_owned(),
                    },
                    6 => self.autoplay_videos = !self.autoplay_videos,
                    7 => self.autoplay_animated_stickers = !self.autoplay_animated_stickers,
                    8 => self.autoplay_animated = !self.autoplay_animated,
                    9 => self.autoplay_images = !self.autoplay_images,
                    10 => self.autoplay_circles = !self.autoplay_circles,
                    11 => self.autoload = !self.autoload,
                    12 => self.vsync = !self.vsync,
                    13 => self.show_mouse_cursor = !self.show_mouse_cursor,
                    14 => self.abxy_layout = if self.abxy_layout == "modern" { "retro".to_owned() } else { "modern".to_owned() },
                    15 => self.vpn_enabled = !self.vpn_enabled,
                    _ => {}
                }
                save_display_preferences(
                    self.target_fps,
                    self.autoplay_animated_stickers,
                    self.autoplay_videos,
                    self.autoplay_images,
                    self.autoplay_circles,
                    self.autoplay_animated,
                    self.autoload,
                    self.vsync,
                    self.show_mouse_cursor,
                    &self.abxy_layout,
                    &self.performance_mode,
                    &self.theme,
                    &self.wallpaper,
                    self.vpn_enabled,
                );
            }
            if input.select || input.send {
                match self.settings_selected {
                    2 => self.theme = if self.theme == "dark" { "light".to_owned() } else { "dark".to_owned() },
                    3 => self.wallpaper = if self.wallpaper == "none" { "default".to_owned() } else { "none".to_owned() },
                    5 => self.performance_mode = match self.performance_mode.as_str() {
                        "minimum" => "balance".to_owned(),
                        "balance" => "performance".to_owned(),
                        "performance" => "maximum".to_owned(),
                        _ => "minimum".to_owned(),
                    },
                    12 => self.vsync = !self.vsync,
                    14 => self.abxy_layout = if self.abxy_layout == "modern" { "retro".to_owned() } else { "modern".to_owned() },
                    _ => {}
                }
                save_display_preferences(
                    self.target_fps,
                    self.autoplay_animated_stickers,
                    self.autoplay_videos,
                    self.autoplay_images,
                    self.autoplay_circles,
                    self.autoplay_animated,
                    self.autoload,
                    self.vsync,
                    self.show_mouse_cursor,
                    &self.abxy_layout,
                    &self.performance_mode,
                    &self.theme,
                    &self.wallpaper,
                    self.vpn_enabled,
                );
            }
            return;
        }
        if self.screen != Screen::Chats && self.screen != Screen::Chat {
            return;
        }

        if self.screen == Screen::Chat {
            if input.toggle_keyboard_layout {
                if let Some(id) = self.focused_message_id {
                    if !self.selected_message_ids.remove(&id) {
                        self.selected_message_ids.insert(id);
                    }
                }
                return;
            }
            if input.up {
                self.move_message_focus(-1);
            }
            if input.down {
                self.move_message_focus(1);
            }
            if input.keyboard_page_previous {
                self.scroll_history_by(240.0);
            } else if input.left {
                self.scroll_history_older();
            }
            if input.keyboard_page_next {
                self.scroll_history_by(-240.0);
            } else if input.right {
                self.scroll_history_newer();
            }
            if input.mouse_wheel.1 > 0.0 {
                self.scroll_history_older();
            } else if input.mouse_wheel.1 < 0.0 {
                self.scroll_history_newer();
            }
            return;
        }

        let visible_count = self.navigation_chat_count();
        if visible_count > 0 {
            if input.up {
                self.selected_chat = self.selected_chat.saturating_sub(1);
            }
            if input.down {
                self.selected_chat = (self.selected_chat + 1).min(visible_count - 1);
            }
            if input.left {
                self.selected_chat = self.selected_chat.saturating_sub(10);
            }
            if input.right {
                self.selected_chat = (self.selected_chat + 10).min(visible_count - 1);
            }
        }
    }

    pub fn visible_chat_indices(&self) -> Vec<usize> {
        let query = self.chat_search_query.trim().to_lowercase();
        self.chats
            .iter()
            .enumerate()
            .filter_map(|(index, chat)| {
                let matches = query.is_empty()
                    || chat.title.to_lowercase().contains(&query)
                    || chat.last_message_preview.to_lowercase().contains(&query);
                matches.then_some(index)
            })
            .collect()
    }

    fn navigation_chat_count(&self) -> usize {
        self.visible_chat_indices().len()
    }

    fn keyboard_target_available(&self) -> bool {
        self.screen == Screen::Chat
            || (self.screen == Screen::Chats && self.chat_search_active)
            || (self.screen == Screen::Auth
                && matches!(
                    self.auth_prompt,
                    AuthPrompt::Phone | AuthPrompt::Code | AuthPrompt::Password
                ))
    }

    fn submit_authentication(&mut self) {
        let Some(request) = authentication_request(self.auth_prompt, &self.auth_input) else {
            self.auth_hint = match self.auth_prompt {
                AuthPrompt::Phone => "Enter a phone number".to_owned(),
                AuthPrompt::Code => "Enter the login code".to_owned(),
                AuthPrompt::Password => "Enter the 2FA password".to_owned(),
                _ => "Waiting for Telegram authorization".to_owned(),
            };
            return;
        };
        let sent = self
            .worker
            .as_ref()
            .is_some_and(|worker| worker.send(request).is_ok());
        if sent {
            self.auth_input.clear();
            self.auth_hint = "Waiting for Telegram authorization".to_owned();
        } else {
            self.auth_hint = "TDLib is not available".to_owned();
        }
    }

    fn request_qr_authentication(&mut self) {
        let sent = self.worker.as_ref().is_some_and(|worker| {
            worker
                .send(json!({
                    "@type": "requestQrCodeAuthentication",
                    "other_user_ids": []
                }))
                .is_ok()
        });
        if sent {
            self.auth_prompt = AuthPrompt::Qr;
            self.qr_requested = true;
            self.auth_hint = "Requesting a QR code".to_owned();
        } else {
            self.auth_hint = "TDLib is not available".to_owned();
        }
    }

    fn activate_keyboard_key(&mut self) {
        let Some(key) = self.keyboard.selected_key().cloned() else {
            return;
        };
        match key {
            Key::Character(character) => self.insert_keyboard_text(&character),
            Key::Space => self.insert_keyboard_text(" "),
            Key::Backspace => {
                if self.screen == Screen::Chats {
                    pop_last_char(&mut self.chat_search_query);
                } else if self.screen == Screen::Auth {
                    pop_last_char(&mut self.auth_input);
                } else {
                    pop_last_char(&mut self.message_draft);
                }
            }
            Key::NextLayout => self.keyboard.cycle_layout(),
            Key::StickerPacks => self.open_sticker_pack_from_keyboard(),
            Key::Shift => self.keyboard.toggle_shift(),
            Key::Done => self.keyboard.open = false,
        }
    }

    fn open_sticker_pack_from_keyboard(&mut self) {
        if self.screen != Screen::Chat {
            return;
        }
        let focused_message = self.focused_message_id.and_then(|id| {
            self.history_messages.iter().find(|m| m.id == id)
        });
        if let Some(message) = focused_message {
            if message.is_sticker {
                if let Some(set_id) = message.sticker_set_id {
                    self.sticker_set_viewer = Some(StickerSetViewer {
                        set_id,
                        title: String::new(),
                        stickers: Vec::new(),
                        focus: 0,
                        scroll: 0,
                    });
                    self.keyboard.open = false;
                    self.overlay_return_screen = self.screen;
                    self.screen = Screen::StickerSetViewer;
                    if let Some(worker) = self.worker.as_ref() {
                        let _ = worker.send(json!({
                            "@type": "getStickerSet",
                            "set_id": set_id,
                            "@extra": "sticker_set"
                        }));
                    }
                    return;
                }
            }
        }
        self.notice = "Open a sticker message first".to_owned();
    }

    fn insert_keyboard_text(&mut self, text: &str) {
        if self.screen == Screen::Chats {
            self.chat_search_query.push_str(text);
            let visible_count = self.navigation_chat_count();
            self.selected_chat = self.selected_chat.min(visible_count.saturating_sub(1));
        } else if self.screen == Screen::Auth {
            self.auth_input.push_str(text);
        } else {
            self.message_draft.push_str(text);
            self.composer_focused = true;
        }
    }

    fn handle_mouse_input(&mut self, input: &mut Input) -> bool {
        let mut open_chat = false;
        if input.mouse_pressed {
            let (x, y) = input.mouse_position;
            let virtual_action = self
                .debug_controller_visible
                .then(|| controller_layout::hit_test(x, y))
                .flatten();
            let in_virtual_panel = self.debug_controller_visible
                && controller_layout::contains(controller_layout::PANEL, x, y);
            if in_virtual_panel {
                if let Some(action) = virtual_action {
                    apply_controller_action(input, action);
                }
            } else {
                open_chat = self.handle_mouse_click(x, y, input);
            }
        }

        open_chat
    }

    fn handle_mouse_click(&mut self, x: f32, y: f32, input: &mut Input) -> bool {
        let has_active_chat = self
            .chats
            .iter()
            .any(|chat| chat.id == self.current_chat_id);
        let left_width = if has_active_chat { 192.0 } else { 320.0 };

        if matches!(self.screen, Screen::Chats | Screen::Chat)
            && x >= 0.0
            && x < left_width
            && (56.0..480.0).contains(&y)
        {
            self.composer_focused = false;
            const HEADER_HEIGHT: f32 = 56.0;
            const ROW_HEIGHT: f32 = 68.0;
            let visible = self.visible_chat_indices();
            let visible_rows = ((480.0 - HEADER_HEIGHT) / ROW_HEIGHT).ceil() as usize;
            let last_start = visible.len().saturating_sub(visible_rows);
            let first = self
                .selected_chat
                .saturating_sub(visible_rows / 2)
                .min(last_start);
            let row = ((y - HEADER_HEIGHT) / ROW_HEIGHT) as usize;
            let selected = first + row;
            if selected < visible.len() {
                self.selected_chat = selected;
                input.select = true;
                return true;
            }
            return false;
        }

        if self.screen == Screen::Chat {
            if let Some(button) = self.history_load_more_rect() {
                if x >= button.x
                    && x <= button.x + button.w
                    && y >= button.y
                    && y <= button.y + button.h
                {
                    self.load_older_history_sticky();
                    return false;
                }
            }
            if x >= left_width && x < 640.0 && (56.0..408.0).contains(&y) {
                self.composer_focused = false;
                let hit = self
                    .message_hitboxes
                    .iter()
                    .rev()
                    .find(|hit| {
                        let inside = x >= hit.x
                            && x <= hit.x + hit.width
                            && y >= hit.y
                            && y <= hit.y + hit.height;
                        if !inside || !hit.circle {
                            return inside;
                        }
                        let dx = x - (hit.x + hit.width / 2.0);
                        let dy = y - (hit.y + hit.height / 2.0);
                        dx * dx + dy * dy <= (hit.width / 2.0).powi(2)
                    })
                    .copied();
                if let Some(hit) = hit {
                    self.focused_message_id = Some(hit.message_id);
                    self.displayed_message_cursor_id = Some(hit.message_id);
                    if let Some(message) = self
                        .messages
                        .iter()
                        .find(|message| message.id == hit.message_id)
                        .cloned()
                    {
                        let file_id = message
                            .sticker_file_id
                            .or(message.animation_file_id)
                            .or(message.video_note_file_id)
                            .or(message.video_file_id);
                        if message.is_photo || message.is_video || message.is_video_note {
                            self.fullscreen_media_id = Some(message.id);
                            self.fullscreen_zoom = 0.5;
                            self.fullscreen_zoom_target = 1.0;
                            self.fullscreen_pan = (0.0, 0.0);
                            self.fullscreen_pan_target = (0.0, 0.0);
                            if let Some(file_id) =
                                message.video_file_id.or(message.video_note_file_id)
                            {
                                self.media_playback_overrides
                                    .insert(file_id, self.autoplay_videos);
                                self.sticker_animation_cache
                                    .set_playing(file_id, self.autoplay_videos);
                                if self.autoplay_videos
                                    && !self.audio_processes.contains_key(&file_id)
                                {
                                    self.toggle_audio_playback(file_id);
                                }
                            }
                            return false;
                        }
                        let animated_sticker = message.is_animation
                            || (message.is_sticker
                                && matches!(
                                    message.sticker_format,
                                    StickerFormat::Tgs | StickerFormat::Webm | StickerFormat::Gif
                                ));
                        if message.is_video_note || message.is_video || animated_sticker {
                            if let Some(file_id) = file_id {
                                self.toggle_media_playback(
                                    file_id,
                                    animated_sticker && self.autoplay_animated_stickers,
                                );
                            }
                        }
                    }
                    return false;
                }
            }
            if x >= left_width && x < 640.0 && (408.0..480.0).contains(&y) {
                let pane_width = 640.0 - left_width;
                let send_x = left_width + pane_width - 72.0;
                self.composer_focused = x < send_x;
                if x >= send_x && x < send_x + 58.0 && (423.0..465.0).contains(&y) {
                    input.send = true;
                }
            } else {
                self.composer_focused = false;
            }
        }
        false
    }

    fn load_older_history(&mut self) {
        self.load_older_history_impl(false);
    }

    fn load_older_history_sticky(&mut self) {
        self.load_older_history_impl(true);
    }

    fn load_older_history_impl(&mut self, stick_to_top: bool) {
        let Some((extra, oldest_id)) = self.history.begin_older(self.current_chat_id) else {
            self.history_older_from_top = false;
            return;
        };
        self.history_older_from_top =
            stick_to_top || self.history_scroll_offset >= self.history_max_scroll - 1.0;
        let sent = self.worker.as_ref().is_some_and(|worker| {
            worker
                .send(json!({
                    "@type": "getChatHistory",
                    "chat_id": self.current_chat_id,
                    "from_message_id": oldest_id,
                    "offset": 0,
                    "limit": HISTORY_PAGE_SIZE,
                    "only_local": false,
                    "@extra": extra.clone()
                }))
                .is_ok()
        });
        if !sent {
            self.history.fail_request(&extra);
            self.history_older_from_top = false;
        }
    }

    fn request_initial_history(&mut self, chat_id: i64) {
        let extra = self.history.begin_initial(chat_id);
        let sent = self.worker.as_ref().is_some_and(|worker| {
            worker
                .send(json!({
                    "@type": "getChatHistory",
                    "chat_id": chat_id,
                    "from_message_id": 0,
                    "offset": 0,
                    "limit": HISTORY_PAGE_SIZE,
                    "only_local": false,
                    "@extra": extra.clone()
                }))
                .is_ok()
        });
        if !sent {
            self.history.fail_request(&extra);
            self.notice = "Не удалось загрузить историю".to_owned();
        }
    }

    fn request_chat_attachments(&mut self) {
        if self.current_chat_id == 0 {
            return;
        }
        let filter = self.attachment_filter.filter();
        self.attachment_messages.clear();
        let sent = self.worker.as_ref().is_some_and(|worker| {
            worker
                .send(json!({
                    "@type":"searchChatMessages",
                    "chat_id":self.current_chat_id,
                    "query":"",
                    "from_message_id":0,
                    "offset":0,
                    "limit":50,
                    "filter":{"@type":filter},
                    "@extra":"attachments"
                }))
                .is_ok()
        });
        if !sent {
            self.notice = "Cannot load attachments".to_owned();
        }
    }

    fn profile_media_filter(category: &str) -> Option<&'static str> {
        match category {
            "photos" => Some("searchMessagesFilterPhoto"),
            "videos" => Some("searchMessagesFilterVideo"),
            "files" => Some("searchMessagesFilterDocument"),
            "links" => Some("searchMessagesFilterUrl"),
            "music" => Some("searchMessagesFilterAudio"),
            "voice" => Some("searchMessagesFilterVoiceAndVideoNote"),
            _ => None,
        }
    }

    fn request_profile_media(&mut self) {
        let Some(chat_id) = self.profile_chat_id else {
            return;
        };
        let Some(filter) = Self::profile_media_filter(self.profile_category.as_str()) else {
            return;
        };
        self.profile_media_messages.clear();
        self.profile_media_scroll = 0;
        let extra = format!("profile_media:{chat_id}:{}", self.profile_category);
        let sent = self.worker.as_ref().is_some_and(|worker| {
            worker
                .send(json!({
                    "@type":"searchChatMessages",
                    "chat_id":chat_id,
                    "query":"",
                    "from_message_id":0,
                    "offset":0,
                    "limit":50,
                    "filter":{"@type":filter},
                    "@extra":extra
                }))
                .is_ok()
        });
        if !sent {
            self.notice = "Cannot load profile media".to_owned();
        }
    }

    fn profile_media_response_matches(&self, extra: &str) -> bool {
        let Some(rest) = extra.strip_prefix("profile_media:") else {
            return extra == "profile_media";
        };
        match rest.split_once(':') {
            Some((chat_id, category)) => {
                chat_id.parse::<i64>().ok() == self.profile_chat_id
                    && category == self.profile_category.as_str()
            }
            None => rest.parse::<i64>().ok() == self.profile_chat_id,
        }
    }

    fn handle_profile_media_response(&mut self, extra: &str, items: &[Value]) {
        if !self.profile_media_response_matches(extra) {
            return;
        }
        self.profile_media_messages = items.iter().filter_map(message_from_tdlib).collect();
        self.profile_media_scroll = 0;
        for item in items {
            self.register_photo_message(item);
            self.register_media_message(item);
        }
    }

    fn move_message_focus(&mut self, delta: isize) {
        if self.history_messages.is_empty() {
            return;
        }
        let current_index = self
            .focused_message_id
            .and_then(|id| {
                self.history_messages
                    .iter()
                    .position(|message| message.id == id)
            })
            .unwrap_or(self.history_messages.len().saturating_sub(1));
        let next_index = if delta < 0 {
            current_index.saturating_sub(delta.unsigned_abs())
        } else {
            current_index
                .saturating_add(delta as usize)
                .min(self.history_messages.len() - 1)
        };
        if next_index == current_index {
            if delta < 0 && current_index == 0 {
                self.load_older_history();
            }
            return;
        }
        self.focused_message_id = Some(self.history_messages[next_index].id);
        self.message_cursor_target_id = self.focused_message_id;
        self.ensure_focused_message_visible();
    }

    fn media_navigation_ids(&self) -> Vec<i64> {
        self.history_messages
            .iter()
            .filter(|message| {
                message.is_photo
                    || message.is_video
                    || message.is_video_note
                    || message.is_sticker
                    || message.is_animation
            })
            .map(|message| message.id)
            .collect()
    }

    fn switch_fullscreen_media(&mut self, delta: isize) {
        let media_ids = self.media_navigation_ids();
        let Some(current) = self.fullscreen_media_id else {
            return;
        };
        let Some(index) = media_ids.iter().position(|id| *id == current) else {
            return;
        };
        let next_index = if delta < 0 {
            index.saturating_sub(delta.unsigned_abs())
        } else {
            index
                .saturating_add(delta as usize)
                .min(media_ids.len().saturating_sub(1))
        };
        if next_index == index {
            return;
        }
        self.stop_fullscreen_playback();
        self.fullscreen_media_id = media_ids.get(next_index).copied();
        self.fullscreen_zoom = 0.5;
        self.fullscreen_zoom_target = 1.0;
        self.fullscreen_pan = (0.0, 0.0);
        self.fullscreen_pan_target = (0.0, 0.0);
    }

    fn activate_focused_message(&mut self) {
        let Some(message) = self
            .focused_message_id
            .and_then(|id| {
                self.history_messages
                    .iter()
                    .find(|message| message.id == id)
            })
            .cloned()
        else {
            return;
        };
        if message.is_photo {
            self.fullscreen_media_id = Some(message.id);
            self.fullscreen_zoom = 1.0;
            self.fullscreen_zoom_target = 1.0;
            self.fullscreen_pan = (0.0, 0.0);
            self.fullscreen_pan_target = (0.0, 0.0);
            self.fullscreen_mode = FullscreenMode::Zoom;
            return;
        }
        if message.is_video || message.is_video_note {
            self.fullscreen_media_id = Some(message.id);
            self.fullscreen_zoom = 0.5;
            self.fullscreen_zoom_target = 1.0;
            self.fullscreen_pan = (0.0, 0.0);
            self.fullscreen_pan_target = (0.0, 0.0);
            self.fullscreen_mode = FullscreenMode::Zoom;
            if let Some(file_id) = message.video_file_id.or(message.video_note_file_id) {
                self.media_playback_overrides
                    .insert(file_id, self.autoplay_videos);
                self.sticker_animation_cache
                    .set_playing(file_id, self.autoplay_videos);
                if self.autoplay_videos && !self.audio_processes.contains_key(&file_id) {
                    self.toggle_audio_playback(file_id);
                }
            }
            return;
        }
        if let Some(file_id) = message.voice_file_id.or(message.audio_file_id) {
            self.toggle_audio_playback(file_id);
            return;
        }
        let file_id = message
            .sticker_file_id
            .or(message.video_note_file_id)
            .or(message.video_file_id)
            .or(message.animation_file_id);
        let Some(file_id) = file_id else {
            return;
        };
        let animated_sticker = message.is_sticker
            && matches!(
                message.sticker_format,
                StickerFormat::Tgs | StickerFormat::Webm | StickerFormat::Gif
            );
        if !(message.is_video_note || message.is_video || animated_sticker || message.is_animation)
        {
            return;
        }
        self.toggle_media_playback(file_id, animated_sticker && self.autoplay_animated_stickers);
    }

    fn open_message_context_menu(&mut self) {
        let Some(message) = self.focused_message_id.and_then(|id| {
            self.history_messages
                .iter()
                .find(|message| message.id == id)
        }) else {
            return;
        };
        let playable = message.is_voice
            || message.is_audio
            || message.is_animation
            || message.is_video
            || message.is_video_note
            || (message.is_sticker
                && matches!(
                    message.sticker_format,
                    StickerFormat::Tgs | StickerFormat::Webm | StickerFormat::Gif
                ));
        let mut menu = context_menu::for_message(
            message.is_outgoing,
            !message.text.is_empty() && !message.is_photo && !message.is_animation,
            message.is_photo
                || message.is_video
                || message.is_video_note
                || message.is_animation
                || message.is_sticker,
            message.is_sticker,
            playable,
            message.is_pinned,
        );
        menu.chat_id = Some(self.current_chat_id);
        menu.message_id = Some(message.id);
        self.context_menu = Some(menu);
    }

    fn open_chat_context_menu(&mut self) {
        let Some(chat) = self
            .visible_chat_indices()
            .get(self.selected_chat)
            .and_then(|index| self.chats.get(*index))
            .cloned()
        else {
            return;
        };
        let mut menu = context_menu::for_chat(chat.is_muted, chat.is_archived, chat.can_leave);
        menu.chat_id = Some(chat.id);
        self.context_menu = Some(menu);
    }

    fn stop_focused_playback(&mut self) -> bool {
        let Some(message) = self.focused_message_id.and_then(|id| {
            self.history_messages
                .iter()
                .find(|message| message.id == id)
        }) else {
            return false;
        };
        if let Some(file_id) = message.voice_file_id.or(message.audio_file_id) {
            if let Some(mut child) = self.audio_processes.remove(&file_id) {
                let _ = child.kill();
                let _ = child.wait();
                self.media_playback_overrides.insert(file_id, false);
                return true;
            }
            return false;
        }
        let file_id = message
            .animation_file_id
            .or(message.sticker_file_id)
            .or(message.video_file_id)
            .or(message.video_note_file_id);
        let Some(file_id) = file_id else {
            return false;
        };
        let playing = self
            .media_playback_overrides
            .get(&file_id)
            .copied()
            .unwrap_or(message.is_sticker && self.autoplay_animated_stickers);
        let animated = message.is_animation
            || message.is_video
            || message.is_video_note
            || (message.is_sticker && message.sticker_format != StickerFormat::Webp);
        if playing && animated {
            self.media_playback_overrides.insert(file_id, false);
            self.sticker_animation_cache.set_playing(file_id, false);
            return true;
        }
        false
    }

    fn settings_vpn_index(&self) -> usize {
        let mut idx = 0;
        let items: Vec<&str> = vec![
            "Exit application", "Open profile", "Theme", "Chat wallpaper",
            "Minimize to muOS menu", "Performance", "Autoplay videos",
            "Autoplay stickers", "Autoplay animated", "Autoplay images",
            "Autoplay circles", "Autoload media", "VSync", "Mouse cursor",
            "ABXY layout", "VPN / Proxy",
        ];
        for (i, item) in items.iter().enumerate() {
            if *item == "VPN / Proxy" {
                idx = i;
                break;
            }
        }
        idx
    }

    fn stop_fullscreen_playback(&mut self) {
        let Some(message) = self
            .fullscreen_media_id
            .and_then(|id| {
                self.history_messages
                    .iter()
                    .find(|message| message.id == id)
            })
            .cloned()
        else {
            return;
        };
        let Some(file_id) = message.video_file_id.or(message.video_note_file_id) else {
            return;
        };
        if let Some(mut child) = self.audio_processes.remove(&file_id) {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.pending_audio_files.remove(&file_id);
        self.media_playback_overrides.insert(file_id, false);
        self.sticker_animation_cache.set_playing(file_id, false);
        self.video_position = 0.0;
        self.audio_position = 0.0;
    }

    fn activate_context_menu(&mut self) {
        let Some(menu) = self.context_menu.take() else {
            return;
        };
        let Some(item) = menu.items.get(menu.selected).cloned() else {
            return;
        };
        let Some(worker) = self.worker.as_ref() else {
            self.notice = "Telegram is unavailable".to_owned();
            return;
        };
        let chat_id = menu.chat_id.unwrap_or(self.current_chat_id);
        let message = menu
            .message_id
            .and_then(|id| {
                self.history_messages
                    .iter()
                    .find(|message| message.id == id)
            })
            .cloned();
        match item.action.as_str() {
            "open_profile" => {
                self.overlay_return_screen = self.screen;
                self.open_profile_chat(Some(chat_id));
            }
            "open_attachments" => {
                self.current_chat_id = chat_id;
                self.overlay_return_screen = self.screen;
                self.attachment_messages.clear();
                self.attachment_filter = ChatAttachmentView::PhotosAndVideo;
                self.attachment_selected = 0;
                self.screen = Screen::Attachments;
                self.request_chat_attachments();
            }
            "send_file" => {
                self.current_chat_id = chat_id;
                self.screen = Screen::Chat;
                self.file_send_pending = true;
                self.message_draft.clear();
                self.composer_focused = true;
                self.notice = "Enter a local file path, then press A".to_owned();
            }
            "mute_chat" | "unmute_chat" | "archive_chat" | "unarchive_chat" | "leave_chat" => {
                if let Some(request) = chat_action(&item.action, chat_id) {
                    let _ = worker.send(request);
                }
            }
            "reply" => {
                if let Some(message) = message {
                    self.reply_to_message_id = Some(message.id);
                    self.composer_focused = true;
                }
            }
            "copy" => {
                if let Some(message) = message {
                    self.copy_buffer.clone_from(&message.text);
                    self.notice = "Copied message".to_owned();
                }
            }
            "mark_read" => {
                if let Some(message_id) = menu.message_id {
                    let _ = worker.send(json!({"@type":"viewMessages","chat_id":chat_id,"message_ids":[message_id]}));
                    self.notice = "Marked as read".to_owned();
                }
            }
            "forward" => {
                if let Some(message) = message {
                    self.forwarding_message_id = Some(message.id);
                    self.forwarding_chat_id = Some(chat_id);
                    self.current_chat_id = 0;
                    self.screen = Screen::Chats;
                }
            }
            "edit" => {
                if let Some(message) = message {
                    self.edit_message_id = Some(message.id);
                    self.message_draft.clone_from(&message.text);
                    self.composer_focused = true;
                }
            }
            "delete" | "delete_all" => {
                if let Some(message_id) = menu.message_id {
                    let _ = worker.send(json!({"@type":"deleteMessages","chat_id":chat_id,"message_ids":[message_id],"revoke":item.action == "delete_all"}));
                }
            }
            "pin" => {
                if let Some(message_id) = menu.message_id {
                    let _ = worker.send(json!({"@type":"pinChatMessage","chat_id":chat_id,"message_id":message_id,"disable_notification":false,"only_for_self":false}));
                }
            }
            "unpin" => {
                if let Some(message_id) = menu.message_id {
                    let _ = worker.send(json!({"@type":"unpinChatMessage","chat_id":chat_id,"message_id":message_id}));
                }
            }
            "view_fullscreen" => {
                if let Some(message_id) = menu.message_id {
                    self.fullscreen_media_id = Some(message_id);
                    self.fullscreen_zoom = 0.5;
                    self.fullscreen_zoom_target = 1.0;
                    self.fullscreen_pan = (0.0, 0.0);
                    self.fullscreen_pan_target = (0.0, 0.0);
                }
            }
            "toggle_playback" => {
                if let Some(message) = message {
                    if let Some(file_id) = message.voice_file_id.or(message.audio_file_id) {
                        self.toggle_audio_playback(file_id);
                    } else if let Some(file_id) = message
                        .animation_file_id
                        .or(message.sticker_file_id)
                        .or(message.video_file_id)
                        .or(message.video_note_file_id)
                    {
                        self.toggle_media_playback(file_id, true);
                    }
                }
            }
            "react" => {
                let mut reactions = context_menu::reactions();
                reactions
                    .iter_mut()
                    .for_each(|item| item.action = item.action.replace("react:", "send_reaction:"));
                self.context_menu = Some(ContextMenu {
                    chat_id: Some(chat_id),
                    message_id: menu.message_id,
                    items: reactions,
                    selected: 0,
                });
            }
            action if action.starts_with("send_reaction:") => {
                if let Some(message_id) = menu.message_id {
                    let emoji = action.trim_start_matches("send_reaction:");
                    let _ = worker.send(json!({"@type":"setMessageReactions","chat_id":chat_id,"message_id":message_id,"reaction":[{"@type":"reactionTypeEmoji","emoji":emoji}],"is_big":false}));
                }
            }
            "sticker_pack" => {
                if let Some(message) = message {
                    if let Some(set_id) = message.sticker_set_id {
                        self.sticker_set_viewer = Some(StickerSetViewer {
                            set_id,
                            title: String::new(),
                            stickers: Vec::new(),
                            focus: 0,
                            scroll: 0,
                        });
                        self.overlay_return_screen = self.screen;
                        self.screen = Screen::StickerSetViewer;
                        if let Some(worker) = self.worker.as_ref() {
                            let _ = worker.send(json!({
                                "@type": "getStickerSet",
                                "set_id": set_id,
                                "@extra": "sticker_set"
                            }));
                        }
                    } else {
                        self.notice = "Sticker pack unavailable".to_owned();
                    }
                }
            }
            _ => self.notice = format!("{} is not available here", item.label),
        }
    }

    fn forward_message_to_selected_chat(&mut self) {
        let Some(destination) = self
            .visible_chat_indices()
            .get(self.selected_chat)
            .and_then(|index| self.chats.get(*index))
            .map(|chat| chat.id)
        else {
            return;
        };
        if let (Some(from_chat_id), Some(message_id), Some(worker)) = (
            self.forwarding_chat_id,
            self.forwarding_message_id,
            self.worker.as_ref(),
        ) {
            let _ = worker.send(json!({"@type":"forwardMessages","chat_id":destination,"from_chat_id":from_chat_id,"message_ids":[message_id],"send_copy":false,"remove_caption":false}));
        }
        self.forwarding_chat_id = None;
        self.forwarding_message_id = None;
    }

    fn send_sticker_from_viewer(&mut self, file_id: i64, emoji: &str) {
        let Some(worker) = self.worker.as_ref() else {
            self.notice = "Telegram is unavailable".to_owned();
            return;
        };
        let chat_id = self.current_chat_id;
        if chat_id == 0 {
            self.notice = "Open a chat first".to_owned();
            return;
        }
        let _ = worker.send(json!({
            "@type": "sendMessage",
            "chat_id": chat_id,
            "input_message_content": {
                "@type": "inputMessageSticker",
                "sticker_file_id": file_id,
                "emoji": emoji
            }
        }));
        self.notice = "Sending sticker...".to_owned();
    }

    fn toggle_media_playback(&mut self, file_id: i64, _default_playing: bool) {
        let playing = match self.media_playback_overrides.get(&file_id) {
            Some(current) => !*current,
            None => true,
        };
        self.media_playback_overrides.insert(file_id, playing);
        self.sticker_animation_cache.set_playing(file_id, playing);
    }

    fn toggle_audio_playback(&mut self, file_id: i64) {
        if let Some(mut child) = self.audio_processes.remove(&file_id) {
            let _ = child.kill();
            let _ = child.wait();
            self.media_playback_overrides.insert(file_id, false);
            self.pending_audio_files.remove(&file_id);
            return;
        }
        let Some(path) = self.media_paths.get(&file_id).cloned() else {
            self.pending_audio_files.insert(file_id);
            self.media_playback_overrides.insert(file_id, true);
            self.notice = "Audio is downloading".to_owned();
            return;
        };
        match Command::new("ffplay")
            .args(["-nodisp", "-autoexit", "-loglevel", "error", "-i"])
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => {
                self.audio_processes.insert(file_id, child);
                self.media_playback_overrides.insert(file_id, true);
                self.pending_audio_files.remove(&file_id);
                self.notice.clear();
            }
            Err(error) => self.notice = format!("Audio playback failed: {error}"),
        }
    }

    fn start_pending_audio_files(&mut self) {
        let ready = self
            .pending_audio_files
            .iter()
            .copied()
            .filter(|file_id| self.media_paths.contains_key(file_id))
            .collect::<Vec<_>>();
        for file_id in ready {
            self.toggle_audio_playback(file_id);
        }
        self.audio_processes
            .retain(|_, child| child.try_wait().ok().flatten().is_none());
    }

    fn sync_history_window(&mut self) {
        self.messages.clone_from(&self.history_messages);
    }

    fn apply_history_stick_to_top(&mut self, max_scroll: f32) {
        if !self.history_stick_to_top {
            return;
        }
        let anchored_oldest = self
            .history_new_page_oldest_id
            .filter(|id| self.history_messages.iter().any(|message| message.id == *id));
        self.history_stick_to_top = false;
        self.history_new_page_oldest_id = None;
        let Some(oldest) = anchored_oldest else {
            return;
        };
        self.history_scroll_offset = max_scroll;
        self.history_scroll_target = max_scroll;
        self.focused_message_id = Some(oldest);
        self.displayed_message_cursor_id = Some(oldest);
        self.message_cursor_target_id = None;
    }

    pub(crate) fn history_load_more_rect(&self) -> Option<Rect> {
        if self.screen != Screen::Chat
            || self.current_chat_id == 0
            || self.history_messages.is_empty()
        {
            return None;
        }
        if !self.history.has_more && !self.history.loading && !self.history.error {
            return None;
        }
        let at_top = self.history_scroll_offset >= self.history_max_scroll - 12.0;
        let pane_x = 192.0;
        let pane_width = 640.0 - pane_x;
        let button_w = 146.0;
        let button_h = 28.0;
        let x = pane_x + (pane_width - button_w) / 2.0;
        let y = if at_top { 126.0 } else { 408.0 - 14.0 - button_h };
        Some(Rect::new(x, y, button_w, button_h))
    }

    fn scroll_history_older(&mut self) {
        self.scroll_history_by(48.0);
    }

    fn scroll_history_by(&mut self, delta: f32) {
        let previous = self.history_scroll_target;
        self.history_scroll_target = (previous + delta).clamp(0.0, self.history_max_scroll);
        if delta > 0.0 && (previous - self.history_scroll_target).abs() < 0.5 {
            self.load_older_history();
        }
    }

    fn scroll_history_newer(&mut self) {
        self.scroll_history_by(-48.0);
    }

    fn animate_history_scroll(&mut self, dt: f32) {
        let factor = 1.0 - (-12.0 * dt).exp();
        self.history_scroll_offset +=
            (self.history_scroll_target - self.history_scroll_offset) * factor;
        if (self.history_scroll_target - self.history_scroll_offset).abs() < 0.5 {
            self.history_scroll_offset = self.history_scroll_target;
            self.displayed_message_cursor_id =
                self.message_cursor_target_id.or(self.focused_message_id);
            self.message_cursor_target_id = None;
        }
    }

    fn ensure_focused_message_visible(&mut self) {
        let Some(id) = self.focused_message_id else {
            return;
        };
        let Some(position) = self.message_positions.get(&id).copied() else {
            return;
        };
        const MESSAGE_TOP: f32 = 120.0;
        const MESSAGE_BOTTOM: f32 = 408.0;
        if position.top < MESSAGE_TOP {
            self.history_scroll_target += MESSAGE_TOP - position.top;
        } else if position.top + position.height > MESSAGE_BOTTOM {
            self.history_scroll_target -= position.top + position.height - MESSAGE_BOTTOM;
        }
        self.history_scroll_target = self
            .history_scroll_target
            .clamp(0.0, self.history_max_scroll);
    }

    pub fn logout(&mut self) {
        debug::log("ACTION logout requested");
        self.worker_status = "Signing out".to_owned();
        self.auth_hint = "Logout in progress".to_owned();
        self.screen = Screen::Auth;
        self.chats.clear();
        self.messages.clear();
        self.history_messages.clear();
        self.focused_message_id = None;
        self.displayed_message_cursor_id = None;
        self.message_cursor_target_id = None;
        self.selected_message_ids.clear();
        self.history_scroll_offset = 0.0;
        self.history_scroll_target = 0.0;
        self.history_max_scroll = 0.0;
        self.message_positions.clear();
        self.displayed_message_cursor_id = None;
        self.message_cursor_target_id = None;
        self.selected_message_ids.clear();
        self.history_scroll_offset = 0.0;
        self.history_scroll_target = 0.0;
        self.history_max_scroll = 0.0;
        self.message_positions.clear();
        self.message_hitboxes.clear();
        self.photo_cache.clear();
        self.sticker_animation_cache.clear();
        self.photo_paths.clear();
        self.media_paths.clear();
        self.media_thumbnail_paths.clear();
        self.avatar_paths.clear();
        self.photo_file_ids.clear();
        self.photo_downloads_requested.clear();
        self.media_file_ids.clear();
        self.media_thumbnail_file_ids.clear();
        self.media_downloads_requested.clear();
        self.media_playback_overrides.clear();
        self.avatar_file_ids.clear();
        self.avatar_downloads_requested.clear();
        self.requested_user_ids.clear();
        self.resolved_user_ids.clear();
        self.user_avatar_file_ids.clear();
        self.current_chat_id = 0;
        self.history.invalidate();
        self.qr_link.clear();
        self.qr_width = 0;
        self.qr_colors.clear();
        self.qr_requested = false;
        if let Some(worker) = self.worker.as_ref() {
            let _ = worker.send(json!({
                "@type": "logOut",
                "@extra": "log_out"
            }));
        }
    }

    fn open_profile(&mut self) {
        let chat_id = if self.current_chat_id != 0 {
            Some(self.current_chat_id)
        } else {
            self.visible_chat_indices()
                .get(self.selected_chat)
                .and_then(|index| self.chats.get(*index))
                .map(|chat| chat.id)
                .or_else(|| self.chats.first().map(|chat| chat.id))
        };
        self.open_profile_chat(chat_id);
    }

    fn open_profile_chat(&mut self, chat_id: Option<i64>) {
        self.profile_chat_id = chat_id;
        self.profile_media_scroll = 0;
        self.profile_media_messages.clear();
        self.screen = Screen::Profile;
        self.request_profile_media();
    }

    fn minimize_app(&mut self) {
        self.notice = "Minimized".to_owned();
    }

    fn refresh_messages(&mut self) {
        self.notice = "Refreshing messages...".to_owned();
        let current_chat_id = self.current_chat_id;
        if current_chat_id != 0 {
            self.messages.clear();
            self.history_messages.clear();
            self.focused_message_id = None;
            self.displayed_message_cursor_id = None;
            self.history = HistoryPagination::default();
        }
        let Some(worker) = self.worker.as_ref() else {
            return;
        };
        let _ = worker.send(json!({
            "@type": "getChats",
            "chat_list": {"@type": "chatListMain"},
            "limit": 50,
            "@extra": "refresh_chats"
        }));
        if current_chat_id != 0 {
            self.request_initial_history(current_chat_id);
            let Some(worker) = self.worker.as_ref() else {
                return;
            };
            let _ = worker.send(json!({
                "@type": "getChat",
                "chat_id": current_chat_id,
                "@extra": "refresh_chat_position"
            }));
        }
    }

    fn add_account(&mut self) {
        let key = format!("account_{}", self.accounts.len() + 1);
        self.accounts.push(AccountSummary {
            key: key.clone(),
            title: "New account".to_owned(),
            authorized: false,
            active: false,
        });
        self.active_account_key = Some(key);
        self.notice = "Add account: log in to the new account".to_owned();
        self.screen = Screen::Auth;
    }

    fn update_from_github(&mut self) {
        self.notice = "Update downloaded; restarting...".to_owned();
        self.restart_requested = true;
    }

    fn delete_account(&mut self) {
        if let Some(key) = self.active_account_key.clone() {
            self.accounts.retain(|account| account.key != key);
        }
        self.active_account_key = None;
        self.logout();
        self.notice = "Account deleted".to_owned();
    }

    fn poll_worker(&mut self) {
        let Some(worker) = self.worker.as_ref() else {
            return;
        };
        for event in worker.poll() {
            match event {
                TdEvent::Ready => {
                    self.worker_status = "TDLib ready".to_owned();
                }
                TdEvent::Error(error) => {
                    self.worker_status = "TDLib error".to_owned();
                    self.auth_hint = error;
                }
                TdEvent::Response(value) => {
                    if let Some((kind, payload)) = response_kind_and_payload(&value) {
                        match kind {
                            "ok" => {
                                if value["@extra"].as_str() == Some("open_chat") {
                                    if let Some(chat_id) = self.pending_open_chat_id.take() {
                                        if chat_id == self.current_chat_id {
                                            self.request_initial_history(chat_id);
                                        }
                                    }
                                }
                            }
                            "stickerSet" => {
                                if value["@extra"].as_str() == Some("sticker_set") {
                                    if let Some(viewer) = self.sticker_set_viewer.as_mut() {
                                        viewer.title = value["title"].as_str().unwrap_or_default().to_owned();
                                        viewer.stickers.clear();
                                        if let Some(stickers) = value["stickers"].as_array() {
                                            for sticker in stickers {
                                                let file_id = sticker["sticker"]["id"].as_i64().unwrap_or(0);
                                                let emoji = sticker["emoji"].as_str().unwrap_or_default().to_owned();
                                                if file_id != 0 {
                                                    viewer.stickers.push(StickerSetItem { file_id, emoji });
                                                }
                                            }
                                        }
                                        viewer.focus = viewer.focus.min(viewer.stickers.len().saturating_sub(1));
                                    }
                                }
                            }
                            "authorizationStateWaitTdlibParameters" => {
                                self.screen = Screen::Auth;
                                self.auth_hint = "TDLib is initialized".to_owned();
                            }
                            "authorizationStateWaitEncryptionKey" => {
                                self.screen = Screen::Auth;
                                self.auth_hint = "Checking existing TDLib database".to_owned();
                                if let Some(worker) = self.worker.as_ref() {
                                    let _ = worker.send(json!({
                                        "@type": "checkDatabaseEncryptionKey",
                                        "encryption_key": self.database_key.clone()
                                    }));
                                }
                            }
                            "authorizationStateWaitPhoneNumber" => {
                                self.screen = Screen::Auth;
                                self.auth_prompt = AuthPrompt::Phone;
                                self.auth_input.clear();
                                self.qr_link.clear();
                                self.qr_width = 0;
                                self.qr_colors.clear();
                                self.auth_hint = "Enter phone number".to_owned();
                            }
                            "authorizationStateWaitOtherDeviceConfirmation" => {
                                self.screen = Screen::Auth;
                                self.auth_prompt = AuthPrompt::Qr;
                                self.auth_input.clear();
                                self.auth_hint =
                                    "Scan QR with Telegram on another device".to_owned();
                                if let Some(link) = payload["link"].as_str() {
                                    if link != self.qr_link {
                                        self.qr_link = link.to_owned();
                                        match QrCode::with_error_correction_level(
                                            link.as_bytes(),
                                            EcLevel::L,
                                        ) {
                                            Ok(code) => {
                                                self.qr_width = code.width();
                                                self.qr_colors = code
                                                    .into_colors()
                                                    .into_iter()
                                                    .map(|color| color == qrcode::Color::Dark)
                                                    .collect();
                                            }
                                            Err(error) => {
                                                self.auth_hint =
                                                    format!("Cannot generate QR: {error}");
                                                self.qr_width = 0;
                                                self.qr_colors.clear();
                                            }
                                        }
                                    }
                                }
                            }
                            "authorizationStateWaitCode" => {
                                self.screen = Screen::Auth;
                                self.auth_prompt = AuthPrompt::Code;
                                self.auth_input.clear();
                                self.auth_hint = "Enter login code".to_owned();
                            }
                            "authorizationStateWaitPassword" => {
                                self.screen = Screen::Auth;
                                self.auth_prompt = AuthPrompt::Password;
                                self.auth_input.clear();
                                self.auth_hint = "Enter 2FA password".to_owned();
                            }
                            "authorizationStateLoggingOut" => {
                                self.screen = Screen::Auth;
                                self.worker_status = "Signing out".to_owned();
                                self.auth_hint = "Telegram session is closing".to_owned();
                            }
                            "authorizationStateClosed" => {
                                self.screen = Screen::Auth;
                                self.worker_status = "Signed out".to_owned();
                                self.auth_hint =
                                    "Authorization session closed; restart to link again"
                                        .to_owned();
                            }
                            "authorizationStateReady" => {
                                self.auth_prompt = AuthPrompt::None;
                                self.auth_input.clear();
                                self.screen = Screen::Chats;
                                self.auth_hint = "Authorized".to_owned();
                                self.chats_loading = true;
                                if let Some(worker) = self.worker.as_ref() {
                                    let _ = worker.send(json!({
                                        "@type": "getChats",
                                        "chat_list": {"@type": "chatListMain"},
                                        "limit": 50,
                                        "@extra": "load_chats"
                                    }));
                                }
                            }
                            "chats" => {
                                if let Some(ids) = value["chat_ids"].as_array() {
                                    for id in ids {
                                        if let Some(chat_id) = id.as_i64() {
                                            if let Some(worker) = self.worker.as_ref() {
                                                let _ = worker.send(json!({
                                                    "@type": "getChat",
                                                    "chat_id": chat_id,
                                                    "@extra": "load_chat"
                                                }));
                                            }
                                        }
                                    }
                                }
                            }
                            "chat" => {
                                let extra = value["@extra"].as_str().unwrap_or_default();
                                if extra.starts_with("forward_source:") {
                                    self.update_forward_source_title(&value);
                                } else {
                                    self.upsert_chat(
                                        &value,
                                        extra == "load_chat" || extra == "refresh_chat_position",
                                    );
                                    if extra == "load_chat" {
                                        self.chats_loading = false;
                                    }
                                }
                            }
                            "user" => self.handle_user_avatar(payload),
                            "updateUser" => self.handle_user_avatar(&payload["user"]),
                            "updateChatPhoto" => self.update_chat_photo(payload),
                            "updateFile" | "file" => {
                                let file = if kind == "updateFile" {
                                    &payload["file"]
                                } else {
                                    payload
                                };
                                if let Some(file_id) = file["id"].as_i64() {
                                    record_completed_image_file(
                                        file_id,
                                        file,
                                        &self.photo_file_ids,
                                        &mut self.photo_paths,
                                        &mut self.photo_downloads_requested,
                                    );
                                    record_completed_image_file(
                                        file_id,
                                        file,
                                        &self.media_file_ids,
                                        &mut self.media_paths,
                                        &mut self.media_downloads_requested,
                                    );
                                    record_completed_image_file(
                                        file_id,
                                        file,
                                        &self.media_thumbnail_file_ids,
                                        &mut self.media_thumbnail_paths,
                                        &mut self.media_downloads_requested,
                                    );
                                    record_completed_image_file(
                                        file_id,
                                        file,
                                        &self.avatar_file_ids,
                                        &mut self.avatar_paths,
                                        &mut self.avatar_downloads_requested,
                                    );
                                }
                            }
                            "updateMessageReactions" => {
                                if let Some(message_id) = value["message_id"].as_i64() {
                                    if let Some(reactions) = value["reactions"].as_array() {
                                        for reaction in reactions {
                                            if let Some(reaction_type) = reaction["type"].as_object() {
                                                if let Some(emoji) = reaction_type["emoji"].as_str() {
                                                    if let Some(msg) = self
                                                        .history_messages
                                                        .iter_mut()
                                                        .chain(self.messages.iter_mut())
                                                        .find(|m| m.id == message_id)
                                                    {
                                                        msg.reaction_emoji = emoji.to_owned();
                                                    }
                                                    break;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            "updateNewChat" => {
                                self.upsert_chat(&value["chat"], false);
                            }
                            "messages" => {
                                if let (Some(extra), Some(items)) =
                                    (value["@extra"].as_str(), value["messages"].as_array())
                                {
                                    if extra == "profile_media" || extra.starts_with("profile_media:") {
                                        self.handle_profile_media_response(extra, items);
                                        continue;
                                    }
                                    if extra == "attachments" {
                                        self.attachment_messages =
                                            items.iter().filter_map(message_from_tdlib).collect();
                                        self.attachment_selected = self
                                            .attachment_selected
                                            .min(self.attachment_messages.len().saturating_sub(1));
                                        for item in items {
                                            self.register_photo_message(item);
                                            self.register_media_message(item);
                                        }
                                        continue;
                                    }
                                    if extra == self.history.pending_extra.as_deref().unwrap_or("")
                                    {
                                        let page_oldest = items
                                            .iter()
                                            .filter_map(|item| item["id"].as_i64())
                                            .min();
                                        let incoming = items
                                            .iter()
                                            .filter_map(message_from_tdlib)
                                            .collect::<Vec<_>>();
                                        debug::log(format!(
                                            "history page received={} rendered={}",
                                            items.len(),
                                            incoming.len()
                                        ));
                                        for item in items {
                                            self.register_photo_message(item);
                                            self.register_media_message(item);
                                            self.request_forward_source(item);
                                        }
                                        if self.history_older_from_top {
                                            if let Some(oldest) = page_oldest {
                                                self.history_stick_to_top = true;
                                                self.history_new_page_oldest_id = Some(oldest);
                                            }
                                            self.history_older_from_top = false;
                                        }
                                        let (messages, _) =
                                            merge_messages(&self.history_messages, incoming);
                                        self.history_messages = messages;
                                        if self.focused_message_id.is_none() {
                                            self.focused_message_id = self
                                                .history_messages
                                                .last()
                                                .map(|message| message.id);
                                            self.displayed_message_cursor_id =
                                                self.focused_message_id;
                                        }
                                        self.sync_history_window();
                                        self.history.finish_page(extra, items.len(), page_oldest);
                                    }
                                }
                            }
                            "updateNewMessage" => {
                                let message = &value["message"];
                                if let Some(chat_id) = message["chat_id"].as_i64() {
                                    self.update_chat_last_message(chat_id, message);
                                }
                                if message["chat_id"].as_i64() == Some(self.current_chat_id) {
                                    self.register_photo_message(message);
                                    self.register_media_message(message);
                                    self.request_forward_source(message);
                                    if let Some(message) = message_from_tdlib(message) {
                                        let was_at_latest = self.history_scroll_target <= 1.0;
                                        self.history_messages =
                                            merge_messages(&self.history_messages, [message]).0;
                                        if was_at_latest {
                                            self.focused_message_id = self
                                                .history_messages
                                                .last()
                                                .map(|message| message.id);
                                            self.displayed_message_cursor_id =
                                                self.focused_message_id;
                                        }
                                        self.sync_history_window();
                                    }
                                }
                            }
                            "updateChatTitle" => {
                                if let (Some(id), Some(title)) =
                                    (value["chat_id"].as_i64(), value["title"].as_str())
                                {
                                    if let Some(chat) =
                                        self.chats.iter_mut().find(|chat| chat.id == id)
                                    {
                                        chat.title = title.to_owned();
                                    }
                                }
                            }
                            "updateChatPosition" => {
                                let chat_id = payload["chat_id"].as_i64();
                                let position = &payload["position"];
                                if position["list"]["@type"].as_str() == Some("chatListMain") {
                                    if position["order"].as_i64().unwrap_or_default() > 0 {
                                        if let (Some(chat_id), Some(worker)) =
                                            (chat_id, self.worker.as_ref())
                                        {
                                            let _ = worker.send(json!({
                                                "@type": "getChat",
                                                "chat_id": chat_id,
                                                "@extra": "refresh_chat_position"
                                            }));
                                        }
                                    } else if let Some(chat_id) = chat_id {
                                        self.chats.retain(|chat| chat.id != chat_id);
                                        self.chat_count = self.chats.len().max(1);
                                    }
                                }
                            }
                            "updateChatLastMessage" => {
                                if let Some(chat_id) = value["chat_id"].as_i64() {
                                    self.update_chat_last_message(chat_id, &value["last_message"]);
                                }
                            }
                            "error" => {
                                let extra = value["@extra"].as_str().unwrap_or_default();
                                if let Some(file_id) = extra
                                    .strip_prefix("photo_download:")
                                    .and_then(|file_id| file_id.parse::<i64>().ok())
                                {
                                    self.photo_downloads_requested.remove(&file_id);
                                } else if let Some(file_id) = extra
                                    .strip_prefix("media_download:")
                                    .and_then(|file_id| file_id.parse::<i64>().ok())
                                {
                                    self.media_downloads_requested.remove(&file_id);
                                } else if let Some(file_id) = extra
                                    .strip_prefix("avatar_download:")
                                    .and_then(|file_id| file_id.parse::<i64>().ok())
                                {
                                    self.avatar_downloads_requested.remove(&file_id);
                                } else if let Some(user_id) = extra
                                    .strip_prefix("chat_avatar_user:")
                                    .and_then(|user_id| user_id.parse::<i64>().ok())
                                {
                                    self.requested_user_ids.remove(&user_id);
                                    self.resolved_user_ids.insert(user_id);
                                } else {
                                    self.history.fail_request(extra);
                                    self.auth_hint = value["message"]
                                        .as_str()
                                        .unwrap_or("TDLib error")
                                        .to_owned();
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    fn upsert_chat(&mut self, value: &Value, trusted_main_list: bool) {
        if !trusted_main_list {
            let in_main_list = value["positions"].as_array().is_some_and(|positions| {
                positions.iter().any(|position| {
                    position["list"]["@type"].as_str() == Some("chatListMain")
                        && position["order"].as_i64().unwrap_or_default() > 0
                })
            });
            if !in_main_list {
                return;
            }
        }
        let Some(mut chat) = chat_summary_from_tdlib(value, &self.user_avatar_file_ids) else {
            return;
        };
        if let Some(user_id) = chat.private_user_id {
            if let Some(username) = self.user_names.get(&user_id) {
                chat.username.clone_from(username);
            }
        }
        if let Some(file) = avatar_file(&value["photo"]) {
            self.register_avatar_file(file);
        }
        if let Some(existing) = self.chats.iter_mut().find(|item| item.id == chat.id) {
            *existing = chat;
        } else {
            self.chats.push(chat);
        }
        self.chat_count = self.chats.len().max(1);
    }

    fn request_forward_source(&mut self, message: &Value) {
        let Some(chat_id) = message["forward_info"]["origin"]["chat_id"].as_i64() else {
            return;
        };
        if !self.forward_source_requests.insert(chat_id) {
            return;
        }
        let sent = self.worker.as_ref().is_some_and(|worker| {
            worker
                .send(json!({
                    "@type": "getChat",
                    "chat_id": chat_id,
                    "@extra": format!("forward_source:{chat_id}")
                }))
                .is_ok()
        });
        if !sent {
            self.forward_source_requests.remove(&chat_id);
        }
    }

    fn update_forward_source_title(&mut self, chat: &Value) {
        let Some(chat_id) = chat["id"].as_i64() else {
            return;
        };
        let Some(title) = chat["title"].as_str() else {
            return;
        };
        let label = format!("Переслано из {title}");
        for message in self
            .history_messages
            .iter_mut()
            .chain(self.messages.iter_mut())
        {
            if message.forwarded_from_chat_id == Some(chat_id) {
                message.forwarded_from.clone_from(&label);
            }
        }
        self.forward_source_requests.remove(&chat_id);
        self.upsert_chat(chat, false);
    }

    fn handle_user_avatar(&mut self, user: &Value) {
        let Some(user_id) = user["id"].as_i64() else {
            return;
        };
        self.requested_user_ids.remove(&user_id);
        self.resolved_user_ids.insert(user_id);

        let photo = avatar_file(&user["profile_photo"]);
        let file_id = photo.and_then(|file| file["id"].as_i64());
        if let Some(file_id) = file_id {
            self.user_avatar_file_ids.insert(user_id, file_id);
        } else {
            self.user_avatar_file_ids.remove(&user_id);
        }
        if let Some(file) = photo {
            self.register_avatar_file(file);
        }
        let username = user["usernames"]["active_usernames"]
            .as_array()
            .and_then(|names| names.first())
            .and_then(Value::as_str)
            .or_else(|| user["username"].as_str())
            .unwrap_or_default()
            .to_owned();
        self.user_names.insert(user_id, username.clone());
        for chat in &mut self.chats {
            if chat.private_user_id == Some(user_id) && chat.chat_photo_file_id.is_none() {
                chat.avatar_file_id = file_id;
            }
            if chat.private_user_id == Some(user_id) {
                chat.username.clone_from(&username);
            }
        }
    }

    fn update_chat_photo(&mut self, update: &Value) {
        let Some(chat_id) = update["chat_id"].as_i64() else {
            return;
        };
        let photo = avatar_file(&update["photo"]);
        let file_id = photo.and_then(|file| file["id"].as_i64());
        if let Some(file) = photo {
            self.register_avatar_file(file);
        }
        let private_user_id = self
            .chats
            .iter()
            .find(|chat| chat.id == chat_id)
            .and_then(|chat| chat.private_user_id);
        let fallback_id =
            private_user_id.and_then(|user_id| self.user_avatar_file_ids.get(&user_id).copied());
        if let Some(chat) = self.chats.iter_mut().find(|chat| chat.id == chat_id) {
            chat.chat_photo_file_id = file_id;
            chat.avatar_file_id = file_id.or(fallback_id);
        }
    }

    fn update_chat_last_message(&mut self, chat_id: i64, message: &Value) {
        if let Some(chat) = self.chats.iter_mut().find(|chat| chat.id == chat_id) {
            chat.last_message_preview = message_preview_from_tdlib(message).unwrap_or_default();
        }
    }

    fn request_visible_chat_avatars(&mut self) {
        if self.chats.is_empty() {
            return;
        }
        let visible_rows =
            ((480.0 - CHAT_LIST_HEADER_HEIGHT) / CHAT_LIST_ROW_HEIGHT).ceil() as usize;
        let last_start = self.chats.len().saturating_sub(visible_rows);
        let first = self
            .selected_chat
            .saturating_sub(visible_rows / 2)
            .min(last_start);
        let last = (first + visible_rows).min(self.chats.len());
        let visible_chats = self.chats[first..last]
            .iter()
            .map(|chat| (chat.id, chat.avatar_file_id, chat.private_user_id))
            .collect::<Vec<_>>();

        for (chat_id, avatar_file_id, private_user_id) in visible_chats {
            if let Some(file_id) = avatar_file_id {
                self.request_avatar_download(file_id);
                continue;
            }
            let Some(user_id) = private_user_id else {
                continue;
            };
            if let Some(file_id) = self.user_avatar_file_ids.get(&user_id).copied() {
                if let Some(chat) = self.chats.iter_mut().find(|chat| chat.id == chat_id) {
                    chat.avatar_file_id = Some(file_id);
                }
                self.request_avatar_download(file_id);
            } else if !self.resolved_user_ids.contains(&user_id)
                && self.requested_user_ids.insert(user_id)
            {
                let sent = self.worker.as_ref().is_some_and(|worker| {
                    worker
                        .send(json!({
                            "@type": "getUser",
                            "user_id": user_id,
                            "@extra": format!("chat_avatar_user:{user_id}")
                        }))
                        .is_ok()
                });
                if !sent {
                    self.requested_user_ids.remove(&user_id);
                }
            }
        }
    }

    fn register_avatar_file(&mut self, file: &Value) {
        let Some(file_id) = file["id"].as_i64() else {
            return;
        };
        self.avatar_file_ids.insert(file_id);
        if let Some(path) = completed_local_photo_path(file) {
            self.avatar_paths.insert(file_id, path);
            self.avatar_downloads_requested.remove(&file_id);
        }
    }

    fn request_avatar_download(&mut self, file_id: i64) {
        self.avatar_file_ids.insert(file_id);
        if self.avatar_paths.contains_key(&file_id) {
            return;
        }
        if let Some(path) = self.photo_paths.get(&file_id).cloned() {
            self.avatar_paths.insert(file_id, path);
            return;
        }
        if self.photo_downloads_requested.contains(&file_id)
            || !self.avatar_downloads_requested.insert(file_id)
        {
            return;
        }
        let sent = self.worker.as_ref().is_some_and(|worker| {
            worker
                .send(json!({
                    "@type": "downloadFile",
                    "file_id": file_id,
                    "priority": 1,
                    "offset": 0,
                    "limit": 0,
                    "synchronous": false,
                    "@extra": format!("avatar_download:{file_id}")
                }))
                .is_ok()
        });
        if !sent {
            self.avatar_downloads_requested.remove(&file_id);
        }
    }

    fn register_photo_message(&mut self, message: &Value) {
        let Some(file) = best_photo_file(&message["content"]) else {
            return;
        };
        let Some(file_id) = file["id"].as_i64() else {
            return;
        };
        self.photo_file_ids.insert(file_id);
        if let Some(path) = completed_local_photo_path(file) {
            self.photo_paths.insert(file_id, path);
            self.photo_downloads_requested.remove(&file_id);
            return;
        }
        if let Some(path) = self.avatar_paths.get(&file_id).cloned() {
            self.photo_paths.insert(file_id, path);
            return;
        }
        if self.avatar_downloads_requested.contains(&file_id) {
            return;
        }
        if self.photo_paths.contains_key(&file_id)
            || !mark_photo_download_requested(&mut self.photo_downloads_requested, file_id)
        {
            return;
        }
        let sent = self.worker.as_ref().is_some_and(|worker| {
            worker
                .send(json!({
                    "@type": "downloadFile",
                    "file_id": file_id,
                    "priority": 1,
                    "offset": 0,
                    "limit": 0,
                    "synchronous": false,
                    "@extra": format!("photo_download:{file_id}")
                }))
                .is_ok()
        });
        if !sent {
            self.photo_downloads_requested.remove(&file_id);
        }
    }

    fn register_media_message(&mut self, message: &Value) {
        if let Some(file) = sticker_file_from_message(message) {
            self.request_media_file(file, false);
        }
        if let Some(file) = media_thumbnail_from_message(message) {
            self.request_media_file(file, true);
        }
        if let Some(file) = video_file_from_message(message) {
            self.request_media_file(file, false);
        }
    }

    fn request_media_file(&mut self, file: &Value, thumbnail: bool) {
        let Some(file_id) = file["id"].as_i64() else {
            return;
        };
        if thumbnail {
            self.media_thumbnail_file_ids.insert(file_id);
        } else {
            self.media_file_ids.insert(file_id);
        }
        if let Some(path) = completed_local_photo_path(file) {
            if thumbnail {
                self.media_thumbnail_paths.insert(file_id, path);
            } else {
                self.media_paths.insert(file_id, path);
            }
            self.media_downloads_requested.remove(&file_id);
            return;
        }
        let existing_path = self
            .photo_paths
            .get(&file_id)
            .or_else(|| self.avatar_paths.get(&file_id))
            .or_else(|| {
                if thumbnail {
                    self.media_paths.get(&file_id)
                } else {
                    self.media_thumbnail_paths.get(&file_id)
                }
            })
            .cloned();
        if let Some(path) = existing_path {
            if thumbnail {
                self.media_thumbnail_paths.insert(file_id, path);
            } else {
                self.media_paths.insert(file_id, path);
            }
            return;
        }
        if self.media_downloads_requested.contains(&file_id) {
            return;
        }
        self.media_downloads_requested.insert(file_id);
        let sent = self.worker.as_ref().is_some_and(|worker| {
            worker
                .send(json!({
                    "@type": "downloadFile",
                    "file_id": file_id,
                    "priority": 1,
                    "offset": 0,
                    "limit": 0,
                    "synchronous": false,
                    "@extra": format!("media_download:{file_id}")
                }))
                .is_ok()
        });
        if !sent {
            self.media_downloads_requested.remove(&file_id);
        }
    }

    fn request_file_download(&mut self, file_id: i64, extra_prefix: &str) {
        if self.photo_downloads_requested.contains(&file_id)
            || self.media_downloads_requested.contains(&file_id)
        {
            return;
        }
        if let Some(path) = self.photo_paths.get(&file_id).cloned() {
            self.media_paths.insert(file_id, path);
            return;
        }
        self.photo_file_ids.insert(file_id);
        self.photo_downloads_requested.insert(file_id);
        let sent = self.worker.as_ref().is_some_and(|worker| {
            worker
                .send(json!({
                    "@type": "downloadFile",
                    "file_id": file_id,
                    "priority": 1,
                    "offset": 0,
                    "limit": 0,
                    "synchronous": false,
                    "@extra": format!("{extra_prefix}:{file_id}")
                }))
                .is_ok()
        });
        if !sent {
            self.photo_downloads_requested.remove(&file_id);
        }
    }
}

fn pop_last_char(value: &mut String) {
    if let Some((index, _)) = value.char_indices().next_back() {
        value.truncate(index);
    }
}

fn apply_controller_action(input: &mut Input, action: controller_layout::Action) {
    use controller_layout::Action;
    match action {
        Action::Up | Action::LeftTrigger => input.up = true,
        Action::Down | Action::RightTrigger => input.down = true,
        Action::Left | Action::LeftShoulder => input.left = true,
        Action::Right | Action::RightShoulder => input.right = true,
        Action::A => input.select = true,
        Action::B => input.back = true,
        Action::X => input.chat_menu = true,
        Action::Y => input.settings = true,
        Action::Start => input.controls = true,
        Action::Select => input.toggle_diagnostics = true,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        authentication_request, avatar_file, best_photo_file, chat_summary_from_tdlib,
        completed_local_photo_path, load_or_create_database_key, mark_photo_download_requested,
        merge_messages, message_from_tdlib, record_completed_image_file, response_kind_and_payload,
        tdlib_parameters_request, App, AuthPrompt, ChatSummary, FullscreenMode, HistoryPagination, Input,
        MessagePosition, MessageSummary, Screen, StickerFormat, HISTORY_PAGE_SIZE,
    };
    use qrcode::Color;
    use qrcode::{EcLevel, QrCode};
    use std::collections::{BTreeMap, BTreeSet};
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn tdlib_parameters_use_the_required_flat_object() {
        let config = super::TelegramConfig {
            api_id: 12345,
            api_hash: "test-hash".to_owned(),
            ..Default::default()
        };
        let request = tdlib_parameters_request(
            &config,
            &std::path::PathBuf::from("/tmp/tdlib-db"),
            &std::path::PathBuf::from("/tmp/tdlib-files"),
        );

        assert_eq!(request["@type"], "setTdlibParameters");
        assert_eq!(request["api_id"], 12345);
        assert_eq!(request["database_directory"], "/tmp/tdlib-db");
        assert!(request.get("parameters").is_none());
    }

    #[test]
    fn app_starts_on_auth_screen() {
        let app = App::new();
        assert_eq!(app.screen, Screen::Auth);
    }

    #[test]
    fn fullscreen_media_opens_zooms_and_closes_with_back() {
        let mut app = App::new();
        app.screen = Screen::Chat;
        app.history_messages.push(MessageSummary {
            id: 91,
            is_photo: true,
            photo_file_id: Some(901),
            ..MessageSummary::default()
        });
        app.focused_message_id = Some(91);
        app.update(Input {
            select: true,
            ..Input::default()
        });
        assert_eq!(app.fullscreen_media_id, Some(91));
        app.update(Input {
            up: true,
            ..Input::default()
        });
        assert!(app.fullscreen_zoom_target > 1.0);
        app.update(Input {
            back: true,
            ..Input::default()
        });
        assert_eq!(app.fullscreen_media_id, None);
    }

    #[test]
    fn auth_inputs_build_phone_code_and_password_requests() {
        let phone = authentication_request(AuthPrompt::Phone, " +15550000000 ").unwrap();
        assert_eq!(phone["@type"], "setAuthenticationPhoneNumber");
        assert_eq!(phone["phone_number"], "+15550000000");
        assert_eq!(
            phone["settings"]["@type"],
            "phoneNumberAuthenticationSettings"
        );

        let code = authentication_request(AuthPrompt::Code, " 12345 ").unwrap();
        assert_eq!(code["@type"], "checkAuthenticationCode");
        assert_eq!(code["code"], "12345");

        let password = authentication_request(AuthPrompt::Password, " pass word ").unwrap();
        assert_eq!(password["@type"], "checkAuthenticationPassword");
        assert_eq!(password["password"], " pass word ");
        assert!(authentication_request(AuthPrompt::Code, "  ").is_none());
    }

    #[test]
    fn tdlib_key_is_generated_once_with_private_permissions() {
        let directory = std::env::temp_dir().join(format!(
            "tgmuos-key-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = directory.join("tdlib.key");
        let first = load_or_create_database_key(&path).unwrap();
        let second = load_or_create_database_key(&path).unwrap();
        assert_eq!(first, second);
        assert_eq!(first.len(), 64);
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn missing_key_does_not_replace_an_existing_tdlib_database() {
        let directory = std::env::temp_dir().join(format!(
            "tgmuos-existing-db-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let database = directory.join("tdlib");
        std::fs::create_dir_all(&database).unwrap();
        let marker = database.join("existing-data");
        std::fs::write(&marker, b"do not replace").unwrap();
        let result = load_or_create_database_key(&directory.join("tdlib.key"));
        assert!(result.is_err());
        assert!(marker.exists());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn select_opens_gamepad_keyboard_and_a_types_into_composer() {
        let mut app = App::new();
        app.screen = Screen::Chat;
        app.current_chat_id = 42;
        app.update(Input {
            controls: true,
            ..Input::default()
        });
        assert!(app.keyboard.open);

        app.update(Input {
            select: true,
            ..Input::default()
        });
        assert_eq!(app.message_draft, "1");
        assert!(app.keyboard.open);
    }

    #[test]
    fn chat_search_gamepad_keyboard_types_and_b_closes_it() {
        let mut app = App::new();
        app.screen = Screen::Chats;
        app.chat_search_active = true;
        app.update(Input {
            controls: true,
            ..Input::default()
        });
        app.update(Input {
            select: true,
            ..Input::default()
        });
        assert_eq!(app.chat_search_query, "1");
        app.update(Input {
            back: true,
            ..Input::default()
        });
        assert!(!app.keyboard.open);
        assert!(app.chat_search_active);
    }

    #[test]
    fn auth_prompt_accepts_gamepad_keyboard_input() {
        let mut app = App::new();
        app.auth_prompt = AuthPrompt::Code;
        app.screen = Screen::Auth;
        app.update(Input {
            controls: true,
            ..Input::default()
        });
        app.update(Input {
            select: true,
            ..Input::default()
        });
        assert_eq!(app.auth_input, "1");
    }

    #[test]
    fn authorization_update_unwraps_nested_state() {
        let update = serde_json::json!({
            "@type": "updateAuthorizationState",
            "authorization_state": {
                "@type": "authorizationStateWaitOtherDeviceConfirmation",
                "link": "tg://login?token=sample"
            }
        });
        let (kind, state) = response_kind_and_payload(&update).expect("state should be present");
        assert_eq!(kind, "authorizationStateWaitOtherDeviceConfirmation");
        assert_eq!(state["link"], "tg://login?token=sample");
    }

    #[test]
    fn navigation_moves_one_chat_and_ten_chats() {
        let mut app = App::new();
        app.screen = Screen::Chats;
        app.chats = (1..=20)
            .map(|id| ChatSummary {
                id,
                title: format!("Chat {id}"),
                ..ChatSummary::default()
            })
            .collect();

        app.update(Input {
            down: true,
            ..Input::default()
        });
        assert_eq!(app.selected_chat, 1);

        app.update(Input {
            right: true,
            ..Input::default()
        });
        assert_eq!(app.selected_chat, 11);

        app.update(Input {
            left: true,
            ..Input::default()
        });
        assert_eq!(app.selected_chat, 1);
    }

    #[test]
    fn navigation_does_not_move_outside_list_bounds() {
        let mut app = App::new();
        app.screen = Screen::Chats;
        app.chats = vec![
            ChatSummary {
                id: 1,
                title: "One".to_owned(),
                ..ChatSummary::default()
            },
            ChatSummary {
                id: 2,
                title: "Two".to_owned(),
                ..ChatSummary::default()
            },
        ];

        app.update(Input {
            up: true,
            ..Input::default()
        });
        assert_eq!(app.selected_chat, 0);

        app.selected_chat = 499;
        app.update(Input {
            down: true,
            ..Input::default()
        });
        assert_eq!(app.selected_chat, 1);

        app.update(Input {
            right: true,
            ..Input::default()
        });
        assert_eq!(app.selected_chat, 1);
    }

    #[test]
    fn chat_search_filters_visible_chats_and_navigation() {
        let mut app = App::new();
        app.screen = Screen::Chats;
        app.chats = vec![
            ChatSummary {
                id: 1,
                title: "Alpha".to_owned(),
                last_message_preview: "hello".to_owned(),
                ..ChatSummary::default()
            },
            ChatSummary {
                id: 2,
                title: "Beta".to_owned(),
                last_message_preview: "world".to_owned(),
                ..ChatSummary::default()
            },
            ChatSummary {
                id: 3,
                title: "Alphabet".to_owned(),
                ..ChatSummary::default()
            },
        ];
        app.chat_search_active = true;
        app.chat_search_query = "alpha".to_owned();

        assert_eq!(app.visible_chat_indices(), vec![0, 2]);

        app.update(Input {
            down: true,
            ..Input::default()
        });
        assert_eq!(app.selected_chat, 1);
        app.update(Input {
            down: true,
            ..Input::default()
        });
        assert_eq!(app.selected_chat, 1);

        app.chat_search_query.clear();
        app.update(Input {
            down: true,
            ..Input::default()
        });
        assert_eq!(app.selected_chat, 2);
    }

    #[test]
    fn navigation_is_clamped_when_search_has_no_matches() {
        let mut app = App::new();
        app.screen = Screen::Chats;
        app.chats = vec![ChatSummary {
            id: 1,
            title: "Alpha".to_owned(),
            ..ChatSummary::default()
        }];
        app.chat_search_active = true;
        app.chat_search_query = "missing".to_owned();

        app.update(Input {
            down: true,
            ..Input::default()
        });
        assert_eq!(app.selected_chat, 0);
    }

    #[test]
    fn load_more_button_appears_when_history_has_more() {
        let mut app = App::new();
        app.screen = Screen::Chat;
        app.current_chat_id = 42;
        app.history_messages = vec![MessageSummary {
            id: 1,
            ..MessageSummary::default()
        }];
        app.history.has_more = true;
        app.history_max_scroll = 200.0;

        app.history_scroll_offset = 190.0;
        let button = app
            .history_load_more_rect()
            .expect("load more button should be visible at the top");
        assert!(button.x > 192.0 && button.x + button.w < 640.0);
        assert!(button.y >= 120.0 && button.y + button.h <= 408.0);

        app.history_scroll_offset = 0.0;
        let button = app
            .history_load_more_rect()
            .expect("load more button should be visible at the bottom");
        assert!(button.y > 300.0 && button.y + button.h <= 408.0);

        app.history.has_more = false;
        app.history.loading = false;
        app.history.error = false;
        assert!(app.history_load_more_rect().is_none());
    }

    #[test]
    fn loading_older_at_top_sticks_to_new_oldest_message() {
        let mut app = App::new();
        app.screen = Screen::Chat;
        app.current_chat_id = 42;
        app.history_messages = vec![
            MessageSummary {
                id: 0,
                ..MessageSummary::default()
            },
            MessageSummary {
                id: 2,
                ..MessageSummary::default()
            },
        ];
        app.history_scroll_offset = 200.0;
        app.history_scroll_target = 200.0;
        app.history_max_scroll = 200.0;
        app.history_older_from_top = true;
        app.history_stick_to_top = true;
        app.history_new_page_oldest_id = Some(0);

        app.apply_history_stick_to_top(320.0);

        assert_eq!(app.history_scroll_offset, 320.0);
        assert_eq!(app.history_scroll_target, 320.0);
        assert_eq!(app.focused_message_id, Some(0));
        assert_eq!(app.displayed_message_cursor_id, Some(0));
        assert!(!app.history_stick_to_top);
        assert_eq!(app.history_new_page_oldest_id, None);
    }

    #[test]
    fn fullscreen_left_right_navigates_media_messages() {
        let mut app = App::new();
        app.screen = Screen::Chat;
        app.current_chat_id = 42;
        app.history_messages = vec![
            MessageSummary {
                id: 1,
                is_photo: true,
                photo_file_id: Some(10),
                ..MessageSummary::default()
            },
            MessageSummary {
                id: 2,
                text: "text".to_owned(),
                ..MessageSummary::default()
            },
            MessageSummary {
                id: 3,
                is_video: true,
                video_file_id: Some(30),
                ..MessageSummary::default()
            },
            MessageSummary {
                id: 4,
                is_animation: true,
                animation_file_id: Some(40),
                ..MessageSummary::default()
            },
        ];
        app.fullscreen_media_id = Some(1);
        app.fullscreen_mode = FullscreenMode::Zoom;

        app.update(Input {
            right: true,
            ..Input::default()
        });
        assert_eq!(app.fullscreen_media_id, Some(3));

        app.update(Input {
            left: true,
            ..Input::default()
        });
        assert_eq!(app.fullscreen_media_id, Some(1));

        app.update(Input {
            left: true,
            ..Input::default()
        });
        assert_eq!(app.fullscreen_media_id, Some(1));
    }

    #[test]
    fn mouse_click_selects_and_opens_chat_row() {
        let mut app = App::new();
        app.screen = Screen::Chats;
        app.chats = vec![
            ChatSummary {
                id: 41,
                title: "First".to_owned(),
                ..ChatSummary::default()
            },
            ChatSummary {
                id: 42,
                title: "Second".to_owned(),
                ..ChatSummary::default()
            },
        ];
        app.chat_count = app.chats.len();

        app.update(Input {
            mouse_position: (120.0, 130.0),
            mouse_pressed: true,
            ..Input::default()
        });

        assert_eq!(app.selected_chat, 1);
        assert_eq!(app.current_chat_id, 42);
        assert_eq!(app.screen, Screen::Chat);
    }

    #[test]
    fn mouse_click_focuses_composer_and_clicking_send_sends_draft() {
        let mut app = App::new();
        app.screen = Screen::Chat;
        app.current_chat_id = 42;
        app.chats.push(ChatSummary {
            id: 42,
            title: "Chat".to_owned(),
            ..ChatSummary::default()
        });

        app.update(Input {
            mouse_position: (400.0, 440.0),
            mouse_pressed: true,
            ..Input::default()
        });
        assert!(app.composer_focused);

        app.update(Input {
            mouse_position: (600.0, 440.0),
            mouse_pressed: true,
            text: "hello".to_owned(),
            ..Input::default()
        });
        assert!(!app.composer_focused);
        assert!(app.message_draft.is_empty());
    }

    #[test]
    fn debug_controller_clicks_dispatch_virtual_pad_actions() {
        let mut app = App::new();
        app.screen = Screen::Chats;
        app.debug_controller_visible = true;
        app.chats.push(ChatSummary {
            id: 7,
            title: "Virtual pad target".to_owned(),
            ..ChatSummary::default()
        });
        app.chat_count = 1;

        app.update(Input {
            mouse_position: (590.0, 385.0),
            mouse_pressed: true,
            ..Input::default()
        });

        assert_eq!(app.screen, Screen::Chat);
        assert_eq!(app.current_chat_id, 7);
    }

    #[test]
    fn controller_debug_toggle_is_public_and_independent() {
        let mut app = App::new();
        app.update(Input {
            toggle_controller_debug: true,
            ..Input::default()
        });
        assert!(app.debug_controller_visible);
    }

    #[test]
    fn diagnostics_screen_disables_chat_navigation() {
        let mut app = App::new();
        app.update(Input {
            toggle_diagnostics: true,
            ..Input::default()
        });
        assert_eq!(app.screen, Screen::Diagnostics);

        app.update(Input {
            down: true,
            ..Input::default()
        });
        assert_eq!(app.selected_chat, 0);

        app.update(Input {
            toggle_diagnostics: true,
            ..Input::default()
        });
        assert_eq!(app.screen, Screen::Chats);
    }

    #[test]
    fn qr_link_creates_non_empty_matrix() {
        let code = QrCode::with_error_correction_level(b"tg://login?token=test", EcLevel::L)
            .expect("QR should be generated");
        let width = code.width();
        let colors = code.into_colors();
        assert!(width > 0);
        assert_eq!(colors.len(), width * width);
        assert!(colors.contains(&Color::Dark));
    }

    #[test]
    fn logout_clears_native_session_and_opens_auth() {
        let mut app = App::new();
        app.chats.push(super::ChatSummary {
            id: 42,
            title: "Test".to_owned(),
            ..super::ChatSummary::default()
        });
        app.current_chat_id = 42;
        app.screen = Screen::Settings;

        app.logout();

        assert_eq!(app.screen, Screen::Auth);
        assert!(app.chats.is_empty());
        assert!(app.messages.is_empty());
        assert_eq!(app.current_chat_id, 0);
        assert_eq!(app.worker_status, "Signing out");
    }

    #[test]
    fn settings_update_requests_a_process_restart() {
        let mut app = App::new();
        app.screen = Screen::Settings;
        app.settings_selected = 18;

        app.update(Input {
            select: true,
            ..Input::default()
        });

        assert!(app.restart_requested);
    }

    #[test]
    fn settings_minimize_does_not_restart() {
        let mut app = App::new();
        app.screen = Screen::Settings;
        app.settings_selected = 4;

        app.update(Input {
            select: true,
            ..Input::default()
        });

        assert!(!app.restart_requested);
        assert_eq!(app.screen, Screen::Settings);
    }

    #[test]
    fn settings_a_matches_new_draw_order() {
        let mut app = App::new();
        app.screen = Screen::Settings;
        app.theme = "dark".to_owned();
        app.wallpaper = "none".to_owned();
        app.performance_mode = "balance".to_owned();
        app.autoplay_videos = false;
        app.autoplay_animated_stickers = false;
        app.autoplay_animated = false;
        app.autoplay_images = false;
        app.autoplay_circles = false;
        app.autoload = false;
        app.vsync = false;
        app.show_mouse_cursor = false;
        app.abxy_layout = "modern".to_owned();
        app.vpn_enabled = false;

        for index in 2..=15 {
            app.settings_selected = index;
            app.update(Input {
                select: true,
                ..Input::default()
            });
        }

        assert_eq!(app.theme, "light");
        assert_eq!(app.wallpaper, "default");
        assert_eq!(app.performance_mode, "performance");
        assert!(app.autoplay_videos);
        assert!(app.autoplay_animated_stickers);
        assert!(app.autoplay_animated);
        assert!(app.autoplay_images);
        assert!(app.autoplay_circles);
        assert!(app.autoload);
        assert!(app.vsync);
        assert!(app.show_mouse_cursor);
        assert_eq!(app.abxy_layout, "retro");
        assert!(app.vpn_enabled);
    }

    #[test]
    fn profile_media_response_uses_current_chat_and_category() {
        let mut app = App::new();
        app.profile_chat_id = Some(42);
        app.profile_category = "photos".to_owned();

        let items: Vec<serde_json::Value> = serde_json::from_str(
            r#"[
                {
                    "id": 10,
                    "chat_id": 42,
                    "content": {
                        "@type": "messagePhoto",
                        "photo": {"id": 100, "sizes": []},
                        "caption": {"text": "photo"}
                    }
                }
            ]"#,
        )
        .unwrap();

        app.handle_profile_media_response("profile_media:42:photos", &items);
        assert_eq!(app.profile_media_messages.len(), 1);
        assert_eq!(app.profile_media_messages[0].id, 10);
        assert_eq!(app.profile_media_messages[0].text, "photo");

        app.profile_category = "videos".to_owned();
        app.handle_profile_media_response("profile_media:42:videos", &items);
        assert_eq!(app.profile_media_messages.len(), 1);
        assert_eq!(app.profile_media_messages[0].id, 10);

        app.handle_profile_media_response("profile_media:43:photos", &items);
        assert_eq!(app.profile_media_messages.len(), 1);
        assert_eq!(app.profile_media_messages[0].id, 10);

        app.handle_profile_media_response("profile_media", &items);
        assert_eq!(app.profile_media_messages.len(), 1);
        assert_eq!(app.profile_media_messages[0].id, 10);
    }

    #[test]
    fn profile_media_filters_cover_all_categories() {
        assert_eq!(
            App::profile_media_filter("photos"),
            Some("searchMessagesFilterPhoto")
        );
        assert_eq!(
            App::profile_media_filter("videos"),
            Some("searchMessagesFilterVideo")
        );
        assert_eq!(
            App::profile_media_filter("files"),
            Some("searchMessagesFilterDocument")
        );
        assert_eq!(
            App::profile_media_filter("links"),
            Some("searchMessagesFilterUrl")
        );
        assert_eq!(
            App::profile_media_filter("music"),
            Some("searchMessagesFilterAudio")
        );
        assert_eq!(
            App::profile_media_filter("voice"),
            Some("searchMessagesFilterVoiceAndVideoNote")
        );
        assert_eq!(App::profile_media_filter("unknown"), None);
    }

    #[test]
    fn settings_a_handles_profile_and_account_actions() {
        let mut app = App::new();
        app.screen = Screen::Settings;
        app.chats.push(ChatSummary {
            id: 42,
            title: "Test".to_owned(),
            ..ChatSummary::default()
        });
        app.current_chat_id = 42;

        app.settings_selected = 1;
        app.update(Input {
            select: true,
            ..Input::default()
        });
        assert_eq!(app.screen, Screen::Profile);
        assert_eq!(app.profile_chat_id, Some(42));

        app.screen = Screen::Settings;
        app.settings_selected = 4;
        app.update(Input {
            select: true,
            ..Input::default()
        });
        assert!(!app.restart_requested);

        app.settings_selected = 17;
        app.update(Input {
            select: true,
            ..Input::default()
        });
        assert_eq!(app.screen, Screen::Auth);
        assert_eq!(app.accounts.len(), 1);

        app.screen = Screen::Settings;
        app.settings_selected = 20;
        app.update(Input {
            select: true,
            ..Input::default()
        });
        assert_eq!(app.screen, Screen::Auth);
        assert!(app.accounts.is_empty());

        app.screen = Screen::Settings;
        app.settings_selected = 18;
        app.update(Input {
            select: true,
            ..Input::default()
        });
        assert!(app.restart_requested);

        app.screen = Screen::Settings;
        app.chats.push(ChatSummary {
            id: 43,
            title: "Test".to_owned(),
            ..ChatSummary::default()
        });
        app.settings_selected = 19;
        app.update(Input {
            select: true,
            ..Input::default()
        });
        assert_eq!(app.screen, Screen::Auth);
        assert!(app.chats.is_empty());
    }

    #[test]
    fn history_merge_deduplicates_and_preserves_ascending_order() {
        let existing = vec![
            MessageSummary {
                id: 8,
                is_outgoing: false,
                text: "eight".to_owned(),
                ..MessageSummary::default()
            },
            MessageSummary {
                id: 10,
                is_outgoing: true,
                text: "old ten".to_owned(),
                ..MessageSummary::default()
            },
        ];
        let incoming = vec![
            MessageSummary {
                id: 10,
                is_outgoing: true,
                text: "updated ten".to_owned(),
                ..MessageSummary::default()
            },
            MessageSummary {
                id: 9,
                is_outgoing: false,
                text: "nine".to_owned(),
                ..MessageSummary::default()
            },
            MessageSummary {
                id: 8,
                is_outgoing: false,
                text: "duplicate eight".to_owned(),
                ..MessageSummary::default()
            },
        ];

        let (merged, new_count) = merge_messages(&existing, incoming);
        assert_eq!(new_count, 1);
        assert_eq!(
            merged.iter().map(|message| message.id).collect::<Vec<_>>(),
            vec![8, 9, 10]
        );
        assert_eq!(merged[0].text, "duplicate eight");
        assert_eq!(merged[2].text, "updated ten");
    }

    #[test]
    fn message_parser_keeps_media_and_unknown_content_types() {
        let video = serde_json::json!({
            "id": 11,
            "is_outgoing": false,
            "content": {
                "@type": "messageVideo",
                "caption": {"text": "Watch this"}
            }
        });
        let unknown = serde_json::json!({
            "id": 12,
            "content": {"@type": "messageFutureType"}
        });
        let static_sticker = serde_json::json!({
            "id": 13,
            "content": {
                "@type": "messageSticker",
                "sticker": {
                    "emoji": "🐱",
                    "format": {"@type": "stickerFormatWebp"},
                    "sticker": {"id": 501},
                    "thumbnail": {"file": {"id": 502}}
                }
            }
        });
        let animated_sticker = serde_json::json!({
            "id": 14,
            "content": {
                "@type": "messageSticker",
                "sticker": {
                    "emoji": "🎉",
                    "format": {"@type": "stickerFormatTgs"},
                    "sticker": {"id": 601},
                    "thumbnail": {"file": {"id": 602}}
                }
            }
        });
        let webm_sticker = serde_json::json!({
            "id": 15,
            "content": {
                "@type": "messageAnimatedEmoji",
                "emoji": "🔥",
                "sticker": {
                    "format": {"@type": "stickerFormatWebm"},
                    "sticker": {"id": 701},
                    "thumbnail": {"file": {"id": 702}}
                }
            }
        });
        let gif = serde_json::json!({
            "id": 16,
            "content": {
                "@type": "messageAnimation",
                "animation": {
                    "animation": {"id": 801},
                    "thumbnail": {"file": {"id": 802}}
                },
                "caption": {"text": "loop"}
            }
        });

        let video = message_from_tdlib(&video).expect("video should be represented");
        let unknown = message_from_tdlib(&unknown).expect("unknown content should be represented");
        let static_sticker =
            message_from_tdlib(&static_sticker).expect("static sticker should be represented");
        let animated_sticker =
            message_from_tdlib(&animated_sticker).expect("animated sticker should be represented");
        let webm_sticker =
            message_from_tdlib(&webm_sticker).expect("WebM emoji should be represented");
        let gif = message_from_tdlib(&gif).expect("GIF animation should be represented");

        assert_eq!(video.text, "[Video] Watch this");
        assert_eq!(unknown.text, "[Future Type]");
        assert!(static_sticker.is_sticker);
        assert_eq!(static_sticker.sticker_format, StickerFormat::Webp);
        assert_eq!(static_sticker.sticker_file_id, Some(501));
        assert_eq!(static_sticker.thumbnail_file_id, Some(502));
        assert!(animated_sticker.is_sticker);
        assert_eq!(animated_sticker.sticker_format, StickerFormat::Tgs);
        assert_eq!(animated_sticker.sticker_file_id, Some(601));
        assert_eq!(animated_sticker.thumbnail_file_id, Some(602));
        assert!(webm_sticker.is_sticker);
        assert_eq!(webm_sticker.sticker_format, StickerFormat::Webm);
        assert_eq!(webm_sticker.sticker_file_id, Some(701));
        assert_eq!(webm_sticker.thumbnail_file_id, Some(702));
        assert_eq!(webm_sticker.sticker_emoji, "🔥");
        assert!(gif.is_animation);
        assert_eq!(gif.animation_file_id, Some(801));
        assert_eq!(gif.thumbnail_file_id, Some(802));
        assert_eq!(gif.text, "loop");
    }

    #[test]
    fn forwarded_channel_post_has_source_and_does_not_create_a_chat_row() {
        let value = serde_json::json!({
            "id": 88,
            "chat_id": 10,
            "forward_info": {
                "origin": {
                    "@type": "messageOriginChannel",
                    "chat_id": -10042,
                    "message_id": 123,
                    "author_signature": "Редакция"
                }
            },
            "content": {"@type": "messageText", "text": {"text": "Пересланный пост"}}
        });
        let message = message_from_tdlib(&value).expect("message should parse");
        assert_eq!(message.forwarded_from_chat_id, Some(-10042));
        assert_eq!(message.forwarded_from, "Переслано · Редакция");

        let mut app = App::new();
        app.upsert_chat(
            &serde_json::json!({
                "id": -10042,
                "title": "Private source channel"
            }),
            false,
        );
        assert!(app.chats.is_empty());

        app.upsert_chat(
            &serde_json::json!({
                "id": 10,
                "title": "My chat",
                "positions": [{
                    "list": {"@type": "chatListMain"},
                    "order": 1234
                }]
            }),
            false,
        );
        assert_eq!(
            app.chats.iter().map(|chat| chat.id).collect::<Vec<_>>(),
            vec![10]
        );
    }

    #[test]
    fn chat_avatar_uses_chat_photo_or_private_user_fallback() {
        let direct_photo = serde_json::json!({
            "id": 7,
            "title": "Group",
            "last_message": {
                "id": 14,
                "content": {
                    "@type": "messageText",
                    "text": {"text": "Latest update"}
                }
            },
            "type": {"@type": "chatTypePrivate", "user_id": 42},
            "photo": {
                "big": {"id": 100},
                "small": {"id": 101}
            }
        });
        let no_photo = serde_json::json!({
            "id": 8,
            "title": "Private",
            "type": {"@type": "chatTypePrivate", "user_id": 43},
            "photo": {}
        });
        let user_avatars = [(43, 200)].into_iter().collect();

        let direct = chat_summary_from_tdlib(&direct_photo, &user_avatars)
            .expect("chat summary should be parsed");
        let fallback =
            chat_summary_from_tdlib(&no_photo, &user_avatars).expect("chat should be parsed");

        assert_eq!(avatar_file(&direct_photo["photo"]).unwrap()["id"], 100);
        assert_eq!(direct.avatar_file_id, Some(100));
        assert_eq!(direct.chat_photo_file_id, Some(100));
        assert_eq!(direct.private_user_id, Some(42));
        assert_eq!(direct.last_message_preview, "Latest update");
        assert_eq!(fallback.avatar_file_id, Some(200));
        assert_eq!(fallback.chat_photo_file_id, None);
        assert_eq!(fallback.private_user_id, Some(43));
    }

    #[test]
    fn chat_last_message_preview_updates_for_new_message() {
        let mut app = App::new();
        app.chats.push(ChatSummary {
            id: 5,
            title: "Test chat".to_owned(),
            ..ChatSummary::default()
        });
        let message = serde_json::json!({
            "id": 8,
            "content": {
                "@type": "messageSticker",
                "sticker": {"emoji": "🐱"}
            }
        });

        app.update_chat_last_message(5, &message);

        assert_eq!(app.chats[0].last_message_preview, "🐱");
    }

    #[test]
    fn history_pagination_rejects_stale_pages_and_stops_at_end() {
        let mut history = HistoryPagination::default();
        let initial_extra = history.begin_initial(42);
        assert!(history.loading);
        assert!(history.finish_page(&initial_extra, HISTORY_PAGE_SIZE, Some(1_000)));
        assert!(history.has_more);
        assert_eq!(history.oldest_id, Some(1_000));

        let (older_extra, cursor) = history
            .begin_older(42)
            .expect("older page can be requested");
        assert_eq!(cursor, 1_000);
        assert!(history.loading);
        assert!(history.begin_older(42).is_none());
        assert!(!history.finish_page(&initial_extra, HISTORY_PAGE_SIZE, Some(900)));
        assert!(history.finish_page(&older_extra, HISTORY_PAGE_SIZE, Some(950)));
        assert_eq!(history.oldest_id, Some(950));
        assert!(history.has_more);

        let (last_extra, _) = history.begin_older(42).expect("next page can be requested");
        assert!(history.finish_page(&last_extra, 3, Some(900)));
        assert!(!history.has_more);
        assert!(history.begin_older(42).is_none());
    }

    #[test]
    fn chat_focus_and_smooth_scroll_keep_all_loaded_messages_available() {
        let mut app = App::new();
        app.screen = Screen::Chat;
        app.history_messages = (1..=12)
            .map(|id| MessageSummary {
                id,
                is_outgoing: false,
                text: id.to_string(),
                ..MessageSummary::default()
            })
            .collect();
        app.sync_history_window();
        app.history_max_scroll = 240.0;

        app.update(Input {
            up: true,
            ..Input::default()
        });
        assert_eq!(app.focused_message_id, Some(11));
        assert_eq!(app.messages.len(), 12);

        app.update(Input {
            down: true,
            ..Input::default()
        });
        assert_eq!(app.focused_message_id, Some(12));
        assert_eq!(app.messages.len(), 12);

        app.update(Input {
            mouse_wheel: (0.0, 1.0),
            ..Input::default()
        });
        assert_eq!(app.history_scroll_target, 48.0);
        assert_eq!(app.focused_message_id, Some(12));
        assert_eq!(app.messages.len(), 12);

        app.update(Input {
            mouse_wheel: (0.0, -1.0),
            ..Input::default()
        });
        assert_eq!(app.history_scroll_target, 0.0);
        assert_eq!(app.focused_message_id, Some(12));
        assert_eq!(app.messages.len(), 12);

        app.update(Input {
            toggle_keyboard_layout: true,
            ..Input::default()
        });
        assert!(app.selected_message_ids.contains(&12));
    }

    #[test]
    fn message_cursor_scrolls_smoothly_and_keeps_its_target_visible() {
        let mut app = App::new();
        app.history_max_scroll = 200.0;
        app.history_scroll_target = 100.0;
        app.animate_history_scroll(1.0 / 60.0);
        assert!(app.history_scroll_offset > 0.0);
        assert!(app.history_scroll_offset < 100.0);

        app.history_messages = vec![MessageSummary {
            id: 8,
            ..MessageSummary::default()
        }];
        app.focused_message_id = Some(8);
        app.history_scroll_target = 0.0;
        app.message_positions.insert(
            8,
            MessagePosition {
                top: 380.0,
                height: 48.0,
            },
        );
        app.ensure_focused_message_visible();
        assert_eq!(app.history_scroll_target, 0.0);

        app.message_positions.insert(
            8,
            MessagePosition {
                top: 100.0,
                height: 48.0,
            },
        );
        app.ensure_focused_message_visible();
        assert_eq!(app.history_scroll_target, 20.0);
    }

    #[test]
    fn backspace_removes_last_unicode_character_from_focused_composer() {
        let mut app = App::new();
        app.screen = Screen::Chat;
        app.composer_focused = true;
        app.message_draft = "тест🙂".to_owned();

        app.update(Input {
            backspace: true,
            ..Input::default()
        });

        assert_eq!(app.message_draft, "тест");
    }

    #[test]
    fn photo_message_uses_size_nearest_to_320_pixels() {
        let value = serde_json::json!({
            "id": 77,
            "is_outgoing": true,
            "content": {
                "@type": "messagePhoto",
                "caption": {"text": "holiday"},
                "photo": {
                    "sizes": [
                        {"width": 128, "photo": {"id": 11}},
                        {"width": 320, "photo": {"id": 22}},
                        {"width": 800, "photo": {"id": 33}}
                    ]
                }
            }
        });

        let message = message_from_tdlib(&value).expect("photo message should be displayed");
        assert!(message.is_photo);
        assert_eq!(message.photo_file_id, Some(22));
        assert_eq!(message.text, "holiday");
        assert_eq!(
            best_photo_file(&value["content"]).and_then(|file| file["id"].as_i64()),
            Some(22)
        );
    }

    #[test]
    fn photo_download_bookkeeping_deduplicates_and_requires_completed_path() {
        let mut requested = BTreeSet::new();
        assert!(mark_photo_download_requested(&mut requested, 91));
        assert!(!mark_photo_download_requested(&mut requested, 91));

        let file = serde_json::json!({
            "local": {
                "path": "/tdlib/cache/photo",
                "is_downloading_completed": false
            }
        });
        assert!(completed_local_photo_path(&file).is_none());
        let completed = serde_json::json!({
            "local": {
                "path": "/tdlib/cache/photo",
                "is_downloading_completed": true
            }
        });
        assert_eq!(
            completed_local_photo_path(&completed).as_deref(),
            Some(std::path::Path::new("/tdlib/cache/photo"))
        );

        let photo_file_ids = [91].into_iter().collect();
        let mut photo_paths = BTreeMap::new();
        assert!(!record_completed_image_file(
            91,
            &file,
            &photo_file_ids,
            &mut photo_paths,
            &mut requested
        ));
        assert!(record_completed_image_file(
            91,
            &completed,
            &photo_file_ids,
            &mut photo_paths,
            &mut requested
        ));
        assert_eq!(
            photo_paths.get(&91),
            Some(&std::path::PathBuf::from("/tdlib/cache/photo"))
        );
        assert!(!requested.contains(&91));
        assert!(!record_completed_image_file(
            92,
            &completed,
            &photo_file_ids,
            &mut photo_paths,
            &mut requested
        ));
    }
}
