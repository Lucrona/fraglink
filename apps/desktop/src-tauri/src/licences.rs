//! Licence and notice files carried inside the program, so the portable exe
//! (which ships as a single file) has them too. The installers also place them
//! next to the program (`bundle.resources` in `tauri.conf.json`). Both come
//! from the same source files at build time, so they cannot drift apart.

use std::fs;
use std::io::{self, Write};
use std::path::Path;

/// Path inside the export folder (the installed layout) and contents.
const FILES: [(&str, &str); 5] = [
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
        "fonts/OFL-IBMPlex.txt",
        include_str!("../../ui/fonts/OFL-IBMPlex.txt"),
    ),
    (
        "fonts/OFL-SpaceGrotesk.txt",
        include_str!("../../ui/fonts/OFL-SpaceGrotesk.txt"),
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

    /// The MSI installs each resource under its source file name, so a resource
    /// cannot be renamed through `bundle.resources`.
    #[test]
    fn installer_resources_keep_their_source_file_names() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let resources = conf["bundle"]["resources"].as_object().unwrap();
        for (source, target) in resources {
            let target = Path::new(target.as_str().unwrap());
            assert_eq!(
                Path::new(source).file_name(),
                target.file_name(),
                "{source}"
            );
        }
        assert_eq!(resources["gen/LICENSE.txt"], "LICENSE.txt");
        assert_eq!(include_str!("../gen/LICENSE.txt"), FILES[0].1);
    }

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
