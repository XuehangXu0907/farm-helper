//! How one version of the app makes way for the next one, and comes back when that does not run here.
//!
//! The computer can be switched off at any moment, and the player can open the app in the middle of it. So the place of the
//! program is never empty, and nothing counts on a copy that still runs: as long as the version before lies beside the
//! program, nobody knows yet whether this one runs here, and whoever opens it watches over it.

use crate::start::Start;
use crate::tray;
use crate::update::VERSION;
use std::io;
use std::net::TcpListener;
use std::os::windows::io::{HandleOrNull, OwnedHandle};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::ptr::null;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::sleep;
use std::time::{Duration, Instant};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, OpenMutexW, TerminateProcess, SYNCHRONIZATION_SYNCHRONIZE,
};

const HANDOVER: Duration = Duration::from_secs(30); // The longest time that another version may take to end
const CLOSING: Duration = Duration::from_secs(15); // For the window of this version. The new one waits twice as long
const TRIAL: Duration = Duration::from_secs(30); // A new version that runs for this long will not break at the start
const HELD: Duration = Duration::from_secs(5); // A virus scanner that reads a program needs less than that
const SOON: Duration = Duration::from_millis(100);

/// Holding this local port keeps a second copy from acting on the same farms.
static TURN: Mutex<Option<TcpListener>> = Mutex::new(None);
/// The version that takes over from this one.
static NEXT: Mutex<Option<Next>> = Mutex::new(None);

/// A new version that this copy has started and watches over, and how it was started.
pub struct Next {
    child: Child,
    version: String,
    start: Start,
    _watch: Option<OwnedHandle>,
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Waits for the turn of this copy. None when another one keeps it.
fn turn(port: u16, patience: Duration) -> Option<TcpListener> {
    let since = Instant::now();
    loop {
        match TcpListener::bind(("127.0.0.1", port)) {
            Ok(turn) => return Some(turn),
            Err(_) if since.elapsed() < patience => sleep(SOON),
            Err(_) => return None,
        }
    }
}

/// Whether this copy looks after the farms from now on. Otherwise another one does, and this one has to end.
pub fn begins(port: u16, start: &Start) -> bool {
    let turn = if start.took_over { turn(port, HANDOVER) } else { opened(&place(), port, start, TRIAL) };
    let begins = turn.is_some();
    *lock(&TURN) = turn;
    begins
}

/// The turn of a copy that the player or Windows opened.
fn opened(exe: &Path, port: u16, start: &Start, trial: Duration) -> Option<TcpListener> {
    let mine = loop {
        let Some(mine) = turn(port, Duration::ZERO) else {
            tray::open_running(port, start);
            return None;
        };
        if !is_watched(port) {
            break mine;
        }
        // The new version needs it, or the one before if that does not run here.
        drop(mine);
        sleep(SOON);
    };
    if !beside(exe)[1].exists() {
        return Some(mine);
    }
    // Nobody has seen for long enough that this version runs, so it starts once more while this copy watches.
    let start = Start { took_over: true, ..start.clone() };
    let _watch = watch(port);
    let Ok(child) = Command::new(exe).args(start.args()).spawn() else { return Some(mine) };
    drop(mine);
    Next { child, version: VERSION.into(), start, _watch }.see_off(exe, trial);
    None
}

/// Tells other copies that this one watches over a new version. Windows forgets it when this copy ends in any way.
fn watch(port: u16) -> Option<OwnedHandle> {
    // SAFETY: a plain Win32 call. Whoever gets the handle closes it.
    unsafe { HandleOrNull::from_raw_handle(CreateMutexW(null(), 0, mark(port).as_ptr())) }.try_into().ok()
}

fn is_watched(port: u16) -> bool {
    // SAFETY: as above.
    let mark = unsafe { HandleOrNull::from_raw_handle(OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, mark(port).as_ptr())) };
    OwnedHandle::try_from(mark).is_ok()
}

fn mark(port: u16) -> Vec<u16> {
    format!(r"Local\FarmHelper-{port}-handover").encode_utf16().chain([0]).collect()
}

