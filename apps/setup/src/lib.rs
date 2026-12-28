//! Shared logic for the Fraglink web installer stub.
//!
//! The stub itself rarely changes: it asks where to install, downloads the
//! latest NSIS installer over HTTPS, checks its SHA-256 against a server
//! manifest, then runs the installer silently with `/D=` for the chosen folder.

use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

pub const DEFAULT_MANIFEST_URL: &str = "https://playfraglink.com/updates/setup.json";
pub const DEFAULT_SIGNUP_URL: &str = "https://playfraglink.com/signup";
pub const APP_EXE_NAME: &str = "fraglink.exe";
pub const PRODUCT_NAME: &str = "Fraglink";
/// Hard cap so a broken or hostile manifest can't fill the disk.
pub const MAX_INSTALLER_BYTES: u64 = 150 * 1024 * 1024;

#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum SetupError {
    #[error("couldn't reach the server")]
    Offline,
    #[error("the server didn't send a usable installer list")]
    BadManifest,
    #[error("that download address isn't HTTPS")]
    InsecureUrl,
    #[error("the download was the wrong size")]
    SizeMismatch,
    #[error("the download didn't match the expected checksum")]
    HashMismatch,
    #[error("this installer is supposed to be signed, and it isn't")]
    SignatureMissing,
    #[error("the installer's signature didn't check out")]
    SignatureInvalid,
    #[error("the installer didn't finish cleanly")]
    InstallFailed,
    #[error("{0}")]
    Other(String),
}

impl SetupError {
    /// Casual wording for the stub window.
    pub fn user_message(&self) -> &'static str {
        match self {
            Self::Offline => "Couldn't reach playfraglink.com. Check your internet and try again.",
            Self::BadManifest => {
                "The server sent something we didn't understand. Try again in a bit."
            }
            Self::InsecureUrl => "The download link wasn't HTTPS, so we stopped.",
            Self::SizeMismatch | Self::HashMismatch => {
                "That download didn't look right, so we didn't run it. Try again?"
            }
            Self::SignatureMissing | Self::SignatureInvalid => {
                "The installer isn't signed the way we expected, so we didn't run it."
            }
            Self::InstallFailed => "The installer didn't finish. You can try again.",
            Self::Other(_) => "Something went wrong. You can try again.",
        }
    }

    pub fn is_retryable(&self) -> bool {
        !matches!(self, Self::InsecureUrl)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct SetupManifest {
    pub version: String,
    pub url: String,
    pub sha256: String,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub signup_url: Option<String>,
    /// When true, the downloaded installer must carry a valid Authenticode signature.
    #[serde(default)]
    pub signed: bool,
}

impl SetupManifest {
    pub fn parse(bytes: &[u8]) -> Result<Self, SetupError> {
        let m: Self = serde_json::from_slice(bytes).map_err(|_| SetupError::BadManifest)?;
        m.validate()?;
        Ok(m)
    }

    pub fn validate(&self) -> Result<(), SetupError> {
        if self.version.trim().is_empty() {
            return Err(SetupError::BadManifest);
        }
        require_https(&self.url)?;
        if normalize_sha256(&self.sha256).len() != 64 {
            return Err(SetupError::BadManifest);
        }
        if let Some(u) = &self.signup_url {
            if !u.is_empty() {
                require_https(u)?;
            }
        }
        if self.size == Some(0) || self.size.is_some_and(|s| s > MAX_INSTALLER_BYTES) {
            return Err(SetupError::BadManifest);
        }
        Ok(())
    }

    pub fn expected_sha256(&self) -> String {
        normalize_sha256(&self.sha256)
    }

    pub fn signup_url(&self) -> &str {
        self.signup_url
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_SIGNUP_URL)
    }
}

pub fn require_https(url: &str) -> Result<(), SetupError> {
    let u = url.trim();
    if let Some(rest) = u.strip_prefix("https://") {
        if rest.is_empty() || rest.starts_with('/') {
            return Err(SetupError::InsecureUrl);
        }
        Ok(())
    } else {
        Err(SetupError::InsecureUrl)
    }
}

pub fn normalize_sha256(hex: &str) -> String {
    hex.trim().to_ascii_lowercase()
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex_encode(&h.finalize())
}

