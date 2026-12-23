#[derive(Debug, Clone, Default)]
pub struct Input {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    pub toggle_diagnostics: bool,
    pub select: bool,
    pub back: bool,
    pub backspace: bool,
    pub chat_menu: bool,
    pub settings: bool,
    pub controls: bool,
    pub send: bool,
    pub toggle_controller_debug: bool,
    pub toggle_keyboard_layout: bool,
    pub keyboard_page_previous: bool,
    pub keyboard_page_next: bool,
    pub toggle_fullscreen_mode: bool,
    pub mouse_position: (f32, f32),
    pub mouse_pressed: bool,
    pub mouse_wheel: (f32, f32),
    pub text: String,
}

// The muOS target uses the kernel joystick interface without initializing a
// windowing or video subsystem.
pub fn read() -> Input {
    let gamepad = read_gamepad();

    Input {
        up: gamepad.up,
        down: gamepad.down,
        left: gamepad.left,
        right: gamepad.right,
        toggle_diagnostics: gamepad.toggle_diagnostics,
        toggle_controller_debug: gamepad.toggle_controller_debug,
        toggle_keyboard_layout: gamepad.toggle_keyboard_layout,
        keyboard_page_previous: gamepad.keyboard_page_previous,
        keyboard_page_next: gamepad.keyboard_page_next,
        toggle_fullscreen_mode: gamepad.toggle_fullscreen_mode,
        select: gamepad.select,
        back: gamepad.back,
        backspace: false,
        chat_menu: gamepad.chat_menu,
        settings: gamepad.settings,
        controls: gamepad.controls,
        send: gamepad.select,
        mouse_position: (0.0, 0.0),
        mouse_pressed: false,
        mouse_wheel: (0.0, 0.0),
        text: String::new(),
    }
}

#[derive(Debug, Default)]
struct GamepadActions {
    up: bool,
    down: bool,
    left: bool,
    right: bool,
    select: bool,
    back: bool,
    toggle_controller_debug: bool,
    toggle_keyboard_layout: bool,
    keyboard_page_previous: bool,
    keyboard_page_next: bool,
    toggle_fullscreen_mode: bool,
    chat_menu: bool,
    settings: bool,
    controls: bool,
    toggle_diagnostics: bool,
}

fn map_gamepad_button(button: u8) -> GamepadActions {
    let mut actions = GamepadActions::default();
    match button {
        0 => actions.select = true,                 // A
        1 => actions.back = true,                   // B
        2 => actions.chat_menu = true,              // X
        3 => actions.toggle_keyboard_layout = true, // Y cycles keyboard layout
        4 => {
            actions.left = true;
            actions.keyboard_page_previous = true;
        }
        5 => {
            actions.right = true;
            actions.keyboard_page_next = true;
        }
        6 => actions.controls = true, // Select: guide/keyboard
        7 => actions.settings = true, // Start
        8 => actions.up = true,       // left trigger
        9 => actions.toggle_fullscreen_mode = true, // R2
        10 => actions.toggle_controller_debug = true, // left-stick click
        11 => actions.up = true,      // d-pad up
        12 => actions.down = true,    // d-pad down
        13 => actions.left = true,    // d-pad left
        14 => actions.right = true,   // d-pad right
        _ => {}
    }
    actions
}

#[cfg(target_os = "linux")]
mod linux_gamepad {
    use super::{map_gamepad_button, GamepadActions};
    use std::fs::{File, OpenOptions};
    use std::io::{self, Read};
    use std::os::unix::fs::OpenOptionsExt;
    use std::time::{Duration, Instant};

    const AXIS_THRESHOLD: i16 = 16_000;

    #[derive(Default)]
    struct State {
        buttons: [bool; 32],
        axes: [i16; 8],
    }

    pub(super) struct Reader {
        file: Option<File>,
        state: State,
        retry_at: Instant,
    }

    impl Default for Reader {
        fn default() -> Self {
            Self {
                file: None,
                state: State::default(),
                retry_at: Instant::now(),
            }
        }
    }

