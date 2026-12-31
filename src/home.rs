//! The folder with the settings and the logs.
//!
//! They used to lie beside the program. Many players keep it among their downloads, took these files for leftovers and deleted
//! their farms with them. So they have a folder of their own now, and move there from places like that.

use crate::bot;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock, PoisonError};

const NAME: &str = "FarmHelper"; // Of the folder, among those of all other programs
const SETTINGS: [&str; 4] = ["language.json", "window.json", "update.json", "news.json"]; // Besides the files of each farm
/// Lies in the folder while the files beside the program are still the ones that count.
const UNFINISHED: &str = "unfinished";
/// Folders where all kinds of files end up have one of these in their path.
const CROWDED: [&str; 6] = ["download", "desktop", "下载", "桌面", "다운로드", "바탕"];

static HOME: OnceLock<Home> = OnceLock::new();

struct Home {
    folder: PathBuf,
    /// What has to go once the files in the folder count: the mark that they do not, and the same files beside the program.
    left: Mutex<Vec<PathBuf>>,
}

/// Finds the folder, before anything is read from it. After an update the version before may still come back, so its files stay
/// until `settle`.
pub fn find(took_over: bool) {
    let home = HOME.get_or_init(|| Home::find(&beside(), std::env::var_os("LOCALAPPDATA").map(|folder| Path::new(&folder).join(NAME))));
    if !took_over {
        home.settle();
    }
}

/// Clears up beside the program. The version before does not come back any more.
pub fn settle() {
    if let Some(home) = HOME.get() {
        home.settle();
    }
}

fn beside() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    exe.parent().map(Path::to_owned).unwrap_or_default()
}

pub fn folder() -> PathBuf {
    HOME.get().map_or_else(beside, |home| home.folder.clone())
}

/// A file of the app.
pub fn file(name: &str) -> PathBuf {
    folder().join(name)
}

/// Shows the folder to the player.
pub fn show() -> Command {
    let mut command = Command::new("explorer");
    command.arg(folder());
    command
}

pub fn save(name: &str, text: &str) -> Result<(), String> {
    replace(&file(name), text).map_err(|error| format!("{name}: {error}"))
}

/// The file stays as it was until the new one is complete, even when the computer is switched off meanwhile.
pub fn replace(file: &Path, text: &str) -> std::io::Result<()> {
    let fresh = file.with_extension("new");
    let written = File::create(&fresh).and_then(|mut new| new.write_all(text.as_bytes()).and_then(|()| new.sync_all()));
    written.and_then(|()| std::fs::rename(&fresh, file)).or_else(|_| {
        // Another program may keep it from being replaced, but not from being written.
        let _ = std::fs::remove_file(&fresh);
        std::fs::write(file, text)
    })
}

/// The settings of a farm always have its link. Other programs also call their files like that.
fn is_farm(settings: &Path) -> bool {
    std::fs::read_to_string(settings).is_ok_and(|text| text.contains("\"farm_url\""))
}

/// The names of all files of this app in a folder.
fn ours(folder: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for [settings, log] in (0..bot::MAX_FARMS).map(bot::file_names) {
        found.extend(Some(settings).filter(|name| is_farm(&folder.join(name))));
        found.extend(Some(log).filter(|name| folder.join(name).is_file()));
    }
    // Nothing tells whose these are but the farms beside them.
    let others = SETTINGS.iter().filter(|name| !found.is_empty() && folder.join(name).is_file());
    let others: Vec<String> = others.map(|name| name.to_string()).collect();
    [found, others].concat()
}

fn is_crowded(folder: &Path) -> bool {
    let path = folder.to_string_lossy().to_lowercase();
    CROWDED.iter().any(|name| path.contains(name))
}