pub fn sha256_file(path: &Path) -> Result<String, SetupError> {
    let mut file = File::open(path).map_err(io_err)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(io_err)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex_encode(&h.finalize()))
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0xf) as usize] as char);
    }
    out
}

pub fn verify_sha256(path: &Path, expected: &str) -> Result<(), SetupError> {
    let got = sha256_file(path)?;
    if got == normalize_sha256(expected) {
        Ok(())
    } else {
        Err(SetupError::HashMismatch)
    }
}

/// Arguments passed to the NSIS installer. `/D=` must be last and unquoted.
pub fn installer_args(install_dir: &Path) -> Result<Vec<String>, SetupError> {
    let dir = normalize_install_dir(install_dir)?;
    Ok(vec!["/S".to_string(), format!("/D={dir}")])
}

pub fn normalize_install_dir(install_dir: &Path) -> Result<String, SetupError> {
    let raw = install_dir.to_string_lossy();
    let dir = raw.trim().trim_end_matches(['\\', '/']);
    if dir.is_empty() {
        return Err(SetupError::Other("pick a folder to install into".into()));
    }
    // Windows absolute path: C:\... or \\?\C:\... — refuse anything that looks like a URL.
    if dir.contains("://") || dir.starts_with("//") && !dir.starts_with("\\\\") {
        return Err(SetupError::Other(
            "that folder path doesn't look right".into(),
        ));
    }
    Ok(dir.to_string())
}

pub fn default_install_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(prev) = previous_install_dir() {
            return prev;
        }
        local_app_data().join(PRODUCT_NAME)
    }
    #[cfg(not(windows))]
    {
        PathBuf::from(r"C:\Users\Name\AppData\Local\Fraglink")
    }
}

#[cfg(windows)]
fn local_app_data() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Users\Public\AppData\Local"))
}

/// HKCU uninstall key, written by the current-user NSIS installer.
#[cfg(windows)]
fn previous_install_dir() -> Option<PathBuf> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY_CURRENT_USER, KEY_READ, REG_SZ,
    };
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Fraglink");
    let mut hkey = std::ptr::null_mut();
    let err = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, KEY_READ, &mut hkey) };
    if err != 0 {
        return None;
    }
    let name = wide("InstallLocation");
    let mut typ = 0u32;
    let mut buf = [0u16; 520];
    let mut len = (buf.len() * 2) as u32;
    let err = unsafe {
        RegQueryValueExW(
            hkey,
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut typ,
            buf.as_mut_ptr() as *mut u8,
            &mut len,
        )
    };
    unsafe { RegCloseKey(hkey) };
    if err != 0 || typ != REG_SZ {
        return None;
    }
    let n = (len as usize / 2).saturating_sub(1);
    let s = String::from_utf16_lossy(&buf[..n])
        .trim()
        .trim_matches('"')
        .trim_end_matches(['\\', '/'])
        .to_string();
    if s.is_empty() {
        None
    } else {
        Some(PathBuf::from(s))
    }
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub trait Transport {
    fn get(&self, url: &str) -> Result<Vec<u8>, SetupError>;
    fn get_with_progress(
        &self,
        url: &str,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Vec<u8>, SetupError>;
}

#[derive(Debug, Default, Clone)]
pub struct UreqTransport {
    pub timeout: Duration,
}

impl UreqTransport {
    pub fn new() -> Self {
        Self {
            timeout: Duration::from_secs(30),
        }
    }

    fn agent(&self) -> ureq::Agent {
        ureq::AgentBuilder::new()
            .timeout_connect(self.timeout)
            .timeout_read(Duration::from_secs(120))
            .https_only(true)
            .user_agent(concat!("FraglinkSetup/", env!("CARGO_PKG_VERSION")))
            .build()
    }
}

impl Transport for UreqTransport {
    fn get(&self, url: &str) -> Result<Vec<u8>, SetupError> {
        self.get_with_progress(url, &mut |_, _| {})
    }

    fn get_with_progress(
        &self,
        url: &str,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Vec<u8>, SetupError> {
        require_https(url)?;
        let resp = match self.agent().get(url).call() {
            Ok(r) => r,
            Err(ureq::Error::Status(_, _)) => return Err(SetupError::BadManifest),
            Err(ureq::Error::Transport(t)) => {
                if is_offline(&t) {
                    return Err(SetupError::Offline);
                }
                return Err(SetupError::Offline);
            }
        };
        // ureq's https_only already refuses http, but a redirect target could be odd; re-check.
        require_https(resp.get_url())?;
        let total = resp
            .header("Content-Length")
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&n| n > 0);
        if total.is_some_and(|n| n > MAX_INSTALLER_BYTES) {
            return Err(SetupError::SizeMismatch);
        }
        let mut reader = resp.into_reader();
        let mut data = Vec::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = reader.read(&mut buf).map_err(|e| {
                if e.kind() == io::ErrorKind::ConnectionAborted
                    || e.kind() == io::ErrorKind::ConnectionReset
                    || e.kind() == io::ErrorKind::TimedOut
                    || e.kind() == io::ErrorKind::UnexpectedEof
                {
                    SetupError::Offline
                } else {
                    io_err(e)
                }
            })?;
            if n == 0 {
                break;
            }
            data.extend_from_slice(&buf[..n]);
            if data.len() as u64 > MAX_INSTALLER_BYTES {
                return Err(SetupError::SizeMismatch);
            }
            progress(data.len() as u64, total);
        }
        Ok(data)
    }
}

