use crate::shared::system::renderer::{draw_text_ex, measure_text, Color, Font, TextParams};

pub fn draw_mixed_text(
    text: &str,
    mut x: f32,
    y: f32,
    font_size: u16,
    color: Color,
    emoji_font: &Font,
) {
    let mut run = String::new();
    let mut run_is_emoji = None;

    for character in text.chars() {
        let is_emoji = is_emoji(character as u32);
        if run_is_emoji.is_some_and(|previous| previous != is_emoji) {
            x += draw_run(
                &run,
                x,
                y,
                font_size,
                color,
                run_is_emoji.unwrap(),
                emoji_font,
            );
            run.clear();
        }
        run_is_emoji = Some(is_emoji);
        run.push(character);
    }

    if let Some(is_emoji) = run_is_emoji {
        draw_run(&run, x, y, font_size, color, is_emoji, emoji_font);
    }
}

fn draw_run(
    text: &str,
    x: f32,
    y: f32,
    font_size: u16,
    color: Color,
    is_emoji: bool,
    emoji_font: &Font,
) -> f32 {
    let font = is_emoji.then_some(emoji_font);
    let width = measure_text(text, font, font_size, 1.0).width;
    draw_text_ex(
        text,
        x,
        y,
        TextParams {
            font,
            font_size,
            color,
        },
    );
    width
}

fn is_emoji(codepoint: u32) -> bool {
    (0x1f600..=0x1f64f).contains(&codepoint)
        || (0x1f300..=0x1f5ff).contains(&codepoint)
        || (0x1f680..=0x1f6ff).contains(&codepoint)
        || (0x1f1e0..=0x1f1ff).contains(&codepoint)
        || (0x2600..=0x26ff).contains(&codepoint)
        || (0x2700..=0x27bf).contains(&codepoint)
        || (0x1f900..=0x1f9ff).contains(&codepoint)
        || (0x1fa00..=0x1faff).contains(&codepoint)
        || codepoint == 0x200d
        || (0xfe00..=0xfe0f).contains(&codepoint)
        || codepoint == 0x20e3
}

#[cfg(test)]
mod tests {
    use super::is_emoji;

    #[test]
    fn classifies_emoji_and_joiners_without_classifying_plain_text() {
        assert!(is_emoji(0x1f600));
        assert!(is_emoji(0x200d));
        assert!(is_emoji(0xfe0f));
        assert!(!is_emoji('A' as u32));
        assert!(!is_emoji('я' as u32));
    }
}
