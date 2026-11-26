//! Window lifecycle: one winit window and one softbuffer surface per page,
//! redraw coalescing, scale and resize handling.

use crate::paint::Canvas;
use limpid_core::transport::Handoff;
use softbuffer::{Context, Surface};
use std::{collections::HashMap, num::NonZeroU32, rc::Rc, time::Duration};
#[cfg(unix)]
use winit::platform::{wayland::WindowAttributesExtWayland, x11::WindowAttributesExtX11};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, OwnedDisplayHandle},
    keyboard::ModifiersState,
    window::{CursorIcon, Window, WindowId},
};

/// What a window shows.
pub trait Page {
    fn title(&self) -> String;
    /// Paint the whole viewport. `canvas` is in device pixels.
    fn paint(&mut self, canvas: &mut Canvas, scale: f32);
    /// Handle a key event. Returns true when the page changed and needs a
    /// repaint.
    fn key(&mut self, event: &KeyEvent) -> bool;
    fn modifiers_changed(&mut self, _modifiers: ModifiersState) {}
    /// The mouse moved, clicked or scrolled. Returns whether the page changed.
    fn pointer(&mut self, _event: PointerEvent) -> bool {
        false
    }
    fn cursor_icon(&self) -> CursorIcon {
        CursorIcon::Default
    }
    /// An input-method event (committed text, uncommitted preedit text, or
    /// the method turning on or off). Returns whether the page changed.
    fn ime(&mut self, _event: &Ime) -> bool {
        false
    }
    /// The window lost focus; write any open draft.
    fn focus_lost(&mut self) {}
    // The window was asked to close; save and send what is left first.
    fn close_requested(&mut self) {}
    /// Whether the page asked for its window to close.
    fn closing(&self) -> bool {
        false
    }
    /// Whether the page needs [`Page::tick`] calls (an embedded editor is
    /// running); the event loop then wakes up every [`TICK_INTERVAL`].
    fn wants_ticks(&self) -> bool {
        false
    }
    /// Called while [`Page::wants_ticks`] is true. Returns true when the page
    /// changed and needs a repaint.
    fn tick(&mut self) -> bool {
        false
    }
    /// How long the loop may sleep before the next [`Page::tick`] while
    /// [`Page::wants_ticks`] is true. A page that only polls slowly should
    /// say so, so an idle window does not wake sixty times a second.
    fn tick_period(&self) -> Duration {
        TICK_INTERVAL
    }
    /// A page this window should show in place of the current one, as when
    /// the picker chooses a file. The window asks after each event and tick.
    fn take_navigation(&mut self) -> Option<Handoff> {
        None
    }
    /// The page asked for by [`Page::take_navigation`] could not be opened.
    fn navigation_failed(&mut self, _message: String) {}
}

/// A pointer event, in device pixels from the top-left of the canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointerEvent {
    /// The pointer moved to `(x, y)`.
    Moved { x: f32, y: f32 },
    /// A wheel turn of `lines`, positive for a scroll down.
    Wheel { lines: f32 },
    /// A trackpad scroll of `dy` device pixels, positive for a scroll down.
    Scroll { dy: f32 },
    /// A button was pressed or released.
    Button {
        button: MouseButton,
        state: ElementState,
    },
    /// The pointer left the window or the window lost focus.
    Cancel,
}

impl PointerEvent {
    fn from_scroll_delta(delta: MouseScrollDelta) -> Self {
        // Winit deltas describe content motion (positive moves content down),
        // while pages use viewport motion (positive reveals content below).
        match delta {
            MouseScrollDelta::LineDelta(_, lines) => Self::Wheel { lines: -lines },
            MouseScrollDelta::PixelDelta(position) => Self::Scroll {
                dy: -position.y as f32,
            },
        }
    }
}

/// How often a page that wants ticks is woken.
pub const TICK_INTERVAL: Duration = Duration::from_millis(16);

pub type PageFactory = Box<dyn FnMut(&Handoff) -> Result<Box<dyn Page>, String>>;

/// Sent to the event loop from the socket thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserEvent {
    Open(Handoff),
    CloseAll,
    // SIGINT or SIGTERM: close every window as if its close button was used.
    Terminate,
    /// A worker thread has a result for a page. Handling the event is enough:
    /// the loop then ticks every page that asks for it.
    Wake,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WindowConfig {
    /// Wayland app id and X11 class; compositor rules match on it.
    pub class: String,
    /// Initial inner size in logical pixels.
    pub width: f64,
    pub height: f64,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            class: "limpid".into(),
            width: 1000.0,
            height: 800.0,
        }
    }
}

struct OpenWindow {
    window: Rc<Window>,
    surface: Surface<OwnedDisplayHandle, Rc<Window>>,
    page: Box<dyn Page>,
    redraw_queued: bool,
    /// The title last given to the window.
    title: String,
}

impl OpenWindow {
    /// Swap in the page the current one asked for, when it asked for one.
    fn navigate(&mut self, factory: &mut PageFactory) {
        let Some(handoff) = self.page.take_navigation() else {
            return;
        };
        match factory(&handoff) {
            Ok(page) => {
                self.page = page;
                self.sync_title();
                self.request_redraw();
            }
            Err(error) => {
                self.page.navigation_failed(error);
                self.request_redraw();
            }
        }
    }