fn is_offline(t: &ureq::Transport) -> bool {
    let s = t.to_string().to_ascii_lowercase();
    s.contains("dns")
        || s.contains("timed out")
        || s.contains("timeout")
        || s.contains("connection")
        || s.contains("offline")
        || s.contains("failed to")
        || s.contains("unreachable")
}

fn io_err(e: io::Error) -> SetupError {
    SetupError::Other(e.to_string())
}

pub fn fetch_manifest(transport: &dyn Transport, url: &str) -> Result<SetupManifest, SetupError> {
    require_https(url)?;
    let bytes = transport.get(url)?;
    if bytes.len() > 64 * 1024 {
        return Err(SetupError::BadManifest);
    }
    SetupManifest::parse(&bytes)
}

pub struct DownloadOptions<'a> {
    pub transport: &'a dyn Transport,
    pub manifest: &'a SetupManifest,
    pub dest: &'a Path,
    pub progress: &'a mut dyn FnMut(u64, Option<u64>),
}

/// Download the installer, refuse on size or hash mismatch, optionally require Authenticode.
pub fn download_and_verify(opts: DownloadOptions<'_>) -> Result<(), SetupError> {
    let data = opts
        .transport
        .get_with_progress(&opts.manifest.url, opts.progress)?;
    if let Some(size) = opts.manifest.size {
        if data.len() as u64 != size {
            return Err(SetupError::SizeMismatch);
        }
    }
    if sha256_hex(&data) != opts.manifest.expected_sha256() {
        return Err(SetupError::HashMismatch);
    }
    if let Some(dir) = opts.dest.parent() {
        fs::create_dir_all(dir).map_err(io_err)?;
    }
    let mut f = File::create(opts.dest).map_err(io_err)?;
    f.write_all(&data).map_err(io_err)?;
    f.flush().map_err(io_err)?;
    drop(f);
    // Re-read from disk so we aren't trusting only the in-memory copy.
    verify_sha256(opts.dest, &opts.manifest.expected_sha256())?;
    if opts.manifest.signed {
        verify_authenticode(opts.dest)?;
    }
    Ok(())
}

