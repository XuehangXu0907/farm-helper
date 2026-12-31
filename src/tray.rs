//! The icon in the notification area. Minimizing or closing hides the window there, and the farms keep running.
//!
//! It has its own thread and hidden window, so it answers clicks while the main window is hidden.

use crate::lang::{say, APP};
use crate::start::{Place, Start};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{channel, Sender};
use std::time::Duration;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CLASS: &str = "FarmHelperTray";
const ICON_CLICKED: u32 = WM_APP + 1;
const OPEN: u32 = WM_APP + 2; // Sent by a second start of the app
const QUIT: u32 = WM_APP + 3; // Sent before a new version takes the place of this one
const HIDE: u32 = WM_APP + 4; // Sent once eframe has shown the window that nobody asked to see
const MENU_OPEN: usize = 1;
const MENU_QUIT: usize = 2;
const HIDDEN_FRAME: u32 = 1000; // Milliseconds between two frames of the hidden window
const SOON: u32 = 100; // Milliseconds until the window should have reacted
const START: u32 = 10_000; // Milliseconds that a copy may need until it has its icon

/// The main window, for the callbacks that Windows calls without any data of ours.
static MAIN: AtomicIsize = AtomicIsize::new(0);
/// The hidden window that has the icon.
static ICON: AtomicIsize = AtomicIsize::new(0);
/// Whether the icon is there. Without it, a hidden window could not be opened again.
static ICON_SHOWN: AtomicBool = AtomicBool::new(false);
static HIDDEN: AtomicBool = AtomicBool::new(false);
static QUITTING: AtomicBool = AtomicBool::new(false);
static TIMER: AtomicUsize = AtomicUsize::new(0);
/// The message Windows sends when the taskbar starts again and has lost all icons.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

/// Removes the icon when dropped.
pub struct Tray(isize);

impl Tray {
    /// Hides the window that was opened minimized.
    pub fn hide(&self) {
        unsafe { PostMessageW(self.0 as HWND, HIDE, 0, 0) };
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe { SendMessageW(self.0 as HWND, WM_CLOSE, 0, 0) };
    }
}

/// `key` tells apart copies of the app that may run at the same time.
pub fn start(main: isize, key: u16) -> Option<Tray> {
    MAIN.store(main, Relaxed);
    let (ready, window) = channel();
    std::thread::spawn(move || run(key, &ready));
    window.recv().ok().map(Tray)
}

/// Whether the main window is hidden, so there is nothing to draw.
pub fn is_hidden() -> bool {
    HIDDEN.load(Relaxed)
}

/// Where the main window is, so that the next version can open its own there.
pub fn place() -> Option<Place> {
    Place::of(MAIN.load(Relaxed))
}

/// Whether closing the window should leave the app running.
pub fn keeps_running() -> bool {
    ICON_SHOWN.load(Relaxed) && !QUITTING.load(Relaxed)
}

/// Opens the window of the copy that already runs, unless it was Windows that started this one. That copy may have started
/// only a moment ago.
pub fn open_running(key: u16, start: &Start) {
    if start.tray {
        return;
    }
    for _ in 0..START / SOON {
        unsafe {
            let window = FindWindowW(wide(CLASS).as_ptr(), wide(&key.to_string()).as_ptr());
            if !window.is_null() {
                let mut process = 0;
                GetWindowThreadProcessId(window, &mut process);
                AllowSetForegroundWindow(process);
                PostMessageW(window, OPEN, 0, 0);
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(SOON.into()));
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn run(key: u16, ready: &Sender<isize>) {
    unsafe {
        let module = GetModuleHandleW(null());
        let class = wide(CLASS);
        let mut description: WNDCLASSW = std::mem::zeroed();
        description.lpfnWndProc = Some(on_message);
        description.hInstance = module;
        description.lpszClassName = class.as_ptr();
        RegisterClassW(&description);
        TASKBAR_CREATED.store(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()), Relaxed);
        // A normal window that is never shown: message-only windows do not hear about a new taskbar.
        let window = CreateWindowExW(0, class.as_ptr(), wide(&key.to_string()).as_ptr(), 0, 0, 0, 0, 0, null_mut(), null_mut(), module, null());
        if window.is_null() {
            return;
        }
        ICON.store(window as isize, Relaxed);
        add_icon(window);
        let (event, outside) = (EVENT_SYSTEM_MINIMIZESTART, WINEVENT_OUTOFCONTEXT);
        SetWinEventHook(event, event, null_mut(), Some(on_minimize), GetCurrentProcessId(), 0, outside);
        let _ = ready.send(window as isize);
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&message);
        }
    }
}

