use macroquad::prelude::*;

use crate::app::{App, Screen};

const BG: Color = Color::new(0.055, 0.065, 0.085, 1.0);
const PANEL: Color = Color::new(0.10, 0.12, 0.15, 1.0);
const ACCENT: Color = Color::new(0.30, 0.68, 0.92, 1.0);
const MUTED: Color = Color::new(0.58, 0.63, 0.70, 1.0);

pub fn draw(app: &App) {
    clear_background(BG);

    match app.screen {
        Screen::Chats => draw_chat_stress_screen(app),
        Screen::Diagnostics => draw_diagnostics(app),
    }
}

fn draw_header(title: &str, subtitle: &str) {
    draw_rectangle(0.0, 0.0, 640.0, 64.0, PANEL);
    draw_text(title, 20.0, 29.0, 23.0, WHITE);
    draw_text(subtitle, 20.0, 50.0, 13.0, MUTED);
}

fn draw_chat_stress_screen(app: &App) {
    draw_header(
        "TGmuOS Native",
        "Rust + Macroquad prototype  |  F3: diagnostics",
    );

    let row_height = 54.0;
    let visible_rows = 7usize;
    let first = app.selected_chat.saturating_sub(visible_rows / 2);
    let last = (first + visible_rows).min(app.chat_count);

    for index in first..last {
        let y = 78.0 + (index - first) as f32 * row_height;
        let selected = index == app.selected_chat;

        if selected {
            draw_rectangle(
                12.0,
                y - 5.0,
                616.0,
                48.0,
                Color::new(0.13, 0.24, 0.32, 1.0),
            );
            draw_rectangle(12.0, y - 5.0, 3.0, 48.0, ACCENT);
        }

        draw_circle(38.0, y + 17.0, 17.0, Color::new(0.20, 0.31, 0.40, 1.0));
        let initials = format!("{:02}", (index + 1) % 100);
        draw_text(&initials, 26.0, y + 22.0, 13.0, WHITE);

        draw_text(
            &format!("Test chat #{:03}", index + 1),
            66.0,
            y + 13.0,
            17.0,
            WHITE,
        );
        draw_text(
            "Synthetic preview message for scrolling benchmark",
            66.0,
            y + 33.0,
            12.0,
            MUTED,
        );
        draw_text("12:34", 565.0, y + 13.0, 12.0, MUTED);
    }

    draw_rectangle(0.0, 448.0, 640.0, 32.0, PANEL);
    draw_text(
        &format!(
            "Chat {}/{}  |  Arrows/WASD: navigate  |  F3: metrics",
            app.selected_chat + 1,
            app.chat_count
        ),
        16.0,
        469.0,
        13.0,
        MUTED,
    );
}

fn draw_diagnostics(app: &App) {
    draw_header("Runtime diagnostics", "F3: return to synthetic chat list");

    let lines = [
        format!("Measured FPS: {}", app.metrics.fps()),
        format!("Frame time: {:.2} ms", app.metrics.frame_time_ms()),
        format!("Update + draw work: {:.3} ms", app.metrics.work_time_ms()),
        format!("Uptime: {} s", app.metrics.uptime_seconds()),
        format!("Synthetic chat count: {}", app.chat_count),
        "Memory RSS: not available in this first cross-platform build".to_owned(),
        "Gamepad: not wired yet; keyboard input is active".to_owned(),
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
