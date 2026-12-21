use macroquad::prelude::*;

use crate::app::Input;

// Keyboard bindings make the first prototype testable on a desktop. The
// physical gamepad mapping will be added after validating the target backend.
pub fn read() -> Input {
    Input {
        up: is_key_pressed(KeyCode::Up) || is_key_pressed(KeyCode::W),
        down: is_key_pressed(KeyCode::Down) || is_key_pressed(KeyCode::S),
        left: is_key_pressed(KeyCode::Left) || is_key_pressed(KeyCode::A),
        right: is_key_pressed(KeyCode::Right) || is_key_pressed(KeyCode::D),
        confirm: is_key_pressed(KeyCode::Enter) || is_key_pressed(KeyCode::Space),
        back: is_key_pressed(KeyCode::Escape) || is_key_pressed(KeyCode::Backspace),
        toggle_diagnostics: is_key_pressed(KeyCode::F3),
    }
}
