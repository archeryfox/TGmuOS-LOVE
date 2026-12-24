use crate::shared::system::renderer::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use crate::app::{
    App, AuthPrompt, FullscreenMode, Screen, CHAT_LIST_HEADER_HEIGHT, CHAT_LIST_ROW_HEIGHT,
};
use crate::entities::chat::ChatSummary;
use crate::entities::message::{MessageHitbox, MessagePosition, MessageSummary, StickerFormat};
use crate::features::chat::ui::controller_layout;
use crate::shared::media::animation_cache::AnimationStatus;
use crate::shared::media::photo_cache::{PhotoCache, PhotoStatus};
use crate::shared::ui::keyboard::{Key, KeyboardLayout};

const BG: Color = Color::new(0.055, 0.065, 0.085, 1.0);
const PANEL: Color = Color::new(0.10, 0.12, 0.15, 1.0);
const ACCENT: Color = Color::new(0.30, 0.68, 0.92, 1.0);
const MUTED: Color = Color::new(0.58, 0.63, 0.70, 1.0);
const CHAT_BG: Color = Color::new(0.09, 0.12, 0.17, 1.0);
const CHAT_PANEL: Color = Color::new(0.13, 0.17, 0.23, 1.0);
const CHAT_PANEL_ALT: Color = Color::new(0.16, 0.21, 0.28, 1.0);
const CHAT_HEADER: Color = Color::new(0.11, 0.15, 0.21, 1.0);
const CHAT_ACCENT: Color = Color::new(0.20, 0.58, 0.90, 1.0);
const CHAT_ACCENT_DARK: Color = Color::new(0.14, 0.42, 0.68, 1.0);
const CHAT_TEXT: Color = Color::new(0.93, 0.95, 0.97, 1.0);
const CHAT_MUTED: Color = Color::new(0.58, 0.65, 0.73, 1.0);

pub fn draw(app: &mut App, emoji_font: Option<&Font>) {
    clear_background(BG);

    match app.screen {
        Screen::Chats | Screen::Chat => draw_messenger(app, emoji_font),
        Screen::Auth => crate::features::auth::ui::draw(app),
        Screen::Settings => draw_settings(app),
        Screen::Controls => crate::features::help::ui::draw_controls(app),
        Screen::Diagnostics => draw_diagnostics(app),
        Screen::Profile => draw_profile(app),
        Screen::Attachments => draw_attachments(app),
        Screen::StickerSetViewer => draw_sticker_set_viewer(app, emoji_font),
    }

    if let Some(message_id) = app.fullscreen_media_id {
        draw_fullscreen_media(app, message_id);
    }

    if let Some(menu) = &app.context_menu {
        draw_context_menu(menu);
    }

    if app.keyboard.open {
        draw_virtual_keyboard(app);
    }

    if app.debug_controller_visible {
        draw_controller_overlay();
    }
}

fn draw_context_menu(menu: &crate::features::chat::ui::context_menu::ContextMenu) {
    let row_height = 30.0;
    let height = (menu.items.len() as f32 * row_height + 34.0).min(420.0);
    let x = 164.0;
    let y = (480.0 - height) / 2.0;
    draw_rounded_rect(
        x,
        y,
        312.0,
        height,
        10.0,
        Color::new(0.035, 0.045, 0.06, 0.98),
    );
    draw_text("Actions  ·  B close", x + 16.0, y + 22.0, 13.0, CHAT_MUTED);
    for (index, item) in menu.items.iter().enumerate() {
        let row_y = y + 30.0 + index as f32 * row_height;
        if index == menu.selected {
            draw_rounded_rect(x + 6.0, row_y, 300.0, row_height - 1.0, 5.0, CHAT_ACCENT);
        }
        draw_text(
            &fit_text(&item.label, 276.0, 14.0),
            x + 16.0,
            row_y + 20.0,
            14.0,
            if index == menu.selected {
                CHAT_TEXT
            } else {
                CHAT_MUTED
            },
        );
    }
}

fn draw_fullscreen_media(app: &mut App, message_id: i64) {
    let Some(message) = app
        .history_messages
        .iter()
        .find(|message| message.id == message_id)
        .cloned()
    else {
        return;
    };
    draw_rectangle(0.0, 0.0, 640.0, 480.0, Color::new(0.0, 0.0, 0.0, 0.92));
    let target = Rect::new(
        (640.0 - 640.0 * app.fullscreen_zoom) / 2.0 - app.fullscreen_pan.0,
        (480.0 - 480.0 * app.fullscreen_zoom) / 2.0 - app.fullscreen_pan.1,
        640.0 * app.fullscreen_zoom,
        480.0 * app.fullscreen_zoom,
    );
    if message.is_photo {
        let photo_id = app
            .fullscreen_high_quality_photo
            .or(message.photo_file_id);
        if let Some(path) = photo_id.and_then(|id| app.photo_paths.get(&id)) {
            let _ = app.photo_cache.draw_tdlib_photo(Some(path), true, target);
        } else if app.fullscreen_high_quality_photo.is_some() {
            draw_text("Downloading high quality...", 258.0, 242.0, 16.0, CHAT_TEXT);
        } else {
            draw_text("Loading photo...", 258.0, 242.0, 16.0, CHAT_TEXT);
        }
    } else if message.is_sticker && message.sticker_format == StickerFormat::Webp {
        if let Some(path) = message
            .sticker_file_id
            .and_then(|id| app.media_paths.get(&id))
        {
            let _ = app.photo_cache.draw_tdlib_photo(Some(path), true, target);
        }
    } else {
        let file_id = message
            .animation_file_id
            .or(message.sticker_file_id)
            .or(message.video_file_id)
            .or(message.video_note_file_id);
        if let Some(file_id) = file_id {
            let format = if message.is_animation {
                StickerFormat::Gif
            } else if message.is_video || message.is_video_note {
                StickerFormat::Webm
            } else {
                message.sticker_format
            };
            let _ = app.sticker_animation_cache.draw(
                file_id,
                app.media_paths.get(&file_id).map(PathBuf::as_path),
                format,
                target,
                app.media_playback_overrides
                    .get(&file_id)
                    .copied()
                    .unwrap_or_else(|| {
                        if message.is_video || message.is_video_note {
                            app.autoplay_videos
                        } else {
                            true
                        }
                    }),
                message.is_video_note,
            );
        }
    }
    draw_rounded_rect(
        8.0,
        8.0,
        310.0,
        30.0,
        6.0,
        Color::new(0.04, 0.05, 0.07, 0.9),
    );
    let mode_label = match app.fullscreen_mode {
        FullscreenMode::Zoom => "Zoom",
        FullscreenMode::Pan => "Pan",
        FullscreenMode::PanX2Speed => "Pan ×2",
    };
    draw_text(
        &format!("B Close  R2/Tab: {mode_label}  A Play/Pause  ←/→ media"),
        16.0,
        28.0,
        12.0,
        CHAT_TEXT,
    );
    let is_video = message.is_video || message.is_video_note;
    let file_id = message.video_file_id.or(message.video_note_file_id);
    let sound_running = file_id.is_some_and(|id| app.audio_processes.contains_key(&id));
    draw_rounded_rect(
        12.0,
        424.0,
        616.0,
        44.0,
        7.0,
        Color::new(0.035, 0.045, 0.06, 0.92),
    );
    if is_video {
        let playing = file_id.is_some_and(|id| {
            app.media_playback_overrides
                .get(&id)
                .copied()
                .unwrap_or(app.autoplay_videos)
        });
        let state = if playing { "⏸ Playing" } else { "▶ Paused" };
        let sound = if sound_running {
            "Sound: ON"
        } else {
            "Sound: OFF"
        };
        draw_text(
            &format!("{state}     {sound}     A: Play/Pause video + sound"),
            24.0,
            452.0,
            14.0,
            CHAT_TEXT,
        );
        if let Some(duration) = message.video_duration.or(message.video_note_duration) {
            let progress = if duration > 0 {
                app.video_position.min(duration as f32) / duration as f32
            } else {
                0.0
            };
            let bar_x = 24.0;
            let bar_y = 396.0;
            let bar_w = 592.0;
            let bar_h = 8.0;
            draw_rounded_rect(
                bar_x,
                bar_y,
                bar_w,
                bar_h,
                bar_h / 2.0,
                Color::new(0.20, 0.26, 0.34, 1.0),
            );
            let fill_w = bar_w * progress;
            if fill_w > 0.0 {
                draw_rectangle(
                    bar_x,
                    bar_y,
                    fill_w,
                    bar_h,
                    CHAT_ACCENT,
                );
            }
            let current_secs = app.video_position as i64;
            let total_secs = duration;
            let time_label = format!(
                "{}:{:02} / {}:{:02}",
                current_secs / 60,
                current_secs % 60,
                total_secs / 60,
                total_secs % 60
            );
            draw_text(
                &time_label,
                bar_x,
                bar_y - 14.0,
                12.0,
                CHAT_MUTED,
            );
            let hint_text = "←/→: media   R2/Tab: mode   A: Play/Pause";
            draw_text(
                hint_text,
                24.0,
                bar_y + bar_h + 6.0,
                12.0,
                CHAT_MUTED,
            );
        }
        if !app.notice.is_empty() {
            draw_text(
                &fit_text(&app.notice, 594.0, 12.0),
                24.0,
                410.0,
                12.0,
                Color::new(1.0, 0.72, 0.38, 1.0),
            );
        }
    } else {
        let is_animated_media = message.is_animation
            || (message.is_sticker
                && matches!(
                    message.sticker_format,
                    StickerFormat::Tgs | StickerFormat::Webm | StickerFormat::Gif
                ));
        if is_animated_media {
            draw_text(
                "A: Play/Pause   ←/→: media   R2/Tab: mode",
                24.0,
                452.0,
                14.0,
                CHAT_TEXT,
            );
        } else {
            draw_text(
                "←/→: media   R2/Tab: mode",
                24.0,
                452.0,
                14.0,
                CHAT_TEXT,
            );
        }
    }
}

