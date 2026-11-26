use super::*;
use crate::paint::Canvas;
use limpid_core::transport::Scheme;
use std::{cell::RefCell, rc::Rc};
use winit::event::KeyEvent;

/// What a fake page did, shared with the test after the page moves into the
/// list.
#[derive(Debug, Default)]
struct Log {
    modified: bool,
    closing: bool,
    /// `close_requested` calls.
    closes: usize,
    discards: usize,
    ticks: usize,
    shown: usize,
    messages: Vec<String>,
    lists: Vec<FixedList>,
    wants_ticks: bool,
    period: Option<Duration>,
    requests: Vec<WindowRequest>,
    last_message: Option<String>,
}

type Shared = Rc<RefCell<Log>>;

struct Fake {
    title: String,
    path: Option<PathBuf>,
    log: Shared,
}

impl Page for Fake {
    fn title(&self) -> String {
        self.title.clone()
    }
    fn paint(&mut self, _canvas: &mut Canvas, _scale: f32) {}
    fn key(&mut self, _event: &KeyEvent) -> bool {
        false
    }
    fn close_requested(&mut self) {
        let mut log = self.log.borrow_mut();
        log.closes += 1;
        // A page with unsaved work saves it before it closes.
        log.modified = false;
        log.closing = true;
    }
    fn closing(&self) -> bool {
        self.log.borrow().closing
    }
    fn wants_ticks(&self) -> bool {
        self.log.borrow().wants_ticks
    }
    fn tick_period(&self) -> Duration {
        self.log
            .borrow()
            .period
            .unwrap_or(crate::window::TICK_INTERVAL)
    }
    fn tick(&mut self) -> bool {
        self.log.borrow_mut().ticks += 1;
        true
    }
    fn take_requests(&mut self) -> Vec<WindowRequest> {
        std::mem::take(&mut self.log.borrow_mut().requests)
    }
    fn show_message(&mut self, message: String) {
        self.log.borrow_mut().messages.push(message);
    }
    fn take_message(&mut self) -> Option<String> {
        self.log.borrow_mut().last_message.take()
    }
    fn show_list(&mut self, _kind: ListKind, list: FixedList) {
        self.log.borrow_mut().lists.push(list);
    }
    fn modified(&self) -> bool {
        self.log.borrow().modified
    }
    fn buffer_path(&self) -> Option<PathBuf> {
        self.path.clone()
    }
    fn became_visible(&mut self) {
        self.log.borrow_mut().shown += 1;
    }
    fn discard_unsaved(&mut self) {
        let mut log = self.log.borrow_mut();
        log.discards += 1;
        log.modified = false;
    }
}

fn fake(title: &str, path: &str) -> (Box<dyn Page>, Shared) {
    let log = Shared::default();
    let page = Fake {
        title: title.into(),
        path: Some(PathBuf::from(path)),
        log: log.clone(),
    };
    (Box::new(page), log)
}

fn handoff(path: &str) -> Handoff {
    Handoff {
        path: PathBuf::from(path),
        theme: Scheme::Dark,
        pane: None,
        source: None,
        source_hash: None,
        source_backed: false,
    }
}

/// A factory that makes fake pages titled after their file, and keeps their
/// logs by path.
fn factory(logs: Rc<RefCell<Vec<(PathBuf, Shared)>>>) -> PageFactory {
    Box::new(move |request: &Handoff| {
        if request.path.to_string_lossy().contains("missing") {
            return Err("no such file".into());
        }
        let title = request
            .path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (page, log) = fake(&title, &request.path.to_string_lossy());
        logs.borrow_mut().push((request.path.clone(), log));
        Ok(page)
    })
}

struct World {
    buffers: Buffers,
    first: Shared,
    logs: Rc<RefCell<Vec<(PathBuf, Shared)>>>,
    factory: PageFactory,
}

impl World {
    fn new() -> Self {
        let (page, first) = fake("a", "/nowhere/a.md");
        let logs = Rc::new(RefCell::new(Vec::new()));
        World {
            buffers: Buffers::new(page),
            first,
            factory: factory(logs.clone()),
            logs,
        }
    }

