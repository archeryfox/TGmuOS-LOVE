use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Chats,
    Diagnostics,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Input {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    pub toggle_diagnostics: bool,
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
    pub selected_chat: usize,
    pub chat_count: usize,
    pub metrics: Metrics,
}

impl App {
    pub fn new() -> Self {
        Self {
            screen: Screen::Chats,
            selected_chat: 0,
            // A deliberately synthetic list used to stress-test scrolling and
            // rendering before TDLib is connected.
            chat_count: 500,
            metrics: Metrics::default(),
        }
    }

    pub fn update(&mut self, input: Input) {
        if input.toggle_diagnostics {
            self.screen = match self.screen {
                Screen::Chats => Screen::Diagnostics,
                Screen::Diagnostics => Screen::Chats,
            };
        }

        if self.screen != Screen::Chats {
            return;
        }

        if input.up {
            self.selected_chat = self.selected_chat.saturating_sub(1);
        }
        if input.down {
            self.selected_chat = (self.selected_chat + 1).min(self.chat_count.saturating_sub(1));
        }
        if input.left {
            self.selected_chat = self.selected_chat.saturating_sub(10);
        }
        if input.right {
            self.selected_chat = (self.selected_chat + 10).min(self.chat_count.saturating_sub(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{App, Input, Screen};

    #[test]
    fn navigation_moves_one_chat_and_ten_chats() {
        let mut app = App::new();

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
        assert_eq!(app.selected_chat, 499);

        app.update(Input {
            right: true,
            ..Input::default()
        });
        assert_eq!(app.selected_chat, 499);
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
}
