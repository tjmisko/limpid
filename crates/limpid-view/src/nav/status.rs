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

/// Space left and right of a bar's text, in px at scale 1.
pub(super) const BAR_PAD: f32 = 12.0;

/// Height of the bar in device pixels.
pub fn height(theme: &Theme, scale: f32) -> f32 {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    (font_size(theme) * 1.6 + 8.0).round() * scale
}

/// Whole pixel rows a bar takes at `scale`, so that a bar painted into rows
/// of its own never ends part way through one.
pub fn rows(theme: &Theme, scale: f32) -> u32 {
    height(theme, scale).round().max(1.0) as u32
}

/// The side the one-pixel rule is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// The bar is along the bottom: the rule is its upper edge.
    Above,
    /// The bar is along the top: the rule is its lower edge.
    Below,
}

/// The scale as the bars take it: finite and above zero, else 1.
pub(super) fn sane_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

/// Fill the bar `top..top + bar_height` of `canvas` with its surface and its
/// rule, and return where its text starts so that it sits in the middle. The
/// status bar and the path bar both look like this.
pub(super) fn paint_surface(
    canvas: &mut Canvas,
    theme: &Theme,
    scale: f32,
    top: f32,
    bar_height: f32,
    rule: Rule,
) -> f32 {
    let width = canvas.width() as f32;
    let thickness = scale.round().max(1.0);
    canvas.fill_rect(Rect::new(0.0, top, width, bar_height), theme.surface);
    let rule_y = match rule {
        Rule::Above => top,
        Rule::Below => top + bar_height - thickness,
    };
    canvas.fill_rect(Rect::new(0.0, rule_y, width, thickness), theme.rule);
    top + (bar_height - font_size(theme) * scale * 1.3) / 2.0
}