    fn open(&mut self, path: &str) -> BufferId {
        self.buffers
            .open(&handoff(path), &mut self.factory)
            .expect("the fake opens")
    }

    fn log(&self, path: &str) -> Shared {
        if path == "/nowhere/a.md" {
            return self.first.clone();
        }
        self.logs
            .borrow()
            .iter()
            .find(|(at, _)| at == Path::new(path))
            .map(|(_, log)| log.clone())
            .expect("a page was made for the path")
    }

    fn run(&mut self, command: BufferCommand) {
        self.buffers
            .handle(WindowRequest::Command(command), &mut self.factory);
        self.buffers.reap();
    }

    fn messages(&self) -> Vec<String> {
        let id = self.buffers.current_id();
        let path = self.buffers.get(id).unwrap().path.clone().unwrap();
        self.log(&path.to_string_lossy()).borrow().messages.clone()
    }
}

#[test]
fn should_make_one_buffer_per_path_when_a_page_is_opened_again() {
    let mut world = World::new();
    let b = world.open("/nowhere/b.md");
    assert_eq!(b, 2);
    let a = world.open("/nowhere/a.md");
    assert_eq!(a, 1, "the first page's buffer is reused");
    assert_eq!(world.buffers.len(), 2);
    assert_eq!(world.buffers.current_id(), 1);
    assert_eq!(world.buffers.alternate_id(), Some(2));
    assert_eq!(world.logs.borrow().len(), 1, "no second page for a");
}

#[test]
fn should_keep_the_old_page_alive_and_unclosed_when_another_opens() {
    let mut world = World::new();
    world.first.borrow_mut().modified = true;
    world.open("/nowhere/b.md");
    let first = world.first.borrow();
    assert_eq!(first.closes, 0, "leaving a page must not close or send it");
    assert!(first.modified, "its unsaved work is kept");
}

#[test]
fn should_tell_a_page_to_look_at_its_file_when_it_is_shown_again() {
    let mut world = World::new();
    world.open("/nowhere/b.md");
    world.open("/nowhere/a.md");
    assert_eq!(world.first.borrow().shown, 1);
}

#[test]
fn should_number_buffers_in_order_and_never_reuse_a_number() {
    let mut world = World::new();
    world.open("/nowhere/b.md");
    world.run(BufferCommand::Delete {
        target: Some(BufferTarget::Number(2)),
        force: false,
    });
    assert_eq!(world.buffers.ids(), vec![1]);
    assert_eq!(world.open("/nowhere/c.md"), 3);
}

#[test]
fn should_switch_by_number_name_and_motion() {
    let mut world = World::new();
    world.open("/nowhere/beta.md");
    world.open("/nowhere/gamma.md");
    world.run(BufferCommand::Go(BufferTarget::Number(1)));
    assert_eq!(world.buffers.current_id(), 1);
    world.run(BufferCommand::Go(BufferTarget::Name("gam".into())));
    assert_eq!(world.buffers.current_id(), 3);
    world.run(BufferCommand::Go(BufferTarget::Next));
    assert_eq!(world.buffers.current_id(), 1, ":bn wraps to the first");
    world.run(BufferCommand::Go(BufferTarget::Previous));
    assert_eq!(world.buffers.current_id(), 3, ":bp wraps to the last");
    world.run(BufferCommand::Go(BufferTarget::First));
    assert_eq!(world.buffers.current_id(), 1);
    world.run(BufferCommand::Go(BufferTarget::Last));
    assert_eq!(world.buffers.current_id(), 3);
}

#[test]
fn should_refuse_a_missing_number_or_an_ambiguous_name_with_vims_message() {
    let mut world = World::new();
    world.open("/nowhere/notes-one.md");
    world.open("/nowhere/notes-two.md");
    world.run(BufferCommand::Go(BufferTarget::Number(9)));
    assert_eq!(world.buffers.current_id(), 3);
    world.run(BufferCommand::Go(BufferTarget::Name("notes".into())));
    world.run(BufferCommand::Go(BufferTarget::Name("zzz".into())));
    assert_eq!(
        world.messages(),
        vec![
            "E86: Buffer 9 does not exist".to_owned(),
            "E93: More than one match for notes".to_owned(),
            "E94: No matching buffer for zzz".to_owned(),
        ]
    );
}

