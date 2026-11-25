//! The editor box without a process: a [`TextBox`] drawn into a [`Grid`](crate::editor::Grid).

use crate::{
    editor::{
        BoxKind, Cell, CursorShape, EditorError, EditorEvent, Grid, HlAttr, TextBox, TextBoxEvent,
    },
    feedback::boxes::{BoxGesture, EditorPort},
};
use unicode_segmentation::UnicodeSegmentation;
use winit::keyboard::{Key, ModifiersState, NamedKey};

pub struct NativePort {
    textbox: TextBox,
    grid: Grid,
    events: Vec<EditorEvent>,
    content_rows: u16,
}

impl NativePort {
    pub fn new(cols: u16, rows: u16) -> Self {
        Self {
            textbox: TextBox::new(""),
            grid: Grid::new(cols.max(1), rows.max(1)),
            events: Vec::new(),
            content_rows: 1,
        }
    }

    fn queue_save(&mut self) {
        self.events
            .push(EditorEvent::Save(self.textbox.text().to_owned()));
    }

    fn quit(&mut self) {
        self.events.push(EditorEvent::Quit { discard: false });
    }

    fn changed(&mut self) {
        self.render();
        self.events
            .push(EditorEvent::Draft(self.textbox.text().to_owned()));
        self.events
            .push(EditorEvent::ContentRows(self.content_rows));
        self.events.push(EditorEvent::Redraw);
    }

    fn feed(&mut self, key: &Key, text: Option<&str>, modifiers: ModifiersState) {
        if is_save(key, modifiers) {
            self.queue_save();
            return;
        }
        let before = (
            self.textbox.text().to_owned(),
            self.textbox.cursor(),
            self.textbox.anchor(),
        );
        match self.textbox.key(key, text, modifiers) {
            TextBoxEvent::Exit => {
                self.quit();
                return;
            }
            TextBoxEvent::Continue => {}
        }
        if before
            != (
                self.textbox.text().to_owned(),
                self.textbox.cursor(),
                self.textbox.anchor(),
            )
        {
            self.changed();
        }
    }

    fn insert_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.textbox.insert(text);
        self.changed();
    }

    fn render(&mut self) {
        let cols = usize::from(self.grid.cols.max(1));
        self.grid.cells.fill(Cell::default());
        self.grid.highlights.clear();
        self.grid.cursor_shape = CursorShape::Bar;
        self.grid.mode = "insert".into();
        let selection = self.textbox.selection();
        if selection.is_some() {
            self.grid.highlights.insert(
                1,
                HlAttr {
                    ui_name: Some("Visual".into()),
                    ..HlAttr::default()
                },
            );
        }

        let text = self.textbox.text();
        let (cursor_row, cursor_col) = self.textbox.row_column(self.textbox.cursor());
        let mut display_row = 0usize;
        let mut cursor_at = None;

        for (line_index, line) in text.split('\n').enumerate() {
            let line_start = self.textbox.line_start(line_index);
            let graphemes: Vec<(usize, &str)> = line.grapheme_indices(true).collect();
            let mut line_rows = graphemes.len().div_ceil(cols).max(1);
            if line_index == cursor_row
                && cursor_col > 0
                && cursor_col == graphemes.len()
                && cursor_col.is_multiple_of(cols)
            {
                line_rows += 1;
            }
            if line_index == cursor_row {
                cursor_at = Some((
                    display_row + cursor_col / cols,
                    if cursor_col.is_multiple_of(cols) {
                        0
                    } else {
                        cursor_col % cols
                    },
                ));
            }
            for (chunk_index, chunk) in graphemes.chunks(cols).enumerate() {
                let row = display_row + chunk_index;
                if row >= usize::from(self.grid.rows) {
                    break;
                }
                for (column, (offset, grapheme)) in chunk.iter().enumerate() {
                    let selected = selection.as_ref().is_some_and(|range| {
                        let start = line_start + offset;
                        start < range.end && start + grapheme.len() > range.start
                    });
                    let cell = Cell {
                        ch: grapheme.chars().next().unwrap_or(' '),
                        hl: u64::from(selected),
                    };
                    self.grid.cells[row * cols + column] = cell;
                }
            }
            display_row += line_rows;
        }

        self.content_rows = display_row.clamp(1, usize::from(u16::MAX)) as u16;
        let (row, column) = cursor_at.unwrap_or((display_row.saturating_sub(1), 0));
        self.grid.cursor = (
            row.min(usize::from(self.grid.rows.saturating_sub(1))) as u16,
            column.min(usize::from(self.grid.cols.saturating_sub(1))) as u16,
        );
    }

    fn apply_keys(&mut self, keys: &str) {
        let mut plain = String::new();
        let mut rest = keys;
        while let Some(start) = rest.find('<') {
            plain.push_str(&rest[..start]);
            let after = &rest[start + 1..];
            let Some(end) = after.find('>') else {
                plain.push_str(&rest[start..]);
                rest = "";
                break;
            };
            let token = &after[..end];
            if token == "lt" {
                plain.push('<');
            } else if let Some((key, text, modifiers)) = nvim_key(token) {
                if !plain.is_empty() {
                    self.insert_text(&plain);
                    plain.clear();
                }
                self.feed(&key, text.as_deref(), modifiers);
            } else {
                plain.push('<');
                plain.push_str(token);
                plain.push('>');
            }
            rest = &after[end + 1..];
        }
        plain.push_str(rest);
        if !plain.is_empty() {
            self.insert_text(&plain);
        }
    }
}