pub(super) fn font_size(theme: &Theme) -> f32 {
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

pub(super) fn text_width(block: &TextBlock) -> f32 {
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
    let scale = sane_scale(scale);
    let bar_height = height(theme, scale);
    let (width, total) = (canvas.width() as f32, canvas.height() as f32);
    if bar_height >= total {
        return;
    }
    let top = total - bar_height;
    let text_y = paint_surface(canvas, theme, scale, top, bar_height, Rule::Above);

    let pad = BAR_PAD * scale;
    let size = font_size(theme) * scale;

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

    let Arranged {
        right,
        hint_block,
        caret_w,
    } = arrange(fonts, theme, scale, view, x, width - pad);
    let middle = text_y + size * 0.62;
    let icon_room = icon_size(theme, scale);
    if let Some((icon, edge)) = right.icon {
        paint_icon(canvas, icon, &icon_room, edge, middle, theme.muted);
    }
    if let Some((figure, at)) = &right.figure {
        canvas.draw_text(fonts, figure, *at, text_y, theme.muted);
    }

    if let Some(typed) = &right.lead {
        canvas.draw_text(fonts, typed, x, text_y, theme.ink);
        if view.prompt.is_some() {
            let typed_w = text_width(typed);
            let caret_x = x + typed_w;
            if let Some(hint_block) = &hint_block {
                let room = right.lead_room - typed_w;
                if text_width(hint_block) <= room {
                    canvas.draw_text(fonts, hint_block, caret_x, text_y, theme.faint);
                }
            }
            // The caret stays inside the room the prompt was granted.
            if caret_x + caret_w <= x + right.lead_room {
                canvas.fill_rect(
                    Rect::new(caret_x, text_y + size * 0.1, caret_w, size * 1.1),
                    theme.ink,
                );
            }
        }
    }

    if let Some((notice, color, at)) = &right.notice {
        canvas.draw_text(fonts, notice, *at, text_y, *color);
    }
    if let Some((text, at)) = &right.text {
        canvas.draw_text(fonts, text, *at, text_y, theme.muted);
    }
}

/// What `paint` draws right of the state label.
struct Arranged {
    right: RightSide,
    /// The prompt's placeholder, dimmed, shown while nothing is typed.
    hint_block: Option<TextBlock>,
    caret_w: f32,
}

/// Decide what shows right of the state label in `from..to` and where: the
/// flash or prompt on the left, and the right side.
fn arrange(
    fonts: &mut Fonts,
    theme: &Theme,
    scale: f32,
    view: &StatusView,
    from: f32,
    to: f32,
) -> Arranged {
    let size = font_size(theme) * scale;
    let line = (size, size * 1.3);
    let caret_w = (size * 0.55).round().max(2.0);
    // What the left of the bar wants: the prompt being typed, else the flash.
    // Shaped whole here, then cut to the room that `place_right` grants.
    let flash = if view.prompt.is_none() {
        bounded_flash(&view.message, to, size)
    } else {
        String::new()
    };
    let typed_line = view
        .prompt
        .as_ref()
        .map(|prompt| format!("{}{}", prompt.sigil, prompt.text));
    let hint = view
        .prompt
        .as_ref()
        .filter(|prompt| prompt.text.is_empty() && !prompt.placeholder.is_empty())
        .map(|prompt| format!("  {}", prompt.placeholder));
    let hint_block = hint.as_deref().map(|hint| {
        let color = TextStyle::mono(theme.faint);
        shape(fonts, theme, scale, hint, color)
    });
    let cut_flash = |fonts: &mut Fonts, room: f32| {
        prompt::shape_start_in(fonts, theme, line, &flash, theme.ink, room)
    };
    let cut_typed = |fonts: &mut Fonts, room: f32| {
        let text = typed_line.as_deref().unwrap_or("");
        let room = (room - caret_w).max(0.0);
        prompt::shape_end_in(fonts, theme, line, text, theme.ink, room)
    };
    let cut: &dyn Fn(&mut Fonts, f32) -> TextBlock = if typed_line.is_some() {
        &cut_typed
    } else {
        &cut_flash
    };
    let lead = if typed_line.is_some() || !flash.is_empty() {
        let whole = cut(fonts, to);
        let extra = if typed_line.is_some() {
            let hint_w = hint_block.as_ref().map_or(0.0, text_width);
            hint_w.max(caret_w)
        } else {
            0.0
        };
        let wanted = text_width(&whole) + extra;
        Some(Lead { whole, wanted, cut })
    } else {
        None
    };

    let right = place_right(fonts, theme, scale, view, lead, from, to);
    Arranged {
        right,
        hint_block,
        caret_w,
    }
}

/// What the right side of the bar shows and where, left to right.
struct RightSide {
    /// What the left of the bar shows, from `from`, cut to fit.
    lead: Option<TextBlock>,
    /// The room the left was granted, from `from`.
    lead_room: f32,
    /// The mode icon and its right edge.
    icon: Option<(InputIcon, f32)>,
    figure: Option<(TextBlock, f32)>,
    text: Option<(TextBlock, f32)>,
    notice: Option<(TextBlock, Color, f32)>,
    /// The left and right edge of everything laid out, for tests.
    #[cfg(test)]
    extents: Vec<(f32, f32)>,
}

/// What the left of the bar wants, a flash or the prompt being typed.
struct Lead<'a> {
    /// The text shaped whole, as it shows when there is room for it.
    whole: TextBlock,
    /// The room it wants, which for a prompt includes its caret and hint.
    wanted: f32,
    /// The text cut to fit a room, with an ellipsis or nothing at all.
    cut: &'a dyn Fn(&mut Fonts, f32) -> TextBlock,
}