fn draw_virtual_keyboard(app: &App) {
    let panel_y = 286.0;
    draw_rounded_rect(
        5.0,
        panel_y,
        630.0,
        190.0,
        9.0,
        Color::new(0.025, 0.035, 0.05, 0.97),
    );
    let title = match app.screen {
        Screen::Chats => "Search chats",
        _ => "Message",
    };
    let layout = match app.keyboard.layout {
        KeyboardLayout::English => "EN",
        KeyboardLayout::Russian => "RU",
        KeyboardLayout::Emoji => "Emoji",
    };
    let page = if app.keyboard.layout == KeyboardLayout::Emoji {
        format!("{} · {}/6", layout, app.keyboard.emoji_page + 1)
    } else {
        layout.to_owned()
    };
    draw_text(
        &format!("{title} · {page} · X/Y: layout · L1/R1: emoji page · B: close"),
        17.0,
        306.0,
        13.0,
        MUTED,
    );

    let available_width = 610.0;
    let gap = 4.0;
    for (row_index, row) in app.keyboard.rows().iter().enumerate() {
        let key_width =
            (available_width - gap * row.len().saturating_sub(1) as f32) / row.len().max(1) as f32;
        let y = 313.0 + row_index as f32 * 33.0;
        for (column_index, key) in row.iter().enumerate() {
            let x = 15.0 + column_index as f32 * (key_width + gap);
            let selected = row_index == app.keyboard.selected_row
                && column_index == app.keyboard.selected_column;
            draw_rounded_rect(
                x,
                y,
                key_width,
                29.0,
                4.0,
                if selected { ACCENT } else { PANEL },
            );
            let label = match key {
                Key::Character(character) => character.as_str(),
                Key::Backspace => "⌫",
                Key::Space => "SPACE",
                Key::NextLayout => "RU/EN/😀",
                Key::StickerPacks => "Стикеры",
                Key::Shift => "Shift",
                Key::Done => "OK",
            };
            let font_size = if label.len() > 3 { 10.0 } else { 14.0 };
            let measured = measure_text(label, None, font_size as u16, 1.0);
            draw_text(
                label,
                x + (key_width - measured.width) / 2.0,
                y + 20.0,
                font_size,
                CHAT_TEXT,
            );
        }
    }
}

fn draw_controller_overlay() {
    let panel = controller_layout::PANEL;
    draw_rounded_rect(
        panel.x,
        panel.y,
        panel.w,
        panel.h,
        12.0,
        Color::new(0.025, 0.035, 0.05, 0.78),
    );

    draw_controller_button(controller_layout::SHOULDER_L, "L1", false);
    draw_controller_button(controller_layout::LEFT_TRIGGER, "L2", false);
    draw_controller_button(controller_layout::RIGHT_TRIGGER, "R2", false);
    draw_controller_button(controller_layout::SHOULDER_R, "R1", false);

    draw_controller_button(controller_layout::DPAD_UP, "^", false);
    draw_controller_button(controller_layout::DPAD_DOWN, "v", false);
    draw_controller_button(controller_layout::DPAD_LEFT, "<", false);
    draw_controller_button(controller_layout::DPAD_RIGHT, ">", false);

    draw_controller_button(controller_layout::FACE_X, "X", true);
    draw_controller_button(controller_layout::FACE_Y, "Y", true);
    draw_controller_button(controller_layout::FACE_A, "A", true);
    draw_controller_button(controller_layout::FACE_B, "B", true);

    draw_controller_button(controller_layout::SELECT, "SELECT", false);
    draw_controller_button(controller_layout::START, "START", false);
}

fn draw_controller_button(rect: Rect, label: &str, diamond: bool) {
    let fill = Color::new(0.16, 0.28, 0.39, 0.88);
    let outline = Color::new(0.68, 0.83, 0.95, 0.85);
    if diamond {
        draw_diamond(rect, fill);
        draw_diamond_outline(rect, outline);
    } else {
        draw_rounded_rect(
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            rect.h.min(rect.w) * 0.24,
            fill,
        );
        draw_rectangle_lines(rect.x, rect.y, rect.w, rect.h, 1.0, outline);
    }

    let font_size = if label.len() > 1 { 9.0 } else { 14.0 };
    let text = measure_text(label, None, font_size as u16, 1.0);
    draw_text(
        label,
        rect.x + (rect.w - text.width) / 2.0,
        rect.y + (rect.h + text.height) / 2.0 - 1.0,
        font_size,
        Color::new(0.96, 0.98, 1.0, 0.98),
    );
}

