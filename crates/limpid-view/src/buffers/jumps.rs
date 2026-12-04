//! The window's jumplist: the places the cursor jumped from, across buffers,
//! walked with `ctrl+o` and `ctrl+i`.
//!
//! It follows vim, with one choice made: a new jump made after going back
//! drops the entries ahead of the cursor, as vim does with
//! `jumpoptions=stack`. Without it, a jump would leave a branch of stale
//! places ahead that `ctrl+i` would wander into.

use super::BufferId;
use crate::nav::Position;

/// vim keeps a hundred.
pub const MAX_JUMPS: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Jump {
    pub buffer: BufferId,
    pub position: Position,
}

impl Jump {
    /// Two jumps to the same block of the same buffer are the same place.
    fn same_place(&self, other: &Jump) -> bool {
        self.buffer == other.buffer && self.position.block == other.position.block
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct JumpList {
    entries: Vec<Jump>,
    /// Where `ctrl+o` and `ctrl+i` stand. `entries.len()` means past the
    /// newest entry, where a new jump starts from.
    at: usize,
}

impl JumpList {
    pub fn entries(&self) -> &[Jump] {
        &self.entries
    }

    pub fn at(&self) -> usize {
        self.at
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.at = 0;
    }

    /// Add `jump`, the place the cursor jumped from. Entries ahead of the
    /// cursor go; an older entry for the same place moves to the end.
    pub fn record(&mut self, jump: Jump) {
        self.entries.truncate(self.at);
        self.push_unique(jump);
        self.at = self.entries.len();
    }

    fn push_unique(&mut self, jump: Jump) {
        self.entries.retain(|entry| !entry.same_place(&jump));
        self.entries.push(jump);
        if self.entries.len() > MAX_JUMPS {
            self.entries.remove(0);
        }
    }

    /// `count` steps back from `current`, skipping entries whose buffer is
    /// gone. Going back from past the newest entry first records `current`,
    /// so `ctrl+i` can return to it. `None` when there is nowhere to go.
    pub fn back(
        &mut self,
        current: Jump,
        count: usize,
        alive: impl Fn(BufferId) -> bool,
    ) -> Option<Jump> {
        if self.at >= self.entries.len() {
            self.push_unique(current);
            self.at = self.entries.len() - 1;
        }
        let mut target = None;
        let mut left = count.max(1);
        for at in (0..self.at).rev() {
            if !alive(self.entries[at].buffer) || self.entries[at].same_place(&current) {
                continue;
            }
            target = Some(at);
            left -= 1;
            if left == 0 {
                break;
            }
        }
        let target = target?;
        self.at = target;
        Some(self.entries[target])
    }

    /// `count` steps forward, skipping entries whose buffer is gone.
    pub fn forward(&mut self, count: usize, alive: impl Fn(BufferId) -> bool) -> Option<Jump> {
        let mut target = None;
        let mut left = count.max(1);
        for (at, entry) in self.entries.iter().enumerate().skip(self.at + 1) {
            if !alive(entry.buffer) {
                continue;
            }
            target = Some(at);
            left -= 1;
            if left == 0 {
                break;
            }
        }
        let target = target?;
        self.at = target;
        Some(self.entries[target])
    }

    /// Stand on entry `index`, as when it is chosen from `:jumps`.
    pub fn go_to(&mut self, index: usize) -> Option<Jump> {
        let jump = *self.entries.get(index)?;
        self.at = index;
        Some(jump)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(buffer: BufferId, block: usize) -> Jump {
        Jump {
            buffer,
            position: Position {
                block,
                scroll: block as f32 * 10.0,
            },
        }
    }

    fn blocks(list: &JumpList) -> Vec<(BufferId, usize)> {
        list.entries()
            .iter()
            .map(|jump| (jump.buffer, jump.position.block))
            .collect()
    }

    const ALL: fn(BufferId) -> bool = |_| true;

    #[test]
    fn should_return_with_ctrl_i_to_where_ctrl_o_started() {
        let mut list = JumpList::default();
        list.record(at(1, 0));
        list.record(at(1, 5));
        // Now at block 9.
        assert_eq!(list.back(at(1, 9), 1, ALL), Some(at(1, 5)));
        assert_eq!(list.back(at(1, 5), 1, ALL), Some(at(1, 0)));
        assert_eq!(list.back(at(1, 0), 1, ALL), None, "nothing older");
        assert_eq!(list.forward(1, ALL), Some(at(1, 5)));
        assert_eq!(list.forward(1, ALL), Some(at(1, 9)), "where it started");
        assert_eq!(list.forward(1, ALL), None, "nothing newer");
    }

    #[test]
    fn should_drop_the_entries_ahead_when_jumping_after_going_back() {
        let mut list = JumpList::default();
        list.record(at(1, 0));
        list.record(at(1, 5));
        list.back(at(1, 9), 2, ALL);
        // At block 0; a new jump from there.
        list.record(at(1, 0));
        assert_eq!(blocks(&list), vec![(1, 0)]);
        assert_eq!(list.forward(1, ALL), None, "the old branch is gone");
    }

    #[test]
    fn should_move_a_repeated_place_to_the_end() {
        let mut list = JumpList::default();
        list.record(at(1, 0));
        list.record(at(1, 5));
        list.record(at(1, 0));
        assert_eq!(blocks(&list), vec![(1, 5), (1, 0)]);
    }

    #[test]
    fn should_skip_entries_whose_buffer_closed() {
        let mut list = JumpList::default();
        list.record(at(1, 0));
        list.record(at(2, 3));
        let alive = |buffer| buffer != 2;
        assert_eq!(list.back(at(1, 7), 1, alive), Some(at(1, 0)));
        assert_eq!(list.forward(1, alive), Some(at(1, 7)), "2 is skipped");
    }

    #[test]
    fn should_step_several_entries_at_once_with_a_count() {
        let mut list = JumpList::default();
        for block in 0..4 {
            list.record(at(1, block));
        }
        assert_eq!(list.back(at(1, 9), 3, ALL), Some(at(1, 1)));
        assert_eq!(list.forward(2, ALL), Some(at(1, 3)));
    }

    #[test]
    fn should_go_as_far_as_it_can_when_the_count_is_too_large() {
        let mut list = JumpList::default();
        list.record(at(1, 0));
        assert_eq!(list.back(at(1, 9), 50, ALL), Some(at(1, 0)));
    }

    #[test]
    fn should_keep_at_most_a_hundred_entries() {
        let mut list = JumpList::default();
        for block in 0..150 {
            list.record(at(1, block));
        }
        assert_eq!(list.entries().len(), MAX_JUMPS);
        assert_eq!(list.entries()[0].position.block, 50);
    }

    #[test]
    fn should_not_step_onto_the_place_it_is_already_at() {
        let mut list = JumpList::default();
        list.record(at(1, 0));
        list.record(at(1, 4));
        // Already at block 4: going back lands on block 0.
        assert_eq!(list.back(at(1, 4), 1, ALL), Some(at(1, 0)));
    }

    #[test]
    fn should_forget_everything_on_clear() {
        let mut list = JumpList::default();
        list.record(at(1, 0));
        list.clear();
        assert!(list.entries().is_empty());
        assert_eq!(list.back(at(1, 3), 1, ALL), None);
    }
}
