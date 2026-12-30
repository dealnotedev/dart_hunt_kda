use crate::{
    banner::{Banner, Language},
    highlights::Status,
    tracker::{self, Detection, Mode, Snapshot},
};
use std::{
    cell::{Cell, RefCell},
    io,
    mem::size_of,
    path::PathBuf,
    ptr::{null, null_mut, without_provenance},
    sync::mpsc,
    thread,
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::{
                DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
                DwmSetWindowAttribute,
            },
            Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT},
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::*,
            Shell::{
                NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
                Shell_NotifyIconW,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

const CLASS_NAME: PCWSTR = w!("HuntStatsBanner");
const TRAY_MESSAGE: u32 = WM_APP + 1;
const UPDATE: u32 = WM_APP + 2;
const ANIMATE: usize = 1;

// All window state stays on the message-loop thread. The tracker only posts
// wakeups, never pointers to Rust objects, across the Win32 message boundary.
thread_local! {
    static BANNER: RefCell<Banner> = RefCell::new(Banner::default());
    static UPDATES: RefCell<Option<mpsc::Receiver<tracker::Snapshot>>> = const { RefCell::new(None) };
    static HAS_TRAY: Cell<bool> = const { Cell::new(false) };
    static TASKBAR_CREATED: u32 = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub fn error(message: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(message).as_ptr(),
            w!("Hunt: Stats"),
            MB_ICONERROR,
        );
    }
}

pub fn run(silent: bool, path: Option<PathBuf>, mode: Mode) -> io::Result<()> {
    if mode == Mode::NoOverlay {
        BANNER.with_borrow_mut(|banner| {
            banner.data.no_overlay = true;
            banner.data.highlights = Detection::Direct(Status::Waiting);
        });
    }
    let (hwnd, _class) = create_window()?;
    update_tray(hwnd, NIM_ADD);
    if !silent || !HAS_TRAY.get() {
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
        }
    }

    let (stop, shutdown) = mpsc::channel();
    let (tx, rx) = mpsc::channel();
    UPDATES.set(Some(rx));
    let handle = hwnd as usize;
    let tracker = thread::spawn(move || {
        tracker::watch(path, mode, shutdown, |snapshot| {
            if tx.send(snapshot).is_ok() {
                // Posting to a window that is already closed just fails.
                unsafe {
                    PostMessageW(handle as HWND, UPDATE, 0, 0);
                }
            }
        });
    });

    let mut msg = MSG::default();
    let result = loop {
        match unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } {
            -1 => break Err(io::Error::last_os_error()),
            0 => break Ok(()),
            _ => unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            },
        }
    };
    // WM_QUIT may also come from outside the normal tray Exit command.
    unsafe {
        if IsWindow(hwnd) != 0 {
            DestroyWindow(hwnd);
        }
    }
    drop(stop);
    UPDATES.take();
    let _ = tracker.join();
    result
}

fn initial_size(dpi: u32) -> POINT {
    POINT {
        x: (368 * dpi / 96) as i32,
        y: (56 * dpi / 96) as i32,
    }
}

struct BannerClass {
    atom: u16,
    small_icon: HICON,
}

impl Drop for BannerClass {
    fn drop(&mut self) {
        // The tray and window borrow the small icon until the window is destroyed.
        unsafe {
            if self.atom != 0 {
                UnregisterClassW(CLASS_NAME, GetModuleHandleW(null()));
            }
            if !self.small_icon.is_null() {
                DestroyIcon(self.small_icon);
            }
        }
    }
}

fn create_window() -> io::Result<(HWND, BannerClass)> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(null());
        let dpi = GetDpiForSystem();
        // Avoid LR_SHARED, whose cache can return the large icon for both sizes.
        let mut registration = BannerClass {
            atom: 0,
            small_icon: LoadImageW(
                instance,
                without_provenance(1),
                IMAGE_ICON,
                GetSystemMetricsForDpi(SM_CXSMICON, dpi),
                GetSystemMetricsForDpi(SM_CYSMICON, dpi),
                LR_DEFAULTCOLOR,
            ),
        };
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpszClassName: CLASS_NAME,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hIcon: LoadIconW(instance, without_provenance(1)),
            hIconSm: registration.small_icon,
            style: CS_HREDRAW | CS_VREDRAW,
            ..Default::default()
        };
        registration.atom = RegisterClassExW(&class);
        if registration.atom == 0 {
            return Err(io::Error::last_os_error());
        }

        let mut area = RECT::default();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut area).cast(), 0);
        let size = initial_size(dpi);
        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW,
            class.lpszClassName,
            w!("hunt_stats"),
            WS_OVERLAPPEDWINDOW & !WS_MAXIMIZEBOX,
            (area.left + area.right - size.x) / 2,
            (area.top + area.bottom - size.y) / 2,
            size.x,
            size.y,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        // Keep native sizing and let DWM clip the full-client banner on Windows 11.
        // Older versions ignore these two optional attributes.
        for (attribute, value) in [
            (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND as u32),
            (DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE),
        ] {
            DwmSetWindowAttribute(
                hwnd,
                attribute as u32,
                (&raw const value).cast(),
                size_of::<u32>() as u32,
            );
        }
        SetWindowPos(
            hwnd,
            null_mut(),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        Ok((hwnd, registration))
    }
}

