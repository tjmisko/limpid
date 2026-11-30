//! How far through the document the reader is, for the status bar.
//!
//! The layout is lazy: the height of the whole page is known only once every
//! block is laid out, which may never happen while the reader is near the
//! top. So the figure is measured in source text instead, which is known for
//! the whole document, and uses only the blocks around the window, which are
//! always laid out. With `a` and `b` the shares of the source above the top
//! and above the bottom of the window, and `b - a` the share the window
//! holds, the scrolled share is `a / (1 - (b - a))`. That is 0 at the top and
//! 1 when the window reaches the end, and equals the scrollbar position on a
//! page whose height follows its source length. What the window shows is
//! counted by its source, so a tall image or a long table does not move the
//! number more than the text it replaces.

use crate::layout::Layout;
use limpid_core::doc::Doc;

/// Whole percent of the document above the top edge of a window `viewport`
/// device pixels tall, scrolled to `scroll`.
///
/// `None` for a page with nothing laid out. 100 exactly when the end of the
/// last block is in the window (so for a page that fits), never before.
pub fn percent(layout: &Layout, doc: &Doc, scroll: f32, viewport: f32) -> Option<u8> {
    let first = doc.blocks.first()?;
    let last = doc.blocks.last()?;
    if layout.blocks.is_empty() || !scroll.is_finite() || !viewport.is_finite() {
        return None;
    }
    let viewport = viewport.max(0.0);
    if layout.is_complete() && scroll + viewport >= layout.covered() - 0.5 {
        return Some(100);
    }
    let (start, end) = (first.src.start, last.src.end);
    let share = |y: f32| source_share(layout, y, start, end);
    let above = share(scroll);
    let held = share(scroll + viewport) - above;
    let room = 1.0 - held;
    // A window holding all but nothing of the source and still not at the
    // end: the end is a single block taller than the window.
    let read = if room > 0.01 { above / room } else { above };
    Some((read.clamp(0.0, 1.0) * 100.0).floor().min(99.0) as u8)
}

/// The share of the source from `start` to `end` that lies above document
/// height `y`: inside a block by how far down it `y` is, flat between blocks.
fn source_share(layout: &Layout, y: f32, start: usize, end: usize) -> f32 {
    let Some(at) = layout.block_at(y) else {
        return 0.0;
    };
    let block = &layout.blocks[at];
    let offset = if y >= block.rect.bottom() || block.rect.h <= 0.0 {
        block.src.end
    } else {
        let down = ((y - block.rect.y) / block.rect.h).clamp(0.0, 1.0);
        block.src.start + (down * block.src.len() as f32) as usize
    };
    let span = end.saturating_sub(start).max(1) as f32;
    (offset.saturating_sub(start) as f32 / span).clamp(0.0, 1.0)
}

/// What the bar showed last, to keep the number from stepping against the
/// direction of the scroll when a long block of source passes the window.
#[derive(Debug, Default)]
pub struct Steady {
    seen: Option<Seen>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Seen {
    /// What the figure depends on besides the scroll: the window, the zoom
    /// and the text. A change starts it afresh.
    key: [u32; 5],
    scroll: f32,
    shown: u8,
}

impl Steady {
    /// The figure to show for `raw` at `scroll`: no lower than the last one
    /// when scrolling down, no higher when scrolling up. Only a `raw` of 100
    /// shows 100, and the figure follows `raw` to 0 and 100 exactly.
    pub fn settle(&mut self, key: [u32; 5], scroll: f32, raw: u8) -> u8 {
        let shown = match self.seen {
            Some(seen) if seen.key == key && scroll > seen.scroll => raw.max(seen.shown),
            Some(seen) if seen.key == key && scroll < seen.scroll => raw.min(seen.shown),
            Some(seen) if seen.key == key => seen.shown,
            _ => raw,
        };
        let shown = if raw == 100 { 100 } else { shown.min(99) };
        let shown = if scroll <= 0.0 { raw } else { shown };
        self.seen = Some(Seen { key, scroll, shown });
        shown
    }

    /// The figure shown last.
    pub fn shown(&self) -> Option<u8> {
        self.seen.map(|seen| seen.shown)
    }

    pub fn forget(&mut self) {
        self.seen = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u32; 5] = [1, 2, 3, 4, 5];

    #[test]
    fn should_not_step_back_when_scrolling_down_and_the_raw_figure_dips() {
        let mut steady = Steady::default();
        assert_eq!(steady.settle(KEY, 100.0, 40), 40);
        assert_eq!(steady.settle(KEY, 200.0, 38), 40);
        assert_eq!(steady.settle(KEY, 300.0, 45), 45);
    }

    #[test]
    fn should_not_step_forward_when_scrolling_up_and_the_raw_figure_rises() {
        let mut steady = Steady::default();
        steady.settle(KEY, 300.0, 45);
        assert_eq!(steady.settle(KEY, 200.0, 47), 45);
        assert_eq!(steady.settle(KEY, 100.0, 30), 30);
    }

    #[test]
    fn should_follow_the_raw_figure_when_the_window_or_text_changed() {
        let mut steady = Steady::default();
        steady.settle(KEY, 300.0, 70);
        assert_eq!(steady.settle([1, 2, 3, 4, 6], 310.0, 20), 20);
    }

    #[test]
    fn should_show_zero_at_the_top_and_100_only_at_the_end() {
        let mut steady = Steady::default();
        steady.settle(KEY, 500.0, 99);
        assert_eq!(steady.settle(KEY, 0.0, 0), 0);
        steady.settle(KEY, 400.0, 98);
        assert_eq!(steady.settle(KEY, 500.0, 100), 100);
        assert_eq!(steady.settle(KEY, 450.0, 97), 97, "leaving the end");
        assert_eq!(steady.settle(KEY, 460.0, 96), 97);
    }

    #[test]
    fn should_hold_the_last_figure_when_the_scroll_has_not_moved() {
        let mut steady = Steady::default();
        steady.settle(KEY, 100.0, 40);
        assert_eq!(steady.settle(KEY, 100.0, 41), 40);
    }
}
