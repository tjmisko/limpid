use super::fields::Pending;
use std::ops::Range;

#[derive(Clone)]
pub(super) struct SourceEdit {
    pub target: Range<usize>,
    pub before: String,
    pub after: String,
}

#[derive(Clone)]
pub(super) struct Edit {
    pub before: Pending,
    pub after: Pending,
    pub source: Option<SourceEdit>,
}

#[derive(Default)]
pub(super) struct History {
    undo: Vec<Edit>,
    redo: Vec<Edit>,
}

impl History {
    fn push(&mut self, edit: Edit) {
        self.undo.push(edit);
        self.redo.clear();
    }

    pub fn record_pending(&mut self, before: Pending, after: Pending) {
        if before == after {
            return;
        }
        self.push(Edit {
            before,
            after,
            source: None,
        });
    }

    pub fn record_block(&mut self, before: Pending, after: Pending, source: SourceEdit) {
        self.push(Edit {
            before,
            after,
            source: Some(source),
        });
    }

    pub fn take_undo(&mut self) -> Option<Edit> {
        self.undo.pop()
    }

    pub fn take_redo(&mut self) -> Option<Edit> {
        self.redo.pop()
    }

    pub fn finish_undo(&mut self, edit: Edit) {
        self.redo.push(edit);
    }

    pub fn finish_redo(&mut self, edit: Edit) {
        self.undo.push(edit);
    }

    pub fn abort_undo(&mut self, edit: Edit) {
        self.undo.push(edit);
    }

    pub fn abort_redo(&mut self, edit: Edit) {
        self.redo.push(edit);
    }
}
