//! Remembers how large the window was, so it opens like that again. After an update it also opens where it was.

use crate::bot;
use crate::start::{Place, Start};
use eframe::egui::{Context, ViewportBuilder, ViewportCommand, ViewportInfo};
use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const FILE: &str = "window.json";

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Size {
    width: f32,
    height: f32,
    pub maximized: bool,
}

impl Default for Size {
    fn default() -> Self {
        Self { width: 1060.0, height: 880.0, maximized: false }
    }
}

impl Size {
    pub fn load() -> Self {
        Self::read(&std::fs::read_to_string(bot::beside_exe(FILE)).unwrap_or_default())
    }

    fn read(text: &str) -> Self {
        serde_json::from_str(text).unwrap_or_default()
    }

    /// Without the file the window opens in its usual size, so a failure is not worth a message.
    fn save(self) {
        if let Ok(text) = serde_json::to_string(&self) {
            let _ = std::fs::write(bot::beside_exe(FILE), text);
        }
    }

    /// Leaves out that the window is maximized, because the window library would then set the smaller size once more.
    pub fn apply(self, builder: ViewportBuilder) -> ViewportBuilder {
        builder.with_inner_size([self.width, self.height])
    }

    /// Prepares the new window, which eframe shows with its first frame. Only a player who opened the app wants the keyboard in
    /// it, so it stays minimized for the tray, and goes behind the windows that lay above it before an update.
    pub fn open(self, ctx: &Context, window: isize, start: &Start) {
        let window = window as HWND;
        let above = start.place.map_or(0, |place| place.above);
        let quiet = start.tray || above != 0;
        // SAFETY: plain Win32 calls. They do nothing when a window is gone.
        unsafe {
            let mut placement = placement(window).unwrap_or_default();
            if let Some(Place { edges: [left, top, right, bottom], .. }) = start.place {
                placement.rcNormalPosition = RECT { left, top, right, bottom };
            }
            placement.flags = if self.maximized { WPF_RESTORETOMAXIMIZED } else { 0 };
            placement.showCmd = if quiet { SW_SHOWMINNOACTIVE } else { SW_HIDE } as u32;
            SetWindowPlacement(window, &placement);
            if quiet && !start.tray {
                // Every other way to maximize a window also gives it the keyboard.
                ShowWindow(window, SW_SHOWNOACTIVATE);
                SetWindowPos(window, above as HWND, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
        if !quiet && self.maximized {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
        }
    }

    /// The size after this one. A maximized window keeps the size it goes back to, and a minimized one has none.
    fn next(self, window: &ViewportInfo) -> Self {
        let Some(inner) = window.inner_rect else { return self };
        if window.maximized == Some(true) {
            return Self { maximized: true, ..self };
        }
        Self { width: inner.width().round(), height: inner.height().round(), maximized: false }
    }
}

fn placement(window: HWND) -> Option<WINDOWPLACEMENT> {
    let mut placement = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    // SAFETY: Windows fills in what it is given.
    (unsafe { GetWindowPlacement(window, &mut placement) } != 0).then_some(placement)
}

impl Place {
    /// Where a window is now.
    pub fn of(window: isize) -> Option<Self> {
        let RECT { left, top, right, bottom } = placement(window as HWND)?.rcNormalPosition;
        // Windows that always stay on top or never get the keyboard say nothing about which one was used last.
        let helper = WS_EX_TOPMOST | WS_EX_NOACTIVATE;
        let counts = |window: HWND| unsafe { IsWindowVisible(window) != 0 && GetWindowLongW(window, GWL_EXSTYLE) as u32 & helper == 0 };
        let mut above = window as HWND;
        loop {
            above = unsafe { GetWindow(above, GW_HWNDPREV) };
            if above.is_null() || counts(above) {
                return Some(Self { edges: [left, top, right, bottom], above: above as isize });
            }
        }
    }
}

/// Follows the size of the open window.
#[derive(Default)]
pub struct Memory {
    saved: Size,
    /// The size in the last frame.
    seen: Size,
}

impl Memory {
    pub fn new(size: Size) -> Self {
        Self { saved: size, seen: size }
    }

    /// Saves a new size.
    pub fn follow(&mut self, ctx: &Context) {
        if let Some(size) = ctx.input(|i| self.update(i.viewport())) {
            size.save();
        }
    }

    /// Returns a new size once it is the same in two frames, so dragging an edge does not save every step.
    fn update(&mut self, window: &ViewportInfo) -> Option<Size> {
        let now = self.saved.next(window);
        let stays = now == std::mem::replace(&mut self.seen, now);
        if stays && now != self.saved {
            self.saved = now;
            return Some(now);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Pos2, Rect, Vec2, ViewportId};
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::GENERIC_ALL;
    use windows_sys::Win32::System::StationsAndDesktops::{CreateDesktopW, SetThreadDesktop};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;

    fn window(width: f32, height: f32, maximized: bool) -> ViewportInfo {
        let inner_rect = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, height)));
        ViewportInfo { inner_rect, maximized: Some(maximized), minimized: Some(false), ..Default::default() }
    }

    #[test]
    fn saves_a_new_size_once_it_stays() {
        let mut memory = Memory::new(Size::default());
        let mut saves = |views: &[ViewportInfo]| views.iter().filter_map(|view| memory.update(view)).collect::<Vec<_>>();
        assert_eq!(saves(&[window(1060.0, 880.0, false), window(1060.0, 880.0, false)]), [], "nothing changed");
        assert_eq!(saves(&[window(1100.0, 880.0, false), window(1150.0, 890.0, false), window(1200.0, 900.0, false)]), [], "still dragging");
        let small = Size { width: 1200.0, height: 900.0, maximized: false };
        assert_eq!(saves(&[window(1200.0, 900.0, false), window(1200.0, 900.0, false)]), [small], "saved once");
        // The size before it was maximized stays, so the window has a size to go back to.
        let large = Size { maximized: true, ..small };
        assert_eq!(saves(&[window(1707.0, 890.0, true), window(1707.0, 890.0, true), window(1707.0, 890.0, true)]), [large]);
        // In the tray the window is minimized and says that it has no size and is not maximized.
        let hidden = ViewportInfo { inner_rect: None, maximized: Some(false), minimized: Some(true), ..Default::default() };
        assert_eq!(saves(&[hidden.clone(), hidden.clone(), hidden]), []);
        assert_eq!(saves(&[window(1707.0, 890.0, true), window(1707.0, 890.0, true)]), []);
        assert_eq!(saves(&[window(1200.0, 900.0, false), window(1200.0, 900.0, false)]), [small]);
    }

    #[test]
    fn opens_like_it_was_saved() {
        let size = Size { width: 1200.0, height: 900.0, maximized: true };
        assert_eq!(Size::read(&serde_json::to_string(&size).unwrap()), size);
        // The window library sets the size after maximizing. That left a small window that counted as maximized.
        let builder = size.apply(ViewportBuilder::default());
        assert_eq!((builder.inner_size, builder.maximized), (Some(Vec2::new(1200.0, 900.0)), None));
        assert_eq!(Size::read("{\"width\": 12"), Size::default(), "a broken file does not keep the app from starting");
        let window = TestWindow::new();
        assert_eq!(window.open(size, &Start::default()), [ViewportCommand::Maximized(true)]);
        assert_eq!(window.open(Size::default(), &Start::default()), []);
        assert!(!window.is_shown(), "eframe shows it once there is something to see");
    }

    thread_local! {
        /// Moves a test to a desktop of its own, which goes away with the program.
        static OWN_DESKTOP: () = {
            let name = format!("farm-helper {} {:?}\0", std::process::id(), std::thread::current().id());
            let name: Vec<u16> = name.encode_utf16().collect();
            // SAFETY: plain Win32 calls. The thread has no window yet.
            unsafe {
                let desktop = CreateDesktopW(name.as_ptr(), null(), null(), 0, GENERIC_ALL, null());
                assert!(!desktop.is_null() && SetThreadDesktop(desktop) != 0);
            }
        };
    }

    /// A real window where nobody sees it, and where no other program or player gives it the keyboard.
    struct TestWindow(isize);

    impl TestWindow {
        fn new() -> Self {
            OWN_DESKTOP.with(|()| ());
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            // SAFETY: a plain Win32 call. The window belongs to this thread and is destroyed when it is dropped.
            let window = unsafe {
                CreateWindowExW(
                    0, class.as_ptr(), class.as_ptr(), WS_OVERLAPPEDWINDOW, 200, 200, 600, 500, null_mut(), null_mut(), null_mut(), null(),
                )
            };
            assert!(!window.is_null());
            Self(window as isize)
        }

        fn is_shown(&self) -> bool {
            unsafe { IsWindowVisible(self.0 as HWND) != 0 }
        }

        fn is_minimized(&self) -> bool {
            unsafe { IsIconic(self.0 as HWND) != 0 }
        }

        fn is_maximized(&self) -> bool {
            unsafe { IsZoomed(self.0 as HWND) != 0 }
        }

        /// Whether it took the keyboard.
        fn is_active(&self) -> bool {
            unsafe { GetActiveWindow() == self.0 as HWND }
        }

        fn show(&self, how: SHOW_WINDOW_CMD) {
            unsafe { ShowWindow(self.0 as HWND, how) };
        }

        /// Returns what eframe is asked to do later.
        fn open(&self, size: Size, start: &Start) -> Vec<ViewportCommand> {
            let output = Context::default().run(Default::default(), |ctx| size.open(ctx, self.0, start));
            output.viewport_output[&ViewportId::ROOT].commands.clone()
        }
    }

    impl Drop for TestWindow {
        fn drop(&mut self) {
            unsafe { DestroyWindow(self.0 as HWND) };
        }
    }

    const EDGES: [i32; 4] = [120, 90, 940, 760];

    #[test]
    fn a_window_for_the_tray_leaves_the_keyboard_alone() {
        for maximized in [true, false] {
            for place in [None, Some(Place { edges: EDGES, above: 0 })] {
                let window = TestWindow::new();
                let size = Size { maximized, ..Default::default() };
                assert_eq!(window.open(size, &Start { tray: true, place, ..Default::default() }), []);
                window.show(SW_SHOW); // With its first frame, eframe shows it like this
                assert!(window.is_minimized() && !window.is_active());
                window.show(SW_HIDE);
                assert_eq!(Place::of(window.0).unwrap().edges, place.map_or([200, 200, 800, 700], |place| place.edges));
                // The icon opens it the same way. Here nobody asked for that, so it must not take the keyboard.
                window.show(SW_SHOWNOACTIVATE);
                assert!(!window.is_minimized() && window.is_maximized() == maximized);
            }
        }
    }

    #[test]
    fn after_an_update_the_window_is_where_it_was() {
        for maximized in [true, false] {
            let (window, player) = (TestWindow::new(), TestWindow::new());
            player.show(SW_SHOWNOACTIVATE);
            let place = Place { edges: EDGES, above: player.0 };
            let size = Size { maximized, ..Default::default() };
            assert_eq!(window.open(size, &Start { place: Some(place), ..Default::default() }), []);
            window.show(SW_SHOW);
            assert!(window.is_shown() && !window.is_minimized() && window.is_maximized() == maximized);
            assert!(!window.is_active(), "somebody may type in the window above it");
            assert_eq!(Place::of(window.0), Some(place));
            // The window library has a window like this, which nobody can use or see. It goes away with the app.
            let helper = TestWindow::new();
            unsafe {
                SetWindowLongW(helper.0 as HWND, GWL_EXSTYLE, GetWindowLongW(helper.0 as HWND, GWL_EXSTYLE) | WS_EX_NOACTIVATE as i32);
                SetWindowPos(helper.0 as HWND, player.0 as HWND, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
            assert_eq!(Place::of(window.0), Some(place));
            // It was in front, so it takes the keyboard again, and eframe can open it like always.
            let window = TestWindow::new();
            let commands = window.open(size, &Start { place: Some(Place { above: 0, ..place }), ..Default::default() });
            assert_eq!(commands, if maximized { vec![ViewportCommand::Maximized(true)] } else { vec![] });
            assert!(!window.is_shown());
            assert_eq!(Place::of(window.0).unwrap().edges, EDGES);
        }
    }
}
