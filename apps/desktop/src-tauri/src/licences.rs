//! Licence and notice files carried inside the program, so the portable exe
//! (which ships as a single file) has them too. The installers also place them
//! next to the program (`bundle.resources` in `tauri.conf.json`). Both come
//! from the same source files at build time, so they cannot drift apart.

use std::fs;
use std::io::{self, Write};
use std::path::Path;

/// Path inside the export folder (the installed layout) and contents.
const FILES: [(&str, &str); 4] = [
    ("LICENSE.txt", include_str!("../../../../LICENSE")),
    (
        "THIRD-PARTY-NOTICES.txt",
        include_str!("../../../../THIRD-PARTY-NOTICES.txt"),
    ),
    (
        "fonts/RussoOne-OFL.txt",
        include_str!("../../ui/fonts/RussoOne-OFL.txt"),
    ),
    (
        "fonts/LICENSE-wine-tahoma.txt",
        include_str!("../../ui/fonts/LICENSE-wine-tahoma.txt"),
    ),
];

/// Write the files into `dir`. Existing files are never overwritten.
pub fn export(dir: &Path) -> io::Result<()> {
    for (name, text) in FILES {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?
            .write_all(text.as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_every_file_and_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("fraglink-licences-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        export(&dir).unwrap();
        for (name, text) in FILES {
            assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), text);
        }
        assert!(export(&dir).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