pub fn verify_authenticode(path: &Path) -> Result<(), SetupError> {
    #[cfg(windows)]
    {
        windows_verify_trust(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        // The real check is Windows-only. A signed manifest on Linux CI still
        // has to fail closed rather than pretend the signature was checked.
        Err(SetupError::SignatureInvalid)
    }
}

#[cfg(windows)]
fn windows_verify_trust(path: &Path) -> Result<(), SetupError> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::Security::WinTrust::{
        WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_FILE_INFO,
        WTD_CHOICE_FILE, WTD_REVOKE_WHOLECHAIN, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY,
        WTD_UI_NONE,
    };
    let wpath = wide(&path.to_string_lossy());
    let mut file = unsafe { std::mem::zeroed::<WINTRUST_FILE_INFO>() };
    file.cbStruct = std::mem::size_of::<WINTRUST_FILE_INFO>() as u32;
    file.pcwszFilePath = wpath.as_ptr();
    let mut data = unsafe { std::mem::zeroed::<WINTRUST_DATA>() };
    data.cbStruct = std::mem::size_of::<WINTRUST_DATA>() as u32;
    data.dwUIChoice = WTD_UI_NONE;
    data.fdwRevocationChecks = WTD_REVOKE_WHOLECHAIN;
    data.dwUnionChoice = WTD_CHOICE_FILE;
    data.Anonymous.pFile = &mut file;
    data.dwStateAction = WTD_STATEACTION_VERIFY;
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let status = unsafe {
        WinVerifyTrust(
            std::ptr::null_mut(),
            &mut action,
            &mut data as *mut _ as *mut core::ffi::c_void,
        )
    };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    unsafe {
        WinVerifyTrust(
            std::ptr::null_mut(),
            &mut action,
            &mut data as *mut _ as *mut core::ffi::c_void,
        )
    };
    if status == ERROR_SUCCESS as i32 {
        Ok(())
    } else if status == windows_sys::Win32::Foundation::TRUST_E_NOSIGNATURE
        || status == 0x800B_0100u32 as i32
    {
        Err(SetupError::SignatureMissing)
    } else {
        Err(SetupError::SignatureInvalid)
    }
}

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn temp_installer_path(version: &str) -> PathBuf {
    let slug = version
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>();
    let n = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir()
        .join("FraglinkSetup")
        .join(format!("{}_{n}", std::process::id()))
        .join(format!("Fraglink_{slug}_x64-setup.exe"))
}

pub fn cleanup(path: &Path) {
    let _ = fs::remove_file(path);
    if let Some(dir) = path.parent() {
        let _ = fs::remove_dir(dir);
    }
}

pub struct RunOptions<'a> {
    pub transport: &'a dyn Transport,
    pub manifest_url: &'a str,
    pub install_dir: &'a Path,
    pub dry_run: bool,
    /// Skip the network and verify this already-downloaded installer instead.
    pub local_installer: Option<&'a Path>,
    /// When set with `local_installer`, skip the manifest fetch and check this hash.
    pub staged_sha256: Option<&'a str>,
    pub progress: &'a mut dyn FnMut(Progress),
}

#[derive(Debug, Clone)]
pub enum Progress {
    FetchingManifest,
    Downloading { done: u64, total: Option<u64> },
    Checking,
    Installing,
}

#[derive(Debug, Clone)]
pub struct RunResult {
    pub version: String,
    pub install_dir: PathBuf,
    pub signup_url: String,
    pub installer_path: Option<PathBuf>,
    /// The command that would be / was run.
    pub args: Vec<String>,
}

pub fn run_setup(opts: RunOptions<'_>) -> Result<RunResult, SetupError> {
    (opts.progress)(Progress::FetchingManifest);
    if let (Some(local), Some(sha)) = (opts.local_installer, opts.staged_sha256) {
        (opts.progress)(Progress::Checking);
        verify_sha256(local, sha)?;
        let args = installer_args(opts.install_dir)?;
        if !opts.dry_run {
            (opts.progress)(Progress::Installing);
            spawn_installer(local, &args)?;
        }
        return Ok(RunResult {
            version: "staging".into(),
            install_dir: PathBuf::from(normalize_install_dir(opts.install_dir)?),
            signup_url: DEFAULT_SIGNUP_URL.to_string(),
            installer_path: Some(local.to_path_buf()),
            args,
        });
    }
    let manifest = fetch_manifest(opts.transport, opts.manifest_url)?;

    let dest = temp_installer_path(&manifest.version);
    let cleanup_dest = dest.clone();
    let result = (|| {
        (opts.progress)(Progress::Checking);
        if let Some(local) = opts.local_installer {
            verify_sha256(local, &manifest.expected_sha256())?;
            if let Some(size) = manifest.size {
                let meta = fs::metadata(local).map_err(io_err)?;
                if meta.len() != size {
                    return Err(SetupError::SizeMismatch);
                }
            }
            if manifest.signed {
                verify_authenticode(local)?;
            }
            let args = installer_args(opts.install_dir)?;
            if !opts.dry_run {
                (opts.progress)(Progress::Installing);
                spawn_installer(local, &args)?;
            }
            return Ok(RunResult {
                version: manifest.version.clone(),
                install_dir: PathBuf::from(normalize_install_dir(opts.install_dir)?),
                signup_url: manifest.signup_url().to_string(),
                installer_path: Some(local.to_path_buf()),
                args,
            });
        }

        (opts.progress)(Progress::Downloading {
            done: 0,
            total: manifest.size,
        });
        download_and_verify(DownloadOptions {
            transport: opts.transport,
            manifest: &manifest,
            dest: &dest,
            progress: &mut |done, total| {
                (opts.progress)(Progress::Downloading { done, total });
            },
        })?;
        let args = installer_args(opts.install_dir)?;
        if !opts.dry_run {
            (opts.progress)(Progress::Installing);
            spawn_installer(&dest, &args)?;
        }
        Ok(RunResult {
            version: manifest.version.clone(),
            install_dir: PathBuf::from(normalize_install_dir(opts.install_dir)?),
            signup_url: manifest.signup_url().to_string(),
            installer_path: Some(dest.clone()),
            args,
        })
    })();
    // Always drop the temp download. A staging `--installer` path is left alone.
    if opts.local_installer.is_none() {
        cleanup(&cleanup_dest);
    }
    result
}

