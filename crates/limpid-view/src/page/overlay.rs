//! The picker drawn over a page: `:open` and `:recent` list files, `:ls`
//! lists buffers. A page that shows an overlay forwards input to it and
//! polls it for what was chosen.

use crate::{
    nav::{
        command::{BufferCommand, ListKind, PickScope},
        complete::PathBase,
    },
    paint::Canvas,
    picker::{FixedList, Picked, PickerPage, PickerScope},
    text::Fonts,
    theme::Theme,
    window::{Page, PointerEvent},
};
use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Duration};
use winit::{event::KeyEvent, keyboard::ModifiersState, window::CursorIcon};

/// What the overlay finished with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverlayDone {
    Dismissed,
    /// The file picker chose a file.
    Open(PathBuf),
    /// A list chose its row.
    Row(ListKind, usize),
    /// A buffer command typed on the overlay's `:` line.
    Command(BufferCommand),
}

#[derive(Default)]
pub struct Overlay {
    picker: Option<PickerPage>,
    /// The list shown, or `None` for the file picker.
    kind: Option<ListKind>,
    outcome: Rc<RefCell<Option<Picked>>>,
}

impl Overlay {
    pub fn is_open(&self) -> bool {
        self.picker.is_some()
    }

    /// Where the file picker showing searches.
    #[cfg(test)]
    pub fn picker_root(&self) -> Option<&std::path::Path> {
        self.picker
            .as_ref()
            .filter(|_| self.kind.is_none())
            .map(|picker| picker.root())
    }

    /// Whether a list (not the file picker) is showing.
    pub fn list_kind(&self) -> Option<ListKind> {
        self.picker.as_ref().and(self.kind)
    }

    fn done_sink(&self) -> Box<dyn FnMut(Picked)> {
        let outcome = self.outcome.clone();
        Box::new(move |picked| *outcome.borrow_mut() = Some(picked))
    }

    /// Where the paths on the overlay's `:` line start. The page it is drawn
    /// over resolves them, so this is not where the picker searches.
    pub fn set_path_base(&mut self, base: PathBase) {
        if let Some(picker) = self.picker.as_mut() {
            picker.set_path_base(base);
        }
    }

    #[cfg(test)]
    pub fn picker(&self) -> Option<&PickerPage> {
        self.picker.as_ref()
    }

    /// `:open` and `:recent`. A second call while one shows does nothing.
    pub fn start_picker(
        &mut self,
        scope: PickScope,
        root: PathBuf,
        base: PathBase,
        theme: Theme,
        fonts: Rc<RefCell<Fonts>>,
        modifiers: ModifiersState,
    ) {
        let scope = match scope {
            PickScope::All => PickerScope::All,
            PickScope::Recent => PickerScope::RecentOnly,
        };
        self.start_scope(scope, root, base, theme, fonts, modifiers);
    }

    /// The picker listing `scope`. A second call while one shows does nothing.
    pub fn start_scope(
        &mut self,
        scope: PickerScope,
        root: PathBuf,
        base: PathBase,
        theme: Theme,
        fonts: Rc<RefCell<Fonts>>,
        modifiers: ModifiersState,
    ) {
        if self.picker.is_some() {
            return;
        }
        let mut picker = PickerPage::overlay(root, scope, theme, fonts, self.done_sink());
        picker.modifiers_changed(modifiers);
        picker.set_path_base(base);
        self.outcome.borrow_mut().take();
        self.picker = Some(picker);
        self.kind = None;
    }

    /// `:ls` and the other lists; replaces whatever overlay was showing.
    pub fn show_list(
        &mut self,
        kind: ListKind,
        list: FixedList,
        base: PathBase,
        theme: Theme,
        fonts: Rc<RefCell<Fonts>>,
        modifiers: ModifiersState,
    ) {
        let root = base.cwd.clone();
        let mut picker = PickerPage::list(list, root, theme, fonts, self.done_sink());
        picker.modifiers_changed(modifiers);
        picker.set_path_base(base);
        self.outcome.borrow_mut().take();
        self.picker = Some(picker);
        self.kind = Some(kind);
    }

    /// What the overlay chose, once it has finished; it is closed then.
    pub fn poll(&mut self) -> Option<OverlayDone> {
        let picked = self.outcome.borrow_mut().take()?;
        self.picker = None;
        let kind = self.kind.take();
        Some(match picked {
            Picked::Dismissed => OverlayDone::Dismissed,
            Picked::Path(path) => OverlayDone::Open(path),
            Picked::Row(row) => match kind {
                Some(kind) => OverlayDone::Row(kind, row),
                None => OverlayDone::Dismissed,
            },
            Picked::Command(command) => OverlayDone::Command(command),
        })
    }

    /// A message for the open overlay's status slot.
    pub fn set_notice(&mut self, text: impl Into<String>) {
        if let Some(picker) = self.picker.as_mut() {
            picker.set_notice(text);
        }
    }

    pub fn paint(&mut self, canvas: &mut Canvas, scale: f32) {
        if let Some(picker) = self.picker.as_mut() {
            picker.paint(canvas, scale);
        }
    }

    /// Returns whether the overlay took the key.
    pub fn key(&mut self, event: &KeyEvent) -> bool {
        let Some(picker) = self.picker.as_mut() else {
            return false;
        };
        picker.key(event);
        true
    }

    pub fn modifiers_changed(&mut self, modifiers: ModifiersState) {
        if let Some(picker) = self.picker.as_mut() {
            picker.modifiers_changed(modifiers);
        }
    }

    pub fn pointer(&mut self, event: PointerEvent) -> bool {
        self.picker
            .as_mut()
            .is_some_and(|picker| picker.pointer(event))
    }

    pub fn cursor_icon(&self) -> Option<CursorIcon> {
        self.picker.as_ref().map(|picker| picker.cursor_icon())
    }

    pub fn wants_ticks(&self) -> bool {
        self.picker
            .as_ref()
            .is_some_and(|picker| picker.wants_ticks())
    }

    pub fn tick_period(&self) -> Option<Duration> {
        self.picker
            .as_ref()
            .filter(|picker| picker.wants_ticks())
            .map(|picker| picker.tick_period())
    }

    pub fn tick(&mut self) -> bool {
        self.picker.as_mut().is_some_and(|picker| picker.tick())
    }

    /// Test hook: finish the overlay as if `picked` was chosen.
    #[cfg(test)]
    pub fn finish_with(&mut self, picked: Picked) {
        *self.outcome.borrow_mut() = Some(picked);
    }
}