    impl Reader {
        pub(super) fn poll(&mut self) -> GamepadActions {
            if self.file.is_none() {
                self.connect();
            }
            let mut actions = GamepadActions::default();
            let Some(file) = self.file.as_mut() else {
                return actions;
            };

            let mut event = [0u8; 8];
            loop {
                match file.read(&mut event) {
                    Ok(8) => {
                        let event_type = event[6] & 0x7f;
                        let is_initial_state = event[6] & 0x80 != 0;
                        let number = event[7];
                        let value = i16::from_le_bytes([event[4], event[5]]);
                        if event_type == 1 && number < self.state.buttons.len() as u8 {
                            let pressed = value != 0;
                            if pressed && !is_initial_state && !self.state.buttons[number as usize]
                            {
                                merge(&mut actions, map_gamepad_button(number));
                            }
                            self.state.buttons[number as usize] = pressed;
                        } else if event_type == 2 && number < self.state.axes.len() as u8 {
                            let previous = self.state.axes[number as usize];
                            self.state.axes[number as usize] = value;
                            let previous_pressed = axis_actions(number, previous);
                            let current_pressed = axis_actions(number, value);
                            if !is_initial_state {
                                merge_new_axes(&mut actions, previous_pressed, current_pressed);
                            }
                        }
                    }
                    Ok(_) => {
                        self.file = None;
                        self.state = State::default();
                        break;
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                    Err(_) => {
                        self.file = None;
                        self.state = State::default();
                        break;
                    }
                }
            }
            actions
        }

        fn connect(&mut self) {
            if Instant::now() < self.retry_at {
                return;
            }
            self.retry_at = Instant::now() + Duration::from_secs(1);
            self.file = ["/dev/input/js0", "/dev/input/js1"]
                .into_iter()
                .find_map(|path| {
                    OpenOptions::new()
                        .read(true)
                        .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
                        .open(path)
                        .ok()
                });
        }
    }

    fn axis_actions(axis: u8, value: i16) -> GamepadActions {
        let mut actions = GamepadActions::default();
        match axis {
            0 if value < -AXIS_THRESHOLD => actions.left = true,
            0 if value > AXIS_THRESHOLD => actions.right = true,
            1 if value < -AXIS_THRESHOLD => actions.up = true,
            1 if value > AXIS_THRESHOLD => actions.down = true,
            4 if value > AXIS_THRESHOLD => actions.up = true,
            5 if value > AXIS_THRESHOLD => actions.toggle_fullscreen_mode = true,
            _ => {}
        }
        actions
    }

    fn merge(target: &mut GamepadActions, value: GamepadActions) {
        target.up |= value.up;
        target.down |= value.down;
        target.left |= value.left;
        target.right |= value.right;
        target.select |= value.select;
        target.back |= value.back;
        target.toggle_controller_debug |= value.toggle_controller_debug;
        target.toggle_keyboard_layout |= value.toggle_keyboard_layout;
        target.keyboard_page_previous |= value.keyboard_page_previous;
        target.keyboard_page_next |= value.keyboard_page_next;
        target.chat_menu |= value.chat_menu;
        target.settings |= value.settings;
        target.controls |= value.controls;
        target.toggle_diagnostics |= value.toggle_diagnostics;
        target.toggle_fullscreen_mode |= value.toggle_fullscreen_mode;
    }

    fn merge_new_axes(
        target: &mut GamepadActions,
        previous: GamepadActions,
        current: GamepadActions,
    ) {
        target.up |= current.up && !previous.up;
        target.down |= current.down && !previous.down;
        target.left |= current.left && !previous.left;
        target.right |= current.right && !previous.right;
        target.toggle_fullscreen_mode |=
            current.toggle_fullscreen_mode && !previous.toggle_fullscreen_mode;
    }
}

#[cfg(target_os = "linux")]
fn read_gamepad() -> GamepadActions {
    use std::sync::{Mutex, OnceLock};
    static READER: OnceLock<Mutex<linux_gamepad::Reader>> = OnceLock::new();
    READER
        .get_or_init(|| Mutex::new(linux_gamepad::Reader::default()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .poll()
}

#[cfg(not(target_os = "linux"))]
fn read_gamepad() -> GamepadActions {
    GamepadActions::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gamepad_buttons_map_to_distinct_actions() {
        assert!(map_gamepad_button(0).select);
        assert!(map_gamepad_button(1).back);
        assert!(map_gamepad_button(2).chat_menu);
        assert!(!map_gamepad_button(3).settings);
        assert!(map_gamepad_button(3).toggle_keyboard_layout);
        assert!(map_gamepad_button(4).left);
        assert!(map_gamepad_button(5).right);
        assert!(map_gamepad_button(4).keyboard_page_previous);
        assert!(map_gamepad_button(5).keyboard_page_next);
        assert!(map_gamepad_button(6).controls);
        assert!(map_gamepad_button(7).settings);
        assert!(map_gamepad_button(8).up);
        assert!(map_gamepad_button(9).toggle_fullscreen_mode);
        assert!(map_gamepad_button(10).toggle_controller_debug);
        assert!(map_gamepad_button(11).up);
        assert!(map_gamepad_button(12).down);
        assert!(map_gamepad_button(13).left);
        assert!(map_gamepad_button(14).right);
    }

    #[test]
    fn default_input_has_no_mouse_click_or_wheel() {
        let input = Input::default();
        assert!(!input.mouse_pressed);
        assert_eq!(input.mouse_position, (0.0, 0.0));
        assert_eq!(input.mouse_wheel, (0.0, 0.0));
    }
}
