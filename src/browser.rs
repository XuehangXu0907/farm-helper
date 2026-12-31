//! A hidden Edge window with the real farm page, driven like a player would: with the mouse and the keyboard.

use serde_json::{json, Value};
use std::ffi::OsStr;
use std::net::TcpStream;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE};
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId, HWND_MESSAGE};

/// Finds the page's game object, which knows where things are on the screen.
pub const GAME: &str = r"
    const stage = document.querySelector('.fg-stage');
    const key = stage && Object.keys(stage).find(k => k.startsWith('__reactFiber$'));
    let game = null;
    for (let part = key && stage[key]; part && !game; part = part.return)
        for (let hook = part.memoizedState; hook && typeof hook === 'object' && 'next' in hook; hook = hook.next)
            if (typeof hook.memoizedState?.current?.worldToScreen === 'function') game = hook.memoizedState.current;
    const place = (scene, x, y) => {
        const spot = scene.worldToScreen(x, y), box = stage.getBoundingClientRect();
        const at = { x: spot.x + box.x, y: spot.y + box.y };
        return { ...at, clear: document.elementFromPoint(at.x, at.y)?.tagName === 'CANVAS' };
    };
    const popup = !!document.querySelector('[role=dialog]');
";

/// The size at which the page shows the farm from top to bottom.
pub const VIEW: (f64, f64) = (719.0, 1500.0);

fn edge_path() -> Option<PathBuf> {
    ["ProgramFiles(x86)", "ProgramFiles"]
        .iter()
        .filter_map(|name| std::env::var_os(name))
        .map(|folder| PathBuf::from(folder).join("Microsoft\\Edge\\Application\\msedge.exe"))
        .find(|path| path.exists())
}

/// Closes every process in it when dropped, also when this app is closed during a fight.
struct Job(HANDLE);

impl Job {
    fn holding(child: &Child) -> Result<Self, String> {
        // SAFETY: plain Win32 calls. The handles are valid and the struct has the size given.
        unsafe {
            let job = Job(CreateJobObjectW(std::ptr::null(), std::ptr::null()));
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size = std::mem::size_of_val(&limits) as u32;
            let limits = std::ptr::from_ref(&limits).cast();
            if job.0.is_null()
                || SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, limits, size) == 0
                || AssignProcessToJobObject(job.0, child.as_raw_handle()) == 0
            {
                return Err("后台浏览器没准备好".into());
            }
            Ok(job)
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: this is the only owner of the handle.
            unsafe { CloseHandle(self.0) };
        }
    }
}

/// Ends a browser that still uses this folder. Edge would hand the new page over to it, but this app cannot drive it: after an
/// update Windows restarts the computer and opens again what was open, also a hidden page of this app.
fn end_leftover(profile: &Path) {
    let wide = |text: &OsStr| text.encode_wide().chain([0]).collect::<Vec<u16>>();
    let (kind, folder) = (wide("Chrome_MessageWindow".as_ref()), wide(profile.as_os_str()));
    // SAFETY: plain Win32 calls. The texts end with a zero, and the handle is only used while it is open.
    unsafe {
        // Edge itself looks in the same way for a browser that is open already.
        let window = FindWindowExW(HWND_MESSAGE, std::ptr::null_mut(), kind.as_ptr(), folder.as_ptr());
        let mut id = 0;
        if window.is_null() || GetWindowThreadProcessId(window, &mut id) == 0 {
            return;
        }
        let process = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, id);
        if !process.is_null() {
            TerminateProcess(process, 0);
            WaitForSingleObject(process, 5000);
            CloseHandle(process);
        }
    }
}

pub struct Browser {
    socket: WebSocket<TcpStream>,
    calls: u64,
    child: Child,
    _job: Job,
}