fn tray_text(data: &Snapshot, lang: Language) -> String {
    let obs = if data.obs_online {
        "127.0.0.1:4080"
    } else {
        lang.text("unavailable", "недоступний")
    };
    let (source, kd) = match data.highlights {
        Detection::Waiting => ("NVIDIA", lang.text("waiting for K/D", "очікування K/D")),
        Detection::Observed => ("NVIDIA", lang.text("K/D received", "K/D отримано")),
        Detection::Direct(status) => (
            lang.text("Direct", "Напряму"),
            match status {
                Status::Waiting => lang.text("waiting for Hunt", "очікування Hunt"),
                Status::Joined => lang.text(
                    "client joined, waiting for SDK",
                    "клієнт приєднався, очікування SDK",
                ),
                Status::Connected => lang.text("SDK connected", "SDK підключено"),
                Status::Partial => lang.text(
                    "missing kill or down type",
                    "бракує типу вбивства або падіння",
                ),
                Status::Ready => {
                    lang.text("both K/D types registered", "обидва типи K/D зареєстровано")
                }
                Status::InGroup => lang.text(
                    "group open, waiting for K/D",
                    "групу відкрито, очікування K/D",
                ),
                Status::Live => lang.text("live K/D received", "отримано події K/D"),
                Status::Busy => lang.text(
                    "pipe busy or access denied",
                    "канал зайнятий або доступ заборонено",
                ),
                Status::Unavailable => lang.text("cannot open pipe", "не вдалося відкрити канал"),
                Status::Unsupported => lang.text("unsupported SDK data", "непідтримувані дані SDK"),
                Status::Rejected => {
                    lang.text("Hunt SDK session rejected", "сеанс SDK Hunt відхилено")
                }
                Status::Incompatible => {
                    lang.text("unsupported SDK version", "версія SDK не підтримується")
                }
                Status::Encrypted => lang.text(
                    "encrypted messages unsupported",
                    "зашифровані дані не підтримуються",
                ),
                Status::MissingGroup => {
                    lang.text("event without an open group", "подія без відкритої групи")
                }
                Status::MissingType => {
                    lang.text("event type not registered", "тип події не зареєстровано")
                }
                Status::PidMismatch => lang.text(
                    "SDK and pipe PIDs differ",
                    "PID SDK відрізняється від PID клієнта",
                ),
            },
        ),
    };
    if data.no_overlay {
        let mode = lang.text("No overlay", "Без оверлею");
        return format!("Hunt: Stats · {mode}\n{kd}\nOBS · {obs}");
    }
    let log = if data.tracking {
        lang.text("reading", "читання")
    } else {
        lang.text("waiting", "очікування")
    };
    format!("Hunt: Stats\n{source} · {kd}\nGame.log · {log}\nOBS · {obs}")
}

fn update_tray(hwnd: HWND, operation: u32) {
    let tip = BANNER.with_borrow(|b| tray_text(&b.data, Language::system()));
    unsafe {
        let mut icon = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_TIP,
            ..Default::default()
        };
        if operation == NIM_ADD {
            let instance = GetModuleHandleW(null());
            let mut class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                ..Default::default()
            };
            GetClassInfoExW(instance, CLASS_NAME, &mut class);
            icon.uFlags |= NIF_MESSAGE | NIF_ICON;
            icon.uCallbackMessage = TRAY_MESSAGE;
            icon.hIcon = if class.hIconSm.is_null() {
                LoadIconW(instance, without_provenance(1))
            } else {
                class.hIconSm
            };
        }
        let capacity = icon.szTip.len() - 1;
        for (dest, c) in icon.szTip.iter_mut().zip(tip.encode_utf16().take(capacity)) {
            *dest = c;
        }
        let ok = Shell_NotifyIconW(operation, &icon) != 0;
        if operation == NIM_ADD {
            HAS_TRAY.set(ok);
        }
    }
}

fn show(hwnd: HWND) {
    unsafe {
        ShowWindow(
            hwnd,
            if IsIconic(hwnd) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            },
        );
        SetForegroundWindow(hwnd);
    }
}

fn menu(hwnd: HWND) {
    let lang = Language::system();
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let mut cursor = POINT::default();
        GetCursorPos(&mut cursor);
        AppendMenuW(
            menu,
            MF_STRING,
            1,
            wide(lang.text("Show", "Показати")).as_ptr(),
        );
        if HAS_TRAY.get() && IsWindowVisible(hwnd) != 0 {
            AppendMenuW(
                menu,
                MF_STRING,
                2,
                wide(lang.text("Hide", "Сховати")).as_ptr(),
            );
        }
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(
            menu,
            MF_STRING,
            3,
            wide(lang.text("Exit", "Вийти")).as_ptr(),
        );
        SetForegroundWindow(hwnd);
        let item = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            cursor.x,
            cursor.y,
            0,
            hwnd,
            null(),
        );
        DestroyMenu(menu);
        PostMessageW(hwnd, WM_NULL, 0, 0);
        match item {
            1 => show(hwnd),
            2 => {
                ShowWindow(hwnd, SW_HIDE);
            }
            3 => {
                DestroyWindow(hwnd);
            }
            _ => {}
        }
    }
}

