//! Where the reader is in the document, for the status bar, in vim's terms:
//! `Top`, `Bottom`, `All`, or a percentage from 1 to 99.
//!
//! The layout is lazy: the height of the whole page is known only once every
//! block is laid out, which may never happen while the reader is near the
//! top. So the percentage is measured in source text instead, which is known
//! for the whole document, and uses only the blocks around the window, which
//! are always laid out. With `a` and `b` the shares of the source above the
//! top and above the bottom of the window, and `b - a` the share the window
//! holds, the scrolled share is `a / (1 - (b - a))`. That is 0 at the top and
//! 1 when the window reaches the end, and equals the scrollbar position on a
//! page whose height follows its source length. What the window shows is
//! counted by its source, so a tall image or a long table does not move the
//! number more than the text it replaces.

use super::status::Place;
use crate::layout::Layout;
use limpid_core::doc::Doc;

/// Where a window `viewport` device pixels tall, scrolled to `scroll`, is.
///
/// `None` for a page with nothing laid out. `Bottom` and `All` exactly when
/// the end of the last block is in the window (the layout is complete by
/// then), `Top` exactly when scrolled to the very top, never before.
pub fn place(layout: &Layout, doc: &Doc, scroll: f32, viewport: f32) -> Option<Place> {
    let first = doc.blocks.first()?;
    let last = doc.blocks.last()?;
    if layout.blocks.is_empty() || !scroll.is_finite() || !viewport.is_finite() {
        return None;
    }
    let viewport = viewport.max(0.0);
    if layout.is_complete() && scroll + viewport >= layout.covered() - 0.5 {
        let top_in_view = scroll <= layout.blocks[0].rect.y + 0.5;
        return Some(if top_in_view {
            Place::All
        } else {
            Place::Bottom
        });
    }
    if scroll <= 0.0 {
        return Some(Place::Top);
    }
    let (start, end) = (first.src.start, last.src.end);
    let share = |y: f32| source_share(layout, y, start, end);
    let above = share(scroll);
    let held = share(scroll + viewport) - above;
    let room = 1.0 - held;
    // A window holding all but nothing of the source and still not at the
    // end: the end is a single block taller than the window.
    let read = if room > 0.01 { above / room } else { above };
    let percent = (read.clamp(0.0, 1.0) * 100.0).floor() as u8;
    Some(Place::Percent(percent.clamp(1, 99)))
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
    shown: Place,
}

impl Steady {
    /// What to show for `raw` at `scroll`: a percentage no lower than the
    /// last one when scrolling down, no higher when scrolling up, and always
    /// within 1 to 99. `Top`, `Bottom` and `All` are exact and pass through.
    pub fn settle(&mut self, key: [u32; 5], scroll: f32, raw: Place) -> Place {
        let shown = match (raw, self.seen) {
            (Place::Percent(now), Some(seen)) if seen.key == key => {
                let before = seen.shown.rank();
                let held = if scroll > seen.scroll {
                    now.max(before)
                } else if scroll < seen.scroll {
                    now.min(before)
                } else {
                    before
                };
                Place::Percent(held.clamp(1, 99))
            }
            _ => raw,
        };
        self.seen = Some(Seen { key, scroll, shown });
        shown
    }

    /// What was shown last.
    pub fn shown(&self) -> Option<Place> {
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
    use Place::{Bottom, Percent, Top};

    #[test]
    fn should_not_step_back_when_scrolling_down_and_the_raw_figure_dips() {
        let mut steady = Steady::default();
        assert_eq!(steady.settle(KEY, 100.0, Percent(40)), Percent(40));
        assert_eq!(steady.settle(KEY, 200.0, Percent(38)), Percent(40));
        assert_eq!(steady.settle(KEY, 300.0, Percent(45)), Percent(45));
    }

    #[test]
    fn should_not_step_forward_when_scrolling_up_and_the_raw_figure_rises() {
        let mut steady = Steady::default();
        steady.settle(KEY, 300.0, Percent(45));
        assert_eq!(steady.settle(KEY, 200.0, Percent(47)), Percent(45));
        assert_eq!(steady.settle(KEY, 100.0, Percent(30)), Percent(30));
    }

    #[test]
    fn should_follow_the_raw_figure_when_the_window_or_text_changed() {
        let mut steady = Steady::default();
        steady.settle(KEY, 300.0, Percent(70));
        assert_eq!(
            steady.settle([1, 2, 3, 4, 6], 310.0, Percent(20)),
            Percent(20)
        );
    }

    #[test]
    fn should_show_top_and_bottom_only_when_the_edge_is_reached() {
        let mut steady = Steady::default();
        steady.settle(KEY, 500.0, Percent(99));
        assert_eq!(steady.settle(KEY, 0.0, Top), Top);
        steady.settle(KEY, 400.0, Percent(98));
        assert_eq!(steady.settle(KEY, 500.0, Bottom), Bottom);
        assert_eq!(steady.settle(KEY, 450.0, Percent(97)), Percent(97));
        assert_eq!(steady.settle(KEY, 460.0, Percent(96)), Percent(97));
    }

    #[test]
    fn should_leave_the_edge_with_a_percentage_when_scrolling_off_top_or_bottom() {
        let mut steady = Steady::default();
        steady.settle(KEY, 0.0, Top);
        assert_eq!(steady.settle(KEY, 5.0, Percent(1)), Percent(1));
        steady.settle(KEY, 900.0, Bottom);
        assert_eq!(steady.settle(KEY, 890.0, Percent(99)), Percent(99));
        steady.settle(KEY, 0.0, Top);
        assert_eq!(steady.settle(KEY, 5.0, Percent(0)), Percent(1), "never 0%");
        assert_eq!(
            steady.settle(KEY, 9.0, Percent(100)),
            Percent(99),
            "never 100%"
        );
    }

    #[test]
    fn should_hold_the_last_figure_when_the_scroll_has_not_moved() {
        let mut steady = Steady::default();
        steady.settle(KEY, 100.0, Percent(40));
        assert_eq!(steady.settle(KEY, 100.0, Percent(41)), Percent(40));
    }
}
