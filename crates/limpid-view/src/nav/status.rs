//! The one-line status bar: the state name, flashes, the `/` and `:` prompts
//! and the keys typed so far.

use super::prompt;
use crate::{
    paint::{Canvas, Rect},
    text::{Fonts, TextBlock, TextStyle},
    theme::{Color, Theme},
};
use limpid_core::transport::Scheme;

/// How long a flash stays up unless configured otherwise.
pub const DEFAULT_FLASH_MS: u64 = 1600;

/// Who owns the keys right now, as the status bar names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateName {
    Page,
    Visual,
    Search,
    Command,
    /// A reply or comment box is open and nvim owns every key.
    Editor,
    /// The review overlay is showing.
    Review,
    /// The key reference is showing.
    Help,
}

impl StateName {
    pub fn label(self) -> &'static str {
        match self {
            StateName::Page => "PAGE",
            StateName::Visual => "VISUAL",
            StateName::Search => "SEARCH",
            StateName::Command => "COMMAND",
            StateName::Editor => "EDITOR",
            StateName::Review => "REVIEW",
            StateName::Help => "HELP",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Flash {
    text: String,
    until_ms: u64,
}

/// The transient message on the status bar.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    flash: Option<Flash>,
}

impl Status {
    pub fn flash(&mut self, text: impl Into<String>, now_ms: u64, flash_ms: u64) {
        self.flash = Some(Flash {
            text: text.into(),
            until_ms: now_ms.saturating_add(flash_ms),
        });
    }

    /// The flash still showing at `now_ms`.
    pub fn current(&self, now_ms: u64) -> Option<&str> {
        self.flash
            .as_ref()
            .filter(|flash| now_ms < flash.until_ms)
            .map(|flash| flash.text.as_str())
    }

    pub fn clear(&mut self) {
        self.flash = None;
    }
}

/// The prompt being typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub sigil: char,
    pub text: String,
    /// Shown dimmed while `text` is empty.
    pub placeholder: &'static str,
}

/// How a [`Notice`] is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeTone {
    /// Work under way, as a send waiting for the agent.
    Busy,
    /// Something the user must know about until it is resolved.
    Error,
}

/// A short state the page holds until it changes, unlike a flash that the
/// next message replaces: `sending…`, `disconnected from agent session`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub tone: NoticeTone,
}

/// Everything the bar shows for one frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusView {
    pub state: StateName,
    pub message: String,
    pub prompt: Option<Prompt>,
    /// Right-aligned: the active search, or keys typed so far.
    pub right: String,
    /// Shown left of `right` for as long as the page holds it.
    pub notice: Option<Notice>,
    /// Where the window is in the document, left of the mode icon. Dropped
    /// before anything else when the bar is too narrow for it.
    pub progress: Option<Place>,
    /// The input mode, at the far right. The first thing to go when the bar
    /// is too narrow, after `progress`.
    pub input: Option<InputIcon>,
}

/// Which way the page is being driven, drawn at the far right of the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputIcon {
    Keys,
    Mouse,
}

/// Where the window is in the document, as vim's ruler says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// At the very top.
    Top,
    /// Whole percent above the window, 1 to 99: never 0 or 100 in between.
    Percent(u8),
    /// The end is in view.
    Bottom,
    /// The whole document is in view.
    All,
}

impl Place {
    pub fn label(self) -> String {
        match self {
            Place::Top => "Top".into(),
            Place::Percent(percent) => format!("{}%", percent.clamp(1, 99)),
            Place::Bottom => "Bottom".into(),
            Place::All => "All".into(),
        }
    }

    /// Where along the document, 0 to 100, for comparing two places.
    pub fn rank(self) -> u8 {
        match self {
            Place::Top => 0,
            Place::Percent(percent) => percent.clamp(1, 99),
            Place::Bottom | Place::All => 100,
        }
    }
}

/// The widest label the bar shows, which sets the width its slot keeps so
/// that what is left of it does not shift as the label changes.
const WIDEST_PROGRESS: &str = "Bottom";

/// Height of the bar in device pixels.
pub fn height(theme: &Theme, scale: f32) -> f32 {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    (font_size(theme) * 1.6 + 8.0).round() * scale
}

fn font_size(theme: &Theme) -> f32 {
    (theme.font_size * 0.8).round().max(8.0)
}