fn hit_test(hwnd: HWND, pos: LPARAM) -> u32 {
    let x = pos as i16 as i32;
    let y = (pos >> 16) as i16 as i32;
    let mut rect = RECT::default();
    let border = unsafe {
        GetWindowRect(hwnd, &mut rect);
        (4 * GetDpiForWindow(hwnd) / 96) as i32
    };
    let left = x < rect.left + border;
    let right = x >= rect.right - border;
    let top = y < rect.top + border;
    let bottom = y >= rect.bottom - border;
    match (left, right, top, bottom) {
        (true, _, true, _) => HTTOPLEFT,
        (true, _, _, true) => HTBOTTOMLEFT,
        (_, true, true, _) => HTTOPRIGHT,
        (_, true, _, true) => HTBOTTOMRIGHT,
        (true, ..) => HTLEFT,
        (_, true, ..) => HTRIGHT,
        (_, _, true, _) => HTTOP,
        (_, _, _, true) => HTBOTTOM,
        _ => HTCAPTION,
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: USER32 supplies a live window and message-specific pointers, used
    // only in their corresponding handlers and never retained beyond this call.
    unsafe {
        match msg {
            WM_NCCALCSIZE => return 0,
            // The banner fills the entire window. Let activation proceed without
            // DefWindowProc painting a sizing frame over the client pixels.
            WM_NCACTIVATE => return DefWindowProcW(hwnd, msg, w, -1),
            // Win32 runs nested message loops during dragging and popup menus.
            // Keep updates here so those loops also refresh the banner.
            UPDATE => {
                let latest = UPDATES.with_borrow(|rx| rx.as_ref()?.try_iter().last());
                if let Some(data) = latest {
                    let visible = IsWindowVisible(hwnd) != 0;
                    let animate = BANNER.with_borrow_mut(|b| {
                        b.update(data, visible);
                        b.animating()
                    });
                    if HAS_TRAY.get() {
                        update_tray(hwnd, NIM_MODIFY);
                    }
                    if animate {
                        SetTimer(hwnd, ANIMATE, 16, None);
                    }
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            WM_NCHITTEST => return hit_test(hwnd, l) as LRESULT,
            WM_GETMINMAXINFO => {
                (*(l as *mut MINMAXINFO)).ptMinTrackSize = initial_size(GetDpiForWindow(hwnd));
            }
            WM_DPICHANGED => {
                let rect = *(l as *const RECT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                InvalidateRect(hwnd, null(), 0);
            }
            WM_PAINT | WM_PRINTCLIENT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = if msg == WM_PRINTCLIENT {
                    w as _
                } else {
                    BeginPaint(hwnd, &mut ps)
                };
                let mut rect = RECT::default();
                GetClientRect(hwnd, &mut rect);
                if !dc.is_null() && rect.right > 0 && rect.bottom > 0 {
                    BANNER.with_borrow(|banner| banner.paint(dc, rect, GetDpiForWindow(hwnd)));
                }
                if msg == WM_PAINT {
                    EndPaint(hwnd, &ps);
                }
            }
            WM_TIMER if w == ANIMATE => {
                if !BANNER.with_borrow(Banner::animating) {
                    KillTimer(hwnd, ANIMATE);
                }
                InvalidateRect(hwnd, null(), 0);
            }
            WM_NCRBUTTONUP | WM_RBUTTONUP => menu(hwnd),
            TRAY_MESSAGE => match l as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => show(hwnd),
                WM_RBUTTONUP => menu(hwnd),
                _ => {}
            },
            WM_CLOSE if HAS_TRAY.get() => {
                ShowWindow(hwnd, SW_HIDE);
            }
            WM_DESTROY => {
                update_tray(hwnd, NIM_DELETE);
                PostQuitMessage(0);
            }
            _ if msg != 0 && msg == TASKBAR_CREATED.with(|id| *id) => {
                update_tray(hwnd, NIM_ADD);
                if !HAS_TRAY.get() {
                    ShowWindow(hwnd, SW_SHOW);
                }
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_separates_log_tracking_from_no_overlay() {
        let mut data = Snapshot {
            no_overlay: true,
            highlights: Detection::Direct(Status::InGroup),
            obs_online: true,
            ..Snapshot::default()
        };
        for lang in [Language::English, Language::Ukrainian] {
            let tip = tray_text(&data, lang);
            assert!(tip.contains(lang.text("group open", "групу відкрито")));
            assert!(tip.contains("127.0.0.1:4080"));
            assert!(!tip.contains("Game.log"));
            assert!(tip.encode_utf16().count() < NOTIFYICONDATAW::default().szTip.len());
        }
        data.no_overlay = false;
        assert!(tray_text(&data, Language::English).contains("Game.log"));
    }
}
