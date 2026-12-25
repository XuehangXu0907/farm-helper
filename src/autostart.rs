//! Lets Windows start the app when the player signs in.
//!
//! Windows has a list of such programs, which the player can also change in its settings. So the app asks Windows each time
//! instead of remembering what was chosen.

use crate::start::TRAY;
use std::ffi::OsString;
use std::fs::DirEntry;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use windows_registry::CURRENT_USER;
use windows_sys::Win32::Globalization::{MultiByteToWideChar, CP_ACP};

const NAME: &str = "FarmHelper"; // Of the app in the list
/// What Windows calls the list and the folder with shortcuts, where it notes what the player switched off in its settings.
const LIST: &str = "Run";
const FOLDER: &str = "StartupFolder";

pub struct Autostart {
    /// Where Windows keeps its lists. Tests have a place of their own.
    windows: String,
    /// Windows also opens the shortcuts in this folder.
    shortcuts: PathBuf,
    /// This program.
    exe: PathBuf,
}

impl Autostart {
    /// For this program on this computer.
    pub fn here() -> Self {
        let roaming = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default());
        Self {
            windows: r"Software\Microsoft\Windows\CurrentVersion".into(),
            shortcuts: roaming.join(r"Microsoft\Windows\Start Menu\Programs\Startup"),
            exe: std::env::current_exe().unwrap_or_default(),
        }
    }

    /// Whether Windows starts this program.
    pub fn is_on(&self) -> bool {
        let is_listed = self.listed().is_some_and(|program| program.as_os_str().eq_ignore_ascii_case(&self.exe));
        is_listed && self.is_allowed(LIST, NAME) || self.own_shortcuts().iter().any(|name| self.is_allowed(FOLDER, name))
    }

    pub fn set(&self, on: bool) -> Result<(), String> {
        if on { self.turn_on() } else { self.turn_off() }.map_err(|error| error.to_string())
    }

    fn turn_on(&self) -> std::io::Result<()> {
        self.enter()?;
        // The mark would still keep Windows from starting it.
        remove(&self.marks(LIST), NAME)
    }

    fn turn_off(&self) -> std::io::Result<()> {
        remove(&self.list(), NAME)?;
        self.own_shortcuts().iter().try_for_each(|name| std::fs::remove_file(self.shortcuts.join(name)))
    }

    /// Goes along with a program that was moved after the switch was turned on.
    pub fn follow(&self) {
        if self.listed().is_some_and(|program| !program.exists()) {
            let _ = self.enter();
        }
    }

    fn list(&self) -> String {
        format!(r"{}\{LIST}", self.windows)
    }

    /// Where Windows marks what the player switched off in its settings.
    fn marks(&self, of: &str) -> String {
        format!(r"{}\Explorer\StartupApproved\{of}", self.windows)
    }

    fn enter(&self) -> std::io::Result<()> {
        let command = format!("\"{}\" {TRAY}", self.exe.display());
        Ok(CURRENT_USER.create(self.list())?.set_string(NAME, command)?)
    }

    /// The program that is in the list under the name of this app.
    fn listed(&self) -> Option<PathBuf> {
        let command = CURRENT_USER.open(self.list()).and_then(|list| list.get_string(NAME)).ok()?;
        command.split('"').nth(1).map(PathBuf::from)
    }

    fn is_allowed(&self, of: &str, name: &str) -> bool {
        let mark = CURRENT_USER.open(self.marks(of)).and_then(|marks| marks.get_value(name));
        !mark.is_ok_and(|mark| mark.first().is_some_and(|kind| kind % 2 == 1))
    }

    /// The names of the shortcuts to this program. The manual told the players to make one before there was a switch.
    fn own_shortcuts(&self) -> Vec<String> {
        let files = std::fs::read_dir(&self.shortcuts).into_iter().flatten().flatten();
        let links = files.filter(|file| Path::new(&file.file_name()).extension().is_some_and(|ending| ending.eq_ignore_ascii_case("lnk")));
        let target = |file: &DirEntry| target(&std::fs::read(file.path()).ok()?);
        let own = links.filter(|file| target(file).is_some_and(|program| program.eq_ignore_ascii_case(&self.exe)));
        own.filter_map(|file| file.file_name().into_string().ok()).collect()
    }
}