fn draw_diamond(rect: Rect, color: Color) {
    let center = vec2(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
    let top = vec2(center.x, rect.y);
    let right = vec2(rect.x + rect.w, center.y);
    let bottom = vec2(center.x, rect.y + rect.h);
    let left = vec2(rect.x, center.y);
    draw_triangle(top, right, center, color);
    draw_triangle(right, bottom, center, color);
    draw_triangle(bottom, left, center, color);
    draw_triangle(left, top, center, color);
}

fn draw_diamond_outline(rect: Rect, color: Color) {
    let center_x = rect.x + rect.w / 2.0;
    let center_y = rect.y + rect.h / 2.0;
    draw_line(center_x, rect.y, rect.x + rect.w, center_y, 1.0, color);
    draw_line(
        rect.x + rect.w,
        center_y,
        center_x,
        rect.y + rect.h,
        1.0,
        color,
    );
    draw_line(center_x, rect.y + rect.h, rect.x, center_y, 1.0, color);
    draw_line(rect.x, center_y, center_x, rect.y, 1.0, color);
}

fn draw_header(title: &str, subtitle: &str) {
    draw_rectangle(0.0, 0.0, 640.0, 64.0, PANEL);
    draw_text(title, 20.0, 29.0, 23.0, WHITE);
    draw_text(subtitle, 20.0, 50.0, 13.0, MUTED);
}

fn draw_messenger(app: &mut App, emoji_font: Option<&Font>) {
    let active_chat = app
        .chats
        .iter()
        .find(|chat| chat.id == app.current_chat_id)
        .cloned();
    let left_width = if active_chat.is_some() { 192.0 } else { 320.0 };
    let right_width = 640.0 - left_width;
    let header_height = CHAT_LIST_HEADER_HEIGHT;
    let row_height = CHAT_LIST_ROW_HEIGHT;

    draw_rectangle(0.0, 0.0, 640.0, 480.0, CHAT_BG);
    draw_rectangle(0.0, 0.0, 640.0, header_height, CHAT_HEADER);
    let visible_chats = app.visible_chat_indices();
    let title = if app.chat_search_active {
        format!("Search: {}", app.chat_search_query)
    } else {
        "Chats".to_owned()
    };
    draw_text(&fit_text(&title, 320.0, 22.0), 20.0, 36.0, 22.0, CHAT_TEXT);
    draw_text(
        &format!("{} / {}", visible_chats.len(), app.chats.len()),
        150.0,
        34.0,
        13.0,
        CHAT_MUTED,
    );
    draw_text("↑/↓ Select   A Open", 452.0, 34.0, 13.0, CHAT_MUTED);

    draw_rectangle(
        0.0,
        header_height,
        left_width,
        480.0 - header_height,
        CHAT_PANEL,
    );
    draw_rectangle(
        left_width - 1.0,
        header_height,
        1.0,
        480.0 - header_height,
        CHAT_BG,
    );

    let visible_rows = ((480.0 - header_height) / row_height).ceil() as usize;
    let last_start = visible_chats.len().saturating_sub(visible_rows);
    let first = app
        .selected_chat
        .saturating_sub(visible_rows / 2)
        .min(last_start);
    let last = (first + visible_rows).min(visible_chats.len());

    for visible_index in first..last {
        let Some(chat) = visible_chats
            .get(visible_index)
            .and_then(|index| app.chats.get(*index))
        else {
            continue;
        };
        let y = header_height + (visible_index - first) as f32 * row_height;
        let selected = visible_index == app.selected_chat;
        let current = chat.id == app.current_chat_id;
        if selected || current {
            draw_rounded_rect(
                7.0,
                y + 4.0,
                left_width - 14.0,
                row_height - 8.0,
                7.0,
                CHAT_PANEL_ALT,
            );
        }
        if selected {
            draw_rectangle(7.0, y + 12.0, 3.0, row_height - 24.0, CHAT_ACCENT);
        }

        let avatar_x = 37.0;
        let avatar_y = y + 37.0;
        let avatar_target = Rect::new(14.0, y + 14.0, 46.0, 46.0);
        let has_avatar = chat
            .avatar_file_id
            .and_then(|file_id| app.avatar_paths.get(&file_id))
            .is_some_and(|path| {
                app.photo_cache.draw_tdlib_avatar(Some(path), avatar_target) == PhotoStatus::Ready
            });
        if !has_avatar {
            draw_circle(avatar_x, avatar_y, 23.0, CHAT_ACCENT);
            let initial = chat
                .title
                .chars()
                .next()
                .unwrap_or('?')
                .to_uppercase()
                .to_string();
            let initial_width = measure_text(&initial, None, 16, 1.0).width;
            draw_text(
                &initial,
                avatar_x - initial_width / 2.0,
                avatar_y + 6.0,
                16.0,
                CHAT_TEXT,
            );
        }

        let title_x = 74.0;
        let title_width = left_width - title_x - 8.0;
        draw_dynamic_text(
            &fit_text(&chat.title, title_width, 16.0),
            title_x,
            y + 29.0,
            16.0,
            CHAT_TEXT,
            emoji_font,
        );
        if !chat.last_message_preview.is_empty() {
            draw_dynamic_text(
                &fit_text(&chat.last_message_preview, title_width, 12.0),
                title_x,
                y + 49.0,
                12.0,
                CHAT_MUTED,
                emoji_font,
            );
        } else if selected || current {
            draw_text(
                if current {
                    "Open conversation"
                } else {
                    "Press A to open"
                },
                title_x,
                y + 49.0,
                11.0,
                CHAT_MUTED,
            );
        }
    }

    if visible_chats.is_empty() {
        let status = if app.chats_loading {
            "Loading chats..."
        } else if !app.chat_search_query.trim().is_empty() {
            "No matching chats"
        } else {
            "No chats loaded"
        };
        draw_text(status, 16.0, header_height + 36.0, 15.0, CHAT_MUTED);
    }

    draw_conversation_pane(
        app,
        left_width,
        right_width,
        active_chat.as_ref(),
        emoji_font,
    );
}

fn draw_conversation_pane(
    app: &mut App,
    left_width: f32,
    pane_width: f32,
    active_chat: Option<&ChatSummary>,
    emoji_font: Option<&Font>,
) {
    let header_y = 56.0;
    let conversation_header_height = 64.0;
    let composer_height = 72.0;
    let composer_y = 480.0 - composer_height;

    if let Some(chat) = active_chat {
        let message_top = header_y + conversation_header_height;
        let message_bottom = composer_y;
        draw_rectangle(
            left_width,
            message_top,
            pane_width,
            message_bottom - message_top,
            CHAT_BG,
        );
        let layout = draw_messages(
            &app.messages,
            MessageRenderContext {
                audio_processes: &app.audio_processes,
                audio_position: app.audio_position,
                photo_paths: &app.photo_paths,
                media_paths: &app.media_paths,
                media_thumbnail_paths: &app.media_thumbnail_paths,
                photo_cache: &mut app.photo_cache,
                sticker_animation_cache: &mut app.sticker_animation_cache,
                pane_x: left_width,
                pane_width,
                message_top,
                message_bottom,
                scroll_offset: app.history_scroll_offset,
                focused_message_id: app.displayed_message_cursor_id,
                selected_message_ids: &app.selected_message_ids,
                emoji_font,
            },
        );
        app.history_max_scroll = layout.max_scroll;
        app.history_scroll_target = app.history_scroll_target.min(layout.max_scroll);
        app.history_scroll_offset = app.history_scroll_offset.min(layout.max_scroll);
        app.apply_history_stick_to_top(layout.max_scroll);
        app.message_positions = layout.positions;
        app.message_hitboxes = layout.hitboxes;
        if app
            .focused_message_id
            .is_some_and(|id| !app.message_positions.contains_key(&id))
        {
            app.focused_message_id = app.messages.last().map(|message| message.id);
            app.displayed_message_cursor_id = app.focused_message_id;
            app.message_cursor_target_id = None;
        }

        // Partially visible bubbles are drawn as whole rectangles. Repaint the
        // entire fixed top area so they cannot spill above the conversation pane.
        draw_rectangle(left_width, 0.0, pane_width, header_y, CHAT_BG);

        // Keep the fixed chat header above the scrolling message layer.
        draw_rectangle(
            left_width,
            header_y,
            pane_width,
            conversation_header_height,
            CHAT_HEADER,
        );
        let avatar_target = Rect::new(left_width + 12.0, header_y + 10.0, 42.0, 42.0);
        let avatar_ready = chat
            .avatar_file_id
            .and_then(|id| app.avatar_paths.get(&id))
            .is_some_and(|path| {
                app.photo_cache.draw_tdlib_avatar(Some(path), avatar_target) == PhotoStatus::Ready
            });
        if !avatar_ready {
            draw_circle(
                avatar_target.x + avatar_target.w / 2.0,
                avatar_target.y + avatar_target.h / 2.0,
                21.0,
                CHAT_ACCENT,
            );
            let initial = chat
                .title
                .chars()
                .next()
                .unwrap_or('?')
                .to_uppercase()
                .to_string();
            let initial_width = measure_text(&initial, None, 16, 1.0).width;
            draw_text(
                &initial,
                avatar_target.x + (avatar_target.w - initial_width) / 2.0,
                avatar_target.y + 27.0,
                16.0,
                CHAT_TEXT,
            );
        }
        draw_dynamic_text(
            &fit_text(&chat.title, pane_width - 72.0, 19.0),
            left_width + 62.0,
            header_y + 27.0,
            19.0,
            CHAT_TEXT,
            emoji_font,
        );
        draw_text(
            &if chat.username.is_empty() {
                "↑↓ focus · ←→ scroll · Y select".to_owned()
            } else {
                format!("@{}", chat.username)
            },
            left_width + 62.0,
            header_y + 49.0,
            12.0,
            CHAT_MUTED,
        );

        draw_rectangle(
            left_width,
            composer_y,
            pane_width,
            composer_height,
            CHAT_HEADER,
        );
        let input_x = left_width + 14.0;
        let input_y = composer_y + 15.0;
        let send_width = 58.0;
        let input_width = pane_width - 14.0 - 14.0 - send_width - 10.0;
        draw_rounded_rect(input_x, input_y, input_width, 42.0, 7.0, CHAT_PANEL_ALT);
        let draft = if app.message_draft.is_empty() {
            "Message..."
        } else {
            app.message_draft.as_str()
        };
        draw_dynamic_text(
            &fit_text(draft, input_width - 22.0, 15.0),
            input_x + 11.0,
            input_y + 27.0,
            15.0,
            if app.message_draft.is_empty() {
                CHAT_MUTED
            } else {
                CHAT_TEXT
            },
            emoji_font,
        );
        draw_rounded_rect(
            input_x + input_width + 10.0,
            input_y,
            send_width,
            42.0,
            7.0,
            CHAT_ACCENT,
        );
        draw_text(
            "Send",
            input_x + input_width + 19.0,
            input_y + 27.0,
            14.0,
            CHAT_TEXT,
        );
        if let Some(button) = app.history_load_more_rect() {
            let label = if app.history.loading {
                "Loading..."
            } else if app.history.error {
                "Retry"
            } else {
                "Load more"
            };
            draw_rounded_rect(
                button.x,
                button.y,
                button.w,
                button.h,
                7.0,
                Color::new(0.04, 0.05, 0.07, 0.94),
            );
            let label_width = measure_text(label, None, 12, 1.0).width;
            draw_text(
                label,
                button.x + (button.w - label_width) / 2.0,
                button.y + 8.0,
                12.0,
                CHAT_TEXT,
            );
        }
    } else {
        draw_rectangle(left_width, header_y, pane_width, 480.0 - header_y, CHAT_BG);
        let center_x = left_width + pane_width / 2.0;
        draw_text("Select a chat", center_x - 64.0, 222.0, 20.0, CHAT_TEXT);
        draw_text(
            "Use the D-pad to browse, then press A",
            center_x - 127.0,
            250.0,
            13.0,
            CHAT_MUTED,
        );
        draw_text(
            "to open the conversation.",
            center_x - 76.0,
            270.0,
            13.0,
            CHAT_MUTED,
        );
    }
}

struct MessageRenderContext<'a> {
    audio_processes: &'a std::collections::BTreeMap<i64, std::process::Child>,
    audio_position: f32,
    photo_paths: &'a BTreeMap<i64, PathBuf>,
    media_paths: &'a BTreeMap<i64, PathBuf>,
    media_thumbnail_paths: &'a BTreeMap<i64, PathBuf>,
    photo_cache: &'a mut PhotoCache,
    sticker_animation_cache: &'a mut crate::shared::media::animation_cache::AnimationCache,
    pane_x: f32,
    pane_width: f32,
    message_top: f32,
    message_bottom: f32,
    scroll_offset: f32,
    focused_message_id: Option<i64>,
    selected_message_ids: &'a BTreeSet<i64>,
    emoji_font: Option<&'a Font>,
}