impl Home {
    fn find(beside: &Path, own: Option<PathBuf>) -> Self {
        let files = ours(beside);
        // Whoever gave the program a folder of its own finds everything there, like before.
        let own = own.filter(|own| own != beside && (files.is_empty() || is_crowded(beside)));
        let own = own.filter(|own| std::fs::create_dir_all(own).is_ok());
        let stay = || Self { folder: beside.into(), left: Mutex::default() };
        let Some(own) = own else { return stay() };
        let unfinished = own.join(UNFINISHED);
        let has_farm = (0..bot::MAX_FARMS).any(|slot| is_farm(&own.join(&bot::file_names(slot)[0])));
        // A farm in there is in use, so what an older program started beside itself must not replace it.
        let files = if has_farm && !unfinished.exists() { Vec::new() } else { files };
        let bring = |name: &String| std::fs::copy(beside.join(name), own.join(name)).is_ok();
        if !files.is_empty() && !(std::fs::write(&unfinished, "").is_ok() && files.iter().all(bring)) {
            return stay();
        }
        let left = std::iter::once(unfinished).chain(files.iter().map(|name| beside.join(name))).collect();
        Self { folder: own, left: Mutex::new(left) }
    }

    fn settle(&self) {
        let left = std::mem::take(&mut *self.left.lock().unwrap_or_else(PoisonError::into_inner));
        let Some((unfinished, files)) = left.split_first() else { return };
        let _ = std::fs::remove_file(unfinished);
        if !unfinished.exists() {
            files.iter().for_each(|file| drop(std::fs::remove_file(file)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Folders of its own for each test: where the program is, and where the settings belong.
    fn computer(test: &str, program: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("farm-helper-home-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let beside = root.join(program);
        std::fs::create_dir_all(&beside).unwrap();
        write(&beside, &[("FarmHelper.exe", "program")]);
        (beside, root.join("Local").join("FarmHelper"))
    }

    fn write(folder: &Path, files: &[(&str, &str)]) {
        for (name, text) in files {
            std::fs::write(folder.join(name), text).unwrap();
        }
    }

    /// Each file with its text, by name.
    fn files(folder: &Path) -> Vec<(String, String)> {
        let entries = std::fs::read_dir(folder).into_iter().flatten().map(|entry| entry.unwrap().path());
        let mut files: Vec<_> = entries
            .map(|path| (path.file_name().unwrap().to_str().unwrap().to_owned(), std::fs::read_to_string(&path).unwrap()))
            .collect();
        files.sort();
        files
    }

    fn names(folder: &Path) -> Vec<String> {
        files(folder).into_iter().map(|(name, _)| name).collect()
    }

    const SETTINGS: &str = r#"{"farm_url": "https://farm/one", "harvest": true}"#;
    const FARM: [(&str, &str); 8] = [
        ("config-2.json", r#"{"farm_url": "https://farm/two"}"#),
        ("config.json", SETTINGS),
        ("farm-helper-2.log", "2 second"),
        ("farm-helper.log", "1 first"),
        ("language.json", "\"Chinese\""),
        ("news.json", "{\"format\":1}"),
        ("update.json", "{\"auto\":false}"),
        ("window.json", "{\"width\":900.0}"),
    ];

    fn farm() -> Vec<(String, String)> {
        FARM.map(|(name, text)| (name.to_owned(), text.to_owned())).to_vec()
    }

    #[test]
    fn nothing_appears_beside_a_new_program() {
        for program in ["Downloads", "Farm"] {
            let (beside, own) = computer("new", program);
            let home = Home::find(&beside, Some(own.clone()));
            assert_eq!((home.folder.as_path(), own.is_dir()), (own.as_path(), true), "{program}");
            home.settle();
            assert_eq!((names(&beside), names(&own)), (vec!["FarmHelper.exe".to_owned()], vec![]), "{program}");
        }
    }

    #[test]
    fn a_farm_among_the_downloads_moves_into_the_folder() {
        for program in ["Downloads", "Desktop", "OneDrive\\桌面", "迅雷下载\\工具", "MY DOWNLOADS"] {
            let (beside, own) = computer("moves", program);
            write(&beside, &FARM);
            write(&beside, &[("photo.jpg", "a photo"), ("config-9.json", "of something else")]);
            let home = Home::find(&beside, Some(own.clone()));
            home.settle();
            assert_eq!((home.folder.as_path(), files(&own)), (own.as_path(), farm()), "{program}");
            assert_eq!(names(&beside), ["FarmHelper.exe", "config-9.json", "photo.jpg"], "{program}");
            // From now on it does not matter where the program is, or whether it was downloaded once more.
            let (elsewhere, _) = computer("elsewhere", "Desktop");
            assert_eq!(Home::find(&elsewhere, Some(own.clone())).folder, own);
            assert_eq!(files(&own), farm());
        }
    }

    #[test]
    fn a_program_in_a_folder_of_its_own_keeps_its_files_beside_it() {
        let (beside, own) = computer("own", "Farm");
        write(&beside, &FARM);
        write(&beside, &[(UNFINISHED, "a story of the player")]);
        let before = files(&beside);
        let home = Home::find(&beside, Some(own.clone()));
        home.settle();
        assert_eq!((home.folder.as_path(), own.exists()), (beside.as_path(), false));
        assert_eq!(files(&beside), before);
    }

    #[test]
    fn the_version_before_can_still_come_back() {
        let (beside, own) = computer("back", "Downloads");
        write(&beside, &FARM);
        let before = names(&beside);
        assert_eq!(Home::find(&beside, Some(own.clone())).folder, own);
        assert_eq!(names(&beside), before, "the version before needs them until it is certain that this one runs");
        // This one did not run, so the player used the version before for some more days.
        let changed = SETTINGS.replace("true", "false");
        write(&beside, &[("config.json", &changed)]);
        let home = Home::find(&beside, Some(own.clone()));
        home.settle();
        assert_eq!(std::fs::read_to_string(own.join("config.json")).unwrap(), changed, "what was used last counts");
        assert_eq!((names(&own), names(&beside)), (FARM.map(|(name, _)| name.to_owned()).to_vec(), vec!["FarmHelper.exe".to_owned()]));
    }

    #[test]
    fn what_an_older_program_left_behind_does_not_replace_the_farm() {
        let (beside, own) = computer("older", "Downloads");
        write(&beside, &FARM);
        Home::find(&beside, Some(own.clone())).settle();
        // Another copy of the program was not up to date and started all over among the downloads.
        write(&beside, &[("config.json", r#"{"farm_url": "https://farm/one"}"#), ("farm-helper.log", "3 started"), ("language.json", "\"English\"")]);
        let left = names(&beside);
        let home = Home::find(&beside, Some(own.clone()));
        home.settle();
        assert_eq!((home.folder.as_path(), files(&own), names(&beside)), (own.as_path(), farm(), left));
    }

    #[test]
    fn files_of_other_programs_stay_where_they_are() {
        let (beside, own) = computer("others", "Downloads");
        write(&beside, &[("config.json", r#"{"theme": "dark"}"#), ("language.json", "\"en\""), ("update.json", "[]"), ("window.json", "{")]);
        let home = Home::find(&beside, Some(own.clone()));
        home.settle();
        assert_eq!((home.folder.as_path(), names(&own)), (own.as_path(), vec![]));
        assert_eq!(names(&beside).len(), 5);
    }

    #[test]
    fn stays_beside_the_program_when_there_is_no_other_place() {
        let (beside, own) = computer("full", "Downloads");
        write(&beside, &FARM);
        std::fs::write(own.parent().unwrap(), "a file is in the way").unwrap();
        for own in [Some(own), None] {
            let home = Home::find(&beside, own);
            home.settle();
            assert_eq!((home.folder.as_path(), names(&beside).len()), (beside.as_path(), FARM.len() + 1));
        }
    }

    #[test]
    fn a_saved_file_is_whole_at_any_moment() {
        // Computers are switched off while the app runs, and that must not cost anybody a farm.
        let (folder, _) = computer("save", "Farm");
        let file = folder.join("config.json");
        let text = |letter: &str| letter.repeat(5_000);
        replace(&file, &text("a")).unwrap();
        let done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|threads| {
            threads.spawn(|| {
                for _ in 0..150 {
                    replace(&file, &text("b")).unwrap();
                    replace(&file, &text("a")).unwrap();
                }
                done.store(true, std::sync::atomic::Ordering::Relaxed);
            });
            while !done.load(std::sync::atomic::Ordering::Relaxed) {
                let read = std::fs::read_to_string(&file).unwrap();
                assert!(read == text("a") || read == text("b"), "{} letters", read.len());
            }
        });
        assert_eq!(names(&folder), ["FarmHelper.exe", "config.json"], "nothing is left over");
    }

    #[test]
    fn shows_the_folder_with_the_files() {
        let command = show();
        assert_eq!((command.get_program(), command.get_args().collect::<Vec<_>>()), ("explorer".as_ref(), vec![folder().as_os_str()]));
        assert_eq!(file("config.json").parent(), Some(folder().as_path()));
    }
}