fn is_save(key: &Key, modifiers: ModifiersState) -> bool {
    modifiers.control_key() && matches!(key, Key::Character(text) if text.eq_ignore_ascii_case("s"))
}

fn nvim_key(token: &str) -> Option<(Key, Option<String>, ModifiersState)> {
    let mut modifiers = ModifiersState::empty();
    let mut name = token;
    loop {
        if let Some(rest) = name.strip_prefix("C-") {
            modifiers |= ModifiersState::CONTROL;
            name = rest;
        } else if let Some(rest) = name.strip_prefix("M-") {
            modifiers |= ModifiersState::ALT;
            name = rest;
        } else if let Some(rest) = name.strip_prefix("S-") {
            modifiers |= ModifiersState::SHIFT;
            name = rest;
        } else {
            break;
        }
    }
    let named = match name {
        "CR" | "Enter" => Some(NamedKey::Enter),
        "Esc" => Some(NamedKey::Escape),
        "BS" | "Backspace" => Some(NamedKey::Backspace),
        "Del" | "Delete" => Some(NamedKey::Delete),
        "Tab" => Some(NamedKey::Tab),
        "Space" => Some(NamedKey::Space),
        "Up" => Some(NamedKey::ArrowUp),
        "Down" => Some(NamedKey::ArrowDown),
        "Left" => Some(NamedKey::ArrowLeft),
        "Right" => Some(NamedKey::ArrowRight),
        "Home" => Some(NamedKey::Home),
        "End" => Some(NamedKey::End),
        _ => None,
    };
    if let Some(named) = named {
        return Some((Key::Named(named), None, modifiers));
    }
    let mut chars = name.chars();
    let (only, None) = (chars.next()?, chars.next()) else {
        return None;
    };
    Some((
        Key::Character(only.to_string().into()),
        Some(only.to_string()),
        modifiers,
    ))
}

impl EditorPort for NativePort {
    fn save(&mut self) {
        self.queue_save();
    }

    fn open(&mut self, text: &str, _kind: BoxKind) -> Result<(), EditorError> {
        self.textbox = TextBox::new(text);
        self.textbox.select_all();
        self.textbox.move_right(false);
        self.events.clear();
        self.render();
        self.events
            .push(EditorEvent::ContentRows(self.content_rows));
        self.events.push(EditorEvent::Mode("insert".into()));
        self.events.push(EditorEvent::Redraw);
        Ok(())
    }

    fn input(&mut self, keys: &str) {
        if !keys.is_empty() {
            self.apply_keys(keys);
        }
    }

    fn input_key(&mut self, key: &Key, text: Option<&str>, modifiers: ModifiersState) {
        self.feed(key, text, modifiers);
    }

    fn input_text(&mut self, text: &str) {
        self.insert_text(text);
    }

    fn pointer(&mut self, gesture: BoxGesture, row: u16, column: u16) {
        let offset = self.textbox.offset_at_display(
            usize::from(row),
            usize::from(column),
            usize::from(self.grid.cols),
        );
        match gesture {
            BoxGesture::Click => self.textbox.click_offset(offset),
            BoxGesture::Drag => self.textbox.drag_to_offset(offset),
            BoxGesture::SelectWord => self.textbox.select_word_offset(offset),
        }
        self.render();
        self.events.push(EditorEvent::Redraw);
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        let (cols, rows) = (cols.max(1), rows.max(1));
        if self.grid.cols == cols && self.grid.rows == rows {
            return;
        }
        self.grid = Grid::new(cols, rows);
        self.render();
        self.events
            .push(EditorEvent::ContentRows(self.content_rows));
        self.events.push(EditorEvent::Redraw);
    }