fn icon_data(window: HWND) -> NOTIFYICONDATAW {
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = window;
    data.uID = 1;
    data
}

unsafe fn add_icon(window: HWND) {
    let mut data = icon_data(window);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    data.uCallbackMessage = ICON_CLICKED;
    let (width, height) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
    // Resource 1 is the icon that `build.rs` puts into the program file.
    data.hIcon = LoadImageW(GetModuleHandleW(null()), 1 as _, IMAGE_ICON, width, height, LR_SHARED);
    write_name(&mut data);
    // Adding fails when the icon is still there: Windows also reports a new taskbar when only the scale changed.
    let shown = Shell_NotifyIconW(NIM_ADD, &data) != 0 || Shell_NotifyIconW(NIM_MODIFY, &data) != 0;
    ICON_SHOWN.store(shown, Relaxed);
    if !shown && is_hidden() {
        open();
    }
}

fn write_name(data: &mut NOTIFYICONDATAW) {
    for (to, from) in data.szTip.iter_mut().zip(wide(&say(APP))) {
        *to = from;
    }
}

/// Writes the name of the app at the icon again, after another language was chosen.
pub fn rename() {
    let window = ICON.load(Relaxed);
    if window != 0 {
        let mut data = icon_data(window as HWND);
        data.uFlags = NIF_TIP;
        write_name(&mut data);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
    }
}

fn main_window() -> HWND {
    MAIN.load(Relaxed) as HWND
}

unsafe fn open() {
    let main = main_window();
    HIDDEN.store(false, Relaxed);
    ShowWindow(main, if IsIconic(main) != 0 { SW_RESTORE } else { SW_SHOW });
    SetForegroundWindow(main);
    look_again(SOON);
}

unsafe fn menu(window: HWND) {
    let menu = CreatePopupMenu();
    AppendMenuW(menu, MF_STRING, MENU_OPEN, wide(&say("打开农场助手")).as_ptr());
    AppendMenuW(menu, MF_STRING, MENU_QUIT, wide(&say("退出，农场不再自动跑")).as_ptr());
    let mut at = POINT { x: 0, y: 0 };
    GetCursorPos(&mut at);
    // Without this the menu would stay open after a click somewhere else.
    SetForegroundWindow(window);
    let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, at.x, at.y, 0, window, null());
    PostMessageW(window, WM_NULL, 0, 0);
    DestroyMenu(menu);
    match picked as usize {
        MENU_OPEN => open(),
        MENU_QUIT => quit(),
        _ => {}
    }
}

/// Closes the window for good, which ends the app.
pub fn quit() {
    QUITTING.store(true, Relaxed);
    unsafe {
        // Otherwise the window would stay on the screen while this version still watches over the next one.
        ShowWindow(main_window(), SW_HIDE);
        PostMessageW(main_window(), WM_CLOSE, 0, 0);
        // The app closes with its next frames, see `on_timer`.
        PostMessageW(main_window(), WM_PAINT, 0, 0);
        PostMessageW(main_window(), WM_PAINT, 0, 0);
    }
}

unsafe extern "system" fn on_minimize(_: HWINEVENTHOOK, _: u32, window: HWND, _: i32, _: i32, _: u32, _: u32) {
    if window == main_window() {
        hide();
    }
}

