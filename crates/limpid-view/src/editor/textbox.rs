use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;
use winit::{
    event::{ElementState, KeyEvent},
    keyboard::{Key, ModifiersState, NamedKey},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextBoxEvent {
    Continue,
    Exit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextBox {
    text: String,
    cursor: usize,
    anchor: Option<usize>,
}

impl Default for TextBox {
    fn default() -> Self {
        Self::new("")
    }
}

impl TextBox {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            cursor: 0,
            anchor: None,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn anchor(&self) -> Option<usize> {
        self.anchor
    }

    pub fn selection(&self) -> Option<Range<usize>> {
        let anchor = self.anchor?;
        let range = anchor.min(self.cursor)..anchor.max(self.cursor);
        (!range.is_empty()).then_some(range)
    }

    pub fn selected_text(&self) -> Option<&str> {
        self.selection().map(|range| &self.text[range])
    }

    pub fn insert(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.delete_selection();
        let at = self.cursor;
        self.text.insert_str(at, text);
        self.cursor = at + text.len();
        self.anchor = None;
    }

    pub fn backspace(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        let start = self.prev_boundary(self.cursor);
        if start == self.cursor {
            return false;
        }
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
        self.anchor = None;
        true
    }

    pub fn delete(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        let end = self.next_boundary(self.cursor);
        if end == self.cursor {
            return false;
        }
        self.text.replace_range(self.cursor..end, "");
        self.anchor = None;
        true
    }

    pub fn delete_word_backward(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        let start = self.previous_word_start(self.cursor);
        if start == self.cursor {
            return false;
        }
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
        self.anchor = None;
        true
    }

    pub fn delete_word_forward(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        let end = self.next_word_start(self.cursor);
        if end == self.cursor {
            return false;
        }
        self.text.replace_range(self.cursor..end, "");
        self.anchor = None;
        true
    }

    pub fn enter(&mut self) {
        self.insert("\n");
    }

    pub fn move_left(&mut self, select: bool) {
        if !select && let Some(range) = self.selection() {
            self.cursor = range.start;
            self.anchor = None;
            return;
        }
        let cursor = self.prev_boundary(self.cursor);
        self.move_to(cursor, select);
    }

    pub fn move_right(&mut self, select: bool) {
        if !select && let Some(range) = self.selection() {
            self.cursor = range.end;
            self.anchor = None;
            return;
        }
        let cursor = self.next_boundary(self.cursor);
        self.move_to(cursor, select);
    }

    pub fn move_word_left(&mut self, select: bool) {
        let cursor = self.previous_word_start(self.cursor);
        self.move_to(cursor, select);
    }

    pub fn move_word_right(&mut self, select: bool) {
        let cursor = self.next_word_start(self.cursor);
        self.move_to(cursor, select);
    }

    pub fn move_up(&mut self, select: bool) {
        let (row, column) = self.row_column(self.cursor);
        let cursor = if row == 0 {
            0
        } else {
            self.offset_at(row - 1, column)
        };
        self.move_to(cursor, select);
    }

    pub fn move_down(&mut self, select: bool) {
        let (row, column) = self.row_column(self.cursor);
        let cursor = if row + 1 >= self.line_count() {
            self.text.len()
        } else {
            self.offset_at(row + 1, column)
        };
        self.move_to(cursor, select);
    }

    pub fn move_home(&mut self, select: bool) {
        let (row, _) = self.row_column(self.cursor);
        let cursor = self.line_start(row);
        self.move_to(cursor, select);
    }

    pub fn move_end(&mut self, select: bool) {
        let (row, _) = self.row_column(self.cursor);
        let cursor = self.line_end(row);
        self.move_to(cursor, select);
    }

    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.cursor = self.text.len();
    }

    pub fn click_at(&mut self, row: usize, column: usize) {
        let offset = self.offset_at(row, column);
        self.click_offset(offset);
    }

    pub fn click_offset(&mut self, offset: usize) {
        self.cursor = offset.min(self.text.len());
        self.anchor = None;
    }

    pub fn drag_to(&mut self, row: usize, column: usize) {
        let offset = self.offset_at(row, column);
        self.drag_to_offset(offset);
    }

    pub fn drag_to_offset(&mut self, offset: usize) {
        let offset = offset.min(self.text.len());
        if self.anchor.is_none() {
            self.anchor = Some(self.cursor);
        }
        self.cursor = offset;
        if self.anchor == Some(self.cursor) {
            self.anchor = None;
        }
    }

    pub fn select_word_at(&mut self, row: usize, column: usize) {
        let offset = self.offset_at(row, column);
        self.select_word_offset(offset);
    }

    pub fn select_word_offset(&mut self, offset: usize) {
        let Some(range) = self.word_bounds(offset) else {
            self.click_offset(offset);
            return;
        };
        self.anchor = Some(range.start);
        self.cursor = range.end;
    }

    pub fn copy(&self) -> Option<String> {
        self.selected_text().map(str::to_owned)
    }

    pub fn cut(&mut self) -> Option<String> {
        let text = self.copy()?;
        self.delete_selection();
        Some(text)
    }

    pub fn paste(&mut self, text: &str) {
        self.insert(text);
    }

    pub fn input(&mut self, event: &KeyEvent, modifiers: ModifiersState) -> TextBoxEvent {
        if event.state != ElementState::Pressed {
            return TextBoxEvent::Continue;
        }
        self.key(&event.logical_key, event.text.as_deref(), modifiers)
    }

    pub fn key(
        &mut self,
        key: &Key,
        text: Option<&str>,
        modifiers: ModifiersState,
    ) -> TextBoxEvent {
        let select = modifiers.shift_key();
        match key {
            Key::Named(named) => {
                if *named == NamedKey::Escape {
                    return TextBoxEvent::Exit;
                }
                if let Some(event) = self.named(*named, select, modifiers) {
                    return event;
                }
            }
            Key::Character(characters) => {
                if modifiers.control_key() && characters.eq_ignore_ascii_case("a") {
                    self.select_all();
                    return TextBoxEvent::Continue;
                }
                if modifiers.control_key() || modifiers.alt_key() || modifiers.super_key() {
                    return TextBoxEvent::Continue;
                }
                let typed = text.filter(|text| !text.is_empty()).unwrap_or(characters);
                self.insert(typed);
                return TextBoxEvent::Continue;
            }
            Key::Dead(_) | Key::Unidentified(_) => return TextBoxEvent::Continue,
        }
        if modifiers.control_key() || modifiers.alt_key() || modifiers.super_key() {
            return TextBoxEvent::Continue;
        }
        if let Some(text) =
            text.filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
        {
            self.insert(text);
        }
        TextBoxEvent::Continue
    }

    fn named(
        &mut self,
        key: NamedKey,
        select: bool,
        modifiers: ModifiersState,
    ) -> Option<TextBoxEvent> {
        match key {
            NamedKey::Backspace => {
                if modifiers.control_key() {
                    self.delete_word_backward();
                } else {
                    self.backspace();
                }
            }
            NamedKey::Delete => {
                if modifiers.control_key() {
                    self.delete_word_forward();
                } else {
                    self.delete();
                }
            }
            NamedKey::Enter => self.enter(),
            NamedKey::ArrowLeft => {
                if modifiers.control_key() {
                    self.move_word_left(select);
                } else {
                    self.move_left(select);
                }
            }
            NamedKey::ArrowRight => {
                if modifiers.control_key() {
                    self.move_word_right(select);
                } else {
                    self.move_right(select);
                }
            }
            NamedKey::ArrowUp => self.move_up(select),
            NamedKey::ArrowDown => self.move_down(select),
            NamedKey::Home => self.move_home(select),
            NamedKey::End => self.move_end(select),
            NamedKey::Space => self.insert(" "),
            _ => return None,
        }
        Some(TextBoxEvent::Continue)
    }

    fn delete_selection(&mut self) -> bool {
        let Some(range) = self.selection() else {
            return false;
        };
        self.text.replace_range(range.clone(), "");
        self.cursor = range.start;
        self.anchor = None;
        true
    }

    fn move_to(&mut self, cursor: usize, select: bool) {
        if select {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
        self.cursor = cursor;
        if self.anchor == Some(cursor) {
            self.anchor = None;
        }
    }

    fn word_bounds(&self, at: usize) -> Option<Range<usize>> {
        let at = at.min(self.text.len());
        let grapheme = self
            .next_grapheme(at)
            .map(|(_, grapheme)| grapheme)
            .or_else(|| self.prev_grapheme(at).map(|(_, grapheme)| grapheme))?;
        if is_space(grapheme) {
            return None;
        }
        let mut start = at;
        while let Some((index, grapheme)) = self.prev_grapheme(start) {
            if is_space(grapheme) {
                break;
            }
            start = index;
        }
        let mut end = at;
        while let Some((index, grapheme)) = self.next_grapheme(end) {
            if is_space(grapheme) {
                break;
            }
            end = index + grapheme.len();
        }
        (start < end).then_some(start..end)
    }

    fn prev_boundary(&self, at: usize) -> usize {
        self.text[..at]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    fn next_boundary(&self, at: usize) -> usize {
        self.text[at..]
            .graphemes(true)
            .next()
            .map_or(at, |grapheme| at + grapheme.len())
    }

    fn previous_word_start(&self, at: usize) -> usize {
        let mut index = at;
        while let Some((start, grapheme)) = self.prev_grapheme(index) {
            if !is_space(grapheme) {
                break;
            }
            index = start;
        }
        while let Some((start, grapheme)) = self.prev_grapheme(index) {
            if is_space(grapheme) {
                break;
            }
            index = start;
        }
        index
    }

    fn next_word_start(&self, at: usize) -> usize {
        let mut index = at;
        while let Some((start, grapheme)) = self.next_grapheme(index) {
            if is_space(grapheme) {
                break;
            }
            index = start + grapheme.len();
        }
        while let Some((start, grapheme)) = self.next_grapheme(index) {
            if !is_space(grapheme) {
                return start;
            }
            index = start + grapheme.len();
        }
        self.text.len()
    }

    fn prev_grapheme(&self, at: usize) -> Option<(usize, &str)> {
        self.text[..at].grapheme_indices(true).next_back()
    }

    fn next_grapheme(&self, at: usize) -> Option<(usize, &str)> {
        self.text[at..]
            .grapheme_indices(true)
            .next()
            .map(|(index, grapheme)| (at + index, grapheme))
    }

    pub fn line_count(&self) -> usize {
        self.text.bytes().filter(|byte| *byte == b'\n').count() + 1
    }

    pub fn line_start(&self, row: usize) -> usize {
        if row == 0 {
            return 0;
        }
        self.text
            .match_indices('\n')
            .nth(row - 1)
            .map_or(self.text.len(), |(index, _)| index + 1)
    }

    pub fn line_end(&self, row: usize) -> usize {
        self.text[self.line_start(row)..]
            .find('\n')
            .map_or(self.text.len(), |offset| self.line_start(row) + offset)
    }

    pub fn offset_at(&self, row: usize, column: usize) -> usize {
        if row >= self.line_count() {
            return self.text.len();
        }
        let start = self.line_start(row);
        let end = self.line_end(row);
        self.text[start..end]
            .grapheme_indices(true)
            .nth(column)
            .map_or(end, |(offset, _)| start + offset)
    }

    pub fn offset_at_display(&self, row: usize, column: usize, cols: usize) -> usize {
        let cols = cols.max(1);
        let mut top = 0;
        for line_index in 0..self.line_count() {
            let start = self.line_start(line_index);
            let end = self.line_end(line_index);
            let graphemes: Vec<(usize, &str)> =
                self.text[start..end].grapheme_indices(true).collect();
            let rows = graphemes.len().div_ceil(cols).max(1);
            if row < top + rows {
                let local = (row - top) * cols + column;
                return graphemes
                    .get(local)
                    .map_or(end, |(offset, _)| start + offset);
            }
            top += rows;
        }
        self.text.len()
    }

    pub fn offset_from_row_col(&self, row: usize, column: usize) -> usize {
        self.offset_at(row, column)
    }

    pub fn row_column(&self, offset: usize) -> (usize, usize) {
        let offset = offset.min(self.text.len());
        let row = self.text[..offset]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count();
        let start = self.line_start(row);
        let column = self.text[start..offset].graphemes(true).count();
        (row, column)
    }
}

fn is_space(grapheme: &str) -> bool {
    grapheme.chars().all(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: ModifiersState = ModifiersState::empty();

    fn press(box_: &mut TextBox, key: NamedKey, modifiers: ModifiersState) -> TextBoxEvent {
        box_.key(&Key::Named(key), None, modifiers)
    }

    fn character(box_: &mut TextBox, text: &str) {
        box_.key(&Key::Character(text.into()), Some(text), NONE);
    }

    #[test]
    fn should_insert_typed_text_including_q_and_multibyte() {
        let mut box_ = TextBox::new("");
        character(&mut box_, "q");
        character(&mut box_, "é");
        character(&mut box_, "🙂");
        assert_eq!(box_.text(), "qé🙂");
        assert_eq!(box_.cursor(), "qé🙂".len());
    }

    #[test]
    fn should_backspace_and_delete_whole_graphemes() {
        let mut box_ = TextBox::new("aé🙂b");
        box_.cursor = box_.text().len();
        press(&mut box_, NamedKey::Backspace, NONE);
        press(&mut box_, NamedKey::Backspace, NONE);
        assert_eq!(box_.text(), "aé");
        box_.cursor = 1;
        press(&mut box_, NamedKey::Delete, NONE);
        assert_eq!(box_.text(), "a");
    }

    #[test]
    fn should_keep_combining_marks_with_their_grapheme() {
        let mut box_ = TextBox::new("e\u{301}x");
        box_.cursor = "e\u{301}".len();
        box_.backspace();
        assert_eq!(box_.text(), "x");
    }

    #[test]
    fn should_insert_a_newline_on_enter() {
        let mut box_ = TextBox::new("ab");
        box_.cursor = 1;
        press(&mut box_, NamedKey::Enter, NONE);
        assert_eq!(box_.text(), "a\nb");
        assert_eq!(box_.cursor(), 2);
    }

    #[test]
    fn should_move_with_all_four_arrows() {
        let mut box_ = TextBox::new("ab\ncd");
        press(&mut box_, NamedKey::ArrowRight, NONE);
        press(&mut box_, NamedKey::ArrowRight, NONE);
        assert_eq!(box_.cursor(), 2);
        press(&mut box_, NamedKey::ArrowDown, NONE);
        assert_eq!(box_.cursor(), 5);
        press(&mut box_, NamedKey::ArrowLeft, NONE);
        assert_eq!(box_.cursor(), 4);
        press(&mut box_, NamedKey::ArrowUp, NONE);
        assert_eq!(box_.cursor(), 1);
    }

    #[test]
    fn should_move_left_and_right_on_grapheme_boundaries() {
        let mut box_ = TextBox::new("é🙂");
        press(&mut box_, NamedKey::ArrowRight, NONE);
        assert_eq!(box_.cursor(), "é".len());
        press(&mut box_, NamedKey::ArrowRight, NONE);
        assert_eq!(box_.cursor(), "é🙂".len());
        press(&mut box_, NamedKey::ArrowLeft, NONE);
        assert_eq!(box_.cursor(), "é".len());
    }

    #[test]
    fn should_move_up_and_down_between_lines() {
        let mut box_ = TextBox::new("abc\nde\nfghi");
        box_.cursor = 2;
        press(&mut box_, NamedKey::ArrowDown, NONE);
        assert_eq!(box_.cursor(), 6);
        press(&mut box_, NamedKey::ArrowDown, NONE);
        assert_eq!(box_.cursor(), 9);
        press(&mut box_, NamedKey::ArrowUp, NONE);
        assert_eq!(box_.cursor(), 6);
    }

    #[test]
    fn should_move_home_and_end_on_the_current_line() {
        let mut box_ = TextBox::new("abc\ndef");
        box_.cursor = 4;
        press(&mut box_, NamedKey::Home, NONE);
        assert_eq!(box_.cursor(), 4);
        press(&mut box_, NamedKey::End, NONE);
        assert_eq!(box_.cursor(), 7);
        press(&mut box_, NamedKey::Home, NONE);
        assert_eq!(box_.cursor(), 4);
    }

    #[test]
    fn should_move_by_word_with_control_arrows() {
        let mut box_ = TextBox::new("one two three");
        box_.key(
            &Key::Named(NamedKey::ArrowRight),
            None,
            ModifiersState::CONTROL,
        );
        assert_eq!(box_.cursor(), 4);
        box_.key(
            &Key::Named(NamedKey::ArrowRight),
            None,
            ModifiersState::CONTROL,
        );
        assert_eq!(box_.cursor(), 8);
        box_.key(
            &Key::Named(NamedKey::ArrowLeft),
            None,
            ModifiersState::CONTROL,
        );
        assert_eq!(box_.cursor(), 4);
    }

    #[test]
    fn should_extend_selection_with_shift_plus_a_move() {
        let mut box_ = TextBox::new("abcd");
        box_.key(
            &Key::Named(NamedKey::ArrowRight),
            None,
            ModifiersState::SHIFT,
        );
        box_.key(
            &Key::Named(NamedKey::ArrowRight),
            None,
            ModifiersState::SHIFT,
        );
        assert_eq!(box_.selection(), Some(0..2));
        assert_eq!(box_.selected_text(), Some("ab"));
        press(&mut box_, NamedKey::ArrowRight, NONE);
        assert_eq!(box_.selection(), None);
        assert_eq!(box_.cursor(), 2);
    }

    #[test]
    fn should_select_all_with_control_a() {
        let mut box_ = TextBox::new("héllo");
        box_.key(&Key::Character("a".into()), None, ModifiersState::CONTROL);
        assert_eq!(box_.selection(), Some(0..box_.text().len()));
        assert_eq!(box_.selected_text(), Some("héllo"));
    }

    #[test]
    fn should_delete_the_previous_word_with_control_backspace() {
        let mut box_ = TextBox::new("one two é🙂");
        box_.cursor = box_.text().len();
        press(&mut box_, NamedKey::Backspace, ModifiersState::CONTROL);
        assert_eq!(box_.text(), "one two ");
    }

    #[test]
    fn should_copy_cut_and_paste_with_a_given_clipboard_string() {
        let mut box_ = TextBox::new("hello");
        box_.select_all();
        assert_eq!(box_.copy().as_deref(), Some("hello"));
        assert_eq!(box_.cut().as_deref(), Some("hello"));
        assert_eq!(box_.text(), "");
        box_.paste("é🙂");
        assert_eq!(box_.text(), "é🙂");
        assert_eq!(box_.cursor(), "é🙂".len());
    }

    #[test]
    fn should_leave_the_box_on_escape_and_keep_the_text() {
        let mut box_ = TextBox::new("draft");
        box_.cursor = 2;
        assert_eq!(press(&mut box_, NamedKey::Escape, NONE), TextBoxEvent::Exit);
        assert_eq!(box_.text(), "draft");
        assert_eq!(box_.cursor(), 2);
    }

    #[test]
    fn should_replace_the_selection_when_typing_or_pasting() {
        let mut box_ = TextBox::new("hello");
        box_.select_all();
        character(&mut box_, "x");
        assert_eq!(box_.text(), "x");
        box_.select_all();
        box_.paste("yz");
        assert_eq!(box_.text(), "yz");
    }

    #[test]
    fn should_hit_test_offsets_from_row_and_column() {
        let box_ = TextBox::new("aé\n🙂b");
        assert_eq!(box_.offset_at(0, 0), 0);
        assert_eq!(box_.offset_at(0, 1), 1);
        assert_eq!(box_.offset_at(0, 2), "aé".len());
        assert_eq!(box_.offset_at(1, 1), "aé\n🙂".len());
        assert_eq!(box_.offset_from_row_col(1, 9), "aé\n🙂b".len());
        assert_eq!(box_.row_column("aé\n🙂".len()), (1, 1));
    }

    #[test]
    fn should_hit_test_wrapped_display_rows() {
        let box_ = TextBox::new("abcd\nef");
        assert_eq!(box_.offset_at_display(0, 0, 2), 0);
        assert_eq!(box_.offset_at_display(0, 1, 2), 1);
        assert_eq!(box_.offset_at_display(1, 0, 2), 2);
        assert_eq!(box_.offset_at_display(2, 1, 2), 6);
        assert_eq!(box_.offset_at_display(3, 0, 2), box_.text().len());
    }

    #[test]
    fn should_place_the_cursor_and_extend_a_selection_from_a_click_and_drag() {
        let mut box_ = TextBox::new("aé\n🙂b");
        box_.click_at(0, 1);
        assert_eq!(box_.cursor(), 1);
        assert_eq!(box_.selection(), None);
        box_.drag_to(1, 1);
        assert_eq!(box_.selection(), Some(1.."aé\n🙂".len()));
        assert_eq!(box_.selected_text(), Some("é\n🙂"));
        box_.click_at(1, 1);
        assert_eq!(box_.cursor(), "aé\n🙂".len());
        assert_eq!(box_.selection(), None);
    }

    #[test]
    fn should_select_the_word_under_a_word_click() {
        let mut box_ = TextBox::new("one two é🙂");
        box_.select_word_at(0, 5);
        assert_eq!(box_.selected_text(), Some("two"));
        box_.select_word_at(0, 8);
        assert_eq!(box_.selected_text(), Some("é🙂"));
        box_.select_word_at(0, 3);
        assert_eq!(box_.selection(), None, "a space is not a word");
        assert_eq!(box_.cursor(), 3);
    }
}
