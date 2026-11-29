//! FraglinkSetup.exe — a tiny signed-ready stub that fetches the latest installer.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use fraglink_setup::{
    app_exe_in, default_install_dir, run_setup, Progress, RunOptions, SetupError, UreqTransport,
    DEFAULT_MANIFEST_URL, DEFAULT_SIGNUP_URL,
};
use std::path::PathBuf;

mod ui;

#[derive(Debug, Clone)]
struct Args {
    manifest: String,
    install_dir: PathBuf,
    dry_run: bool,
    local_installer: Option<PathBuf>,
    staged_sha256: Option<String>,
    preview: Option<String>,
    gui: bool,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut manifest = DEFAULT_MANIFEST_URL.to_string();
    let mut install_dir = default_install_dir();
    let mut dry_run = false;
    let mut local_installer = None;
    let mut staged_sha256 = None;
    let mut preview = None;
    let mut gui = true;
    let mut iter = args.into_iter().skip(1);
    while let Some(a) = iter.next() {
        match a.as_str() {
            "--manifest" => {
                manifest = iter.next().ok_or("missing --manifest URL")?;
            }
            "--install-dir" => {
                install_dir = PathBuf::from(iter.next().ok_or("missing --install-dir path")?);
            }
            "--installer" => {
                local_installer = Some(PathBuf::from(
                    iter.next().ok_or("missing --installer path")?,
                ));
            }
            "--sha256" => {
                staged_sha256 = Some(iter.next().ok_or("missing --sha256 hex")?);
            }
            "--dry-run" => dry_run = true,
            "--preview" => {
                preview = Some(iter.next().ok_or("missing --preview name")?);
            }
            "--cli" => gui = false,
            "--help" | "-h" => {
                return Err(
                    "FraglinkSetup.exe [--cli] [--dry-run] [--manifest URL] [--install-dir DIR] [--installer FILE]"
                        .into(),
                );
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(Args {
        manifest,
        install_dir,
        dry_run,
        local_installer,
        staged_sha256,
        preview,
        gui,
    })
}

fn main() {
    let args = match parse_args(std::env::args()) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    if let Some(name) = args.preview.as_deref() {
        ui::preview(name);
        return;
    }
    if args.gui {
        ui::run(ui::UiStart {
            manifest_url: args.manifest,
            install_dir: args.install_dir,
            dry_run: args.dry_run,
            local_installer: args.local_installer,
        });
        return;
    }
    if let Err(e) = run_cli(args) {
        eprintln!("{}", e.user_message());
        std::process::exit(1);
    }
}

fn run_cli(args: Args) -> Result<(), SetupError> {
    let transport = UreqTransport::new();
    let local = args.local_installer;
    let mut last = None;
    let result = run_setup(RunOptions {
        transport: &transport,
        manifest_url: &args.manifest,
        install_dir: &args.install_dir,
        dry_run: args.dry_run,
        local_installer: local.as_deref(),
        staged_sha256: args.staged_sha256.as_deref(),
        progress: &mut |p| {
            let msg = match p {
                Progress::FetchingManifest => "Checking for the latest Fraglink…".to_string(),
                Progress::Downloading { done, total } => match total {
                    Some(t) if t > 0 => format!("Downloading… {}%", (done * 100 / t).min(100)),
                    _ => format!("Downloading… {done} bytes"),
                },
                Progress::Checking => "Checking the download…".into(),
                Progress::Installing => "Installing…".into(),
            };
            if last.as_deref() != Some(msg.as_str()) {
                eprintln!("{msg}");
                last = Some(msg);
            }
        },
    })?;
    if args.dry_run {
        eprintln!(
            "Looks good: version {} would install to {} with {}",
            result.version,
            result.install_dir.display(),
            result.args.join(" ")
        );
    } else {
        eprintln!("All set. Fraglink is in {}.", result.install_dir.display());
        eprintln!(
            "Got an account? Sign in in the app: {}",
            app_exe_in(&result.install_dir).display()
        );
        eprintln!("Create account: {}", result.signup_url);
        let _ = DEFAULT_SIGNUP_URL;
    }
    Ok(())
}

#[cfg(test)]
mod arg_tests {
    use super::*;

    #[test]
    fn parses_cli_flags() {
        let a = parse_args([
            "FraglinkSetup".into(),
            "--cli".into(),
            "--dry-run".into(),
            "--manifest".into(),
            "https://example.com/setup.json".into(),
            "--install-dir".into(),
            r"D:\Fraglink".into(),
        ])
        .unwrap();
        assert!(!a.gui && a.dry_run);
        assert_eq!(a.manifest, "https://example.com/setup.json");
        assert_eq!(a.install_dir, PathBuf::from(r"D:\Fraglink"));
    }
}