/// Hides the minimized window, so that only the icon is left.
unsafe fn hide() {
    if ICON_SHOWN.load(Relaxed) && !is_hidden() {
        HIDDEN.store(true, Relaxed);
        ShowWindowAsync(main_window(), SW_HIDE);
        look_again(SOON);
    }
}

/// Calls `on_timer` once after this many milliseconds, instead of any call planned before.
unsafe fn look_again(after: u32) {
    let timer = SetTimer(null_mut(), 0, after, Some(on_timer));
    KillTimer(null_mut(), TIMER.swap(timer, Relaxed));
}

/// Makes sure the window really is hidden or shown, because a busy window reacts late and in any order.
///
/// It also asks the hidden window for a frame now and then. Windows never does that, and eframe keeps a whole
/// processor core busy while it waits for one.
unsafe extern "system" fn on_timer(_: HWND, _: u32, _: usize, _: u32) {
    let main = main_window();
    match (is_hidden(), IsWindowVisible(main) != 0) {
        // Something else opened it.
        (true, true) if IsIconic(main) == 0 => HIDDEN.store(false, Relaxed),
        (true, true) => {
            ShowWindowAsync(main, SW_HIDE);
        }
        (true, false) => {
            PostMessageW(main, WM_PAINT, 0, 0);
            return look_again(HIDDEN_FRAME);
        }
        (false, false) => {
            ShowWindowAsync(main, SW_SHOW);
        }
        (false, true) => {
            KillTimer(null_mut(), TIMER.swap(0, Relaxed));
            return;
        }
    }
    look_again(SOON);
}

unsafe extern "system" fn on_message(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        ICON_CLICKED if l as u32 == WM_LBUTTONUP => open(),
        ICON_CLICKED if l as u32 == WM_RBUTTONUP => menu(window),
        OPEN => open(),
        QUIT => quit(),
        HIDE => hide(),
        WM_DESTROY => {
            Shell_NotifyIconW(NIM_DELETE, &icon_data(window));
            PostQuitMessage(0);
        }
        _ if message != 0 && message == TASKBAR_CREATED.load(Relaxed) => add_icon(window),
        _ => return DefWindowProcW(window, message, w, l),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hidden window of another copy. It belongs to the thread that calls this, and is never shown.
    fn copy(key: u16) -> HWND {
        let class = wide(CLASS);
        // SAFETY: plain Win32 calls.
        unsafe {
            let description = WNDCLASSW { lpfnWndProc: Some(DefWindowProcW), lpszClassName: class.as_ptr(), ..Default::default() };
            RegisterClassW(&description);
            CreateWindowExW(0, class.as_ptr(), wide(&key.to_string()).as_ptr(), 0, 0, 0, 0, 0, null_mut(), null_mut(), null_mut(), null())
        }
    }

    fn is_asked(window: HWND) -> bool {
        unsafe { PeekMessageW(&mut MSG::default(), window, OPEN, OPEN, PM_REMOVE) != 0 }
    }

    #[test]
    fn only_the_player_opens_the_window_of_a_copy_that_runs() {
        let (key, window) = (1, copy(1));
        open_running(key, &Start { tray: true, ..Default::default() });
        assert!(!is_asked(window), "Windows started the other copy after the player had already opened this one");
        open_running(key, &Start::default());
        assert!(is_asked(window));
        unsafe { DestroyWindow(window) };
    }

    #[test]
    fn a_copy_that_has_just_started_opens_its_window_as_soon_as_it_has_one() {
        let (over, wait) = channel();
        let other = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            let window = copy(2);
            wait.recv().unwrap();
            let asked = is_asked(window);
            unsafe { DestroyWindow(window) };
            asked
        });
        open_running(2, &Start::default());
        over.send(()).unwrap();
        assert!(other.join().unwrap(), "the player would have to click once more");
    }
}