/// The longest flash worth shaping in a bar `width` wide: no more characters
/// than could show, with control characters made spaces. Keeps a very long
/// message cheap.
fn bounded_flash(text: &str, width: f32, size: f32) -> String {
    let shown = (width.max(0.0) / (size * prompt::NARROWEST)) as usize;
    text.chars()
        .take(shown.saturating_add(8))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// How `room` is shared by the left (`lead`) and the notice, each wanting
/// its width, with `gap` between them. Both whole when they fit; else each is
/// guaranteed half of what is left after the gap, and what one does not use
/// the other may. Returns `(lead, notice)`.
fn share_room(lead: f32, notice: f32, room: f32, gap: f32) -> (f32, f32) {
    if lead <= 0.0 {
        return (0.0, notice.min(room));
    }
    if notice <= 0.0 {
        return (lead.min(room), 0.0);
    }
    let both = (room - gap).max(0.0);
    let half = both / 2.0;
    if lead + notice <= both {
        (lead, notice)
    } else if lead <= half {
        (lead, both - lead)
    } else if notice <= half {
        (both - notice, notice)
    } else {
        (half, half)
    }
}

/// Lay out the left and right in `from..to`, the room the state label and
/// its gap leave. The left (a flash or prompt) starts at `from` and is kept
/// ahead of everything on the right. All of it fits with a gap between
/// neighbours, or the figure goes, then the icon; and if the left, text and
/// notice still do not fit, the left and the notice share the room (see
/// [`share_room`]), both cut with an ellipsis, and the text gets what is
/// left, cut or dropped. Nothing is left of `from`.
fn place_right(
    fonts: &mut Fonts,
    theme: &Theme,
    scale: f32,
    view: &StatusView,
    lead: Option<Lead<'_>>,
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
    let lead_w = lead.as_ref().map_or(0.0, |lead| lead.wanted).max(0.0);
    let (has_icon, has_figure) = (view.input.is_some(), view.progress.is_some());
    // The widest first: icon and figure, icon alone, neither.
    let stages = [(has_icon, has_figure), (has_icon, false), (false, false)];
    let mut chosen = (false, false);
    for (icon, figure) in stages {
        let mut parts = Vec::new();
        if lead_w > 0.0 {
            parts.push(lead_w);
        }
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
        lead: None,
        lead_room: 0.0,
        icon: None,
        figure: None,
        text: None,
        notice: None,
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
    }
    // What is left for the left, the notice and the text, which share it.
    let left = (edge - from).max(0.0);
    let cut = |fonts: &mut Fonts, text: &str, color: Color, room: f32| {
        let block = prompt::shape_start_in(fonts, theme, (size, size * 1.3), text, color, room);
        (text_width(&block) > 0.0).then_some(block)
    };
    let (lead_room, notice_room) = share_room(lead_w, notice_w, left, gap);
    let had_notice = notice.is_some();
    let mut notice_block = notice;
    if let Some((block, color)) = &mut notice_block
        && text_width(block) > notice_room
    {
        let source = view.notice.as_ref().map_or("", |n| n.text.as_str());
        match cut(fonts, source, *color, notice_room) {
            Some(cut_block) => *block = cut_block,
            None => notice_block = None,
        }
    }
    // A notice with no room for a character leaves its share to the left.
    let lead_room = if had_notice && notice_block.is_none() {
        lead_w.min(left)
    } else {
        lead_room
    };
    side.lead_room = lead_room;
    side.lead = lead.and_then(|lead| {
        let block = if lead_room >= lead.wanted {
            lead.whole
        } else {
            (lead.cut)(fonts, lead_room)
        };
        (text_width(&block) > 0.0).then_some(block)
    });
    let lead_used = side.lead.as_ref().map_or(0.0, text_width);
    #[cfg(test)]
    if lead_used > 0.0 {
        side.extents.push((from, from + lead_used));
    }
    let notice_w = notice_block
        .as_ref()
        .map_or(0.0, |(block, _)| text_width(block));
    let mut after_notice = left;
    if lead_used > 0.0 {
        after_notice -= lead_used + gap;
    }
    if notice_w > 0.0 {
        after_notice -= notice_w + gap;
    }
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
        edge = at - gap;
        side.text = Some((block, at));
    }
    if let Some((block, color)) = notice_block {
        let at = edge - text_width(&block);
        #[cfg(test)]
        side.extents.push((at, at + text_width(&block)));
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
    fn should_take_whole_rows_for_the_bar_when_the_scale_is_fractional() {
        let theme = Theme::dark();
        for scale in [0.5, 1.0, 1.25, 1.5, 2.0, 2.75, 3.0, f32::NAN, -1.0, 0.0] {
            let rows = rows(&theme, scale) as f32;
            assert!(rows >= 1.0);
            assert!((rows - height(&theme, scale)).abs() <= 0.5, "scale {scale}");
        }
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

    thread_local! {
        /// Loading the fonts costs more than painting a bar, and the sweeps
        /// paint thousands, so each test thread loads them once.
        static FONTS: std::cell::RefCell<Fonts> = std::cell::RefCell::new(Fonts::new());
    }

    fn painted(theme: &Theme, view: &StatusView) -> Vec<u32> {
        painted_at(theme, view, 600, 1.0)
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
        FONTS.with_borrow_mut(|fonts| painted_with(fonts, theme, view, width, scale))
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
                let tag = FONTS.with_borrow_mut(|fonts| {
                    shape(
                        fonts,
                        &theme,
                        scale,
                        "PAGE",
                        TextStyle::mono(theme.muted).bold(),
                    )
                });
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
                    let side = arrange(&mut fonts, &theme, scale, &view, from, to).right;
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
        let wide = arrange(&mut fonts, &theme, 1.0, &crowded(), 60.0, 1200.0).right;
        assert_eq!(wide.extents.len(), 4, "icon, figure, text and notice");
        let mut seen = Vec::new();
        for to in (80..=700).step_by(4) {
            let side = arrange(&mut fonts, &theme, 1.0, &crowded(), 60.0, to as f32).right;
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

    // The flash and the left of the bar.

    const FLASHES: [&str; 3] = [
        "Zoom 120%",
        "E447: Can't find file \"notes/very-long-name.md\" in path",
        "Yanked 2 blocks to the system clipboard and the register",
    ];

    /// Every mix of notice, search text, figure and icon around a flash.
    fn mixed(flash: &str, mix: u8) -> StatusView {
        let mut view = crowded();
        view.message = flash.into();
        if mix & 1 == 0 {
            view.notice = None;
        }
        if mix & 2 == 0 {
            view.right.clear();
        }
        if mix & 4 == 0 {
            view.progress = None;
        }
        if mix & 8 == 0 {
            view.input = None;
        }
        view
    }

    /// The left and right edge of everything `arrange` lays out, and the
    /// first position the flash may take.
    fn spans(side: &RightSide) -> Vec<(f32, f32)> {
        let mut spans = side.extents.clone();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        spans
    }

    fn flash_width(fonts: &mut Fonts, theme: &Theme, scale: f32, flash: &str) -> f32 {
        let mut view = mixed(flash, 0);
        view.right.clear();
        let side = arrange(fonts, theme, scale, &view, 100.0 * scale, 1.0e5).right;
        side.lead.as_ref().map_or(0.0, text_width)
    }

    #[test]
    fn should_keep_the_flash_and_the_right_side_apart_when_the_bar_is_any_width() {
        let theme = Theme::dark();
        let mut fonts = Fonts::new();
        for scale in [1.0, 1.5, 2.0, 3.0] {
            let (from, gap) = (100.0 * scale, 14.0 * scale);
            for width in (40..=1200u32).step_by(29) {
                let to = width as f32 - 12.0 * scale;
                for flash in FLASHES {
                    // Every mix for the flash that crowds, a few for the rest.
                    let every = flash == FLASHES[1];
                    for mix in (0..16).filter(|mix| every || [15, 3, 12].contains(mix)) {
                        let view = mixed(flash, mix);
                        let side = arrange(&mut fonts, &theme, scale, &view, from, to).right;
                        let spans = spans(&side);
                        let at = format!("{flash:?} mix {mix} at {width}, {scale}");
                        for (left, right) in &spans {
                            assert!(*left >= from - 0.01, "{left} < {from}: {at}");
                            assert!(*right <= to + 0.01, "{right} > {to}: {at}");
                        }
                        for pair in spans.windows(2) {
                            assert!(pair[0].1 + gap - 0.01 <= pair[1].0, "{pair:?} touch: {at}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn should_keep_the_flash_whole_ahead_of_the_search_figure_and_icon_when_it_fits() {
        let theme = Theme::dark();
        let mut fonts = Fonts::new();
        for scale in [1.0, 2.0] {
            let from = 100.0 * scale;
            for flash in FLASHES {
                let whole = flash_width(&mut fonts, &theme, scale, flash);
                assert!(whole > 0.0);
                for width in (40..=1200u32).step_by(31) {
                    let to = width as f32 - 12.0 * scale;
                    let mut view = mixed(flash, 0b1100);
                    view.right = "/search".into();
                    let side = arrange(&mut fonts, &theme, scale, &view, from, to).right;
                    let shown = side.lead.as_ref().map_or(0.0, text_width);
                    if to - from >= whole {
                        assert_eq!(shown, whole, "{flash:?} cut at {width}, {scale}");
                    } else {
                        assert!(
                            shown <= (to - from).max(0.0),
                            "{flash:?} at {width}, {scale}"
                        );
                        let others = side.icon.is_some() || side.figure.is_some();
                        assert!(
                            !others && side.text.is_none(),
                            "{flash:?} at {width}, {scale}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn should_drop_the_figure_then_the_icon_then_cut_the_search_when_a_flash_crowds_them() {
        let theme = Theme::dark();
        let mut fonts = Fonts::new();
        let scale = 1.0;
        let mut view = mixed(FLASHES[1], 0b1110);
        view.right = "/a long search query that goes on and on".into();
        let mut seen = Vec::new();
        for to in (100..=900).step_by(3) {
            let side = arrange(&mut fonts, &theme, scale, &view, 100.0, to as f32).right;
            seen.push((
                side.icon.is_some(),
                side.figure.is_some(),
                side.text.as_ref().map(|(block, _)| text_width(block)),
            ));
        }
        for pair in seen.windows(2) {
            assert!(pair[0].0 <= pair[1].0 && pair[0].1 <= pair[1].1, "{pair:?}");
        }
        assert!(
            seen.iter()
                .any(|(icon, figure, text)| !icon && !figure && text.is_some()),
            "the search is cut, not the icon kept, once the flash is up"
        );
    }

    #[test]
    fn should_share_room_between_the_flash_and_the_notice_when_both_are_long() {
        let gap = 10.0;
        assert_eq!(share_room(0.0, 50.0, 100.0, gap), (0.0, 50.0));
        assert_eq!(share_room(0.0, 500.0, 100.0, gap), (0.0, 100.0));
        assert_eq!(share_room(500.0, 0.0, 100.0, gap), (100.0, 0.0));
        assert_eq!(share_room(30.0, 40.0, 100.0, gap), (30.0, 40.0), "both fit");
        assert_eq!(
            share_room(30.0, 500.0, 100.0, gap),
            (30.0, 60.0),
            "short flash"
        );
        assert_eq!(
            share_room(500.0, 30.0, 100.0, gap),
            (60.0, 30.0),
            "short notice"
        );
        assert_eq!(
            share_room(500.0, 500.0, 100.0, gap),
            (45.0, 45.0),
            "half each"
        );
        assert_eq!(share_room(500.0, 500.0, 5.0, gap), (0.0, 0.0), "no room");
    }

    #[test]
    fn should_cut_both_with_ellipses_when_the_flash_and_notice_cannot_both_fit() {
        let theme = Theme::dark();
        let mut fonts = Fonts::new();
        let mut view = mixed(FLASHES[2], 0b0001);
        view.right.clear();
        let notice = view.notice.as_ref().unwrap().text.clone();
        let (from, to) = (100.0, 420.0);
        let side = arrange(&mut fonts, &theme, 1.0, &view, from, to).right;
        let lead = side.lead.expect("the flash keeps a part");
        let (cut, _, _) = side.notice.expect("the notice keeps a part");
        let whole = |text: &str, fonts: &mut Fonts| {
            text_width(&shape(fonts, &theme, 1.0, text, TextStyle::mono(theme.ink)))
        };
        assert!(text_width(&lead) < whole(FLASHES[2], &mut fonts));
        assert!(text_width(&cut) < whole(&notice, &mut fonts));
        assert!(
            text_width(&lead) > 40.0 && text_width(&cut) > 40.0,
            "both readable"
        );
        assert!(lead.glyphs().count() > 3 && cut.glyphs().count() > 3);
    }

    #[test]
    fn should_paint_nothing_of_the_flash_when_not_even_one_character_fits() {
        let theme = Theme::dark();
        let mut fonts = Fonts::new();
        let mut view = mixed("Zoom 120%", 0);
        view.right.clear();
        for scale in [1.0, 2.0] {
            let from = 100.0 * scale;
            for room in [-5.0f32, 0.0, 1.0, 3.0] {
                let side = arrange(&mut fonts, &theme, scale, &view, from, from + room).right;
                assert!(side.lead.is_none(), "{room} at {scale}");
            }
            let side = arrange(&mut fonts, &theme, scale, &view, from, from + 60.0 * scale).right;
            let lead = side.lead.expect("a few characters fit");
            assert!(text_width(&lead) <= 60.0 * scale);
        }
    }

    #[test]
    fn should_move_nothing_when_a_short_flash_shows_in_a_wide_bar() {
        let theme = Theme::dark();
        let mut fonts = Fonts::new();
        for scale in [1.0, 2.0] {
            let (from, to) = (100.0 * scale, 1200.0 * scale);
            let mut view = mixed("", 0b1111);
            let bare = arrange(&mut fonts, &theme, scale, &view, from, to).right;
            view.message = "Zoom 120%".into();
            let with = arrange(&mut fonts, &theme, scale, &view, from, to).right;
            assert_eq!(with.icon.map(|i| i.1), bare.icon.map(|i| i.1));
            assert_eq!(
                with.figure.as_ref().map(|f| f.1),
                bare.figure.as_ref().map(|f| f.1)
            );
            assert_eq!(
                with.text.as_ref().map(|t| t.1),
                bare.text.as_ref().map(|t| t.1)
            );
            assert_eq!(
                with.notice.as_ref().map(|n| n.2),
                bare.notice.as_ref().map(|n| n.2)
            );
            assert!(with.lead.is_some() && bare.lead.is_none());
        }
    }

    #[test]
    fn should_return_the_right_side_exactly_when_the_flash_expires() {
        let theme = Theme::dark();
        let mut fonts = Fonts::new();
        let mut status = Status::default();
        status.flash(FLASHES[1], 1000, 1600);
        for scale in [1.0, 2.0] {
            for width in (200..=1200u32).step_by(250) {
                let mut view = mixed("", 0b1111);
                let before = painted_with(&mut fonts, &theme, &view, width, scale);
                view.message = status.current(1500).unwrap_or("").into();
                assert_ne!(
                    painted_with(&mut fonts, &theme, &view, width, scale),
                    before
                );
                view.message = status.current(2600).unwrap_or("").into();
                assert_eq!(
                    painted_with(&mut fonts, &theme, &view, width, scale),
                    before
                );
            }
        }
    }

    fn painted_with(
        fonts: &mut Fonts,
        theme: &Theme,
        view: &StatusView,
        width: u32,
        scale: f32,
    ) -> Vec<u32> {
        let mut pixels = vec![0u32; (width * 120) as usize];
        paint(
            &mut Canvas::new(&mut pixels, width, 120),
            fonts,
            theme,
            scale,
            view,
        );
        pixels
    }

    #[test]
    fn should_never_paint_over_the_state_label_when_a_flash_shows() {
        for theme in [Theme::dark(), Theme::light()] {
            let mut fonts = Fonts::new();
            for scale in [1.0, 1.5, 2.0, 3.0] {
                let mut bare = view(StateName::Page);
                bare.message.clear();
                bare.right.clear();
                let tag = shape(
                    &mut fonts,
                    &theme,
                    scale,
                    "PAGE",
                    TextStyle::mono(theme.muted).bold(),
                );
                let reach = (12.0 * scale + text_width(&tag) + 14.0 * scale).floor() as usize;
                for width in (40..=1200u32).step_by(41) {
                    let plain = painted_with(&mut fonts, &theme, &bare, width, scale);
                    for mix in [0b1111, 0b0001] {
                        let full =
                            painted_with(&mut fonts, &theme, &mixed(FLASHES[1], mix), width, scale);
                        for (row, (a, b)) in plain
                            .chunks(width as usize)
                            .zip(full.chunks(width as usize))
                            .enumerate()
                        {
                            let reach = reach.min(width as usize);
                            assert_eq!(a[..reach], b[..reach], "row {row}, {width}, {scale}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn should_paint_only_inside_the_laid_out_extents_when_a_flash_shows() {
        for theme in [Theme::dark(), Theme::light()] {
            let mut fonts = Fonts::new();
            for scale in [1.0, 2.0] {
                let (pad, size) = (12.0 * scale, font_size(&theme) * scale);
                let tag = shape(
                    &mut fonts,
                    &theme,
                    scale,
                    "PAGE",
                    TextStyle::mono(theme.muted).bold(),
                );
                let from = pad + text_width(&tag) + 14.0 * scale;
                let margin = (size * 0.3).ceil() as i32;
                let inset = (scale * 2.0).ceil() as u32;
                for width in (60..=900u32).step_by(53) {
                    let view = mixed(FLASHES[1], 0b1111);
                    let side =
                        arrange(&mut fonts, &theme, scale, &view, from, width as f32 - pad).right;
                    let bare = painted_with(
                        &mut fonts,
                        &theme,
                        &StatusView {
                            message: String::new(),
                            right: String::new(),
                            notice: None,
                            progress: None,
                            input: None,
                            ..view.clone()
                        },
                        width,
                        scale,
                    );
                    let full = painted_with(&mut fonts, &theme, &view, width, scale);
                    let rows = full.len() / width as usize;
                    for row in (rows as u32 - 3 * inset - 1)..rows as u32 {
                        for col in from.ceil() as u32..width {
                            let at = (row * width + col) as usize;
                            if full[at] == bare[at] {
                                continue;
                            }
                            let inside = side.extents.iter().any(|(l, r)| {
                                (col as i32) >= (*l as i32 - margin)
                                    && (col as i32) <= (*r as i32 + margin)
                            });
                            assert!(
                                inside,
                                "col {col} row {row} outside extents at {width}, {scale}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn should_stay_inside_the_room_when_the_flash_is_hostile() {
        let theme = Theme::dark();
        let mut fonts = Fonts::new();
        let hostile = [
            "line one\nline two\r\nthree".to_string(),
            "tab\there \u{1b}[31mred\u{7} bell \u{0} nul".to_string(),
            "\u{2028}\u{2029}\u{85}".repeat(50),
            "日本語のメッセージ".repeat(60),
            "e\u{301}".repeat(400),
            "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}".repeat(80),
            "\u{5e9}\u{5dc}\u{5d5}\u{5dd} abc ".repeat(80),
            format!("a{}", "\u{301}".repeat(50_000)),
            "\u{200b}".repeat(50_000),
            "x".repeat(2_000_000),
        ];
        for flash in &hostile {
            for scale in [1.0, 2.0] {
                let (from, to) = (100.0 * scale, 400.0 * scale);
                let mut view = mixed("", 0b1111);
                view.message = flash.clone();
                let side = arrange(&mut fonts, &theme, scale, &view, from, to).right;
                let shown = side.lead.as_ref().map_or(0.0, text_width);
                assert!(
                    shown <= to - from,
                    "{} chars at {scale}",
                    flash.chars().count()
                );
                if let Some(lead) = &side.lead {
                    assert!(lead.line_count() <= 1);
                }
                let mut pixels = vec![0u32; 400 * 80];
                paint(
                    &mut Canvas::new(&mut pixels, 400, 80),
                    &mut fonts,
                    &theme,
                    scale,
                    &view,
                );
            }
        }
    }

    #[test]
    fn should_keep_a_prompt_apart_from_the_right_side_when_it_is_long() {
        let theme = Theme::dark();
        let mut fonts = Fonts::new();
        for scale in [1.0, 2.0] {
            let (from, gap) = (100.0 * scale, 14.0 * scale);
            for width in (40..=900u32).step_by(37) {
                for typed in ["", "wq", "e a very long command that is typed out in full"] {
                    let mut view = mixed("", 0b1111);
                    view.prompt = Some(Prompt {
                        sigil: ':',
                        text: typed.into(),
                        placeholder: "command",
                    });
                    let to = width as f32 - 12.0 * scale;
                    let arranged = arrange(&mut fonts, &theme, scale, &view, from, to);
                    let spans = spans(&arranged.right);
                    for pair in spans.windows(2) {
                        assert!(pair[0].1 + gap - 0.01 <= pair[1].0, "{pair:?} at {width}");
                    }
                    for (left, right) in &spans {
                        assert!(*left >= from - 0.01 && *right <= to + 0.01, "{width}");
                    }
                    let shown = arranged.right.lead.as_ref().map_or(0.0, text_width);
                    assert!(shown <= arranged.right.lead_room + 0.01);
                }
            }
        }
    }

    #[test]
    fn should_show_the_flash_before_any_search_or_notice_when_the_room_is_tiny() {
        let theme = Theme::dark();
        let mut fonts = Fonts::new();
        for scale in [1.0, 2.0] {
            let view = mixed("Zoom 120%", 0b1111);
            for room in (0..=600).step_by(2) {
                let (from, to) = (100.0 * scale, 100.0 * scale + room as f32);
                let side = arrange(&mut fonts, &theme, scale, &view, from, to).right;
                if side.text.is_some() || side.notice.is_some() {
                    assert!(side.lead.is_some(), "room {room} at {scale}");
                }
            }
        }
    }
}