    fn poll(&mut self) -> Vec<EditorEvent> {
        std::mem::take(&mut self.events)
    }

    fn grid(&self) -> &Grid {
        &self.grid
    }

    fn is_running(&mut self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(port: &NativePort) -> String {
        (0..port.grid.rows)
            .map(|row| port.grid.row_text(row).trim_end().to_owned())
            .collect::<Vec<_>>()
            .join("\n")
            .trim_end()
            .to_owned()
    }

    fn press(port: &mut NativePort, key: Key, text: Option<&str>, modifiers: ModifiersState) {
        port.input_key(&key, text, modifiers);
    }

    #[test]
    fn should_show_the_text_and_put_the_cursor_at_its_end_when_opening() {
        let mut port = NativePort::new(10, 4);
        port.open("hello", BoxKind::Reply).unwrap();
        assert_eq!(port.grid.row_text(0).trim_end(), "hello");
        assert_eq!(port.grid.cursor, (0, 5));
        assert_eq!(port.grid.cursor_shape, CursorShape::Bar);
        assert_eq!(port.grid.mode, "insert");
        let events = port.poll();
        assert!(events.contains(&EditorEvent::ContentRows(1)));
        assert!(events.contains(&EditorEvent::Mode("insert".into())));
        assert!(events.contains(&EditorEvent::Redraw));
    }

    #[test]
    fn should_insert_typed_text_and_save_with_control_s_when_given_winit_keys() {
        let mut port = NativePort::new(20, 4);
        port.open("", BoxKind::Comment).unwrap();
        port.poll();
        for ch in "note".chars() {
            let text = ch.to_string();
            press(
                &mut port,
                Key::Character(text.clone().into()),
                Some(&text),
                ModifiersState::empty(),
            );
        }
        assert_eq!(text(&port), "note");
        press(
            &mut port,
            Key::Character("s".into()),
            Some("s"),
            ModifiersState::CONTROL,
        );
        assert_eq!(port.poll().last(), Some(&EditorEvent::Save("note".into())));
        assert!(port.is_running(), "saving keeps the box open");
    }

    #[test]
    fn should_quit_without_discarding_when_escape_is_pressed() {
        let mut port = NativePort::new(20, 4);
        port.open("draft", BoxKind::Block).unwrap();
        port.poll();
        press(
            &mut port,
            Key::Named(NamedKey::Escape),
            None,
            ModifiersState::empty(),
        );
        assert_eq!(port.poll(), [EditorEvent::Quit { discard: false }]);
        assert_eq!(port.textbox.text(), "draft");
        assert!(port.is_running(), "the native port has no process to stop");
    }

    #[test]
    fn should_wrap_text_and_report_the_display_rows_when_resizing() {
        let mut port = NativePort::new(4, 4);
        port.open("abcdef\nxy", BoxKind::Reply).unwrap();
        port.poll();
        assert_eq!(port.grid.row_text(0).trim_end(), "abcd");
        assert_eq!(port.grid.row_text(1).trim_end(), "ef");
        assert_eq!(port.grid.row_text(2).trim_end(), "xy");
        port.resize(2, 6);
        let events = port.poll();
        assert!(events.contains(&EditorEvent::ContentRows(5)));
        assert_eq!(port.grid.cols, 2);
        assert_eq!(port.grid.row_text(0).trim_end(), "ab");
    }

    #[test]
    fn should_place_the_cursor_and_select_with_pointer_gestures() {
        let mut port = NativePort::new(10, 4);
        port.open("one two", BoxKind::Reply).unwrap();
        port.poll();
        port.pointer(BoxGesture::Click, 0, 0);
        assert_eq!(port.textbox.cursor(), 0);
        assert_eq!(port.grid.cursor, (0, 0));
        port.pointer(BoxGesture::Drag, 0, 3);
        assert_eq!(port.textbox.selected_text(), Some("one"));
        assert_eq!(port.grid.cells[0].hl, 1, "the selection is painted");
        port.pointer(BoxGesture::SelectWord, 0, 5);
        assert_eq!(port.textbox.selected_text(), Some("two"));
        assert!(port.poll().contains(&EditorEvent::Redraw));
    }

    #[test]
    fn should_accept_nvim_notation_when_input_is_given_as_text() {
        let mut port = NativePort::new(20, 4);
        port.open("", BoxKind::Reply).unwrap();
        port.poll();
        port.input("a<lt>b<C-s>");
        let events = port.poll();
        assert!(events.contains(&EditorEvent::Save("a<b".into())));
        port.input("<Esc>");
        assert!(port.poll().contains(&EditorEvent::Quit { discard: false }));
    }
}
