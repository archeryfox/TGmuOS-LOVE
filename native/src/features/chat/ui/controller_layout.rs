pub use crate::shared::system::renderer::Rect;

pub fn contains(rect: Rect, x: f32, y: f32) -> bool {
    x >= rect.x && y >= rect.y && x < rect.x + rect.w && y < rect.y + rect.h
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Up,
    Down,
    Left,
    Right,
    A,
    B,
    X,
    Y,
    Start,
    Select,
    LeftShoulder,
    RightShoulder,
    LeftTrigger,
    RightTrigger,
}

pub const PANEL: Rect = Rect::new(420.0, 260.0, 210.0, 210.0);
pub const LEFT_SHOULDER: Rect = Rect::new(425.0, 264.0, 78.0, 24.0);
pub const LEFT_TRIGGER: Rect = Rect::new(505.0, 264.0, 36.0, 24.0);
pub const RIGHT_TRIGGER: Rect = Rect::new(545.0, 264.0, 36.0, 24.0);
pub const RIGHT_SHOULDER: Rect = Rect::new(583.0, 264.0, 42.0, 24.0);
pub const SHOULDER_L: Rect = LEFT_SHOULDER;
pub const SHOULDER_R: Rect = RIGHT_SHOULDER;

pub const DPAD_UP: Rect = Rect::new(456.0, 294.0, 34.0, 30.0);
pub const DPAD_LEFT: Rect = Rect::new(426.0, 324.0, 30.0, 34.0);
pub const DPAD_RIGHT: Rect = Rect::new(490.0, 324.0, 30.0, 34.0);
pub const DPAD_DOWN: Rect = Rect::new(456.0, 358.0, 34.0, 30.0);

pub const BUTTON_Y: Rect = Rect::new(574.0, 300.0, 34.0, 34.0);
pub const BUTTON_X: Rect = Rect::new(540.0, 334.0, 34.0, 34.0);
pub const BUTTON_B: Rect = Rect::new(608.0, 334.0, 22.0, 34.0);
pub const BUTTON_A: Rect = Rect::new(574.0, 368.0, 34.0, 34.0);
pub const FACE_A: Rect = BUTTON_A;
pub const FACE_B: Rect = BUTTON_B;
pub const FACE_X: Rect = BUTTON_X;
pub const FACE_Y: Rect = BUTTON_Y;

pub const SELECT: Rect = Rect::new(472.0, 428.0, 62.0, 30.0);
pub const START: Rect = Rect::new(548.0, 428.0, 62.0, 30.0);

pub fn hit_test(x: f32, y: f32) -> Option<Action> {
    [
        (LEFT_SHOULDER, Action::LeftShoulder),
        (LEFT_TRIGGER, Action::LeftTrigger),
        (RIGHT_TRIGGER, Action::RightTrigger),
        (RIGHT_SHOULDER, Action::RightShoulder),
        (DPAD_UP, Action::Up),
        (DPAD_LEFT, Action::Left),
        (DPAD_RIGHT, Action::Right),
        (DPAD_DOWN, Action::Down),
        (BUTTON_Y, Action::Y),
        (BUTTON_X, Action::X),
        (BUTTON_B, Action::B),
        (BUTTON_A, Action::A),
        (SELECT, Action::Select),
        (START, Action::Start),
    ]
    .into_iter()
    .find_map(|(rect, action)| contains(rect, x, y).then_some(action))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_and_buttons_have_expected_boundaries() {
        assert!(contains(PANEL, 420.0, 260.0));
        assert!(contains(PANEL, 629.99, 469.99));
        assert!(!contains(PANEL, 630.0, 470.0));
        assert_eq!(hit_test(456.0, 294.0), Some(Action::Up));
        assert_eq!(hit_test(440.0, 340.0), Some(Action::Left));
        assert_eq!(hit_test(574.0, 368.0), Some(Action::A));
        assert_eq!(hit_test(548.0, 428.0), Some(Action::Start));
    }

    #[test]
    fn gaps_and_outer_edges_do_not_hit_buttons() {
        assert_eq!(hit_test(421.0, 261.0), None);
        assert_eq!(hit_test(490.0, 294.0), None);
        assert_eq!(hit_test(630.0, 470.0), None);
    }
}