#[test]
fn should_prefer_an_exact_title_when_a_name_also_matches_others_in_part() {
    let mut world = World::new();
    world.open("/nowhere/ab.md");
    world.run(BufferCommand::Go(BufferTarget::Name("A".into())));
    assert_eq!(world.buffers.current_id(), 1, "title \"a\" matches exactly");
}

#[test]
fn should_toggle_between_the_last_two_buffers_when_switching_to_the_alternate() {
    let mut world = World::new();
    world.open("/nowhere/b.md");
    world.open("/nowhere/c.md");
    let alternate = || BufferCommand::Go(BufferTarget::Alternate);
    world.run(alternate());
    assert_eq!(world.buffers.current_id(), 2);
    assert_eq!(world.buffers.alternate_id(), Some(3));
    world.run(alternate());
    assert_eq!(world.buffers.current_id(), 3);
    world.run(alternate());
    assert_eq!(world.buffers.current_id(), 2);
}

#[test]
fn should_say_there_is_no_alternate_and_stay_when_only_one_buffer_exists() {
    let mut world = World::new();
    world.run(BufferCommand::Go(BufferTarget::Alternate));
    assert_eq!(world.buffers.current_id(), 1);
    assert_eq!(
        world.first.borrow().messages,
        vec!["E23: No alternate buffer".to_owned()]
    );
}

#[test]
fn should_refuse_to_delete_a_modified_buffer_unless_forced() {
    let mut world = World::new();
    world.open("/nowhere/b.md");
    world.log("/nowhere/b.md").borrow_mut().modified = true;
    world.run(BufferCommand::Delete {
        target: None,
        force: false,
    });
    assert_eq!(world.buffers.len(), 2);
    assert_eq!(world.log("/nowhere/b.md").borrow().closes, 0);
    assert_eq!(
        world.messages(),
        vec!["E89: No write since last change for buffer 2 (add ! to override)".to_owned()]
    );
    world.run(BufferCommand::Delete {
        target: None,
        force: true,
    });
    let b = world.log("/nowhere/b.md");
    assert_eq!(b.borrow().discards, 1, ":bd! drops the unsaved edits");
    assert_eq!(b.borrow().closes, 1, "and closes, sending saved feedback");
    assert_eq!(world.buffers.ids(), vec![1]);
}

#[test]
fn should_show_the_alternate_when_the_current_buffer_closes() {
    let mut world = World::new();
    world.open("/nowhere/b.md");
    world.open("/nowhere/c.md");
    world.run(BufferCommand::Go(BufferTarget::Number(1)));
    world.run(BufferCommand::Go(BufferTarget::Number(3)));
    // Current 3, alternate 1.
    world.run(BufferCommand::Delete {
        target: None,
        force: false,
    });
    assert_eq!(world.buffers.current_id(), 1);
    assert_eq!(world.buffers.alternate_id(), None);
}

#[test]
fn should_show_the_previous_number_when_there_is_no_alternate() {
    let mut world = World::new();
    world.open("/nowhere/b.md");
    world.open("/nowhere/c.md");
    world.run(BufferCommand::Delete {
        target: Some(BufferTarget::Number(2)),
        force: false,
    });
    // Current 3, its alternate (2) is gone.
    world.run(BufferCommand::Delete {
        target: None,
        force: false,
    });
    assert_eq!(world.buffers.current_id(), 1);
}

#[test]
fn should_leave_the_window_empty_when_its_last_buffer_closes() {
    let mut world = World::new();
    world.buffers.delete(None, false).unwrap();
    assert!(world.buffers.reap());
    assert!(world.buffers.is_empty());
}