/// Where this program belongs, and where the shortcut leads to. The version before runs from its other name as long as
/// something keeps it out of its place.
pub fn place() -> PathBuf {
    belongs(std::env::current_exe().unwrap_or_default())
}

fn belongs(exe: PathBuf) -> PathBuf {
    let name = exe.with_extension("");
    if name.extension().is_some_and(|ending| ending == "old") { name.with_extension("exe") } else { exe }
}

/// The programs beside this one: the next version, and the one before.
pub fn beside(exe: &Path) -> [PathBuf; 2] {
    ["new.exe", "old.exe"].map(|ending| exe.with_extension(ending))
}

/// Puts the program `by` in the place of another one, which may be running and goes on under the name `kept`.
fn replace(exe: &Path, by: &Path, kept: &Path) -> io::Result<()> {
    let _ = std::fs::remove_file(kept);
    if exe.exists() {
        // Windows lets nobody replace a running program, unless it has a second name. Some drives know only one for each file.
        std::fs::hard_link(exe, kept).or_else(|error| if kept.exists() { Err(error) } else { std::fs::rename(exe, kept) })?;
    }
    std::fs::rename(by, exe).inspect_err(|_| {
        let _ = if exe.exists() { std::fs::remove_file(kept) } else { std::fs::rename(kept, exe) };
    })
}

/// Puts the new program in the place of the running one.
fn swap(exe: &Path) -> io::Result<()> {
    let [fresh, old] = beside(exe);
    replace(exe, &fresh, &old)
}

/// Puts the program back that ran before, unless another copy has done that already.
fn swap_back(exe: &Path, patience: Duration) -> io::Result<()> {
    let [fresh, old] = beside(exe);
    let since = Instant::now();
    while let Err(error) = replace(exe, &old, &fresh) {
        if !old.exists() {
            break;
        }
        if since.elapsed() >= patience {
            return Err(error);
        }
        sleep(SOON);
    }
    // As long as it runs somewhere, it stays until the next version comes.
    let _ = std::fs::remove_file(&fresh);
    Ok(())
}

/// Puts this version back into its place, however long another program holds one of the files.
pub fn come_back(exe: &Path) {
    while beside(exe)[1].exists() && swap_back(exe, Duration::ZERO).is_err() {
        sleep(HELD);
    }
}

/// Swaps the programs and starts the new one.
pub fn hand_over(exe: &Path, port: u16, version: String, start: Start) -> io::Result<Next> {
    let _watch = watch(port);
    swap(exe)?;
    let child = Command::new(exe).args(start.args()).spawn().inspect_err(|_| {
        let _ = swap_back(exe, Duration::ZERO);
    })?;
    Ok(Next { child, version, start, _watch })
}

/// Whether a program still runs after this time, or has ended the way it should.
fn runs(child: &mut Child, trial: Duration) -> bool {
    let since = Instant::now();
    while since.elapsed() < trial {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => sleep(SOON),
            Err(_) => return true,
        }
    }
    true
}

impl Next {
    /// This version ends now, even when its window hangs, because the new one waits for its turn.
    pub fn takes_over(self) {
        *lock(&NEXT) = Some(self);
        std::thread::spawn(|| {
            sleep(CLOSING);
            see_off();
            // SAFETY: ends this program at once, whatever its window waits for.
            unsafe { TerminateProcess(GetCurrentProcess(), 0) };
        });
    }

    /// Stays until it is certain that the new version runs. If it does not, the one before comes back.
    fn see_off(mut self, exe: &Path, trial: Duration) {
        if runs(&mut self.child, trial) {
            return;
        }
        let [_, old] = beside(exe);
        let program = if swap_back(exe, HELD).is_ok() { exe } else { &old };
        let start = Start { failed: Some(self.version), ..self.start };
        let _ = Command::new(program).args(start.args()).spawn();
    }
}