#[derive(Default)]
struct MessageRenderLayout {
    max_scroll: f32,
    positions: BTreeMap<i64, MessagePosition>,
    hitboxes: Vec<MessageHitbox>,
}

fn draw_messages(
    messages: &[MessageSummary],
    context: MessageRenderContext<'_>,
) -> MessageRenderLayout {
    let MessageRenderContext {
        audio_processes,
        audio_position,
        photo_paths,
        media_paths,
        media_thumbnail_paths,
        photo_cache,
        sticker_animation_cache,
        pane_x,
        pane_width,
        message_top,
        message_bottom,
        scroll_offset,
        focused_message_id,
        selected_message_ids,
        emoji_font,
    } = context;
    let mut layout = MessageRenderLayout::default();
    if messages.is_empty() {
        draw_text(
            "No messages yet",
            pane_x + (pane_width - 106.0) / 2.0,
            message_top + (message_bottom - message_top) / 2.0,
            14.0,
            CHAT_MUTED,
        );
        return layout;
    }

    let max_bubble_width = (pane_width * 0.84).min(370.0);
    let text_size = 15.0;
    let text_width = max_bubble_width - 28.0;
    let photo_width = max_bubble_width.min(240.0);
    let photo_height = 128.0;
    let sticker_size = 128.0;
    let video_width = 184.0;
    let video_height = 104.0;
    let line_height = 19.0;
    let content_height = messages
        .iter()
        .map(|message| {
            message_bubble_height(
                message,
                text_width,
                photo_height,
                sticker_size,
                video_height,
                line_height,
            ) + 7.0
        })
        .sum::<f32>()
        - 7.0;
    let viewport_height = message_bottom - message_top;
    layout.max_scroll = (content_height - viewport_height).max(0.0);
    let scroll_offset = scroll_offset.clamp(0.0, layout.max_scroll);
    let mut bottom = message_bottom - 10.0 + scroll_offset;

    for message in messages.iter().rev() {
        let frame_media =
            message.is_sticker || message.is_video || message.is_video_note || message.is_animation;
        let media_width = if message.is_video {
            video_width
        } else {
            sticker_size
        };
        let media_height = if message.is_video {
            video_height
        } else {
            sticker_size
        };
        let mut lines = if message.is_voice
            || message.is_audio
            || ((message.is_photo || frame_media) && message.text.is_empty())
        {
            Vec::new()
        } else {
            wrap_text(&message.text, text_width, text_size)
        };
        if lines.len() > 5 {
            lines.truncate(5);
            if let Some(last) = lines.last_mut() {
                last.push_str("...");
                *last = fit_text(last, text_width, text_size);
            }
        }
        let content_width = lines
            .iter()
            .map(|line| measure_text(line, None, text_size as u16, 1.0).width)
            .fold(0.0_f32, f32::max);
        let bubble_width = (content_width + 28.0)
            .max(if message.is_photo {
                photo_width + 28.0
            } else if frame_media {
                media_width + 28.0
            } else {
                86.0
            })
            .max(if message.is_voice || message.is_audio {
                232.0
            } else {
                0.0
            })
            .max(if message.forwarded_from.is_empty() {
                0.0
            } else {
                160.0
            })
            .min(max_bubble_width);
        let caption_height = lines.len() as f32 * line_height;
        let photo_gap = if message.is_photo && !lines.is_empty() {
            7.0
        } else {
            0.0
        };
        let bubble_height = caption_height
            + if message.forwarded_from.is_empty() {
                0.0
            } else {
                16.0
            }
            + if message.is_photo {
                photo_height + photo_gap + 20.0
            } else if frame_media {
                media_height + 20.0
            } else if message.is_voice || message.is_audio {
                54.0
            } else {
                20.0
            };
        let top = bottom - bubble_height;
        layout.positions.insert(
            message.id,
            MessagePosition {
                top,
                height: bubble_height,
            },
        );
        let visible = top + bubble_height >= message_top && top <= message_bottom;

        let x = if message.is_outgoing {
            pane_x + pane_width - bubble_width - 12.0
        } else {
            pane_x + 12.0
        };
        if !visible {
            bottom = top - 7.0;
            continue;
        }
        let is_text_only = !message.is_photo
            && !message.is_sticker
            && !message.is_video
            && !message.is_video_note
            && !message.is_animation
            && !message.is_voice
            && !message.is_audio;
        if is_text_only {
            draw_rounded_rect(
                x,
                top,
                bubble_width,
                bubble_height,
                9.0,
                if message.is_outgoing {
                    CHAT_ACCENT_DARK
                } else {
                    CHAT_PANEL_ALT
                },
            );
        }
        layout.hitboxes.push(MessageHitbox {
            message_id: message.id,
            x,
            y: top,
            width: bubble_width,
            height: bubble_height,
            circle: false,
        });
        let mut text_y = top + 20.0;
        if !message.forwarded_from.is_empty() {
            draw_dynamic_text(
                &fit_text(&message.forwarded_from, bubble_width - 28.0, 12.0),
                x + 14.0,
                text_y,
                12.0,
                CHAT_MUTED,
                emoji_font,
            );
            text_y += 16.0;
        }
        if message.is_photo {
            let target = Rect::new(x + 14.0, text_y - 6.0, photo_width, photo_height);
            let placeholder = message
                .photo_file_id
                .and_then(|file_id| photo_paths.get(&file_id))
                .map(|path| {
                    match photo_cache.draw_tdlib_photo(Some(path.as_path()), true, target) {
                        PhotoStatus::Ready => None,
                        PhotoStatus::Pending => Some("Downloading photo..."),
                        _ => Some("Photo unavailable"),
                    }
                })
                .unwrap_or_else(|| {
                    Some(if message.photo_file_id.is_some() {
                        "Downloading photo..."
                    } else {
                        "Photo unavailable"
                    })
                });
            if let Some(label) = placeholder {
                draw_rounded_rect(target.x, target.y, target.w, target.h, 7.0, CHAT_PANEL);
                let label_width = measure_text(label, None, 13, 1.0).width;
                draw_text(
                    label,
                    target.x + (target.w - label_width) / 2.0,
                    target.y + target.h / 2.0 + 5.0,
                    13.0,
                    CHAT_MUTED,
                );
            }
            text_y += photo_height + photo_gap;
        }
        if frame_media {
            let target = Rect::new(x + 14.0, text_y - 6.0, media_width, media_height);
            let media_file_id = message
                .sticker_file_id
                .or(message.animation_file_id)
                .or(message.video_file_id)
                .or(message.video_note_file_id);
            let animated_sticker = message.is_animation
                || (message.is_sticker
                    && matches!(
                        message.sticker_format,
                        StickerFormat::Tgs | StickerFormat::Webm | StickerFormat::Gif
                    ));
            let animated = animated_sticker || message.is_video || message.is_video_note;
            let format = if message.is_animation {
                StickerFormat::Gif
            } else if message.is_sticker {
                message.sticker_format
            } else {
                StickerFormat::Webm
            };
            let animation_status = if animated {
                media_file_id
                    .map(|file_id| {
                        sticker_animation_cache.draw(
                            file_id,
                            media_paths.get(&file_id).map(PathBuf::as_path),
                            format,
                            target,
                            animated_sticker,
                            message.is_video_note,
                        )
                    })
                    .unwrap_or(AnimationStatus::Unavailable)
            } else {
                AnimationStatus::Unavailable
            };
            let thumbnail_status = message
                .thumbnail_file_id
                .and_then(|file_id| media_thumbnail_paths.get(&file_id))
                .map(|path| {
                    if message.is_video_note {
                        photo_cache.draw_tdlib_avatar(Some(path.as_path()), target)
                    } else {
                        photo_cache.draw_tdlib_photo(Some(path.as_path()), true, target)
                    }
                })
                .unwrap_or(PhotoStatus::Unavailable);
            let full_file_status = if animated {
                match animation_status {
                    AnimationStatus::Ready => PhotoStatus::Ready,
                    AnimationStatus::Pending => PhotoStatus::Pending,
                    AnimationStatus::Failed | AnimationStatus::Unavailable => {
                        PhotoStatus::Unavailable
                    }
                }
            } else {
                media_file_id
                    .and_then(|file_id| media_paths.get(&file_id))
                    .map(|path| photo_cache.draw_tdlib_photo(Some(path.as_path()), true, target))
                    .unwrap_or(PhotoStatus::Unavailable)
            };
            let has_visible_image =
                full_file_status == PhotoStatus::Ready || thumbnail_status == PhotoStatus::Ready;
            let placeholder = if has_visible_image {
                None
            } else if matches!(full_file_status, PhotoStatus::Pending) {
                Some(if message.is_video_note {
                    "Loading video note..."
                } else if animated {
                    "Loading sticker animation..."
                } else {
                    "Loading media..."
                })
            } else if message
                .sticker_file_id
                .or(message.video_file_id)
                .or(message.video_note_file_id)
                .is_some_and(|file_id| !media_paths.contains_key(&file_id))
            {
                Some(if message.is_video_note {
                    "Downloading video note..."
                } else if animated {
                    "Downloading sticker animation..."
                } else {
                    "Downloading video..."
                })
            } else if media_file_id.is_some() {
                Some(if message.is_video_note {
                    "Video note unavailable"
                } else if message.is_video {
                    "Video unavailable"
                } else if animated {
                    "Animated sticker unavailable"
                } else {
                    "Sticker unavailable"
                })
            } else if message.sticker_emoji.is_empty() {
                Some("Sticker")
            } else {
                Some(message.sticker_emoji.as_str())
            };
            if let Some(label) = placeholder {
                if message.is_video_note {
                    draw_circle(
                        target.x + target.w / 2.0,
                        target.y + target.h / 2.0,
                        target.w / 2.0,
                        CHAT_PANEL,
                    );
                } else {
                    draw_rounded_rect(target.x, target.y, target.w, target.h, 7.0, CHAT_PANEL);
                }
                let label_width = measure_text(label, None, 13, 1.0).width;
                draw_dynamic_text(
                    label,
                    target.x + (target.w - label_width) / 2.0,
                    target.y + target.h / 2.0 + 5.0,
                    13.0,
                    CHAT_MUTED,
                    emoji_font,
                );
            }
            if message.is_video_note {
                if let Some(duration) = message.video_note_duration {
                    let label = format!("{}:{:02}", duration / 60, duration % 60);
                    draw_text(
                        &label,
                        target.x + target.w - 34.0,
                        target.y + target.h - 7.0,
                        11.0,
                        WHITE,
                    );
                }
            }
            text_y += media_height;
        }
        if message.is_voice || message.is_audio {
            let label = if message.is_voice {
                "▶ Voice message"
            } else {
                "▶ Audio"
            };
            let duration = message
                .voice_duration
                .or(message.audio_duration)
                .unwrap_or(0);
            let file_id = message
                .voice_file_id
                .or(message.audio_file_id);
            let playing = file_id
                .map(|id| audio_processes.contains_key(&id))
                .unwrap_or(false);
            let progress = if duration > 0 {
                audio_position.min(duration as f32) / duration as f32
            } else {
                0.0
            };
            let wave_x = x + 14.0;
            let wave_y = text_y - 10.0;
            let wave_w = 204.0;
            let wave_h = 34.0;
            draw_rounded_rect(wave_x, wave_y, wave_w, wave_h, 7.0, CHAT_PANEL_ALT);
            draw_text(label, wave_x + 10.0, wave_y + 6.0, 12.0, CHAT_TEXT);
            // Sound wave visualization
            let wave_bottom = wave_y + wave_h - 8.0;
            let bar_count = 12;
            let bar_w = 3.0;
            let bar_gap = 4.0;
            for i in 0..bar_count {
                let bar_x = wave_x + 10.0 + i as f32 * (bar_w + bar_gap);
                let height = if i % 3 == 0 { 6.0 } else if i % 3 == 1 { 10.0 } else { 4.0 };
                let bar_color = if playing {
                    if i % 2 == 0 { CHAT_ACCENT } else { CHAT_MUTED }
                } else {
                    CHAT_MUTED
                };
                draw_rectangle(bar_x, wave_bottom - height, bar_w, height, bar_color);
            }
            // Progress bar
            if duration > 0 {
                let prog_y = wave_y + wave_h + 2.0;
                let prog_h = 3.0;
                draw_rectangle(wave_x, prog_y, wave_w, prog_h, Color::new(0.20, 0.26, 0.34, 1.0));
                let fill_w = wave_w * progress;
                if fill_w > 0.0 {
                    draw_rectangle(wave_x, prog_y, fill_w, prog_h, CHAT_ACCENT);
                }
                draw_text(
                    &format!("{}:{:02}", duration / 60, duration % 60),
                    wave_x + wave_w - 30.0,
                    wave_y + 6.0,
                    11.0,
                    CHAT_MUTED,
                );
                let current_secs = audio_position as i64;
                draw_text(
                    &format!("{}:{:02}", current_secs / 60, current_secs % 60),
                    wave_x + 10.0,
                    prog_y + prog_h + 1.0,
                    10.0,
                    CHAT_MUTED,
                );
            } else {
                draw_text(
                    &format!("{}:{:02}", duration / 60, duration % 60),
                    wave_x + wave_w - 30.0,
                    wave_y + 6.0,
                    11.0,
                    CHAT_MUTED,
                );
            }
            text_y += 34.0 + if duration > 0 { 14.0 } else { 0.0 };
        }
        for (line_index, line) in lines.iter().enumerate() {
            draw_dynamic_text(
                line,
                x + 14.0,
                text_y + line_index as f32 * line_height,
                text_size,
                CHAT_TEXT,
                emoji_font,
            );
        }
        let mut button_index = 0;
        if !message.reaction_emoji.is_empty() {
            draw_dynamic_text(
                &message.reaction_emoji,
                x + 14.0,
                text_y + lines.len() as f32 * line_height + 2.0,
                14.0,
                CHAT_MUTED,
                emoji_font,
            );
        }
        for button in &message.inline_buttons {
            let btn_y = text_y + lines.len() as f32 * line_height + 2.0 + button_index as f32 * 16.0;
            draw_rounded_rect(
                x + 14.0,
                btn_y,
                120.0,
                14.0,
                3.0,
                CHAT_PANEL_ALT,
            );
            draw_text(
                &button.text,
                x + 20.0,
                btn_y + 2.0,
                12.0,
                CHAT_TEXT,
            );
            button_index += 1;
        }
        if selected_message_ids.contains(&message.id) {
            draw_outline(
                x - 2.0,
                top - 2.0,
                bubble_width + 4.0,
                bubble_height + 4.0,
                CHAT_ACCENT,
                2.0,
            );
        }
        if focused_message_id == Some(message.id) {
            draw_outline(
                x - 3.0,
                top - 3.0,
                bubble_width + 6.0,
                bubble_height + 6.0,
                if selected_message_ids.contains(&message.id) {
                    Color::new(0.98, 0.78, 0.33, 1.0)
                } else {
                    CHAT_ACCENT
                },
                2.0,
            );
        }
        bottom = top - 7.0;
    }
    layout
}