#[test]
fn should_carry_the_closed_pages_last_message_to_the_buffer_shown_next() {
    let mut world = World::new();
    world.open("/nowhere/b.md");
    world.log("/nowhere/b.md").borrow_mut().last_message = Some("Sent".into());
    world.run(BufferCommand::Delete {
        target: None,
        force: false,
    });
    assert_eq!(world.first.borrow().messages, vec!["Sent".to_owned()]);
}

#[test]
fn should_list_buffers_with_current_alternate_and_modified_flags() {
    let mut world = World::new();
    world.open("/nowhere/b.md");
    world.open("/nowhere/c.md");
    world.log("/nowhere/b.md").borrow_mut().modified = true;
    world.run(BufferCommand::Go(BufferTarget::Number(2)));
    world.run(BufferCommand::List(ListKind::Buffers));
    let lists = world.log("/nowhere/b.md").borrow().lists.clone();
    let list = lists.last().expect(":ls draws a list");
    let labels: Vec<&str> = list.rows.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(labels, vec!["  1    a", "  2 %+ b", "  3 #  c"]);
    assert_eq!(list.selected, 1, "the current buffer is selected");
    assert_eq!(list.noun, "buffers");
}

#[test]
fn should_switch_to_the_buffer_whose_row_was_chosen() {
    let mut world = World::new();
    world.open("/nowhere/b.md");
    world.buffers.handle(
        WindowRequest::Chose(ListKind::Buffers, 0),
        &mut world.factory,
    );
    assert_eq!(world.buffers.current_id(), 1);
    world.buffers.handle(
        WindowRequest::Chose(ListKind::Buffers, 7),
        &mut world.factory,
    );
    assert_eq!(world.buffers.current_id(), 1, "a stale row does nothing");
}

#[test]
fn should_report_a_page_that_cannot_open_and_stay_on_the_current_buffer() {
    let mut world = World::new();
    world.buffers.handle(
        WindowRequest::Open(handoff("/nowhere/missing.md")),
        &mut world.factory,
    );
    assert_eq!(world.buffers.len(), 1);
    assert_eq!(
        world.first.borrow().messages,
        vec!["Could not open the page: no such file".to_owned()]
    );
}

#[test]
fn should_carry_out_requests_from_hidden_pages_too() {
    let mut world = World::new();
    world.open("/nowhere/b.md");
    world.first.borrow_mut().requests = vec![WindowRequest::Command(BufferCommand::Go(
        BufferTarget::Number(1),
    ))];
    assert!(world.buffers.drain_requests(&mut world.factory));
    assert_eq!(world.buffers.current_id(), 1);
}

#[test]
fn should_tick_hidden_buffers_slowly_unless_they_hold_unsaved_work() {
    let mut world = World::new();
    world.open("/nowhere/b.md");
    let a = world.first.clone();
    let b = world.log("/nowhere/b.md");
    for log in [&a, &b] {
        log.borrow_mut().wants_ticks = true;
        log.borrow_mut().period = Some(Duration::from_millis(300));
    }
    let start = Instant::now();
    world.buffers.tick(start);
    let later = start + Duration::from_millis(500);
    let ticked = world.buffers.tick(later);
    assert_eq!(b.borrow().ticks, 2, "the current page ticks every time");
    assert_eq!(a.borrow().ticks, 1, "a hidden page waits two seconds");
    assert_eq!(
        ticked.next,
        Some(Duration::from_millis(300)),
        "the current page sets the wake-up"
    );
    world.buffers.tick(start + HIDDEN_TICK_PERIOD);
    assert_eq!(a.borrow().ticks, 2);

    a.borrow_mut().modified = true;
    world
        .buffers
        .tick(start + HIDDEN_TICK_PERIOD + Duration::from_millis(300));
    assert_eq!(a.borrow().ticks, 3, "unsaved work ticks at its own rate");
}

#[test]
fn should_only_repaint_for_the_current_page_when_a_hidden_one_changes() {
    let mut world = World::new();
    world.open("/nowhere/b.md");
    world.first.borrow_mut().wants_ticks = true;
    let ticked = world.buffers.tick(Instant::now());
    assert_eq!(world.first.borrow().ticks, 1);
    assert!(!ticked.repaint);
}
