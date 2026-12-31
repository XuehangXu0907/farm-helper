#![windows_subsystem = "windows"]

mod autos;
mod autostart;
mod bot;
mod browser;
mod bugs;
mod changes;
mod club;
mod costs;
mod dive;
mod eta;
mod folk;
mod friends;
mod handover;
mod home;
mod income;
mod land;
mod lang;
mod market;
mod menu;
mod mine;
mod news;
mod plan;
mod sail;
mod start;
mod thefts;
mod theme;
mod tray;
mod treasure;
mod ui;
mod update;
mod walk;
mod wild;
mod window;
mod worth;
mod zaun;

use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

const PORT: u16 = 47615; // Of this computer only. The copy that has it looks after the farms

fn main() -> eframe::Result {
    if std::env::args().any(|arg| arg == "--version") {
        println!("{}", update::VERSION);
        return Ok(());
    }
    let start = start::Start::read(std::env::args());
    // Nothing that may fail comes before this, because the way back from a version that does not run here begins with it.
    if !handover::begins(PORT, &start) {
        return Ok(());
    }

    home::find(start.took_over);
    lang::start();
    let updates = update::Updates::start(&start);
    let autostart = autostart::Autostart::here();
    autostart.follow();
    let news = news::News::start();
    let farms = bot::saved_farms().into_iter().map(|slot| bot::start(slot, bot::load_config(slot), start.hello(), news.clone())).collect();
    let size = window::Size::load();
    let options = eframe::NativeOptions {
        viewport: size
            .apply(egui::ViewportBuilder::default())
            .with_min_inner_size([820.0, 600.0])
            .with_icon(theme::icon()),
        ..Default::default()
    };
    let result = eframe::run_native(
        &lang::say(lang::APP),
        options,
        Box::new(move |cc| {
            theme::apply(&cc.egui_ctx);
            let tray = match cc.window_handle().map(|handle| handle.as_raw()) {
                Ok(RawWindowHandle::Win32(window)) => {
                    let window = window.hwnd.get();
                    size.open(&cc.egui_ctx, window, &start);
                    tray::start(window, PORT)
                }
                _ => None,
            };
            Ok(Box::new(ui::App::new(farms, window::Memory::new(size), updates, autostart, tray, start.tray)))
        }),
    );
    handover::see_off();
    result
}

/// What Windows and a virus scanner see of the program file itself.
#[cfg(test)]
mod tests {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    use windows_sys::Win32::System::LibraryLoader::{FindResourceW, GetModuleHandleW, LoadResource, LockResource, SizeofResource};

    fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
        text.as_ref().encode_wide().chain([0]).collect()
    }

    /// One of the lines that Windows shows in the properties of the file, on the page with the details.
    fn detail(name: &str) -> String {
        let (file, path) = (wide(std::env::current_exe().unwrap()), wide(format!(r"\StringFileInfo\040904b0\{name}")));
        unsafe {
            let mut details = vec![0u8; GetFileVersionInfoSizeW(file.as_ptr(), null_mut()) as usize];
            let (mut text, mut length) = (null_mut(), 0);
            let found = GetFileVersionInfoW(file.as_ptr(), 0, details.len() as u32, details.as_mut_ptr().cast()) != 0
                && VerQueryValueW(details.as_ptr().cast(), path.as_ptr(), &mut text, &mut length) != 0;
            assert!(found, "the program file does not tell its {name}");
            String::from_utf16_lossy(std::slice::from_raw_parts(text.cast::<u16>(), length as usize)).trim_end_matches('\0').into()
        }
    }

    #[test]
    fn the_program_file_says_what_it_is() {
        assert_eq!(detail("ProductName"), "Farm Helper");
        assert_eq!(detail("FileDescription"), "Farm Helper", "this is the name in the task manager and in warnings of Windows");
        assert_eq!(detail("CompanyName"), "XuehangXu0907");
        assert_eq!((detail("FileVersion"), detail("ProductVersion")), (crate::update::VERSION.into(), crate::update::VERSION.into()));
        assert_eq!(detail("OriginalFilename"), "FarmHelper.exe");
    }

    #[test]
    fn the_program_file_asks_for_no_special_rights() {
        const MANIFEST: usize = 24;
        let manifest = unsafe {
            let place = FindResourceW(null_mut(), 1 as _, MANIFEST as _);
            assert!(!place.is_null(), "the program file has no manifest");
            let start = LockResource(LoadResource(null_mut(), place));
            String::from_utf8_lossy(std::slice::from_raw_parts(start.cast::<u8>(), SizeofResource(null_mut(), place) as usize))
        };
        assert!(manifest.contains(r#"level="asInvoker""#) && manifest.contains(r#"uiAccess="false""#), "{manifest}");
    }

    #[test]
    fn nothing_else_has_to_be_installed() {
        for runtime in ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll", "libgcc_s_seh-1.dll", "libwinpthread-1.dll"] {
            assert!(unsafe { GetModuleHandleW(wide(runtime).as_ptr()) }.is_null(), "it needs {runtime}");
        }
        assert!(!unsafe { GetModuleHandleW(null()) }.is_null());
    }
}