pub fn spawn_installer(installer: &Path, args: &[String]) -> Result<(), SetupError> {
    use std::process::Command;
    if !installer.is_file() {
        return Err(SetupError::InstallFailed);
    }
    let mut cmd = Command::new(installer);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
        // raw_arg so /D=C:\path with spaces is not wrapped in quotes (NSIS forbids that).
        for a in args {
            cmd.raw_arg(a);
        }
    }
    #[cfg(not(windows))]
    {
        cmd.args(args);
    }
    let status = cmd.status().map_err(|_| SetupError::InstallFailed)?;
    if status.success() {
        Ok(())
    } else {
        Err(SetupError::InstallFailed)
    }
}

pub fn app_exe_in(install_dir: &Path) -> PathBuf {
    install_dir.join(APP_EXE_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    struct FakeTransport {
        files: HashMap<String, Result<Vec<u8>, SetupError>>,
        hits: Mutex<Vec<String>>,
    }

    impl FakeTransport {
        fn new() -> Self {
            Self {
                files: HashMap::new(),
                hits: Mutex::new(Vec::new()),
            }
        }
        fn ok(mut self, url: &str, body: impl Into<Vec<u8>>) -> Self {
            self.files.insert(url.to_string(), Ok(body.into()));
            self
        }
        fn err(mut self, url: &str, e: SetupError) -> Self {
            self.files.insert(url.to_string(), Err(e));
            self
        }
    }

    impl Transport for FakeTransport {
        fn get(&self, url: &str) -> Result<Vec<u8>, SetupError> {
            self.get_with_progress(url, &mut |_, _| {})
        }
        fn get_with_progress(
            &self,
            url: &str,
            progress: &mut dyn FnMut(u64, Option<u64>),
        ) -> Result<Vec<u8>, SetupError> {
            require_https(url)?;
            self.hits.lock().unwrap().push(url.to_string());
            match self.files.get(url) {
                Some(Ok(data)) => {
                    progress(data.len() as u64, Some(data.len() as u64));
                    Ok(data.clone())
                }
                Some(Err(e)) => Err(match e {
                    SetupError::Other(s) => SetupError::Other(s.clone()),
                    other => other.clone(),
                }),
                None => Err(SetupError::Offline),
            }
        }
    }

    fn manifest_for(url: &str, body: &[u8], signed: bool) -> String {
        manifest_for_ver("0.3.0-beta.11.2", url, body, signed)
    }

    fn manifest_for_ver(version: &str, url: &str, body: &[u8], signed: bool) -> String {
        serde_json::to_string(&SetupManifest {
            version: version.into(),
            url: url.into(),
            sha256: sha256_hex(body),
            size: Some(body.len() as u64),
            signup_url: Some("https://playfraglink.com/signup".into()),
            signed,
        })
        .unwrap()
    }

    #[test]
    fn refuses_http_urls() {
        assert_eq!(
            require_https("http://playfraglink.com/x"),
            Err(SetupError::InsecureUrl)
        );
        assert_eq!(
            require_https("ftp://playfraglink.com/x"),
            Err(SetupError::InsecureUrl)
        );
        assert_eq!(require_https("https://"), Err(SetupError::InsecureUrl));
        assert!(require_https("https://playfraglink.com/updates/setup.json").is_ok());
    }

    #[test]
    fn manifest_rejects_http_and_bad_hash() {
        let bad = br#"{ "version": "1", "url": "http://evil.example/x.exe", "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" }"#;
        assert_eq!(SetupManifest::parse(bad), Err(SetupError::InsecureUrl));
        let bad_hash =
            br#"{ "version": "1", "url": "https://playfraglink.com/x.exe", "sha256": "abc" }"#;
        assert_eq!(SetupManifest::parse(bad_hash), Err(SetupError::BadManifest));
    }

    #[test]
    fn nsis_dir_is_last_and_unquoted() {
        let args = installer_args(Path::new(r"C:\Games\My Folder\Fraglink")).unwrap();
        assert_eq!(
            args,
            vec![
                "/S".to_string(),
                r"/D=C:\Games\My Folder\Fraglink".to_string()
            ]
        );
        let args = installer_args(Path::new(r"C:\Users\Name\AppData\Local\Fraglink\")).unwrap();
        assert_eq!(args[1], r"/D=C:\Users\Name\AppData\Local\Fraglink");
    }

    #[test]
    fn happy_path_dry_run_checks_hash_and_cleans_up() {
        let payload = b"fake-nsis-installer";
        let url = "https://playfraglink.com/updates/Fraglink_0.3.0-beta.11.2_x64-setup.exe";
        let man = manifest_for_ver("0.3.0-beta.11.2-happy", url, payload, false);
        let t = FakeTransport::new()
            .ok("https://playfraglink.com/updates/setup.json", man)
            .ok(url, payload.to_vec());
        let mut seen = vec![];
        let out = run_setup(RunOptions {
            transport: &t,
            manifest_url: "https://playfraglink.com/updates/setup.json",
            install_dir: Path::new(r"D:\Games\Fraglink"),
            dry_run: true,
            local_installer: None,
            staged_sha256: None,
            progress: &mut |p| seen.push(format!("{p:?}")),
        })
        .unwrap();
        assert_eq!(out.version, "0.3.0-beta.11.2-happy");
        assert_eq!(out.args[1], r"/D=D:\Games\Fraglink");
        assert_eq!(out.signup_url, "https://playfraglink.com/signup");
        let dest = out.installer_path.as_ref().expect("temp path recorded");
        assert!(!dest.exists(), "temp installer must be deleted");
        if let Some(dir) = dest.parent() {
            assert!(
                !dir.exists() || dir.read_dir().map(|d| d.count()).unwrap_or(0) == 0,
                "temp dir should be cleaned up"
            );
        }
        assert!(seen.iter().any(|s| s.contains("Downloading")));
    }

    #[test]
    fn hash_mismatch_is_refused_and_cleaned_up() {
        let payload = b"real-bytes";
        let url = "https://playfraglink.com/updates/Fraglink_0.3.0-beta.11.2_x64-setup.exe";
        let mut man: SetupManifest =
            serde_json::from_str(&manifest_for(url, payload, false)).unwrap();
        man.sha256 = "0".repeat(64);
        let t = FakeTransport::new()
            .ok(
                "https://playfraglink.com/updates/setup.json",
                serde_json::to_vec(&man).unwrap(),
            )
            .ok(url, payload.to_vec());
        let err = run_setup(RunOptions {
            transport: &t,
            manifest_url: "https://playfraglink.com/updates/setup.json",
            install_dir: Path::new(r"C:\Fraglink"),
            dry_run: true,
            local_installer: None,
            staged_sha256: None,
            progress: &mut |_| {},
        })
        .unwrap_err();
        assert_eq!(err, SetupError::HashMismatch);
        assert_eq!(
            err.user_message(),
            "That download didn't look right, so we didn't run it. Try again?"
        );
    }

    #[test]
    fn size_mismatch_is_refused() {
        let payload = b"12345";
        let url = "https://playfraglink.com/updates/x.exe";
        let mut man: SetupManifest =
            serde_json::from_str(&manifest_for(url, payload, false)).unwrap();
        man.size = Some(4);
        let t = FakeTransport::new()
            .ok(
                "https://playfraglink.com/updates/setup.json",
                serde_json::to_vec(&man).unwrap(),
            )
            .ok(url, payload.to_vec());
        let err = run_setup(RunOptions {
            transport: &t,
            manifest_url: "https://playfraglink.com/updates/setup.json",
            install_dir: Path::new(r"C:\Fraglink"),
            dry_run: true,
            local_installer: None,
            staged_sha256: None,
            progress: &mut |_| {},
        })
        .unwrap_err();
        assert_eq!(err, SetupError::SizeMismatch);
    }

    #[test]
    fn offline_manifest_has_retry_copy() {
        let t = FakeTransport::new().err(
            "https://playfraglink.com/updates/setup.json",
            SetupError::Offline,
        );
        let err = fetch_manifest(&t, "https://playfraglink.com/updates/setup.json").unwrap_err();
        assert_eq!(err, SetupError::Offline);
        assert!(err.is_retryable());
        assert!(err.user_message().contains("playfraglink.com"));
    }

    #[test]
    fn signed_manifest_is_refused_on_non_windows_without_a_real_check() {
        let payload = b"signed-bytes";
        let tmp = std::env::temp_dir().join("fraglink-setup-signed-test.bin");
        fs::write(&tmp, payload).unwrap();
        let err = verify_sha256(&tmp, &sha256_hex(payload)).and_then(|_| {
            let mut m: SetupManifest = serde_json::from_str(&manifest_for(
                "https://playfraglink.com/updates/x.exe",
                payload,
                true,
            ))
            .unwrap();
            m.signed = true;
            if m.signed {
                verify_authenticode(&tmp)
            } else {
                Ok(())
            }
        });
        let _ = fs::remove_file(&tmp);
        #[cfg(not(windows))]
        assert_eq!(err, Err(SetupError::SignatureInvalid));
        let _ = err;
    }

    #[test]
    fn local_staging_file_happy_path_dry_run() {
        let payload = b"staging-installer-bytes";
        let tmp = std::env::temp_dir().join("fraglink-setup-staging.exe");
        fs::write(&tmp, payload).unwrap();
        let url = "https://playfraglink.com/updates/x.exe";
        let man = manifest_for(url, payload, false);
        let t = FakeTransport::new().ok("https://playfraglink.com/updates/setup.json", man);
        let out = run_setup(RunOptions {
            transport: &t,
            manifest_url: "https://playfraglink.com/updates/setup.json",
            install_dir: Path::new(r"C:\Local\Fraglink"),
            dry_run: true,
            local_installer: Some(&tmp),
            staged_sha256: None,
            progress: &mut |_| {},
        })
        .unwrap();
        assert_eq!(out.args[1], r"/D=C:\Local\Fraglink");
        assert!(tmp.exists(), "staging copy must be left in place");
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn staged_sha256_skips_the_network_and_refuses_a_mismatch() {
        let payload = b"staged-copy";
        let tmp = std::env::temp_dir().join("fraglink-setup-sha-staging.exe");
        fs::write(&tmp, payload).unwrap();
        let t = FakeTransport::new(); // no URLs; would be Offline if fetched
        let out = run_setup(RunOptions {
            transport: &t,
            manifest_url: "https://playfraglink.com/updates/setup.json",
            install_dir: Path::new(r"C:\Staged\Fraglink"),
            dry_run: true,
            local_installer: Some(&tmp),
            staged_sha256: Some(&sha256_hex(payload)),
            progress: &mut |_| {},
        })
        .unwrap();
        assert_eq!(out.args[1], r"/D=C:\Staged\Fraglink");
        let err = run_setup(RunOptions {
            transport: &t,
            manifest_url: "https://playfraglink.com/updates/setup.json",
            install_dir: Path::new(r"C:\Staged\Fraglink"),
            dry_run: true,
            local_installer: Some(&tmp),
            staged_sha256: Some(&"0".repeat(64)),
            progress: &mut |_| {},
        })
        .unwrap_err();
        assert_eq!(err, SetupError::HashMismatch);
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn default_signup_url_is_the_live_site() {
        assert_eq!(DEFAULT_SIGNUP_URL, "https://playfraglink.com/signup");
        let m = SetupManifest {
            version: "1".into(),
            url: "https://playfraglink.com/updates/x.exe".into(),
            sha256: "a".repeat(64),
            size: None,
            signup_url: None,
            signed: false,
        };
        assert_eq!(m.signup_url(), DEFAULT_SIGNUP_URL);
    }
}
