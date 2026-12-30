use std::fs;
use std::path::Path;

fn main() {
    copy_licence();
    tauri_build::build()
}

/// The MSI bundler installs a resource under its source file name and ignores
/// the file name given in `bundle.resources`, so the licence needs a source
/// called `LICENSE.txt`. It is generated here (and not committed) from the root
/// `LICENSE`, before `tauri_build` checks that the resources exist.
fn copy_licence() {
    const SOURCE: &str = "../../../LICENSE";
    const COPY: &str = "gen/LICENSE.txt";
    println!("cargo:rerun-if-changed={SOURCE}");
    println!("cargo:rerun-if-changed={COPY}");
    let text = fs::read(SOURCE).expect("cannot read the root LICENSE");
    if fs::read(COPY).is_ok_and(|current| current == text) {
        return;
    }
    fs::create_dir_all(Path::new(COPY).parent().unwrap()).expect("cannot create gen/");
    let temp = format!("{COPY}.{}.tmp", std::process::id());
    fs::write(&temp, text).expect("cannot write the licence copy");
    fs::rename(&temp, COPY).expect("cannot put the licence copy in place");
}
