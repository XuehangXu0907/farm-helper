#![windows_subsystem = "windows"]

mod autos;
mod autostart;
mod bot;
mod browser;
mod bugs;
mod club;
mod costs;
mod dive;
mod eta;
mod friends;
mod home;
mod income;
mod land;
mod lang;
mod market;
mod menu;
mod mine;
mod plan;
mod start;
mod thefts;
mod theme;
mod tray;
mod treasure;
mod ui;
mod update;
mod window;
mod worth;

use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::net::TcpListener;
use std::time::{Duration, Instant};

const PORT: u16 = 47615;
const HANDOVER: Duration = Duration::from_secs(30); // The longest time that another version may take to end

/// Holding this local port keeps a second copy from acting on the same farms.
fn only_copy(patience: Duration) -> Option<TcpListener> {
    let since = Instant::now();
    loop {
        match TcpListener::bind(("127.0.0.1", PORT)) {
            Ok(only_copy) => return Some(only_copy),
            Err(_) if since.elapsed() < patience => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => return None,
        }
    }
}

fn main() -> eframe::Result {
    if std::env::args().any(|arg| arg == "--version") {
        println!("{}", update::VERSION);
        return Ok(());
    }
    let start = start::Start::read(std::env::args());
    let Some(only_copy) = only_copy(if start.took_over { HANDOVER } else { Duration::ZERO }) else {
        if start.took_over {
            // The version before has to come back.
            std::process::exit(1);
        }
        tray::open_running(PORT, &start);
        return Ok(());
    };

    home::find(start.took_over);
    lang::start();
    let updates = update::Updates::start(&start);
    let autostart = autostart::Autostart::here();
    autostart.follow();
    let farms = bot::saved_farms().into_iter().map(|slot| bot::start(slot, bot::load_config(slot), start.hello())).collect();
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
    // Now the next version can start its work.
    drop(only_copy);
    update::see_off();
    result
}
