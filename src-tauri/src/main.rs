#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use panom_windows_lib::LaunchOptions;

fn main() {
    let flags = panom_windows_lib::system_win32::parse_launch_flags(std::env::args());
    let opts = LaunchOptions {
        disable_gpu: flags.disable_gpu,
        show_studio: flags.show_studio,
        show_popup: flags.show_popup,
    };

    panom_windows_lib::run(opts);
}