fn message_bubble_height(
    message: &MessageSummary,
    text_width: f32,
    photo_height: f32,
    sticker_size: f32,
    video_height: f32,
    line_height: f32,
) -> f32 {
    let frame_media =
        message.is_sticker || message.is_video || message.is_video_note || message.is_animation;
    let mut lines = if message.is_voice
        || message.is_audio
        || ((message.is_photo || frame_media) && message.text.is_empty())
    {
        Vec::new()
    } else {
        wrap_text(&message.text, text_width, 15.0)
    };
    lines.truncate(5);
    let photo_gap = if message.is_photo && !lines.is_empty() {
        7.0
    } else {
        0.0
    };
    lines.len() as f32 * line_height
        + if message.forwarded_from.is_empty() {
            0.0
        } else {
            16.0
        }
        + if !message.reaction_emoji.is_empty() {
            18.0
        } else {
            0.0
        }
        + if !message.inline_buttons.is_empty() {
            16.0 * message.inline_buttons.len() as f32
        } else {
            0.0
        }
        + if message.is_photo {
            photo_height + photo_gap + 20.0
        } else if frame_media {
            (if message.is_video {
                video_height
            } else {
                sticker_size
            }) + 20.0
        } else if message.is_voice || message.is_audio {
            68.0
        } else {
            20.0
        }
}

