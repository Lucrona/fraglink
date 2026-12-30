// Hide the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `fraglink.exe --export-licences <folder>` writes the licence and notice
    // files carried inside the program, then exits without starting the app.
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|a| a == "--export-licences") {
        let folder = args.next().map(std::path::PathBuf::from);
        std::process::exit(fraglink_desktop_lib::export_licences(folder.as_deref()));
    }
    fraglink_desktop_lib::run();
}