    fn request_redraw(&mut self) {
        if self.redraw_queued {
            return;
        }
        self.redraw_queued = true;
        self.window.request_redraw();
    }

    /// Give the window the page's title if it changed (a document's heading
    /// arrives after its window opened).
    fn sync_title(&mut self) {
        let title = self.page.title();
        if title == self.title {
            return;
        }
        self.window.set_title(&title);
        self.title = title;
    }

    fn redraw(&mut self) {
        self.redraw_queued = false;
        let size = self.window.inner_size();
        let (Some(width), Some(height)) =
            (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
        else {
            return;
        };
        if let Err(error) = self.surface.resize(width, height) {
            eprintln!("limpid-view: could not resize the surface: {error}");
            return;
        }
        let mut buffer = match self.surface.buffer_mut() {
            Ok(buffer) => buffer,
            Err(error) => {
                eprintln!("limpid-view: could not map the surface: {error}");
                return;
            }
        };
        let mut canvas = Canvas::new(&mut buffer, width.get(), height.get());
        self.page
            .paint(&mut canvas, self.window.scale_factor() as f32);
        self.window.set_cursor(self.page.cursor_icon());
        if let Err(error) = buffer.present() {
            eprintln!("limpid-view: could not present: {error}");
        }
    }
}

pub struct App {
    factory: PageFactory,
    config: WindowConfig,
    windows: HashMap<WindowId, OpenWindow>,
    context: Option<Context<OwnedDisplayHandle>>,
    ever_opened: bool,
    exit_on_failed_open: bool,
    initial_page: Option<Box<dyn Page>>,
}

impl App {
    /// With `exit_on_failed_open`, a request that cannot be opened ends the
    /// process when no window exists (used when there is no socket to wait on).
    pub fn new(factory: PageFactory, config: WindowConfig, exit_on_failed_open: bool) -> Self {
        Self {
            factory,
            config,
            windows: HashMap::new(),
            context: None,
            ever_opened: false,
            exit_on_failed_open,
            initial_page: None,
        }
    }

    pub fn with_initial_page(mut self, page: Box<dyn Page>) -> Self {
        self.initial_page = Some(page);
        self
    }

    fn open(&mut self, event_loop: &ActiveEventLoop, request: &Handoff) -> Result<(), String> {
        let page = (self.factory)(request)?;
        self.open_page(event_loop, page)
    }

    pub fn open_page(
        &mut self,
        event_loop: &ActiveEventLoop,
        page: Box<dyn Page>,
    ) -> Result<(), String> {
        #[cfg(unix)]
        let class = self.config.class.clone();
        let title = page.title();
        let attributes = Window::default_attributes()
            .with_title(title.clone())
            .with_inner_size(LogicalSize::new(self.config.width, self.config.height));
        #[cfg(unix)]
        let attributes = WindowAttributesExtWayland::with_name(attributes, &class, &class);
        #[cfg(unix)]
        let attributes = WindowAttributesExtX11::with_name(attributes, &class, &class);
        let window = Rc::new(
            event_loop
                .create_window(attributes)
                .map_err(|error| error.to_string())?,
        );
        // Input methods deliver committed and preedit text as Ime events,
        // which the editor box forwards to nvim.
        window.set_ime_allowed(true);
        let context = match self.context.take() {
            Some(context) => context,
            None => Context::new(event_loop.owned_display_handle())
                .map_err(|error| error.to_string())?,
        };
        let surface = Surface::new(&context, window.clone()).map_err(|error| error.to_string());
        self.context = Some(context);
        let mut open = OpenWindow {
            window: window.clone(),
            surface: surface?,
            page,
            redraw_queued: false,
            title,
        };
        open.request_redraw();
        self.windows.insert(window.id(), open);
        self.ever_opened = true;
        Ok(())
    }

    /// Close the windows whose pages asked for it.
    fn reap_closing(&mut self, event_loop: &ActiveEventLoop) {
        let before = self.windows.len();
        self.windows.retain(|_, open| !open.page.closing());
        if self.windows.len() != before {
            self.exit_if_finished(event_loop);
        }
    }