/// Spares memory and work for a page that stays open for long and shows no picture.
const SPARING: [&str; 8] = [
    "--disable-gpu",
    "--in-process-gpu",
    "--renderer-process-limit=1",
    "--disable-background-networking",
    "--disable-component-update",
    "--disable-component-extensions-with-background-pages",
    "--disable-breakpad",
    "--no-pings",
];

/// Opens the page and lets `play` use it.
pub fn with_page<T>(url: &str, profile: &Path, play: impl FnOnce(&mut Browser) -> Result<T, String>) -> Result<T, String> {
    open_page(url, profile, &[], play)
}

/// The same for a page that nobody ever takes a picture of.
pub fn with_blind_page<T>(url: &str, profile: &Path, play: impl FnOnce(&mut Browser) -> Result<T, String>) -> Result<T, String> {
    open_page(url, profile, &SPARING, play)
}

fn open_page<T>(url: &str, profile: &Path, options: &[&str], play: impl FnOnce(&mut Browser) -> Result<T, String>) -> Result<T, String> {
    let mut browser = Browser::open(profile, options)?;
    let outcome = browser.visit(url).and_then(|_| play(&mut browser));
    browser.close();
    outcome
}

impl Browser {
    fn open(profile: &Path, options: &[&str]) -> Result<Self, String> {
        let edge = edge_path().ok_or("没找到 Edge 浏览器")?;
        std::fs::create_dir_all(profile).map_err(|e| format!("浏览器文件夹：{e}"))?;
        end_leftover(profile);
        // Edge writes its port here. An old file would point to a browser that is gone.
        let port_file = profile.join("DevToolsActivePort");
        let _ = std::fs::remove_file(&port_file);

        // The farm link is private, so it is not put on the command line.
        let mut child = Command::new(edge)
            .arg(format!("--user-data-dir={}", profile.display()))
            .args(["--headless=new", "--remote-debugging-port=0", "--no-first-run", "--no-default-browser-check"])
            .args(["--disable-extensions", "--disable-sync", "--mute-audio", "--window-size=1100,800"])
            .args(options)
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Edge 没能启动：{e}"))?;
        let job = Job::holding(&child).inspect_err(|_| {
            let _ = child.kill();
        })?;

        let started = Instant::now();
        let socket = loop {
            if let Some(socket) = connect(&port_file) {
                break socket;
            }
            if started.elapsed() > Duration::from_secs(20) {
                return Err("Edge 启动太慢".into());
            }
            std::thread::sleep(Duration::from_millis(150));
        };
        Ok(Self { socket, calls: 0, child, _job: job })
    }