/// Lets the next version start its work, once the window of this one is closed or hangs. Whoever comes here second waits for
/// the first one, because this program must not end before that.
pub fn see_off() {
    drop(lock(&TURN).take());
    let mut waiting = lock(&NEXT);
    if let Some(next) = waiting.take() {
        next.see_off(&place(), TRIAL);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs::File;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::sync::{Arc, Once};
    use std::thread::{sleep, spawn};
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ACCESS_DENIED};
    use windows_sys::Win32::System::Console::AttachConsole;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    const MOMENT: Duration = Duration::from_millis(300);
    const LONG: Duration = Duration::from_secs(20);

    /// What the tests start would each open a window on the screen when the tests themselves have no console. So they join a
    /// hidden one, and everything that they start uses it, too.
    fn hide_consoles() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            let mut host = Command::new("ping");
            host.args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null()).creation_flags(CREATE_NO_WINDOW);
            let (mut host, since) = (host.spawn().unwrap(), Instant::now());
            // SAFETY: plain Win32 calls. Joining is denied when the tests have a console, and fails while the hidden one starts.
            while unsafe { AttachConsole(host.id()) == 0 && GetLastError() != ERROR_ACCESS_DENIED } && since.elapsed() < LONG {
                sleep(SOON);
            }
            host.kill().unwrap();
        });
    }

    /// An empty folder of its own for each test, with the program that runs now.
    pub fn installed(test: &str) -> PathBuf {
        hide_consoles();
        let folder = std::env::temp_dir().join(format!("farm-helper-update-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let exe = folder.join("农场助手.exe");
        std::fs::write(&exe, "the version before").unwrap();
        exe
    }

    /// Nobody uses it, and Windows gives it to nobody else for a while.
    pub fn free_port() -> u16 {
        TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    fn text(file: &Path) -> Option<String> {
        std::fs::read_to_string(file).ok()
    }

    fn clear(exe: &Path) {
        std::fs::remove_dir_all(exe.parent().unwrap()).unwrap();
    }

    #[test]
    fn the_new_program_takes_the_place_of_the_running_one() {
        let exe = installed("swap");
        let [fresh, old] = beside(&exe);
        assert!(swap(&exe).is_err(), "nothing was downloaded");
        assert_eq!([text(&exe), text(&fresh), text(&old)], [Some("the version before".into()), None, None], "it stays usable");
        std::fs::write(&fresh, "the new version").unwrap();
        std::fs::write(&old, "left behind by an update long ago").unwrap();
        swap(&exe).unwrap();
        assert_eq!([text(&exe), text(&fresh), text(&old)], [Some("the new version".into()), None, Some("the version before".into())]);
        swap_back(&exe, LONG).unwrap();
        assert_eq!([text(&exe), text(&fresh), text(&old)], [Some("the version before".into()), None, None]);
        clear(&exe);
    }

    #[test]
    fn a_power_cut_never_finds_the_place_of_the_program_empty() {
        let exe = installed("empty");
        let [fresh, _] = beside(&exe);
        let over = Arc::new(AtomicBool::new(false));
        let watcher = spawn({
            let (exe, over) = (exe.clone(), over.clone());
            move || std::iter::repeat_with(|| exe.try_exists()).take_while(|_| !over.load(SeqCst)).filter(|there| matches!(there, Ok(false))).count()
        });
        for _ in 0..200 {
            std::fs::write(&fresh, "the new version").unwrap();
            swap(&exe).unwrap();
            swap_back(&exe, LONG).unwrap();
        }
        over.store(true, SeqCst);
        assert_eq!(watcher.join().unwrap(), 0, "the shortcut would lead nowhere after that");
        clear(&exe);
    }

    #[test]
    fn programs_are_swapped_while_both_of_them_run() {
        // One more byte at its end tells the versions of this program apart, and Windows does not mind it.
        let ping = std::fs::read(Path::new(&std::env::var_os("SystemRoot").unwrap()).join(r"System32\PING.EXE")).unwrap();
        let version = |file: &Path| std::fs::read(file).ok().and_then(|bytes| bytes.last().copied());
        let start = |exe: &Path| Command::new(exe).args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
        let exe = installed("running");
        let [fresh, old] = beside(&exe);
        std::fs::write(&exe, [&ping[..], &[1]].concat()).unwrap();
        std::fs::write(&fresh, [&ping[..], &[2]].concat()).unwrap();
        let mut before = start(&exe);
        swap(&exe).unwrap();
        assert_eq!([version(&exe), version(&fresh), version(&old)], [Some(2), None, Some(1)]);
        // Whoever watches over a new version may run from the same file.
        let mut next = start(&exe);
        swap_back(&exe, LONG).unwrap();
        assert_eq!([version(&exe), version(&old)], [Some(1), None]);
        for program in [&mut before, &mut next] {
            assert!(program.try_wait().unwrap().is_none(), "it goes on under another name");
            program.kill().unwrap();
            program.wait().unwrap();
        }
        clear(&exe);
    }

    #[test]
    fn a_virus_scanner_that_reads_a_program_does_not_stop_the_way_back() {
        let hold = |file: &Path| File::options().read(true).share_mode(1).open(file).unwrap(); // Others may only read it, too
        let exe = installed("held");
        let [fresh, old] = beside(&exe);
        std::fs::write(&fresh, "the new version").unwrap();
        let held = hold(&fresh);
        assert!(swap(&exe).is_err());
        assert_eq!([text(&exe), text(&old)], [Some("the version before".into()), None], "it stays usable");
        drop(held);
        swap(&exe).unwrap();
        let held = hold(&old);
        spawn(move || {
            sleep(MOMENT);
            drop(held);
        });
        swap_back(&exe, LONG).unwrap();
        assert_eq!([text(&exe), text(&fresh), text(&old)], [Some("the version before".into()), None, None]);
        clear(&exe);
    }

    #[test]
    fn a_way_back_that_another_copy_has_already_gone_changes_nothing() {
        let exe = installed("gone-before");
        let [fresh, old] = beside(&exe);
        swap_back(&exe, LONG).unwrap();
        assert_eq!([text(&exe), text(&fresh), text(&old)], [Some("the version before".into()), None, None]);
        clear(&exe);
    }

    #[test]
    fn a_version_that_runs_from_its_other_name_knows_its_place() {
        let exe = Path::new(r"D:\games\农场助手.exe");
        assert_eq!([exe.to_owned(), beside(exe)[1].clone()].map(belongs), [exe, exe]);
        for name in [r"D:\games.old\FarmHelper.exe", r"D:\FarmHelper (1).exe", "old.exe"] {
            assert_eq!(belongs(name.into()), Path::new(name), "the player chose this name");
        }
    }

    #[test]
    fn notices_when_a_new_version_does_not_run() {
        hide_consoles();
        let start = |command: &str| Command::new("cmd").args(["/c", command]).stdout(Stdio::null()).spawn().unwrap();
        assert!(!runs(&mut start("exit 101"), LONG), "it broke at the start");
        assert!(runs(&mut start("exit 0"), LONG), "the player closed it at once");
        let mut busy = start("ping -n 30 127.0.0.1");
        assert!(runs(&mut busy, MOMENT));
        busy.kill().unwrap();
    }

    /// A program that writes down how it was started, and then does something else. A batch file is the smallest one that can.
    fn program(name: &str, then: &str) -> String {
        format!("@echo {name} %*>>\"%~dp0started.txt\"\r\n@{then}\r\n")
    }

    /// The same as `installed`, with a program that Windows can start.
    fn runnable(test: &str, now: &str) -> PathBuf {
        let exe = installed(test).with_file_name("app.cmd");
        std::fs::write(&exe, now).unwrap();
        exe
    }

    /// What was started so far, once there is this much of it.
    fn started(exe: &Path, count: usize) -> Vec<String> {
        let since = Instant::now();
        loop {
            let started = text(&exe.with_file_name("started.txt")).unwrap_or_default();
            // Batch files get some arguments in quotes.
            let lines: Vec<String> = started.lines().map(|line| line.trim().replace('"', "")).collect();
            if lines.len() >= count || since.elapsed() > LONG {
                return lines;
            }
            sleep(SOON);
        }
    }

    #[test]
    fn a_new_version_that_windows_does_not_start_is_taken_back() {
        let exe = installed("no-program");
        let [fresh, old] = beside(&exe);
        std::fs::write(&fresh, "no program at all").unwrap();
        assert!(hand_over(&exe, free_port(), "99.0.0".into(), Start::default()).is_err());
        assert_eq!([text(&exe), text(&fresh), text(&old)], [Some("the version before".into()), None, None]);
        clear(&exe);
    }

    #[test]
    fn others_know_that_a_new_version_is_watched_until_that_is_over() {
        let (exe, port) = (runnable("watched", &program("old", "exit 0")), free_port());
        std::fs::write(&beside(&exe)[0], program("new", "exit 0")).unwrap();
        assert!(!is_watched(port));
        let next = hand_over(&exe, port, "99.0.0".into(), Start { took_over: true, ..Default::default() }).unwrap();
        assert!(is_watched(port) && !is_watched(free_port()));
        next.see_off(&exe, LONG);
        assert!(!is_watched(port));
        assert_eq!(started(&exe, 1), ["new --took-over"]);
        clear(&exe);
    }

    #[test]
    fn a_copy_that_the_player_opens_leaves_the_turn_to_the_new_version() {
        let (exe, port) = (runnable("between", &program("new", "exit 0")), free_port());
        let watch = watch(port);
        let copy = spawn({
            let exe = exe.clone();
            move || opened(&exe, port, &Start { tray: true, ..Default::default() }, LONG).is_some()
        });
        sleep(MOMENT);
        let turn = turn(port, MOMENT * 10).expect("the copy keeps the port, so the new version would give up");
        assert!(!copy.join().unwrap(), "two versions would act on the same farms");
        assert_eq!(started(&exe, 0), [""; 0]);
        drop((turn, watch));
        clear(&exe);
    }

    #[test]
    fn a_copy_that_the_player_opens_works_once_nobody_else_may_need_its_turn() {
        let (exe, port) = (runnable("after", &program("new", "exit 0")), free_port());
        let watch = watch(port);
        let copy = spawn({
            let exe = exe.clone();
            move || opened(&exe, port, &Start { tray: true, ..Default::default() }, LONG).is_some()
        });
        sleep(MOMENT);
        assert!(!copy.is_finished(), "the new version has not started yet");
        drop(watch);
        assert!(copy.join().unwrap(), "the player closed the new version");
        clear(&exe);
    }

    #[test]
    fn a_version_that_nobody_saw_run_is_watched_by_whoever_opens_it() {
        let start = Start { tray: true, ..Default::default() };
        // The computer was switched off right after the update, and it does not run here.
        let (exe, port) = (runnable("unproven", &program("new", "exit 101")), free_port());
        let [_, old] = beside(&exe);
        std::fs::write(&old, program("old", "exit 0")).unwrap();
        assert!(opened(&exe, port, &start, LONG).is_none());
        assert_eq!(started(&exe, 2), ["new --tray --took-over", &format!("old --tray --took-over --failed={VERSION}")]);
        assert!(text(&exe).unwrap().contains("old") && !old.exists(), "the shortcut leads to the version before again");
        clear(&exe);
        // This one runs, and it can have the port.
        let (exe, port) = (runnable("proven", &program("new", "ping -n 3 127.0.0.1 >nul")), free_port());
        let [_, old] = beside(&exe);
        std::fs::write(&old, program("old", "exit 0")).unwrap();
        let copy = spawn({
            let (exe, start) = (exe.clone(), start.clone());
            move || opened(&exe, port, &start, LONG).is_some()
        });
        assert_eq!(started(&exe, 1), ["new --tray --took-over"]);
        assert!(turn(port, MOMENT * 3).is_some() && is_watched(port));
        assert!(!copy.join().unwrap());
        assert!(text(&exe).unwrap().contains("new") && old.exists());
        clear(&exe);
    }

    #[test]
    fn a_copy_works_when_no_other_one_does() {
        let (exe, port) = (runnable("alone", &program("new", "exit 0")), free_port());
        let start = Start { tray: true, ..Default::default() };
        let mine = opened(&exe, port, &start, LONG);
        assert!(mine.is_some());
        assert!(opened(&exe, port, &start, LONG).is_none(), "a second copy must not act on the same farms");
        assert_eq!(started(&exe, 0), [""; 0]);
        clear(&exe);
    }
}
