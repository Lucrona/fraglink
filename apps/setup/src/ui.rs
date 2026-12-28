//! Small dark Fraglink-style window for the stub.

use std::path::PathBuf;

#[allow(dead_code)]
pub struct UiStart {
    pub manifest_url: String,
    pub install_dir: PathBuf,
    pub dry_run: bool,
    pub local_installer: Option<PathBuf>,
}

pub fn run(start: UiStart) {
    #[cfg(windows)]
    windows_ui::run(start);
    #[cfg(not(windows))]
    {
        let _ = (
            &start.manifest_url,
            &start.install_dir,
            start.dry_run,
            &start.local_installer,
        );
        eprintln!("Fraglink Setup needs Windows for the graphical installer. Use --cli.");
        std::process::exit(2);
    }
}

pub fn preview(name: &str) {
    #[cfg(windows)]
    windows_ui::preview(name);
    #[cfg(not(windows))]
    {
        eprintln!("--preview is a Windows UI snapshot ({name}).");
        std::process::exit(2);
    }
}

#[cfg(windows)]
mod windows_ui {
    use super::UiStart;
    use crate::{app_exe_in, run_setup, Progress, RunOptions, SetupError, UreqTransport};
    use std::path::PathBuf;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BeginPaint, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect, InvalidateRect,
        SetBkColor, SetBkMode, SetTextColor, UpdateWindow, DT_END_ELLIPSIS, DT_SINGLELINE,
        DT_VCENTER, HDC, PAINTSTRUCT, TRANSPARENT,
    };
    use windows_sys::Win32::System::Com::{
        CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_SELECTED};
    use windows_sys::Win32::UI::Shell::{
        SHBrowseForFolderW, SHGetPathFromIDListW, ShellExecuteW, BIF_NEWDIALOGSTYLE,
        BIF_RETURNONLYFSDIRS, BROWSEINFOW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
        GetMessageW, GetWindowLongPtrW, GetWindowTextW, LoadCursorW, LoadIconW, MessageBoxW,
        MoveWindow, PostMessageW, PostQuitMessage, RegisterClassExW, SetWindowLongPtrW,
        SetWindowTextW, ShowWindow, TranslateMessage, BS_OWNERDRAW, CS_HREDRAW, CS_VREDRAW,
        CW_USEDEFAULT, ES_AUTOHSCROLL, ES_READONLY, GWLP_USERDATA, IDC_ARROW, IDI_APPLICATION,
        MB_ICONWARNING, MB_OK, MSG, SW_SHOW, WM_APP, WM_COMMAND, WM_CTLCOLOREDIT,
        WM_CTLCOLORSTATIC, WM_DESTROY, WM_DRAWITEM, WM_ERASEBKGND, WM_PAINT, WNDCLASSEXW,
        WS_BORDER, WS_CAPTION, WS_CHILD, WS_OVERLAPPED, WS_SYSMENU, WS_VISIBLE,
    };

    const ID_PATH: i32 = 101;
    const ID_CHANGE: i32 = 102;
    const ID_INSTALL: i32 = 103;
    const ID_RETRY: i32 = 104;
    const ID_SIGNIN: i32 = 105;
    const ID_SIGNUP: i32 = 106;
    const ID_STATUS: i32 = 107;
    const WM_DONE: u32 = WM_APP + 2;
    const WM_PROG: u32 = WM_APP + 1;

    const BG: COLORREF = 0x0011_0E0C; // #0c0e11 BGR
    const TEXT: COLORREF = 0x00D6_CEC8;
    const MUTED: COLORREF = 0x009E_938A;
    const BAR: COLORREF = 0x003B_89D9;
    const ERR: COLORREF = 0x005A_60D0;
    const LINE: COLORREF = 0x0035_2C26;

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Screen {
        Location,
        Working,
        Error,
        Account,
    }

    struct State {
        screen: Screen,
        manifest_url: String,
        install_dir: PathBuf,
        dry_run: bool,
        local_installer: Option<PathBuf>,
        status: String,
        error: Option<SetupError>,
        progress_done: u64,
        progress_total: Option<u64>,
        signup_url: String,
        path: HWND,
        change: HWND,
        install: HWND,
        retry: HWND,
        signin: HWND,
        signup: HWND,
        status_l: HWND,
        bg: isize,
        busy: bool,
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn from_wide(buf: &[u16]) -> String {
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..n])
    }

    unsafe fn text_of(hwnd: HWND) -> String {
        let mut buf = [0u16; 520];
        GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        from_wide(&buf)
    }

    pub fn preview(name: &str) {
        let dir = fraglink_setup::default_install_dir();
        let start = UiStart {
            manifest_url: fraglink_setup::DEFAULT_MANIFEST_URL.into(),
            install_dir: dir,
            dry_run: true,
            local_installer: None,
        };
        let screen = match name {
            "location" => Screen::Location,
            "progress" | "working" => Screen::Working,
            "error" => Screen::Error,
            "account" => Screen::Account,
            other => {
                let msg = wide(&format!(
                    "unknown --preview {other} (use location, progress, error, account)"
                ));
                unsafe {
                    MessageBoxW(
                        null_mut(),
                        msg.as_ptr(),
                        wide("Fraglink Setup").as_ptr(),
                        MB_OK | MB_ICONWARNING,
                    )
                };
                return;
            }
        };
        run_with(start, Some(screen));
    }

    pub fn run(start: UiStart) {
        run_with(start, None);
    }

    fn run_with(start: UiStart, preview: Option<Screen>) {
        unsafe {
            CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as u32);
            let inst = GetModuleHandleW(null_mut());
            let class = wide("FraglinkSetupWnd");
            let icon = LoadIconW(inst, 1 as _);
            let icon = if icon.is_null() {
                LoadIconW(inst, IDI_APPLICATION as _)
            } else {
                icon
            };
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(wndproc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: inst,
                hIcon: icon,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: CreateSolidBrush(BG),
                lpszMenuName: null_mut(),
                lpszClassName: class.as_ptr(),
                hIconSm: icon,
            };
            RegisterClassExW(&wc);

            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                wide("Fraglink Setup").as_ptr(),
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                476,
                340,
                null_mut(),
                null_mut(),
                inst,
                null_mut(),
            );
            let path = child(
                hwnd,
                "EDIT",
                "",
                WS_CHILD | WS_VISIBLE | WS_BORDER | ES_AUTOHSCROLL as u32 | ES_READONLY as u32,
                ID_PATH,
            );
            let change = child(
                hwnd,
                "BUTTON",
                "Change…",
                WS_CHILD | WS_VISIBLE | BS_OWNERDRAW as u32,
                ID_CHANGE,
            );
            let install = child(
                hwnd,
                "BUTTON",
                "Install Fraglink",
                WS_CHILD | WS_VISIBLE | BS_OWNERDRAW as u32,
                ID_INSTALL,
            );
            let retry = child(
                hwnd,
                "BUTTON",
                "Try again",
                WS_CHILD | BS_OWNERDRAW as u32,
                ID_RETRY,
            );
            let signin = child(
                hwnd,
                "BUTTON",
                "Got an account? Sign in in the app",
                WS_CHILD | BS_OWNERDRAW as u32,
                ID_SIGNIN,
            );
            let signup = child(
                hwnd,
                "BUTTON",
                "Create account",
                WS_CHILD | BS_OWNERDRAW as u32,
                ID_SIGNUP,
            );
            let status_l = child(hwnd, "STATIC", "", WS_CHILD | WS_VISIBLE, ID_STATUS);

            let screen = preview.unwrap_or(Screen::Location);
            let state = Box::new(State {
                screen,
                manifest_url: start.manifest_url,
                install_dir: start.install_dir.clone(),
                dry_run: start.dry_run,
                local_installer: start.local_installer,
                status: match screen {
                    Screen::Working => "Grabbing the latest Fraglink…".into(),
                    Screen::Error => {
                        "Couldn't reach playfraglink.com. Check your internet and try again.".into()
                    }
                    Screen::Account => "All set. Fraglink is on this PC.".into(),
                    Screen::Location => {
                        "We'll download the latest version and set it up for you.".into()
                    }
                },
                error: if preview == Some(Screen::Error) {
                    Some(SetupError::Offline)
                } else {
                    None
                },
                progress_done: if preview == Some(Screen::Working) {
                    42
                } else {
                    0
                },
                progress_total: if preview == Some(Screen::Working) {
                    Some(100)
                } else {
                    None
                },
                signup_url: fraglink_setup::DEFAULT_SIGNUP_URL.into(),
                path,
                change,
                install,
                retry,
                signin,
                signup,
                status_l,
                bg: CreateSolidBrush(BG) as isize,
                busy: false,
            });
            SetWindowTextW(path, wide(&start.install_dir.to_string_lossy()).as_ptr());
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
            layout(hwnd);
            ShowWindow(hwnd, SW_SHOW);
            UpdateWindow(hwnd);
            let mut msg = std::mem::zeroed::<MSG>();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            CoUninitialize();
        }
    }

    unsafe fn child(parent: HWND, class: &str, title: &str, style: u32, id: i32) -> HWND {
        let inst = GetModuleHandleW(null_mut());
        CreateWindowExW(
            0,
            wide(class).as_ptr(),
            wide(title).as_ptr(),
            style,
            0,
            0,
            0,
            0,
            parent,
            id as isize as _,
            inst,
            null_mut(),
        )
    }

    fn show(hwnd: HWND, on: bool) {
        unsafe { ShowWindow(hwnd, if on { 1 } else { 0 }) };
    }

    unsafe fn state_mut(hwnd: HWND) -> Option<&'static mut State> {
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
        if p == 0 {
            None
        } else {
            Some(&mut *(p as *mut State))
        }
    }

    unsafe fn layout(hwnd: HWND) {
        let Some(s) = state_mut(hwnd) else { return };
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        GetClientRect(hwnd, &mut rc);
        let w = rc.right - rc.left;
        // path + change on location
        MoveWindow(s.path, 24, 148, w - 24 - 24 - 100, 28, 1);
        MoveWindow(s.change, w - 24 - 96, 148, 96, 28, 1);
        MoveWindow(s.install, 24, 200, w - 48, 36, 1);
        MoveWindow(s.retry, 24, 210, w - 48, 36, 1);
        MoveWindow(s.signin, 24, 180, w - 48, 36, 1);
        MoveWindow(s.signup, 24, 224, w - 48, 36, 1);
        MoveWindow(s.status_l, 24, 108, w - 48, 40, 1);
        let loc = s.screen == Screen::Location;
        let work = s.screen == Screen::Working;
        let err = s.screen == Screen::Error;
        let acc = s.screen == Screen::Account;
        show(s.path, loc);
        show(s.change, loc);
        show(s.install, loc);
        show(s.retry, err);
        show(s.signin, acc);
        show(s.signup, acc);
        show(s.status_l, false);
        if work || err {
            SetWindowTextW(s.status_l, wide(&s.status).as_ptr());
        } else if acc {
            SetWindowTextW(
                s.status_l,
                wide("All set. Fraglink is on this PC.").as_ptr(),
            );
        }
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        match msg {
            WM_ERASEBKGND => {
                let mut rc = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                GetClientRect(hwnd, &mut rc);
                if let Some(s) = state_mut(hwnd) {
                    FillRect(w as HDC, &rc, s.bg as _);
                }
                return 1;
            }
            WM_PAINT => {
                let mut ps = std::mem::zeroed::<PAINTSTRUCT>();
                let hdc = BeginPaint(hwnd, &mut ps);
                paint(hwnd, hdc);
                EndPaint(hwnd, &ps);
                return 0;
            }
            WM_DRAWITEM => {
                draw_item(hwnd, l);
                return 1;
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
                SetTextColor(w as HDC, TEXT);
                SetBkColor(w as HDC, BG);
                if let Some(s) = state_mut(hwnd) {
                    return s.bg as LRESULT;
                }
            }
            WM_COMMAND => {
                let id = (w & 0xffff) as i32;
                match id {
                    ID_CHANGE => pick_folder(hwnd),
                    ID_INSTALL => start_install(hwnd),
                    ID_RETRY => start_install(hwnd),
                    ID_SIGNIN => open_app(hwnd),
                    ID_SIGNUP => open_signup(hwnd),
                    _ => {}
                }
                return 0;
            }
            WM_PROG => {
                if let Some(s) = state_mut(hwnd) {
                    s.progress_done = w as u64;
                    s.progress_total = if l == 0 { None } else { Some(l as u64) };
                    SetWindowTextW(s.status_l, wide(&s.status).as_ptr());
                }
                InvalidateRect(hwnd, null_mut(), 1);
                return 0;
            }
            WM_DONE => {
                finish(hwnd, w as i32, l);
                return 0;
            }
            WM_DESTROY => {
                let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
                if p != 0 {
                    let s = Box::from_raw(p as *mut State);
                    DeleteObject(s.bg as _);
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
                PostQuitMessage(0);
                return 0;
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, w, l)
    }

    unsafe fn paint(hwnd: HWND, hdc: HDC) {
        let Some(s) = state_mut(hwnd) else { return };
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        GetClientRect(hwnd, &mut rc);
        FillRect(hdc, &rc, s.bg as _);
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(hdc, TEXT);
        // Title
        let mut title = RECT {
            left: 24,
            top: 20,
            right: rc.right - 24,
            bottom: 52,
        };
        DrawTextW(
            hdc,
            wide("Fraglink").as_ptr(),
            -1,
            &mut title,
            DT_SINGLELINE | DT_VCENTER,
        );
        SetTextColor(hdc, MUTED);
        let mut sub = RECT {
            left: 24,
            top: 52,
            right: rc.right - 24,
            bottom: 100,
        };
        let subtitle = match s.screen {
            Screen::Location => "We'll download the latest version and set it up for you.\nWhere should it live on this PC?",
            Screen::Working => "",
            Screen::Error => "",
            Screen::Account => "You can sign in from the app, or create an account on the site.",
        };
        if !subtitle.is_empty() {
            DrawTextW(hdc, wide(subtitle).as_ptr(), -1, &mut sub, 0);
        }
        if s.screen == Screen::Location {
            SetTextColor(hdc, MUTED);
            let mut lab = RECT {
                left: 24,
                top: 126,
                right: rc.right - 24,
                bottom: 146,
            };
            DrawTextW(
                hdc,
                wide("Install it here:").as_ptr(),
                -1,
                &mut lab,
                DT_SINGLELINE | DT_VCENTER,
            );
        }
        if s.screen != Screen::Location && !s.status.is_empty() {
            SetTextColor(hdc, if s.screen == Screen::Error { ERR } else { TEXT });
            let mut st = RECT {
                left: 24,
                top: 100,
                right: rc.right - 24,
                bottom: 152,
            };
            DrawTextW(hdc, wide(&s.status).as_ptr(), -1, &mut st, 0);
        }
        if s.screen == Screen::Working {
            let total = s.progress_total.unwrap_or(0);
            let pct = match total {
                0 if s.progress_done > 0 => 20,
                0 => 0,
                t => (s.progress_done.saturating_mul(100) / t).min(100) as i32,
            };
            let bar = RECT {
                left: 24,
                top: 160,
                right: rc.right - 24,
                bottom: 176,
            };
            let track = CreateSolidBrush(LINE);
            FillRect(hdc, &bar, track);
            DeleteObject(track);
            if pct > 0 {
                let mut fill = bar;
                fill.right = bar.left + (bar.right - bar.left) * pct / 100;
                let brush = CreateSolidBrush(BAR);
                FillRect(hdc, &fill, brush);
                DeleteObject(brush);
            }
            SetTextColor(hdc, MUTED);
            let mut into = RECT {
                left: 24,
                top: 184,
                right: rc.right - 24,
                bottom: 208,
            };
            let msg = format!("Installing into {}", s.install_dir.display());
            DrawTextW(
                hdc,
                wide(&msg).as_ptr(),
                -1,
                &mut into,
                DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }
        if s.screen == Screen::Error {
            SetTextColor(hdc, ERR);
        }
    }

    unsafe fn draw_item(_hwnd: HWND, l: LPARAM) {
        let dis = &*(l as *const DRAWITEMSTRUCT);
        let mut buf = [0u16; 160];
        GetWindowTextW(dis.hwndItem, buf.as_mut_ptr(), buf.len() as i32);
        let label = from_wide(&buf);
        let primary = matches!(dis.CtlID as i32, ID_INSTALL | ID_RETRY | ID_SIGNIN);
        let pressed = dis.itemState & ODS_SELECTED != 0;
        let (fill, border, txt) = if primary {
            if pressed {
                (0x001C_4A7F, 0x003B_77B9, 0x00FB_E9D6)
            } else {
                (0x002A_66A8, 0x003A_77B9, 0x00FB_E9D6)
            }
        } else if pressed {
            (0x0015_1A1F, 0x0044_3B35, TEXT)
        } else {
            (0x0019_1F25, 0x0035_2C26, 0x00C5_BEB9)
        };
        let brush = CreateSolidBrush(fill);
        FillRect(dis.hDC, &dis.rcItem, brush);
        DeleteObject(brush);
        let frame = CreateSolidBrush(border);
        // 1px border
        let rc = dis.rcItem;
        let top = RECT {
            left: rc.left,
            top: rc.top,
            right: rc.right,
            bottom: rc.top + 1,
        };
        FillRect(dis.hDC, &top, frame);
        let bot = RECT {
            left: rc.left,
            top: rc.bottom - 1,
            right: rc.right,
            bottom: rc.bottom,
        };
        FillRect(dis.hDC, &bot, frame);
        let left = RECT {
            left: rc.left,
            top: rc.top,
            right: rc.left + 1,
            bottom: rc.bottom,
        };
        FillRect(dis.hDC, &left, frame);
        let right = RECT {
            left: rc.right - 1,
            top: rc.top,
            right: rc.right,
            bottom: rc.bottom,
        };
        FillRect(dis.hDC, &right, frame);
        DeleteObject(frame);
        SetBkMode(dis.hDC, TRANSPARENT as i32);
        SetTextColor(dis.hDC, txt);
        let mut trc = dis.rcItem;
        DrawTextW(
            dis.hDC,
            wide(&label).as_ptr(),
            -1,
            &mut trc,
            DT_SINGLELINE | DT_VCENTER | 1, // DT_CENTER = 1
        );
    }

    unsafe fn pick_folder(hwnd: HWND) {
        let Some(s) = state_mut(hwnd) else { return };
        let title = wide("Pick a folder for Fraglink");
        let mut bi = std::mem::zeroed::<BROWSEINFOW>();
        bi.hwndOwner = hwnd;
        bi.lpszTitle = title.as_ptr();
        bi.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
        let pidl = SHBrowseForFolderW(&bi);
        if pidl.is_null() {
            return;
        }
        let mut buf = [0u16; 260];
        let ok = SHGetPathFromIDListW(pidl, buf.as_mut_ptr());
        CoTaskMemFree(pidl as _);
        if ok == 0 {
            return;
        }
        let mut path = from_wide(&buf);
        if !path.to_ascii_lowercase().ends_with("\\fraglink")
            && !path.to_ascii_lowercase().ends_with("/fraglink")
        {
            path.push_str("\\Fraglink");
        }
        s.install_dir = PathBuf::from(&path);
        SetWindowTextW(s.path, wide(&path).as_ptr());
    }

    unsafe fn start_install(hwnd: HWND) {
        let Some(s) = state_mut(hwnd) else { return };
        if s.busy {
            return;
        }
        // refresh path from the box in case we ever make it editable
        let typed = text_of(s.path);
        if !typed.trim().is_empty() {
            s.install_dir = PathBuf::from(typed.trim());
        }
        s.busy = true;
        s.screen = Screen::Working;
        s.status = "Checking for the latest Fraglink…".into();
        s.progress_done = 0;
        s.progress_total = None;
        s.error = None;
        layout(hwnd);
        InvalidateRect(hwnd, null_mut(), 1);

        let manifest_url = s.manifest_url.clone();
        let install_dir = s.install_dir.clone();
        let dry_run = s.dry_run;
        let local = s.local_installer.clone();
        let hwnd_thread = hwnd as usize;
        std::thread::spawn(move || {
            let transport = UreqTransport::new();
            let hwnd = hwnd_thread as HWND;
            let result = run_setup(RunOptions {
                transport: &transport,
                manifest_url: &manifest_url,
                install_dir: &install_dir,
                dry_run,
                local_installer: local.as_deref(),
                staged_sha256: None,
                progress: &mut |p| {
                    let (msg, done, total) = match p {
                        Progress::FetchingManifest => {
                            ("Checking for the latest Fraglink…".into(), 0, 0)
                        }
                        Progress::Downloading { done, total } => {
                            let msg = match total {
                                Some(t) if t > 0 => format!(
                                    "Grabbing the latest Fraglink… {}%",
                                    (done * 100 / t).min(100)
                                ),
                                _ => "Grabbing the latest Fraglink…".into(),
                            };
                            (msg, done, total.unwrap_or(0))
                        }
                        Progress::Checking => ("Checking the download…".into(), 1, 1),
                        Progress::Installing => ("Installing…".into(), 1, 1),
                    };
                    // stash message on the window text of the status label via a packed progress message
                    let wmsg = wide(&msg);
                    // We only post numbers; the UI will also set a canned phrase from progress kind.
                    let _ = wmsg;
                    unsafe {
                        // Store latest status by posting WM_PROG and using window text set in finish path.
                        PostMessageW(hwnd, WM_PROG, done as usize, total as isize);
                    }
                },
            });
            match result {
                Ok(r) => {
                    let signup = r.signup_url;
                    // leak a tiny box so the UI thread can read the URL
                    let boxed = Box::into_raw(Box::new(signup));
                    unsafe { PostMessageW(hwnd, WM_DONE, 1, boxed as isize) };
                }
                Err(e) => {
                    let boxed = Box::into_raw(Box::new(e));
                    unsafe { PostMessageW(hwnd, WM_DONE, 0, boxed as isize) };
                }
            }
        });
    }

    unsafe fn finish(hwnd: HWND, ok: i32, l: LPARAM) {
        let Some(s) = state_mut(hwnd) else { return };
        s.busy = false;
        if ok == 1 {
            let url = Box::from_raw(l as *mut String);
            s.signup_url = *url;
            s.screen = Screen::Account;
            s.status = "All set. Fraglink is on this PC.".into();
        } else {
            let err = Box::from_raw(l as *mut SetupError);
            s.status = err.user_message().to_string();
            s.error = Some(*err);
            s.screen = Screen::Error;
        }
        layout(hwnd);
        InvalidateRect(hwnd, null_mut(), 1);
    }

    unsafe fn open_app(hwnd: HWND) {
        let Some(s) = state_mut(hwnd) else { return };
        let exe = app_exe_in(&s.install_dir);
        let path = wide(&exe.to_string_lossy());
        let r = ShellExecuteW(
            hwnd,
            wide("open").as_ptr(),
            path.as_ptr(),
            null_mut(),
            null_mut(),
            SW_SHOW,
        );
        if (r as isize) <= 32 {
            let msg = wide("Fraglink is installed, but we couldn't open it from here. Look for it in the Start menu.");
            MessageBoxW(
                hwnd,
                msg.as_ptr(),
                wide("Fraglink Setup").as_ptr(),
                MB_OK | MB_ICONWARNING,
            );
            return;
        }
        DestroyWindow(hwnd);
    }

    unsafe fn open_signup(hwnd: HWND) {
        let Some(s) = state_mut(hwnd) else { return };
        let url = wide(&s.signup_url);
        ShellExecuteW(
            hwnd,
            wide("open").as_ptr(),
            url.as_ptr(),
            null_mut(),
            null_mut(),
            SW_SHOW,
        );
    }
}