    /// Sends one command and waits for its reply, which holds either `result` or `error`.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.calls += 1;
        let request = json!({"id": self.calls, "method": method, "params": params});
        let lost = |_| "和后台浏览器断开了".to_owned();
        self.socket.send(Message::text(request.to_string())).map_err(lost)?;
        loop {
            let Message::Text(text) = self.socket.read().map_err(lost)? else { continue };
            let reply: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            if reply["id"] == self.calls {
                return Ok(reply);
            }
        }
    }

    pub fn evaluate(&mut self, script: &str) -> Result<Value, String> {
        let mut reply = self.call("Runtime.evaluate", json!({"expression": script, "returnByValue": true}))?;
        Ok(reply["result"]["result"]["value"].take())
    }

    fn visit(&mut self, url: &str) -> Result<(), String> {
        // The page lets go of the line when it loses focus.
        self.call("Emulation.setFocusEmulationEnabled", json!({"enabled": true}))?;
        match self.call("Page.navigate", json!({"url": url}))?["result"]["errorText"].as_str() {
            Some(problem) => Err(format!("农场网页打不开（{problem}）")),
            None => Ok(()),
        }
    }

    /// Shows the whole height of the farm.
    pub fn show_all(&mut self) -> Result<(), String> {
        let size = json!({"width": VIEW.0, "height": VIEW.1, "deviceScaleFactor": 1, "mobile": false});
        self.call("Emulation.setDeviceMetricsOverride", size).map(drop)
    }

    pub fn hold_e(&mut self, down: bool) -> Result<(), String> {
        let kind = if down { "rawKeyDown" } else { "keyUp" };
        let key = json!({"type": kind, "key": "e", "code": "KeyE", "windowsVirtualKeyCode": 69});
        self.call("Input.dispatchKeyEvent", key).map(drop)
    }

    pub fn escape(&mut self) -> Result<(), String> {
        for kind in ["rawKeyDown", "keyUp"] {
            let key = json!({"type": kind, "key": "Escape", "code": "Escape", "windowsVirtualKeyCode": 27});
            self.call("Input.dispatchKeyEvent", key)?;
        }
        Ok(())
    }

    fn mouse(&mut self, kind: &str, (x, y): (f64, f64), pressed: bool) -> Result<(), String> {
        let button = if kind == "mouseMoved" && !pressed { "none" } else { "left" };
        let event = json!({"type": kind, "x": x, "y": y, "button": button, "buttons": i32::from(pressed), "clickCount": 1});
        self.call("Input.dispatchMouseEvent", event).map(drop)
    }

    pub fn click(&mut self, at: (f64, f64)) -> Result<(), String> {
        self.drag(at, at)
    }

    pub fn drag(&mut self, from: (f64, f64), to: (f64, f64)) -> Result<(), String> {
        self.mouse("mouseMoved", from, false)?;
        self.mouse("mousePressed", from, true)?;
        std::thread::sleep(Duration::from_millis(40));
        if from != to {
            let middle = ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
            for step in [middle, to] {
                self.mouse("mouseMoved", step, true)?;
                std::thread::sleep(Duration::from_millis(40));
            }
        }
        self.mouse("mouseReleased", to, false)
    }

    /// Closes Edge normally, so it saves the page's data. The job ends it if that fails.
    fn close(mut self) {
        let _ = self.call("Browser.close", json!({}));
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(6) && matches!(self.child.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Connects to the browser's blank tab, or returns `None` while Edge is still starting.
fn connect(port_file: &Path) -> Option<WebSocket<TcpStream>> {
    let port: u16 = std::fs::read_to_string(port_file).ok()?.lines().next()?.parse().ok()?;
    let tabs: Value = ureq::get(&format!("http://127.0.0.1:{port}/json/list"))
        .timeout(Duration::from_secs(3))
        .call()
        .ok()?
        .into_json()
        .ok()?;
    let tab = tabs.as_array()?.iter().find(|tab| tab["type"] == "page")?;
    let stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(15))).ok()?;
    stream.set_nodelay(true).ok()?;
    Some(tungstenite::client::client(tab["webSocketDebuggerUrl"].as_str()?, stream).ok()?.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// After an update Windows restarts the computer and opens again what was open, also a hidden page of this app. Nobody
    /// drives that one any more, but Edge hands every new page of the same folder over to it.
    #[test]
    fn takes_the_place_of_a_page_that_windows_opened_again() {
        let profile = std::env::temp_dir().join(format!("farm-helper-test-left-{}", std::process::id()));
        std::fs::create_dir_all(&profile).unwrap();
        let left = Command::new(edge_path().unwrap())
            .arg(format!("--user-data-dir={}", profile.display()))
            .args(["--headless=new", "--remote-debugging-port=0", "--no-first-run", "--restart", "about:blank"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let _ends_with_the_test = Job::holding(&left).unwrap();
        let started = Instant::now();
        while connect(&profile.join("DevToolsActivePort")).is_none() {
            assert!(started.elapsed() < Duration::from_secs(20), "the page of the test did not open");
            std::thread::sleep(Duration::from_millis(100));
        }

        let answer = with_page("about:blank", &profile, |page| page.evaluate("6 * 7"));

        let _ = std::fs::remove_dir_all(&profile);
        assert_eq!(answer, Ok(json!(42)));
    }
}