fn draw_dynamic_text(
    text: &str,
    x: f32,
    y: f32,
    font_size: f32,
    color: Color,
    emoji_font: Option<&Font>,
) {
    if let Some(emoji_font) = emoji_font {
        crate::shared::lib::emoji::draw_mixed_text(text, x, y, font_size as u16, color, emoji_font);
    } else {
        draw_text(text, x, y, font_size, color);
    }
}

fn draw_rounded_rect(x: f32, y: f32, width: f32, height: f32, radius: f32, color: Color) {
    let radius = radius.min(width / 2.0).min(height / 2.0);
    draw_rectangle(x + radius, y, width - radius * 2.0, height, color);
    draw_rectangle(x, y + radius, width, height - radius * 2.0, color);
    for (cx, cy) in [
        (x + radius, y + radius),
        (x + width - radius, y + radius),
        (x + radius, y + height - radius),
        (x + width - radius, y + height - radius),
    ] {
        draw_circle(cx, cy, radius, color);
    }
}

fn draw_outline(x: f32, y: f32, width: f32, height: f32, color: Color, stroke: f32) {
    draw_rectangle(x, y, width, stroke, color);
    draw_rectangle(x, y + height - stroke, width, stroke, color);
    draw_rectangle(x, y + stroke, stroke, height - stroke * 2.0, color);
    draw_rectangle(
        x + width - stroke,
        y + stroke,
        stroke,
        height - stroke * 2.0,
        color,
    );
}

fn fit_text(text: &str, max_width: f32, font_size: f32) -> String {
    if measure_text(text, None, font_size as u16, 1.0).width <= max_width {
        return text.to_owned();
    }
    let mut fitted = text.to_owned();
    while !fitted.is_empty()
        && measure_text(&format!("{fitted}…"), None, font_size as u16, 1.0).width > max_width
    {
        fitted.pop();
    }
    format!("{fitted}…")
}

