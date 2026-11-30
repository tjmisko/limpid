//! The text of the `:` and `/` prompts, which shows its end when it is too
//! long: that is where the caret is.

use crate::{
    text::{Fonts, Span, TextBlock, TextStyle},
    theme::{Color, Theme},
};
use unicode_segmentation::UnicodeSegmentation;

/// Stands for the text hidden on the left.
const HIDDEN: &str = "…";
/// No character that takes up room is narrower than this, in font sizes, so
/// it bounds how much of a line can show.
pub(super) const NARROWEST: f32 = 0.2;
/// Bytes looked at for each character that could show. Generous: marks and
/// joined emoji take several.
const BYTES_EACH: usize = 8;

pub(super) fn extent(block: &TextBlock) -> f32 {
    block
        .glyphs()
        .map(|glyph| glyph.x + glyph.width)
        .fold(0.0, f32::max)
}

/// The end of `text`, with everything that could show in `room` and not much
/// more, so that a long paste is not shaped whole on every frame.
fn tail_within(text: &str, size: f32, room: f32) -> &str {
    let shown = ((room.max(0.0) / (size * NARROWEST)) as usize).saturating_add(8);
    let mut start = text.len().saturating_sub(shown.saturating_mul(BYTES_EACH));
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

/// Where the shown end of `tail` starts: the earliest whole character from
/// which the glyphs of `block` fit in `room`. Counted in text order, so that
/// right-to-left text keeps its end too.
fn fitting_start(block: &TextBlock, tail: &str, room: f32) -> usize {
    let mut glyphs: Vec<(usize, f32)> = block
        .glyphs()
        .map(|glyph| (glyph.start, glyph.width))
        .collect();
    glyphs.sort_by_key(|glyph| std::cmp::Reverse(glyph.0));
    let mut glyphs = glyphs.into_iter().peekable();
    let mut start = tail.len();
    let mut width = 0.0;
    for (at, _) in tail.grapheme_indices(true).rev() {
        while let Some((_, glyph)) = glyphs.next_if(|(begin, _)| *begin >= at) {
            width += glyph;
        }
        if width > room {
            break;
        }
        start = at;
    }
    start
}

/// `text` shaped on one line at most `room` wide: whole, else its end after a
/// faint ellipsis. Nothing at all when not even the ellipsis fits.
pub(super) fn shape_end(
    fonts: &mut Fonts,
    theme: &Theme,
    size: f32,
    text: &str,
    color: Color,
    room: f32,
) -> TextBlock {
    shape_end_in(fonts, theme, (size, size * 1.4), text, color, room)
}

/// [`shape_end`] with the line height given: `(size, line height)`.
pub(super) fn shape_end_in(
    fonts: &mut Fonts,
    theme: &Theme,
    (size, line): (f32, f32),
    text: &str,
    color: Color,
    room: f32,
) -> TextBlock {
    let mut shape = |hidden: &str, text: &str| {
        let mut block = TextBlock::new(fonts, size, line);
        let spans = [
            Span {
                text: hidden,
                style: TextStyle::mono(theme.faint),
            },
            Span {
                text,
                style: TextStyle::mono(color),
            },
        ];
        let spans = if hidden.is_empty() {
            &spans[1..]
        } else {
            &spans[..]
        };
        block.set_spans(fonts, spans, TextStyle::mono(color), &theme.families);
        block.set_width(fonts, None);
        block
    };
    let tail = tail_within(text, size, room);
    let whole = tail.len() == text.len();
    // The only characters a prompt can hold that would start another line.
    let tail = tail.replace(['\u{2028}', '\u{2029}'], " ");
    let block = shape("", &tail);
    if whole && extent(&block) <= room {
        return block;
    }
    let ellipsis = extent(&shape(HIDDEN, ""));
    let mut start = fitting_start(&block, &tail, room - ellipsis);
    // Shaping the end alone can come out wider, as when a ligature splits.
    for _ in 0..4 {
        let block = shape(HIDDEN, &tail[start..]);
        if extent(&block) <= room {
            return block;
        }
        start += tail[start..].graphemes(true).next().map_or(0, str::len);
    }
    if ellipsis <= room {
        return shape(HIDDEN, "");
    }
    shape("", "")
}

/// The longest start of `text` whose glyphs in `block` fit in `room`, in
/// whole characters, as a byte length.
fn fitting_head(block: &TextBlock, text: &str, room: f32) -> usize {
    let mut glyphs: Vec<(usize, f32)> = block
        .glyphs()
        .map(|glyph| (glyph.start, glyph.width))
        .collect();
    glyphs.sort_by_key(|glyph| glyph.0);
    let mut glyphs = glyphs.into_iter().peekable();
    let mut end = 0;
    let mut width = 0.0;
    for (at, grapheme) in text.grapheme_indices(true) {
        let next = at + grapheme.len();
        while let Some((_, glyph)) = glyphs.next_if(|(begin, _)| *begin < next) {
            width += glyph;
        }
        if width > room {
            break;
        }
        end = next;
    }
    end
}

/// `text` shaped on one line at most `room` wide: whole, else its start
/// followed by a faint ellipsis. Nothing at all when not even the ellipsis
/// fits. The mirror of [`shape_end`], for text with nothing typed yet.
pub(super) fn shape_start(
    fonts: &mut Fonts,
    theme: &Theme,
    size: f32,
    text: &str,
    color: Color,
    room: f32,
) -> TextBlock {
    shape_start_in(fonts, theme, (size, size * 1.4), text, color, room)
}

/// [`shape_start`] with the line height given: `(size, line height)`.
pub(super) fn shape_start_in(
    fonts: &mut Fonts,
    theme: &Theme,
    (size, line): (f32, f32),
    text: &str,
    color: Color,
    room: f32,
) -> TextBlock {
    let mut shape = |head: &str, hidden: &str| {
        let mut block = TextBlock::new(fonts, size, line);
        let spans = [
            Span {
                text: head,
                style: TextStyle::mono(color),
            },
            Span {
                text: hidden,
                style: TextStyle::mono(theme.faint),
            },
        ];
        block.set_spans(fonts, &spans, TextStyle::mono(color), &theme.families);
        block.set_width(fonts, None);
        block
    };
    let text = text.replace(['\u{2028}', '\u{2029}', '\n', '\r'], " ");
    let block = shape(&text, "");
    if extent(&block) <= room {
        return block;
    }
    let ellipsis = extent(&shape("", HIDDEN));
    let mut end = fitting_head(&block, &text, room - ellipsis);
    // Shaping the start alone can come out wider, as when a ligature splits.
    for _ in 0..4 {
        let head = text[..end].trim_end();
        let block = shape(head, HIDDEN);
        if extent(&block) <= room {
            return block;
        }
        end = text[..end]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(at, _)| at);
    }
    if ellipsis <= room {
        return shape("", HIDDEN);
    }
    shape("", "")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: f32 = 14.0;

    fn shaped(text: &str, room: f32) -> TextBlock {
        let theme = Theme::dark();
        shape_end(&mut Fonts::new(), &theme, SIZE, text, theme.ink, room)
    }

    fn characters(block: &TextBlock) -> usize {
        block.glyphs().count()
    }

    #[test]
    fn should_show_the_whole_text_when_it_fits() {
        for text in ["", "wq", "e caf\u{e9} 日本.md"] {
            let wide = shaped(text, 1000.0);
            let exact = shaped(text, extent(&wide));
            assert_eq!(characters(&exact), characters(&wide), "{text}");
        }
        assert_eq!(characters(&shaped("e  ", 1000.0)), 3, "spaces count");
    }

    #[test]
    fn should_show_as_much_of_the_end_as_fits_after_an_ellipsis() {
        let advance = extent(&shaped("x", 100.0));
        for columns in [2, 3, 10, 40] {
            let room = advance * (columns as f32 + 0.5);
            let block = shaped(&"x".repeat(500), room);
            assert_eq!(characters(&block), columns, "the ellipsis is one");
            assert!(extent(&block) <= room);
        }
    }

    #[test]
    fn should_never_be_wider_than_the_room() {
        let texts = [
            "x".repeat(300),
            "日本語".repeat(100),
            "e\u{301}".repeat(300),
            "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}".repeat(60),
            "\u{1f1e9}\u{1f1ea}".repeat(100),
            "\u{5e9}\u{5dc}\u{5d5}\u{5dd} ".repeat(60),
            "\u{627}\u{644}\u{633}\u{644}\u{627}\u{645} abc ".repeat(60),
            "a\u{2029}b\u{2028}".repeat(100),
            format!("a{}", "\u{301}".repeat(20_000)),
            "\u{200b}".repeat(5_000),
            " ".repeat(500),
        ];
        for text in &texts {
            for room in [-5.0, 0.0, 1.0, 9.0, 20.0, 100.0, 333.0] {
                let block = shaped(text, room);
                let start: String = text.chars().take(6).collect();
                assert!(extent(&block) <= room.max(0.0), "{start} in {room}");
                assert!(block.line_count() <= 1, "{start} in {room}");
            }
        }
    }

    #[test]
    fn should_not_split_a_character_and_its_marks() {
        let text = "e\u{301}".repeat(50);
        let advance = extent(&shaped("x", 100.0));
        for tenths in 20..60 {
            let tail_start = {
                let room = advance * tenths as f32 / 10.0;
                let block = shaped(&text, 10_000.0);
                fitting_start(&block, &text, room)
            };
            assert_eq!(tail_start % "e\u{301}".len(), 0);
        }
    }

    #[test]
    fn should_shape_a_bounded_end_when_the_text_is_huge() {
        let huge = "日".repeat(1_000_000);
        let tail = tail_within(&huge, SIZE, 1000.0);
        assert!(tail.len() < 4096, "{}", tail.len());
        assert!(tail.len() >= (1000.0 / SIZE) as usize * 3);
        assert_eq!(tail_within("short", SIZE, 1000.0), "short");
        assert_eq!(tail_within("", SIZE, -1.0), "");
    }

    fn shaped_start(text: &str, room: f32) -> TextBlock {
        let theme = Theme::dark();
        shape_start(&mut Fonts::new(), &theme, SIZE, text, theme.ink, room)
    }

    #[test]
    fn should_show_the_start_before_an_ellipsis_when_the_text_is_too_long() {
        let advance = extent(&shaped("x", 100.0));
        for columns in [2, 3, 10, 40] {
            let room = advance * (columns as f32 + 0.5);
            let block = shaped_start(&"x".repeat(500), room);
            assert_eq!(characters(&block), columns, "the ellipsis is one");
            assert!(extent(&block) <= room);
        }
    }

    #[test]
    fn should_show_the_whole_text_from_the_start_when_it_fits() {
        let wide = shaped_start("q   w   wq", 1000.0);
        let exact = shaped_start("q   w   wq", extent(&wide));
        assert_eq!(characters(&exact), characters(&wide));
        assert_eq!(characters(&shaped_start("", 0.0)), 0);
    }

    #[test]
    fn should_show_nothing_from_the_start_when_not_even_the_ellipsis_fits() {
        let advance = extent(&shaped("x", 100.0));
        assert_eq!(characters(&shaped_start("xxxxxxxxxx", advance * 0.5)), 0);
        assert_eq!(characters(&shaped_start("xxxxxxxxxx", 0.0)), 0);
        assert_eq!(characters(&shaped_start("xxxxxxxxxx", -4.0)), 0);
        assert_eq!(characters(&shaped_start("xxxxxxxxxx", advance * 1.2)), 1);
    }

    #[test]
    fn should_never_be_wider_than_the_room_from_the_start() {
        let texts = [
            "x".repeat(300),
            "日本語".repeat(100),
            "e\u{301}".repeat(300),
            "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}".repeat(60),
            "a\u{2029}b\u{2028}".repeat(100),
        ];
        for text in &texts {
            for room in [-5.0, 0.0, 1.0, 9.0, 20.0, 100.0, 333.0] {
                let block = shaped_start(text, room);
                assert!(extent(&block) <= room.max(0.0), "{room}");
                assert!(block.line_count() <= 1, "{room}");
            }
        }
    }
}