/// A muted red for errors, readable on either scheme's surface.
fn notice_color(theme: &Theme, tone: NoticeTone) -> Color {
    match (tone, theme.scheme) {
        (NoticeTone::Busy, _) => theme.muted,
        (NoticeTone::Error, Scheme::Dark) => Color::rgb(0xd9, 0x8a, 0x8a),
        (NoticeTone::Error, Scheme::Light) => Color::rgb(0xa8, 0x44, 0x42),
    }
}

fn text_width(block: &TextBlock) -> f32 {
    block
        .glyphs()
        .map(|glyph| glyph.x + glyph.width)
        .fold(0.0, f32::max)
}

fn shape(fonts: &mut Fonts, theme: &Theme, scale: f32, text: &str, style: TextStyle) -> TextBlock {
    let size = font_size(theme) * scale;
    let mut block = TextBlock::new(fonts, size, size * 1.3);
    block.set_text(fonts, text, style, &theme.families);
    block.set_width(fonts, None);
    block
}

/// The pixel sizes the icons are drawn at: the height of the mouse, the
/// width and height of the keyboard, and the stroke.
struct IconSize {
    height: f32,
    keys_width: f32,
    keys_height: f32,
    mouse_width: f32,
    stroke: f32,
}

fn icon_size(theme: &Theme, scale: f32) -> IconSize {
    let size = font_size(theme) * scale;
    let height = (size * 0.75).round().max(5.0);
    let mouse_width = ((height * 0.56).round() as i32 | 1) as f32;
    IconSize {
        height,
        keys_width: (height * 1.55).round(),
        keys_height: (height * 0.78).round().max(4.0),
        mouse_width,
        stroke: scale.floor().max(1.0),
    }
}

/// Draw `icon` in `color` with its right edge at `right` and its middle at
/// `middle`, on whole pixels so that it is crisp at any scale. The keyboard
/// and the mouse have the width of the wider one to stand in, so the figure
/// beside them stays put when the mode changes.
fn paint_icon(
    canvas: &mut Canvas,
    icon: InputIcon,
    size: &IconSize,
    right: f32,
    middle: f32,
    color: Color,
) {
    let s = size.stroke;
    let top = (middle - size.height / 2.0).round();
    match icon {
        InputIcon::Keys => {
            let (w, h) = (size.keys_width, size.keys_height);
            let (x, y) = (right - w, (middle - h / 2.0).round());
            canvas.stroke_rounded_rect(Rect::new(x, y, w, h), 1.5 * s, s, color);
            let pad = s.max(1.0);
            let (inner_x, inner_y) = (x + s + pad, y + s + pad);
            let (inner_w, inner_h) = (w - 2.0 * (s + pad), h - 2.0 * (s + pad));
            if inner_w < 3.0 * s || inner_h < s {
                return;
            }
            let rows = if inner_h >= 5.0 * s { 3 } else { 2 };
            let row_y =
                |row: i32| inner_y + ((inner_h - s) * row as f32 / (rows - 1) as f32).round();
            let keys = if inner_w >= 9.0 * s { 5 } else { 3 };
            for row in 0..rows - 1 {
                for key in 0..keys {
                    let at = inner_x + ((inner_w - s) * key as f32 / (keys - 1) as f32).round();
                    canvas.fill_rect(Rect::new(at, row_y(row), s, s), color);
                }
            }
            let bar = ((inner_w * 0.55) / s).round() * s;
            let bar_x = inner_x + ((inner_w - bar) / 2.0).floor();
            canvas.fill_rect(Rect::new(bar_x, row_y(rows - 1), bar, s), color);
        }
        InputIcon::Mouse => {
            let (w, h) = (size.mouse_width, size.height);
            let x = right - ((size.keys_width + w) / 2.0).round();
            canvas.stroke_rounded_rect(Rect::new(x, top, w, h), w / 2.0, s, color);
            let split = (top + (h * 0.4).round()).max(top + s + 1.0);
            canvas.fill_rect(Rect::new(x + s, split, w - 2.0 * s, s), color);
            let mid = x + ((w - s) / 2.0).floor();
            canvas.fill_rect(Rect::new(mid, top + s, s, split - top - s), color);
        }
    }
}