fn wrap_text(text: &str, max_width: f32, font_size: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();

    for word in text.split_whitespace() {
        let candidate = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if measure_text(&candidate, None, font_size as u16, 1.0).width <= max_width {
            line = candidate;
        } else {
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            if measure_text(word, None, font_size as u16, 1.0).width <= max_width {
                line = word.to_owned();
            } else {
                for character in word.chars() {
                    let candidate = format!("{line}{character}");
                    if !line.is_empty()
                        && measure_text(&candidate, None, font_size as u16, 1.0).width > max_width
                    {
                        lines.push(std::mem::take(&mut line));
                    }
                    line.push(character);
                }
            }
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn draw_diagnostics(app: &App) {
    draw_header("Runtime diagnostics", "F3: return to chats");

    let lines = [
        format!("Measured FPS: {}", app.metrics.fps()),
        format!("Frame time: {:.2} ms", app.metrics.frame_time_ms()),
        format!("Update + draw work: {:.3} ms", app.metrics.work_time_ms()),
        format!("Uptime: {} s", app.metrics.uptime_seconds()),
        format!("Loaded chat count: {}", app.chat_count),
        "Memory RSS: not available in this first cross-platform build".to_owned(),
        "Linux joystick input active; keyboard/mouse input unavailable".to_owned(),
    ];

    for (index, line) in lines.iter().enumerate() {
        let y = 104.0 + index as f32 * 38.0;
        draw_text(line, 24.0, y, 19.0, if index < 3 { ACCENT } else { WHITE });
    }

    draw_text(
        "These are prototype measurements, not a comparison against LÖVE.",
        24.0,
        420.0,
        13.0,
        MUTED,
    );
}

fn draw_profile(app: &mut App) {
    draw_rectangle(0.0, 0.0, 640.0, 480.0, CHAT_BG);
    draw_header("Profile", "B Back  ←→ Category  ↑/↓ Scroll");
    let chat = app
        .profile_chat_id
        .and_then(|id| app.chats.iter().find(|chat| chat.id == id))
        .cloned();
    if let Some(chat) = chat {
        let target = Rect::new(260.0, 104.0, 120.0, 120.0);
        let ready = chat
            .avatar_file_id
            .and_then(|id| app.avatar_paths.get(&id))
            .is_some_and(|path| {
                app.photo_cache.draw_tdlib_avatar(Some(path), target) == PhotoStatus::Ready
            });
        if !ready {
            draw_circle(320.0, 164.0, 60.0, CHAT_ACCENT);
        }
        draw_text(
            &fit_text(&chat.title, 500.0, 22.0),
            70.0,
            270.0,
            22.0,
            CHAT_TEXT,
        );
        let username = if chat.username.is_empty() {
            "Username unavailable".to_owned()
        } else {
            format!("@{}", chat.username)
        };
        draw_text(&username, 70.0, 302.0, 16.0, CHAT_MUTED);
        draw_text(
            &format!("Chat ID: {}", chat.id),
            70.0,
            332.0,
            13.0,
            CHAT_MUTED,
        );
    }

    // Profile media categories
    let categories = [
        ("photos", "Photos"),
        ("videos", "Videos"),
        ("files", "Files"),
        ("links", "Links"),
        ("music", "Music"),
        ("voice", "Voice"),
    ];
    for (index, (_, label)) in categories.iter().enumerate() {
        let x = 16.0 + index as f32 * 100.0;
        let selected = app.profile_category == *categories[index].0;
        draw_rounded_rect(
            x,
            216.0,
            94.0,
            26.0,
            5.0,
            if selected { CHAT_ACCENT } else { CHAT_PANEL_ALT },
        );
        draw_text(label, x + 8.0, 221.0, 11.0, CHAT_TEXT);
    }

    let messages = &app.profile_media_messages;
    let list_y = 254.0;
    let list_h = 480.0 - list_y - 42.0;
    draw_rectangle(12.0, list_y, 616.0, list_h, PANEL);
    if messages.is_empty() {
        draw_text(
            &format!("No {} in this chat", app.profile_category),
            24.0,
            list_y + 20.0,
            14.0,
            CHAT_MUTED,
        );
    } else {
        let row_h = 44.0;
        let visible = ((list_h - 8.0) / row_h).floor() as usize;
        let start = app.profile_media_scroll;
        let end = (start + visible).min(messages.len());
        for idx in start..end {
            let row_y = list_y + 6.0 + (idx - start) as f32 * row_h;
            let message = &messages[idx];
            draw_text(
                &fit_text(&message.text, 520.0, 13.0),
                68.0,
                row_y + 4.0,
                13.0,
                CHAT_TEXT,
            );
            draw_rectangle(68.0, row_y + row_h - 1.0, 572.0, 1.0, CHAT_PANEL_ALT);
        }
    }
    draw_text(
        "←/→ — categories   ↑/↓ — scroll",
        24.0,
        452.0,
        12.0,
        CHAT_MUTED,
    );
}

fn draw_attachments(app: &App) {
    draw_rectangle(0.0, 0.0, 640.0, 480.0, CHAT_BG);
    draw_header("Chat attachments", "B Back  ←→ Category  A Open");
    let categories = ["Photos & video", "Files", "Voice & audio"];
    for (index, label) in categories.iter().enumerate() {
        let x = 14.0 + index as f32 * 205.0;
        draw_rounded_rect(
            x,
            76.0,
            194.0,
            38.0,
            6.0,
            if app.attachment_filter.index() == index {
                CHAT_ACCENT
            } else {
                CHAT_PANEL_ALT
            },
        );
        draw_text(label, x + 12.0, 100.0, 14.0, CHAT_TEXT);
    }
    if app.attachment_messages.is_empty() {
        draw_text(
            "Press A to load this category",
            188.0,
            226.0,
            15.0,
            CHAT_MUTED,
        );
    } else {
        for (index, message) in app.attachment_messages.iter().take(9).enumerate() {
            let y = 132.0 + index as f32 * 36.0;
            if index == app.attachment_selected {
                draw_rounded_rect(14.0, y, 612.0, 32.0, 5.0, CHAT_PANEL_ALT);
            }
            draw_text(
                &fit_text(&message.text, 570.0, 14.0),
                26.0,
                y + 22.0,
                14.0,
                CHAT_TEXT,
            );
        }
    }
}

pub fn draw_auth(app: &App) {
    draw_header("Telegram authorization", &app.worker_status);
    if app.qr_width > 0 && !app.qr_colors.is_empty() {
        let box_size = 280.0;
        let margin = 20.0;
        let size = box_size as usize / app.qr_width;
        let rendered = size * app.qr_width;
        let offset_x = (640.0 - rendered as f32) / 2.0;
        let offset_y = 82.0 + (box_size - rendered as f32) / 2.0;
        draw_rectangle(
            offset_x - margin,
            offset_y - margin,
            rendered as f32 + margin * 2.0,
            rendered as f32 + margin * 2.0,
            WHITE,
        );
        for y in 0..app.qr_width {
            for x in 0..app.qr_width {
                if app.qr_colors[y * app.qr_width + x] {
                    draw_rectangle(
                        offset_x + x as f32 * size as f32,
                        offset_y + y as f32 * size as f32,
                        size as f32,
                        size as f32,
                        BLACK,
                    );
                }
            }
        }
        draw_text(
            "Scan with Telegram  |  Settings > Devices > Link Desktop Device",
            28.0,
            403.0,
            13.0,
            WHITE,
        );
        draw_text(&app.auth_hint, 28.0, 427.0, 13.0, ACCENT);
        draw_text("Esc: back", 28.0, 454.0, 12.0, MUTED);
        return;
    }

    draw_rectangle(32.0, 100.0, 576.0, 230.0, PANEL);
    draw_text(&app.auth_hint, 56.0, 145.0, 20.0, WHITE);
    if matches!(
        app.auth_prompt,
        AuthPrompt::Phone | AuthPrompt::Code | AuthPrompt::Password
    ) {
        let (label, placeholder) = match app.auth_prompt {
            AuthPrompt::Phone => ("Phone number", "+1 555 000 0000"),
            AuthPrompt::Code => ("Login code", "Enter the code from Telegram"),
            AuthPrompt::Password => ("2FA password", "Enter your password"),
            _ => unreachable!(),
        };
        draw_text(label, 56.0, 187.0, 14.0, MUTED);
        draw_rounded_rect(54.0, 199.0, 532.0, 42.0, 6.0, CHAT_PANEL_ALT);
        let visible_input = if app.auth_prompt == AuthPrompt::Password {
            "•".repeat(app.auth_input.chars().count())
        } else {
            app.auth_input.clone()
        };
        draw_text(
            if visible_input.is_empty() {
                placeholder
            } else {
                &visible_input
            },
            66.0,
            226.0,
            15.0,
            if visible_input.is_empty() {
                MUTED
            } else {
                CHAT_TEXT
            },
        );
        draw_text(
            "A: submit   Select: keyboard   X: use QR",
            56.0,
            276.0,
            13.0,
            ACCENT,
        );
        draw_text("B: back", 56.0, 304.0, 13.0, MUTED);
        return;
    }
    if app.auth_prompt == AuthPrompt::Qr {
        draw_text("Waiting for a QR login link...", 56.0, 194.0, 15.0, MUTED);
        draw_text("B/Esc: return", 56.0, 242.0, 13.0, ACCENT);
        return;
    }
    draw_text(
        "Desktop: configure TG_API_ID and TG_API_HASH.",
        56.0,
        190.0,
        14.0,
        MUTED,
    );
    draw_text(
        "Device: use the private Telegram config.",
        56.0,
        220.0,
        14.0,
        MUTED,
    );
    draw_text(
        "The prototype never copies or logs credentials.",
        56.0,
        250.0,
        14.0,
        MUTED,
    );
    draw_text("B/Esc: return to chats", 56.0, 298.0, 13.0, ACCENT);
}

fn draw_sticker_set_viewer(app: &mut App, _emoji_font: Option<&Font>) {
    let Some(viewer) = app.sticker_set_viewer.as_ref() else {
        return;
    };
    draw_header(&viewer.title, "↑/↓/←/→ select   A send   B back");
    let stickers = &viewer.stickers;
    if stickers.is_empty() {
        draw_text("Loading sticker pack...", 24.0, 120.0, 16.0, CHAT_MUTED);
        return;
    }
    let columns = 5;
    let cell_w = 104.0;
    let cell_h = 104.0;
    let gap = 12.0;
    let start_x = 16.0;
    let start_y = 76.0;
    let rows_visible = 4;
    let scroll = viewer.scroll.min(stickers.len().saturating_sub(columns * rows_visible));
    for (index, sticker) in stickers.iter().enumerate().skip(scroll * columns).take(columns * rows_visible) {
        let row = (index - scroll * columns) / columns;
        let col = (index - scroll * columns) % columns;
        let x = start_x + col as f32 * (cell_w + gap);
        let y = start_y + row as f32 * (cell_h + gap);
        let selected = index == viewer.focus;
        if index >= scroll * columns && index < (scroll + rows_visible) * columns {
            draw_rounded_rect(
                x,
                y,
                cell_w,
                cell_h,
                7.0,
                if selected { CHAT_ACCENT } else { CHAT_PANEL_ALT },
            );
            if let Some(path) = app.media_paths.get(&sticker.file_id) {
                let target = Rect::new(x + 8.0, y + 8.0, cell_w - 16.0, cell_h - 16.0);
                let _ = app.photo_cache.draw_tdlib_photo(Some(path.as_path()), true, target);
            }
            if selected {
                draw_outline(x - 2.0, y - 2.0, cell_w + 4.0, cell_h + 4.0, CHAT_ACCENT, 2.0);
            }
            draw_text(
                &sticker.emoji,
                x + cell_w / 2.0 - 8.0,
                y + cell_h - 16.0,
                14.0,
                CHAT_TEXT,
            );
        }
    }
    draw_text(
        &format!("{} / {}", viewer.focus + 1, stickers.len()),
        24.0,
        444.0,
        14.0,
        CHAT_MUTED,
    );
}

fn draw_settings(app: &App) {
    draw_header("Settings", "↑/↓ select  ←/→ change  A activate  B back");
    let items: Vec<(String, String)> = vec![
        ("Exit application".to_owned(), "".to_owned()),
        ("Open profile".to_owned(), "".to_owned()),
        (
            format!("Theme: {}", app.theme),
            if app.theme == "dark" { "dark".to_owned() } else { "light".to_owned() },
        ),
        (
            format!("Chat wallpaper: {}", app.wallpaper),
            app.wallpaper.clone(),
        ),
        ("Minimize to muOS menu".to_owned(), "".to_owned()),
        (
            format!("Performance: {}", app.performance_mode),
            app.performance_mode.clone(),
        ),
        (
            format!("Autoplay videos: {}", if app.autoplay_videos { "On" } else { "Off" }),
            if app.autoplay_videos { "On".to_owned() } else { "Off".to_owned() },
        ),
        (
            format!("Autoplay stickers: {}", if app.autoplay_animated_stickers { "On" } else { "Off" }),
            if app.autoplay_animated_stickers { "On".to_owned() } else { "Off".to_owned() },
        ),
        (
            format!("Autoplay animated: {}", if app.autoplay_animated { "On" } else { "Off" }),
            if app.autoplay_animated { "On".to_owned() } else { "Off".to_owned() },
        ),
        (
            format!("Autoplay images: {}", if app.autoplay_images { "On" } else { "Off" }),
            if app.autoplay_images { "On".to_owned() } else { "Off".to_owned() },
        ),
        (
            format!("Autoplay circles: {}", if app.autoplay_circles { "On" } else { "Off" }),
            if app.autoplay_circles { "On".to_owned() } else { "Off".to_owned() },
        ),
        (
            format!("Autoload media: {}", if app.autoload { "On" } else { "Off" }),
            if app.autoload { "On".to_owned() } else { "Off".to_owned() },
        ),
        (format!("VSync: {}", if app.vsync { "On" } else { "Off" }), if app.vsync { "On".to_owned() } else { "Off".to_owned() }),
        (format!("Mouse cursor: {}", if app.show_mouse_cursor { "On" } else { "Off" }), if app.show_mouse_cursor { "On".to_owned() } else { "Off".to_owned() }),
        (format!("ABXY layout: {}", app.abxy_layout), app.abxy_layout.clone()),
        (format!("VPN / Proxy: {}", if app.vpn_enabled { "On" } else { "Off" }), if app.vpn_enabled { "On".to_owned() } else { "Off".to_owned() }),
        ("Refresh messages".to_owned(), "".to_owned()),
        ("Add account".to_owned(), "".to_owned()),
        ("Update from GitHub".to_owned(), "".to_owned()),
        ("Logout".to_owned(), "".to_owned()),
        ("Delete account".to_owned(), "".to_owned()),
    ];
    let item_h = 34.0;
    let start_y = 74.0;
    let max_visible = 9;
    let total = items.len();
    let last_start = total.saturating_sub(max_visible);
    let first = app
        .settings_selected
        .saturating_sub(max_visible / 2)
        .min(last_start)
        .max(app.settings_selected.saturating_sub(max_visible - 1));
    for (idx, (label, value)) in items.iter().enumerate().skip(first).take(max_visible) {
        let display_idx = idx - first;
        let y = start_y + display_idx as f32 * (item_h + 12.0);
        let selected = idx == app.settings_selected;
        draw_rectangle(
            40.0,
            y,
            560.0,
            item_h,
            if selected { ACCENT } else { PANEL },
        );
        draw_text(label, 54.0, y + 6.0, 14.0, if selected { WHITE } else { CHAT_TEXT });
        if !value.is_empty() {
            draw_text(value, 480.0, y + 6.0, 13.0, MUTED);
        }
    }
    draw_text(
        "↑/↓ select  ←/→ change  A activate  B back",
        24.0,
        452.0,
        12.0,
        MUTED,
    );
}

pub fn draw_controls(_app: &App) {
    draw_header("Controls", "Select: close controls");
    let lines = [
        "D-pad or left stick: navigate",
        "A: select",
        "B: back",
        "X: chat search",
        "Y: select message / switch keyboard layout",
        "Left / Right in chat: scroll history",
        "Start: settings",
        "Select in chat/search: virtual keyboard",
        "F1 on PC: runtime diagnostics",
    ];
    for (index, line) in lines.iter().enumerate() {
        draw_text(
            line,
            32.0,
            104.0 + index as f32 * 44.0,
            17.0,
            if index == 0 { ACCENT } else { WHITE },
        );
    }
}