/// The program that a shortcut starts, from the part of its file that the description by Microsoft (MS-SHLLINK) calls LinkInfo.
fn target(link: &[u8]) -> Option<OsString> {
    let number = |at: usize| Some(u32::from_le_bytes(link.get(at..at + 4)?.try_into().ok()?) as usize);
    let ids = if number(20)? % 2 == 1 { 2 + number(76)? % 0x10000 } else { 0 };
    let info = 76 + ids;
    let from = |place: usize| link.get(info + number(info + place)?..);
    // The path is divided where a shared folder ends, like C:\Users.
    let path = if number(info + 4)? < 36 {
        let part = |place: usize| from(place)?.split(|byte| *byte == 0).next();
        from_code_page(&[part(16)?, part(24)?].concat())
    } else {
        // It has characters that the code page of the computer lacks.
        let units = |place: usize| Some(from(place)?.chunks_exact(2).map(|unit| u16::from_le_bytes([unit[0], unit[1]])));
        units(28)?.take_while(|unit| *unit != 0).chain(units(32)?.take_while(|unit| *unit != 0)).collect()
    };
    Some(OsString::from_wide(&path))
}

/// Removes an entry, if there is one.
fn remove(key: &str, name: &str) -> std::io::Result<()> {
    if CURRENT_USER.open(key).and_then(|key| key.get_type(name)).is_ok() {
        CURRENT_USER.create(key)?.remove_value(name)?;
    }
    Ok(())
}

/// Reads a text of a program without Unicode.
fn from_code_page(text: &[u8]) -> Vec<u16> {
    let mut units = vec![0; text.len()];
    // SAFETY: a plain Win32 call that is told how much it may read and write.
    let size = unsafe { MultiByteToWideChar(CP_ACP, 0, text.as_ptr(), text.len() as i32, units.as_mut_ptr(), units.len() as i32) };
    units.truncate(size as usize);
    units
}

#[cfg(test)]
impl Autostart {
    /// Where nothing is found and nothing can be written, because no name in the registry can be that long.
    pub fn nowhere() -> Self {
        Self { windows: "x".repeat(300), shortcuts: "nowhere".into(), exe: "nothing.exe".into() }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use windows_sys::core::GUID;
    use windows_sys::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};

    /// A computer for one test. Its lists and its folders are not those of the real one.
    pub struct Computer {
        key: String,
        folder: PathBuf,
    }