/// Paint the bar along the bottom edge of `canvas`.
pub fn paint(canvas: &mut Canvas, fonts: &mut Fonts, theme: &Theme, scale: f32, view: &StatusView) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let bar_height = height(theme, scale);
    let (width, total) = (canvas.width() as f32, canvas.height() as f32);
    if bar_height >= total {
        return;
    }
    let top = total - bar_height;
    canvas.fill_rect(Rect::new(0.0, top, width, bar_height), theme.surface);
    canvas.fill_rect(
        Rect::new(0.0, top, width, scale.round().max(1.0)),
        theme.rule,
    );

    let pad = 12.0 * scale;
    let size = font_size(theme) * scale;
    let text_y = top + (bar_height - size * 1.3) / 2.0;

    let tag_color = match view.state {
        StateName::Page => theme.muted,
        StateName::Visual => theme.purple,
        StateName::Search | StateName::Command => theme.amber,
        StateName::Editor | StateName::Review | StateName::Help => theme.teal,
    };
    let tag = shape(
        fonts,
        theme,
        scale,
        view.state.label(),
        TextStyle::mono(tag_color).bold(),
    );
    canvas.draw_text(fonts, &tag, pad, text_y, tag_color);
    let x = pad + text_width(&tag) + 14.0 * scale;

    let right = place_right(fonts, theme, scale, view, x, width - pad);
    let middle = text_y + size * 0.62;
    let icon_room = icon_size(theme, scale);
    if let Some((icon, edge)) = right.icon {
        paint_icon(canvas, icon, &icon_room, edge, middle, theme.muted);
    }
    if let Some((figure, at)) = &right.figure {
        canvas.draw_text(fonts, figure, *at, text_y, theme.muted);
    }
    let notice_left = right.notice_left;

    if let Some(prompt) = &view.prompt {
        let line = format!("{}{}", prompt.sigil, prompt.text);
        let typed = shape(fonts, theme, scale, &line, TextStyle::mono(theme.ink));
        canvas.draw_text(fonts, &typed, x, text_y, theme.ink);
        let mut caret_x = x + text_width(&typed);
        if prompt.text.is_empty() && !prompt.placeholder.is_empty() {
            let hint = shape(
                fonts,
                theme,
                scale,
                &format!("  {}", prompt.placeholder),
                TextStyle::mono(theme.faint),
            );
            canvas.draw_text(fonts, &hint, caret_x, text_y, theme.faint);
        }
        caret_x = caret_x.min(notice_left - size * 0.6);
        canvas.fill_rect(
            Rect::new(
                caret_x,
                text_y + size * 0.1,
                (size * 0.55).round().max(2.0),
                size * 1.1,
            ),
            theme.ink,
        );
    } else if !view.message.is_empty() {
        let message = shape(
            fonts,
            theme,
            scale,
            &view.message,
            TextStyle::mono(theme.ink),
        );
        canvas.draw_text(fonts, &message, x, text_y, theme.ink);
    }

    if let Some((notice, color, at)) = &right.notice {
        canvas.draw_text(fonts, notice, *at, text_y, *color);
    }
    if let Some((text, at)) = &right.text {
        canvas.draw_text(fonts, text, *at, text_y, theme.muted);
    }
}

/// What the right side of the bar shows and where, left to right.
struct RightSide {
    /// The mode icon and its right edge.
    icon: Option<(InputIcon, f32)>,
    figure: Option<(TextBlock, f32)>,
    text: Option<(TextBlock, f32)>,
    notice: Option<(TextBlock, Color, f32)>,
    /// Where the notice, else the text, else the icon or figure starts: the
    /// limit for a prompt's caret.
    notice_left: f32,
    /// The left and right edge of everything laid out, for tests.
    #[cfg(test)]
    extents: Vec<(f32, f32)>,
}

