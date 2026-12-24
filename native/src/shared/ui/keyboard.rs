#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyboardLayout {
    English,
    Russian,
    Emoji,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Character(String),
    Backspace,
    Space,
    NextLayout,
    StickerPacks,
    Shift,
    Done,
}

#[derive(Debug, Clone)]
pub struct VirtualKeyboard {
    pub open: bool,
    pub selected_row: usize,
    pub selected_column: usize,
    pub layout: KeyboardLayout,
    pub shifted: bool,
    pub emoji_page: usize,
    rows: Vec<Vec<Key>>,
}

impl Default for VirtualKeyboard {
    fn default() -> Self {
        Self::new()
    }
}

impl VirtualKeyboard {
    pub fn new() -> Self {
        let mut keyboard = Self {
            open: false,
            selected_row: 0,
            selected_column: 0,
            layout: KeyboardLayout::English,
            shifted: false,
            emoji_page: 0,
            rows: Vec::new(),
        };
        keyboard.rebuild();
        keyboard
    }

    pub fn rows(&self) -> &[Vec<Key>] {
        &self.rows
    }

    pub fn selected_key(&self) -> Option<&Key> {
        self.rows
            .get(self.selected_row)
            .and_then(|row| row.get(self.selected_column))
    }

    pub fn move_by(&mut self, dx: isize, dy: isize) {
        if self.rows.is_empty() {
            return;
        }
        self.selected_row =
            (self.selected_row as isize + dy).rem_euclid(self.rows.len() as isize) as usize;
        let row_len = self.rows[self.selected_row].len();
        if row_len == 0 {
            self.selected_column = 0;
            return;
        }
        self.selected_column =
            (self.selected_column as isize + dx).rem_euclid(row_len as isize) as usize;
    }

    pub fn cycle_layout(&mut self) {
        self.layout = match self.layout {
            KeyboardLayout::English => KeyboardLayout::Russian,
            KeyboardLayout::Russian => KeyboardLayout::Emoji,
            KeyboardLayout::Emoji => KeyboardLayout::English,
        };
        self.emoji_page = 0;
        self.selected_row = 0;
        self.selected_column = 0;
        self.rebuild();
    }

    pub fn toggle_shift(&mut self) {
        self.shifted = !self.shifted;
        self.rebuild();
    }

    pub fn cycle_emoji_page(&mut self, delta: isize) {
        if self.layout != KeyboardLayout::Emoji {
            return;
        }
        self.emoji_page = (self.emoji_page as isize + delta).rem_euclid(6) as usize;
        self.rebuild();
    }

    fn rebuild(&mut self) {
        let source = match self.layout {
            KeyboardLayout::English => {
                ["1234567890", "qwertyuiop", "asdfghjkl", "zxcvbnm"].map(str::to_owned)
            }
            KeyboardLayout::Russian => {
                ["1234567890", "йцукенгшщз", "фывапролд", "ячсмитьбю"].map(str::to_owned)
            }
            KeyboardLayout::Emoji => emoji_page(self.emoji_page),
        };
        self.rows = source
            .into_iter()
            .filter(|row| self.layout != KeyboardLayout::Emoji || !row.is_empty())
            .map(|row| {
                if self.layout == KeyboardLayout::Emoji {
                    row.split('|')
                        .filter(|item| !item.is_empty())
                        .map(|item| Key::Character(item.to_owned()))
                        .collect()
                } else {
                    row.chars()
                        .map(|character| {
                            let character = if self.shifted {
                                character.to_uppercase().collect::<String>()
                            } else {
                                character.to_string()
                            };
                            Key::Character(character)
                        })
                        .collect()
                }
            })
            .collect();
        self.rows.push(vec![
            Key::Backspace,
            Key::Space,
            Key::NextLayout,
            Key::StickerPacks,
            Key::Shift,
            Key::Done,
        ]);
        self.selected_row = self.selected_row.min(self.rows.len() - 1);
        self.selected_column = self
            .selected_column
            .min(self.rows[self.selected_row].len() - 1);
    }
}

fn emoji_page(page: usize) -> [String; 4] {
    const PAGES: [&str; 6] = [
        "😀|😃|😄|😁|😆|😅|😂|🙂|🙃|😉",
        "😊|😍|🥰|😘|😗|😙|😚|😋|😛|😜",
        "🤔|😐|😑|😶|🙄|😏|😣|😥|😮|😯",
        "👍|👎|👏|🙌|🙏|🔥|❤️|✨|🎉|😭",
        "🐱|🐶|🐻|🐼|🦊|🐸|🐵|🦄|🐙|🦋",
        "🍎|🍕|🍔|🍟|☕|🍰|⚽|🎮|🚀|🌈",
    ];
    let tokens: Vec<_> = PAGES[page % PAGES.len()].split('|').collect();
    [
        tokens[..5].join("|"),
        tokens[5..].join("|"),
        String::new(),
        String::new(),
    ]
}

#[cfg(test)]
mod tests {
    use super::{Key, KeyboardLayout, VirtualKeyboard};

    #[test]
    fn layouts_cover_english_russian_and_emoji_keys() {
        let mut keyboard = VirtualKeyboard::new();
        keyboard.cycle_layout();
        assert_eq!(keyboard.layout, KeyboardLayout::Russian);
        assert_eq!(keyboard.rows()[1][0], Key::Character("й".to_owned()));
        keyboard.cycle_layout();
        assert_eq!(keyboard.layout, KeyboardLayout::Emoji);
        assert_eq!(keyboard.rows()[0][0], Key::Character("😀".to_owned()));
    }

    #[test]
    fn navigation_wraps_and_keeps_a_valid_column() {
        let mut keyboard = VirtualKeyboard::new();
        keyboard.move_by(-1, 0);
        assert_eq!(keyboard.selected_column, 9);
        keyboard.move_by(0, 1);
        assert_eq!(keyboard.selected_row, 1);
        assert_eq!(keyboard.selected_column, 9);
    }

    #[test]
    fn emoji_pages_wrap_without_splitting_emoji_tokens() {
        let mut keyboard = VirtualKeyboard::new();
        keyboard.cycle_layout();
        keyboard.cycle_layout();
        keyboard.cycle_emoji_page(-1);
        assert_eq!(keyboard.emoji_page, 5);
        assert_eq!(keyboard.rows()[0][0], Key::Character("🍎".to_owned()));
    }
}