    impl Computer {
        pub fn new(test: &str) -> Self {
            let name = format!("FarmHelperTest-{test}-{}", std::process::id());
            // Shortcuts have the long form of a path, but the folder for temporary files can be given in the short one.
            let temp = std::fs::canonicalize(std::env::temp_dir()).unwrap();
            let folder = PathBuf::from(temp.to_str().unwrap().trim_start_matches(r"\\?\")).join(&name);
            std::fs::create_dir_all(folder.join("Startup")).unwrap();
            Self { key: format!(r"Software\{name}"), folder }
        }

        /// A copy of the app on this computer.
        pub fn program(&self, name: &str) -> Autostart {
            let exe = self.folder.join(name);
            std::fs::write(&exe, "program").unwrap();
            Autostart { windows: self.key.clone(), shortcuts: self.folder.join("Startup"), exe }
        }

        /// The names and commands of all programs in the list.
        fn started(&self) -> Vec<(String, String)> {
            let list = CURRENT_USER.open(format!(r"{}\Run", self.key)).unwrap();
            let programs = list.values().unwrap().map(|(name, command)| (name, command.try_into().unwrap()));
            programs.collect()
        }

        /// Does what the settings of Windows and its Task Manager do.
        fn allow(&self, list: &str, name: &str, allowed: bool) {
            let mut mark = [0; 12];
            mark[0] = if allowed { 2 } else { 3 };
            let marks = CURRENT_USER.create(format!(r"{}\Explorer\StartupApproved\{list}", self.key)).unwrap();
            marks.set_value(name, &mark.into()).unwrap();
        }

        /// Lets Windows make a shortcut to a program.
        fn shortcut(&self, name: &str, program: &str) {
            type SetText = unsafe extern "system" fn(*mut c_void, *const u16) -> i32;
            type Query = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32;
            type Save = unsafe extern "system" fn(*mut c_void, *const u16, i32) -> i32;
            /// A function of an object, by its place in the declaration of the interface.
            unsafe fn function<F: Copy>(object: *mut c_void, place: usize) -> F {
                *(*object.cast::<*const F>()).add(place)
            }
            let id = |number: u128| GUID::from_u128(number << 96 | 0xc000_0000_0000_0046);
            let wide = |text: &Path| text.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
            let (target, file) = (wide(&self.folder.join(program)), wide(&self.folder.join("Startup").join(name)));
            let (mut link, mut saved) = (null_mut(), null_mut());
            // SAFETY: calls ShellLink through IShellLinkW and IPersistFile as they are declared in ShObjIdl_core.h and ObjIdl.h.
            unsafe {
                CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
                assert_eq!(CoCreateInstance(&id(0x21401), null_mut(), CLSCTX_INPROC_SERVER, &id(0x214f9), &mut link), 0);
                assert_eq!(function::<SetText>(link, 20)(link, target.as_ptr()), 0);
                assert_eq!(function::<SetText>(link, 11)(link, wide("--tray".as_ref()).as_ptr()), 0);
                assert_eq!(function::<Query>(link, 0)(link, &id(0x10b), &mut saved), 0);
                assert_eq!(function::<Save>(saved, 6)(saved, file.as_ptr(), 1), 0);
            }
        }

        fn shortcuts(&self) -> Vec<String> {
            let files = std::fs::read_dir(self.folder.join("Startup")).unwrap();
            files.map(|file| file.unwrap().file_name().into_string().unwrap()).collect()
        }
    }

    impl Drop for Computer {
        fn drop(&mut self) {
            let _ = CURRENT_USER.remove_tree(&self.key);
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    #[test]
    fn windows_starts_the_program_in_the_tray_while_the_switch_is_on() {
        let computer = Computer::new("switch");
        let switch = computer.program("Farm Helper.exe");
        assert!(!switch.is_on());
        switch.set(true).unwrap();
        assert!(switch.is_on());
        let command = format!("\"{}\" --tray", computer.folder.join("Farm Helper.exe").display());
        assert_eq!(computer.started(), [("FarmHelper".to_owned(), command)]);
        switch.set(false).unwrap();
        assert!(!switch.is_on());
        assert_eq!(computer.started(), []);
        assert_eq!(switch.set(false), Ok(()), "there is nothing left to remove");
    }

    #[test]
    fn what_was_switched_off_in_the_settings_of_windows_is_off() {
        let computer = Computer::new("settings");
        let switch = computer.program("FarmHelper.exe");
        switch.set(true).unwrap();
        computer.allow("Run", "FarmHelper", true);
        assert!(switch.is_on());
        computer.allow("Run", "FarmHelper", false);
        assert!(!switch.is_on(), "Windows does not start it");
        switch.set(true).unwrap();
        assert!(switch.is_on(), "the player wants it again");
    }

    #[test]
    fn the_switch_goes_along_with_a_program_that_was_moved() {
        let computer = Computer::new("moved");
        let (before, after) = (computer.program("FarmHelper.exe"), computer.program("FarmHelper (1).exe"));
        after.follow();
        assert!(!after.is_on(), "nobody turned it on");
        before.set(true).unwrap();
        after.follow();
        assert!(before.is_on() && !after.is_on(), "Windows starts the other copy, which is still there");
        std::fs::remove_file(computer.folder.join("FarmHelper.exe")).unwrap();
        after.follow();
        assert!(after.is_on());
        computer.allow("Run", "FarmHelper", false);
        std::fs::remove_file(computer.folder.join("FarmHelper (1).exe")).unwrap();
        let last = computer.program("FarmHelper (2).exe");
        last.follow();
        assert!(!last.is_on(), "the player switched it off in the settings of Windows");
    }

    #[test]
    fn knows_the_shortcuts_that_players_made_themselves() {
        for name in ["FarmHelper.exe", "农场助手.exe"] {
            let computer = Computer::new("shortcut");
            let (switch, _) = (computer.program(name), computer.program("Other.exe"));
            computer.shortcut("Other.lnk", "Other.exe");
            assert!(!switch.is_on());
            computer.shortcut("Farm - Shortcut.lnk", name);
            assert!(switch.is_on(), "{name}");
            computer.allow("StartupFolder", "Farm - Shortcut.lnk", false);
            assert!(!switch.is_on(), "Windows does not open it");
            computer.allow("StartupFolder", "Farm - Shortcut.lnk", true);
            assert!(switch.is_on());
            switch.set(false).unwrap();
            assert!(!switch.is_on());
            assert_eq!(computer.shortcuts(), ["Other.lnk"], "the other one is not about this program");
        }
    }
}