/// Lay out the right side in `from..to`, the room the state label and its
/// gap leave. All of it fits with a gap between neighbours, or the figure
/// goes, then the icon; and if the text and notice still do not fit, the
/// text is cut with an ellipsis (dropped if nothing of it fits), and so is
/// the notice, which keeps its place the longest. Nothing is left of `from`.
fn place_right(
    fonts: &mut Fonts,
    theme: &Theme,
    scale: f32,
    view: &StatusView,
    from: f32,
    to: f32,
) -> RightSide {
    let gap = 14.0 * scale;
    let size = font_size(theme) * scale;
    let room = (to - from).max(0.0);
    let icon_w = icon_size(theme, scale).keys_width;
    let slot = view.progress.map_or(0.0, |_| {
        text_width(&shape(
            fonts,
            theme,
            scale,
            WIDEST_PROGRESS,
            TextStyle::mono(theme.muted),
        ))
    });
    let text = (!view.right.is_empty()).then(|| {
        shape(
            fonts,
            theme,
            scale,
            &view.right,
            TextStyle::mono(theme.muted),
        )
    });
    let notice = view.notice.as_ref().map(|notice| {
        let color = notice_color(theme, notice.tone);
        (
            shape(fonts, theme, scale, &notice.text, TextStyle::mono(color)),
            color,
        )
    });
    let text_w = text.as_ref().map_or(0.0, text_width);
    let notice_w = notice.as_ref().map_or(0.0, |(block, _)| text_width(block));
    let words = [notice_w, text_w].iter().filter(|w| **w > 0.0).count();
    let words_w = notice_w + text_w + gap * words.saturating_sub(1) as f32;
    let (has_icon, has_figure) = (view.input.is_some(), view.progress.is_some());
    // The widest first: icon and figure, icon alone, neither.
    let stages = [(has_icon, has_figure), (has_icon, false), (false, false)];
    let mut chosen = (false, false);
    for (icon, figure) in stages {
        let mut parts = Vec::new();
        if icon {
            parts.push(icon_w);
        }
        if figure {
            parts.push(slot);
        }
        if words > 0 {
            parts.push(words_w);
        }
        let total: f32 = parts.iter().sum::<f32>() + gap * parts.len().saturating_sub(1) as f32;
        if total <= room {
            chosen = (icon, figure);
            break;
        }
    }
    let mut side = RightSide {
        icon: None,
        figure: None,
        text: None,
        notice: None,
        notice_left: to,
        #[cfg(test)]
        extents: Vec::new(),
    };
    let mut edge = to;
    if chosen.0 {
        let icon = view.input.expect("an icon was chosen");
        side.icon = Some((icon, edge));
        #[cfg(test)]
        side.extents.push((edge - icon_w, edge));
        edge -= icon_w + gap;
        side.notice_left = edge;
    }
    if chosen.1
        && let Some(place) = view.progress
    {
        let figure = shape(
            fonts,
            theme,
            scale,
            &place.label(),
            TextStyle::mono(theme.muted),
        );
        let at = edge - text_width(&figure);
        #[cfg(test)]
        side.extents.push((at, edge));
        side.figure = Some((figure, at));
        edge -= slot + gap;
        side.notice_left = edge;
    }
    // What is left for the text and notice. Cut to this when too wide.
    let left = (edge - from).max(0.0);
    let cut = |fonts: &mut Fonts, text: &str, color: Color, room: f32| {
        let block = prompt::shape_start_in(fonts, theme, (size, size * 1.3), text, color, room);
        (text_width(&block) > 0.0).then_some(block)
    };
    let mut notice_block = notice;
    if let Some((block, color)) = &mut notice_block
        && text_width(block) > left
    {
        let source = view.notice.as_ref().map_or("", |n| n.text.as_str());
        match cut(fonts, source, *color, left) {
            Some(cut_block) => *block = cut_block,
            None => notice_block = None,
        }
    }
    let notice_w = notice_block
        .as_ref()
        .map_or(0.0, |(block, _)| text_width(block));
    let after_notice = if notice_w > 0.0 {
        left - notice_w - gap
    } else {
        left
    };
    let text_block = text.and_then(|block| {
        if text_width(&block) <= after_notice {
            return Some(block);
        }
        if after_notice <= 0.0 {
            return None;
        }
        cut(fonts, &view.right, theme.muted, after_notice)
    });
    if let Some(block) = text_block {
        let at = edge - text_width(&block);
        #[cfg(test)]
        side.extents.push((at, edge));
        side.notice_left = at;
        edge = at - gap;
        side.text = Some((block, at));
    }
    if let Some((block, color)) = notice_block {
        let at = edge - text_width(&block);
        #[cfg(test)]
        side.extents.push((at, at + text_width(&block)));
        side.notice_left = at;
        side.notice = Some((block, color, at));
    }
    side
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_show_a_flash_until_its_deadline_when_flashing() {
        let mut status = Status::default();
        assert_eq!(status.current(0), None);
        status.flash("Yanked 2 blocks", 100, 1600);
        assert_eq!(status.current(100), Some("Yanked 2 blocks"));
        assert_eq!(status.current(1699), Some("Yanked 2 blocks"));
        assert_eq!(status.current(1700), None);
    }

    #[test]
    fn should_replace_the_flash_when_a_newer_one_arrives() {
        let mut status = Status::default();
        status.flash("first", 0, 1000);
        status.flash("second", 500, 1000);
        assert_eq!(status.current(1200), Some("second"));
        status.clear();
        assert_eq!(status.current(1200), None);
    }

    #[test]
    fn should_not_overflow_when_the_deadline_is_astronomical() {
        let mut status = Status::default();
        status.flash("late", u64::MAX - 1, u64::MAX);
        assert_eq!(status.current(u64::MAX - 1), Some("late"));
    }

    #[test]
    fn should_name_each_state_when_labelling() {
        assert_eq!(StateName::Page.label(), "PAGE");
        assert_eq!(StateName::Search.label(), "SEARCH");
        assert_eq!(StateName::Command.label(), "COMMAND");
        assert_eq!(StateName::Visual.label(), "VISUAL");
        assert_eq!(StateName::Editor.label(), "EDITOR");
        assert_eq!(StateName::Review.label(), "REVIEW");
    }

    #[test]
    fn should_scale_the_bar_height_when_the_scale_changes() {
        let theme = Theme::dark();
        let one = height(&theme, 1.0);
        assert!(one > 10.0);
        assert_eq!(height(&theme, 2.0), one * 2.0);
        assert_eq!(height(&theme, f32::NAN), one);
        assert_eq!(height(&theme, -1.0), one);
    }

    fn view(state: StateName) -> StatusView {
        StatusView {
            state,
            message: "hello".into(),
            prompt: None,
            right: "[1/3]".into(),
            notice: None,
            progress: None,
            input: None,
        }
    }

    fn painted(theme: &Theme, view: &StatusView) -> Vec<u32> {
        let (width, canvas_height) = (600u32, 120u32);
        let mut pixels = vec![0u32; (width * canvas_height) as usize];
        paint(
            &mut Canvas::new(&mut pixels, width, canvas_height),
            &mut Fonts::new(),
            theme,
            1.0,
            view,
        );
        pixels
    }

    #[test]
    fn should_paint_a_notice_in_its_own_colour_when_the_page_holds_one() {
        for theme in [Theme::dark(), Theme::light()] {
            let plain = view(StateName::Page);
            let mut with_notice = plain.clone();
            with_notice.notice = Some(Notice {
                text: "disconnected from agent session".into(),
                tone: NoticeTone::Error,
            });
            let without = painted(&theme, &plain);
            let with = painted(&theme, &with_notice);
            assert_ne!(with, without, "the notice is drawn");
            let error = notice_color(&theme, NoticeTone::Error);
            assert_ne!(error, theme.ink);
            assert_ne!(error, theme.muted);
        }
    }

    #[test]
    fn should_paint_a_notice_alone_when_nothing_else_is_on_the_right() {
        let theme = Theme::dark();
        let mut lone = view(StateName::Page);
        lone.message.clear();
        lone.right.clear();
        let blank = painted(&theme, &lone);
        lone.notice = Some(Notice {
            text: "sending…".into(),
            tone: NoticeTone::Busy,
        });
        assert_ne!(painted(&theme, &lone), blank);
    }

    #[test]
    fn should_paint_the_bar_background_at_the_bottom_when_painting() {
        let theme = Theme::dark();
        let (width, bar) = (300u32, height(&theme, 1.0) as u32);
        let canvas_height = 200u32;
        let mut pixels = vec![0u32; (width * canvas_height) as usize];
        let mut canvas = Canvas::new(&mut pixels, width, canvas_height);
        paint(
            &mut canvas,
            &mut Fonts::new(),
            &theme,
            1.0,
            &view(StateName::Page),
        );
        let inside = canvas.pixel(2, (canvas_height - 3) as i32).unwrap();
        assert_eq!(inside, theme.surface.to_pixel());
        let above = canvas.pixel(2, (canvas_height - bar - 3) as i32).unwrap();
        assert_eq!(above, 0, "nothing above the bar is touched");
    }

    #[test]
    fn should_draw_a_caret_when_a_prompt_is_open() {
        let theme = Theme::dark();
        let (width, canvas_height) = (400u32, 120u32);
        let mut with_prompt = vec![0u32; (width * canvas_height) as usize];
        let mut without = with_prompt.clone();
        let mut fonts = Fonts::new();
        let mut prompt_view = view(StateName::Search);
        prompt_view.message.clear();
        prompt_view.prompt = Some(Prompt {
            sigil: '/',
            text: String::new(),
            placeholder: "",
        });
        paint(
            &mut Canvas::new(&mut with_prompt, width, canvas_height),
            &mut fonts,
            &theme,
            1.0,
            &prompt_view,
        );
        prompt_view.prompt = None;
        paint(
            &mut Canvas::new(&mut without, width, canvas_height),
            &mut fonts,
            &theme,
            1.0,
            &prompt_view,
        );
        assert_ne!(with_prompt, without);
    }

    #[test]
    fn should_skip_painting_when_the_canvas_is_shorter_than_the_bar() {
        let theme = Theme::dark();
        let mut pixels = vec![0u32; 50 * 10];
        let mut canvas = Canvas::new(&mut pixels, 50, 10);
        paint(
            &mut canvas,
            &mut Fonts::new(),
            &theme,
            1.0,
            &view(StateName::Page),
        );
        assert!(pixels.iter().all(|&pixel| pixel == 0));
    }

    #[test]
    fn should_survive_a_zero_sized_canvas_and_long_text_when_painting() {
        let theme = Theme::dark();
        let mut empty: Vec<u32> = Vec::new();
        paint(
            &mut Canvas::new(&mut empty, 0, 0),
            &mut Fonts::new(),
            &theme,
            1.0,
            &view(StateName::Page),
        );
        let mut long = view(StateName::Command);
        long.message = "x".repeat(5000);
        long.right = "y".repeat(5000);
        let mut pixels = vec![0u32; 200 * 80];
        paint(
            &mut Canvas::new(&mut pixels, 200, 80),
            &mut Fonts::new(),
            &theme,
            2.0,
            &long,
        );
    }

    fn painted_at(theme: &Theme, view: &StatusView, width: u32, scale: f32) -> Vec<u32> {
        let mut pixels = vec![0u32; (width * 120) as usize];
        paint(
            &mut Canvas::new(&mut pixels, width, 120),
            &mut Fonts::new(),
            theme,
            scale,
            view,
        );
        pixels
    }

    #[test]
    fn should_not_move_its_neighbours_when_the_figure_changes_width() {
        for theme in [Theme::dark(), Theme::light()] {
            for scale in [1.0, 2.0] {
                let mut shown = view(StateName::Page);
                shown.progress = Some(Place::Percent(5));
                let five = painted_at(&theme, &shown, 600, scale);
                shown.progress = Some(Place::Bottom);
                let full = painted_at(&theme, &shown, 600, scale);
                shown.progress = Some(Place::Percent(42));
                let mid = painted_at(&theme, &shown, 600, scale);
                let left = (600.0 - 12.0 * scale - 130.0 * scale) as usize;
                for (row, ((a, b), c)) in five
                    .chunks(600)
                    .zip(full.chunks(600))
                    .zip(mid.chunks(600))
                    .enumerate()
                {
                    assert_eq!(a[..left], b[..left], "row {row} at {scale}");
                    assert_eq!(a[..left], c[..left], "row {row} at {scale}");
                }
                for place in [Place::Top, Place::All] {
                    shown.progress = Some(place);
                    let other = painted_at(&theme, &shown, 600, scale);
                    for (row, (a, b)) in five.chunks(600).zip(other.chunks(600)).enumerate() {
                        assert_eq!(a[..left], b[..left], "{place:?} row {row} at {scale}");
                    }
                }
                assert_ne!(five, full, "the figure itself is drawn");
                assert_ne!(
                    five,
                    painted_at(&theme, &view(StateName::Page), 600, scale),
                    "and 5% differs from none"
                );
            }
        }
    }

    #[test]
    fn should_drop_the_figure_when_it_would_reach_the_state_label() {
        let theme = Theme::dark();
        let mut bare = view(StateName::Page);
        bare.message.clear();
        bare.right.clear();
        let mut with = bare.clone();
        with.progress = Some(Place::Percent(50));
        for scale in [1.0, 2.0] {
            for width in [0u32, 1, 40, 80, 100] {
                assert!(
                    painted_at(&theme, &with, width, scale)
                        == painted_at(&theme, &bare, width, scale),
                    "{width} at {scale}"
                );
            }
            assert!(painted_at(&theme, &with, 400, scale) != painted_at(&theme, &bare, 400, scale));
        }
    }

    fn with_input(input: Option<InputIcon>, progress: Option<Place>) -> StatusView {
        let mut bare = view(StateName::Page);
        bare.message.clear();
        bare.right.clear();
        bare.input = input;
        bare.progress = progress;
        bare
    }

    #[test]
    fn should_draw_a_different_icon_for_each_input_mode() {
        for theme in [Theme::dark(), Theme::light()] {
            for scale in [1.0, 1.5, 2.0] {
                let none = painted_at(&theme, &with_input(None, None), 300, scale);
                let keys = painted_at(&theme, &with_input(Some(InputIcon::Keys), None), 300, scale);
                let mouse = painted_at(
                    &theme,
                    &with_input(Some(InputIcon::Mouse), None),
                    300,
                    scale,
                );
                assert_ne!(keys, none, "{scale}");
                assert_ne!(mouse, none, "{scale}");
                assert_ne!(keys, mouse, "{scale}");
            }
        }
    }

    #[test]
    fn should_keep_the_figure_still_when_the_input_mode_changes() {
        let theme = Theme::dark();
        for scale in [1.0, 2.0] {
            let keys = painted_at(
                &theme,
                &with_input(Some(InputIcon::Keys), Some(Place::Percent(40))),
                400,
                scale,
            );
            let mouse = painted_at(
                &theme,
                &with_input(Some(InputIcon::Mouse), Some(Place::Percent(40))),
                400,
                scale,
            );
            let left = (400.0 - 12.0 * scale - 24.0 * scale) as usize;
            for (row, (a, b)) in keys.chunks(400).zip(mouse.chunks(400)).enumerate() {
                assert_eq!(a[..left], b[..left], "row {row} at {scale}");
            }
        }
    }

    #[test]
    fn should_stay_inside_the_icon_slot_when_drawing_either_icon() {
        let theme = Theme::dark();
        for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
            let width = 300u32;
            let slot = icon_size(&theme, scale).keys_width;
            let left = (width as f32 - 12.0 * scale - slot) as usize;
            let right = (width as f32 - 12.0 * scale) as usize;
            let bare = painted_at(&theme, &with_input(None, None), width, scale);
            for icon in [InputIcon::Keys, InputIcon::Mouse] {
                let drawn = painted_at(&theme, &with_input(Some(icon), None), width, scale);
                for (row, (a, b)) in drawn
                    .chunks(width as usize)
                    .zip(bare.chunks(width as usize))
                    .enumerate()
                {
                    assert_eq!(a[..left], b[..left], "{icon:?} row {row} at {scale}");
                    assert_eq!(a[right..], b[right..], "{icon:?} row {row} at {scale}");
                }
            }
        }
    }

    #[test]
    fn should_drop_the_figure_first_and_then_the_icon_when_the_bar_narrows() {
        let theme = Theme::dark();
        for scale in [1.0, 2.0] {
            let mut stage = 0;
            for width in (0..=360u32).step_by(2) {
                let paint_with = |input, progress| {
                    painted_at(&theme, &with_input(input, progress), width, scale)
                };
                let bare = paint_with(None, None);
                let icon = paint_with(Some(InputIcon::Keys), None);
                let both = paint_with(Some(InputIcon::Keys), Some(Place::Percent(50)));
                let now = if both == icon && icon == bare {
                    0
                } else if both == icon {
                    1
                } else {
                    2
                };
                assert!(now >= stage, "{width} at {scale}: {now} after {stage}");
                if width <= 40 {
                    assert_eq!(now, 0, "nothing reaches the label at {width}");
                }
                stage = now;
            }
            assert_eq!(stage, 2, "both show when there is room");
        }
    }

    #[test]
    fn should_spell_the_place_as_vim_does_when_labelling() {
        assert_eq!(Place::Top.label(), "Top");
        assert_eq!(Place::Bottom.label(), "Bottom");
        assert_eq!(Place::All.label(), "All");
        assert_eq!(Place::Percent(42).label(), "42%");
        assert_eq!(Place::Percent(0).label(), "1%", "never 0%");
        assert_eq!(Place::Percent(100).label(), "99%", "never 100%");
        assert_eq!(Place::Top.rank(), 0);
        assert_eq!(Place::Bottom.rank(), 100);
    }

    fn crowded() -> StatusView {
        let mut crowded = view(StateName::Page);
        crowded.message.clear();
        crowded.right = "[12/34] /a long search query that goes on and on".into();
        crowded.notice = Some(Notice {
            text: "disconnected from agent session, retrying".into(),
            tone: NoticeTone::Error,
        });
        crowded.progress = Some(Place::Percent(37));
        crowded.input = Some(InputIcon::Mouse);
        crowded
    }

    #[test]
    fn should_never_paint_over_the_state_label_when_the_bar_is_narrow() {
        for theme in [Theme::dark(), Theme::light()] {
            for scale in [1.0, 1.5, 2.0, 3.0] {
                let mut bare = view(StateName::Page);
                bare.message.clear();
                bare.right.clear();
                let tag = shape(
                    &mut Fonts::new(),
                    &theme,
                    scale,
                    "PAGE",
                    TextStyle::mono(theme.muted).bold(),
                );
                let reach = (12.0 * scale + text_width(&tag) + 14.0 * scale).floor() as usize;
                for width in (40..=1200u32).step_by(7) {
                    let plain = painted_at(&theme, &bare, width, scale);
                    let full = painted_at(&theme, &crowded(), width, scale);
                    for (row, (a, b)) in plain
                        .chunks(width as usize)
                        .zip(full.chunks(width as usize))
                        .enumerate()
                    {
                        let reach = reach.min(width as usize);
                        assert_eq!(a[..reach], b[..reach], "row {row}, width {width}, {scale}");
                    }
                }
            }
        }
    }

    #[test]
    fn should_keep_the_right_side_apart_and_inside_its_room_when_laying_it_out() {
        let theme = Theme::dark();
        let mut fonts = Fonts::new();
        for scale in [1.0, 1.5, 2.0, 3.0] {
            let (from, gap) = (100.0 * scale, 14.0 * scale);
            for width in (40..=1200u32).step_by(7) {
                let to = width as f32 - 12.0 * scale;
                for view in [crowded(), {
                    let mut no_notice = crowded();
                    no_notice.notice = None;
                    no_notice
                }] {
                    let side = place_right(&mut fonts, &theme, scale, &view, from, to);
                    let mut spans = side.extents.clone();
                    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
                    for (left, right) in &spans {
                        assert!(*left >= from - 0.01, "{left} < {from} at {width}, {scale}");
                        assert!(*right <= to + 0.01, "{right} > {to} at {width}, {scale}");
                    }
                    for pair in spans.windows(2) {
                        assert!(
                            pair[0].1 + gap - 0.01 <= pair[1].0,
                            "{pair:?} touch at {width}, {scale}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn should_show_everything_when_there_is_room_and_cut_the_text_last_when_not() {
        let theme = Theme::dark();
        let mut fonts = Fonts::new();
        let wide = place_right(&mut fonts, &theme, 1.0, &crowded(), 60.0, 1200.0);
        assert_eq!(wide.extents.len(), 4, "icon, figure, text and notice");
        let mut seen = Vec::new();
        for to in (80..=700).step_by(4) {
            let side = place_right(&mut fonts, &theme, 1.0, &crowded(), 60.0, to as f32);
            seen.push((
                side.icon.is_some(),
                side.figure.is_some(),
                side.text.is_some(),
            ));
        }
        for pair in seen.windows(2) {
            assert!(
                (pair[0].0 <= pair[1].0) && (pair[0].1 <= pair[1].1),
                "the figure goes before the icon, and neither returns: {pair:?}"
            );
        }
        assert!(
            seen.iter()
                .any(|(icon, figure, text)| !icon && !figure && *text),
            "text is cut rather than the icon kept: {seen:?}"
        );
    }
}