    fn exit_if_finished(&self, event_loop: &ActiveEventLoop) {
        if self.ever_opened && self.windows.is_empty() {
            event_loop.exit();
        }
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(page) = self.initial_page.take()
            && let Err(error) = self.open_page(event_loop, page)
        {
            eprintln!("limpid-view: {error}");
            event_loop.exit();
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Open(request) => {
                if let Err(error) = self.open(event_loop, &request) {
                    eprintln!("limpid-view: {error}");
                    if self.exit_on_failed_open && self.windows.is_empty() {
                        event_loop.exit();
                    }
                }
            }
            UserEvent::CloseAll => {
                self.windows.clear();
                event_loop.exit();
            }
            UserEvent::Terminate => {
                for open in self.windows.values_mut() {
                    open.page.close_requested();
                }
                if self.windows.is_empty() {
                    event_loop.exit();
                }
            }
            UserEvent::Wake => {}
        }
        self.reap_closing(event_loop);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let mut next_wake: Option<Duration> = None;
        for open in self.windows.values_mut() {
            if !open.page.wants_ticks() {
                continue;
            }
            if open.page.tick() {
                open.sync_title();
                open.request_redraw();
            }
            open.navigate(&mut self.factory);
            let period = open.page.tick_period();
            next_wake = Some(next_wake.map_or(period, |soonest| soonest.min(period)));
        }
        self.reap_closing(event_loop);
        let flow = match next_wake {
            Some(period) => ControlFlow::WaitUntil(std::time::Instant::now() + period),
            None => ControlFlow::Wait,
        };
        event_loop.set_control_flow(flow);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(open) = self.windows.get_mut(&id) else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => {
                open.page.close_requested();
                self.reap_closing(event_loop);
            }
            WindowEvent::RedrawRequested => open.redraw(),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                open.request_redraw();
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                open.page.modifiers_changed(modifiers.state());
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let changed = open.page.key(&event);
                if changed {
                    open.request_redraw();
                }
                open.navigate(&mut self.factory);
                open.window.set_cursor(open.page.cursor_icon());
                self.reap_closing(event_loop);
            }
            WindowEvent::CursorMoved { position, .. } => {
                let event = PointerEvent::Moved {
                    x: position.x as f32,
                    y: position.y as f32,
                };
                if open.page.pointer(event) {
                    open.request_redraw();
                }
                open.window.set_cursor(open.page.cursor_icon());
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let event = PointerEvent::from_scroll_delta(delta);
                if open.page.pointer(event) {
                    open.request_redraw();
                }
            }
            WindowEvent::MouseInput { button, state, .. } => {
                if open.page.pointer(PointerEvent::Button { button, state }) {
                    open.request_redraw();
                }
                open.navigate(&mut self.factory);
                open.window.set_cursor(open.page.cursor_icon());
            }
            WindowEvent::Focused(false) => {
                open.page.focus_lost();
                open.page.pointer(PointerEvent::Cancel);
                open.window.set_cursor(open.page.cursor_icon());
            }
            WindowEvent::CursorLeft { .. } => {
                open.page.pointer(PointerEvent::Cancel);
                open.window.set_cursor(open.page.cursor_icon());
            }
            WindowEvent::Ime(ime) if open.page.ime(&ime) => open.request_redraw(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{page::DocPage, snapshot::render, text::Fonts};
    use limpid_core::{settings::Settings, transport::Scheme};
    use std::cell::RefCell;
    use winit::dpi::PhysicalPosition;

    fn assert_scroll_direction(down: MouseScrollDelta, up: MouseScrollDelta) {
        let source: String = (0..100).map(|n| format!("paragraph {n}\n\n")).collect();
        let mut page = DocPage::from_source(
            &source,
            "scroll".into(),
            &Settings::default(),
            Scheme::Dark,
            Rc::new(RefCell::new(Fonts::new())),
        );
        render(&mut page, 400, 300, 1.0).unwrap();
        assert_eq!(page.scroll(), 0.0);

        page.pointer(PointerEvent::from_scroll_delta(down));
        render(&mut page, 400, 300, 1.0).unwrap();
        assert!(page.scroll() > 0.0, "scroll down must reveal later content");
        if let MouseScrollDelta::PixelDelta(position) = down {
            assert_eq!(page.scroll(), -position.y as f32);
        }

        page.pointer(PointerEvent::from_scroll_delta(up));
        render(&mut page, 400, 300, 1.0).unwrap();
        assert_eq!(page.scroll(), 0.0, "scroll up must return to the top");
    }

    #[test]
    fn should_scroll_in_the_requested_direction_for_mouse_wheel_input() {
        assert_scroll_direction(
            MouseScrollDelta::LineDelta(0.0, -1.0),
            MouseScrollDelta::LineDelta(0.0, 1.0),
        );
    }

    #[test]
    fn should_scroll_in_the_requested_direction_for_trackpad_input() {
        assert_scroll_direction(
            MouseScrollDelta::PixelDelta(PhysicalPosition::new(12.0, -37.5)),
            MouseScrollDelta::PixelDelta(PhysicalPosition::new(-12.0, 37.5)),
        );
    }

    struct Still;

    impl Page for Still {
        fn title(&self) -> String {
            "still".into()
        }
        fn paint(&mut self, _canvas: &mut Canvas, _scale: f32) {}
        fn key(&mut self, _event: &KeyEvent) -> bool {
            false
        }
    }

    #[test]
    fn should_not_ask_for_ticks_when_a_page_has_no_editor() {
        let mut page = Still;
        assert!(!page.wants_ticks());
        assert!(!page.tick());
        assert_eq!(page.tick_period(), TICK_INTERVAL);
        assert!(TICK_INTERVAL < Duration::from_millis(100));
    }

    #[test]
    fn should_default_to_the_limpid_class_when_no_class_is_configured() {
        let config = WindowConfig::default();
        assert_eq!(config.class, "limpid");
        assert!(config.width > 0.0 && config.height > 0.0);
    }
}
