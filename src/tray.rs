use crate::hooks::Worker;
use std::{
    cell::{Cell, RefCell},
    io,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        System::{LibraryLoader::GetModuleHandleW, RemoteDesktop::*, Threading::CreateMutexW},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::w,
};

const CALLBACK: u32 = WM_APP + 1;
const TOGGLE: usize = 1;
const EXIT: usize = 2;
const CLASS: *const u16 = w!("Keyglide.Tray");

thread_local! {
    static WORKER: RefCell<Option<Worker>> = const { RefCell::new(None) };
    static PAUSED: Cell<bool> = const { Cell::new(false) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
}

pub fn show_error(error: &io::Error) {
    let message: Vec<_> = format!("Keyglide stopped.\n\n{error}\0")
        .encode_utf16()
        .collect();
    unsafe {
        MessageBoxW(null_mut(), message.as_ptr(), w!("Keyglide"), MB_ICONERROR);
    }
}

fn notify(hwnd: HWND, op: u32) -> bool {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    };
    unsafe {
        if op != NIM_DELETE {
            data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            data.uCallbackMessage = CALLBACK;
            let size = GetSystemMetrics(SM_CXSMICON);
            data.hIcon = LoadImageW(
                GetModuleHandleW(null()),
                // MAKEINTRESOURCEW(1) identifies the icon embedded by build.rs.
                std::ptr::without_provenance(1),
                IMAGE_ICON,
                size,
                size,
                LR_SHARED,
            );
            if data.hIcon.is_null() {
                return false;
            }
            let tip = if PAUSED.get() {
                "Keyglide - Paused"
            } else {
                "Keyglide - Caps: tap Esc, hold Ctrl. Esc: Caps Lock"
            };
            for (unit, ch) in data.szTip.iter_mut().zip(tip.encode_utf16()) {
                *unit = ch;
            }
        }
        Shell_NotifyIconW(op, &data) != 0
    }
}

fn menu(paused: bool) -> HMENU {
    unsafe {
        let menu = CreatePopupMenu();
        if !menu.is_null() {
            let label = if paused { w!("&Resume") } else { w!("&Pause") };
            AppendMenuW(menu, MF_STRING, TOGGLE, label);
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, EXIT, w!("E&xit"));
        }
        menu
    }
}

fn set_mode(paused: bool, reset: bool) {
    WORKER.with_borrow(|worker| {
        if let Some(worker) = worker
            && !worker.mode(paused, reset)
        {
            unsafe {
                PostQuitMessage(1);
            }
        }
    });
}

fn popup(hwnd: HWND) {
    unsafe {
        let menu = menu(PAUSED.get());
        if menu.is_null() {
            return;
        }
        let mut point = POINT::default();
        GetCursorPos(&mut point);
        SetForegroundWindow(hwnd);
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            point.x,
            point.y,
            0,
            hwnd,
            null(),
        );
        DestroyMenu(menu);
        PostMessageW(hwnd, WM_NULL, 0, 0);
        match choice as usize {
            TOGGLE => {
                PAUSED.set(!PAUSED.get());
                set_mode(PAUSED.get(), false);
                if !notify(hwnd, NIM_MODIFY) && !notify(hwnd, NIM_ADD) {
                    PostQuitMessage(1);
                }
            }
            EXIT => PostQuitMessage(0),
            _ => (),
        }
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            CALLBACK if matches!(lp as u32, WM_RBUTTONUP | WM_LBUTTONUP | WM_CONTEXTMENU) => {
                popup(hwnd)
            }
            WM_CLOSE => PostQuitMessage(0),
            WM_ENDSESSION if wp != 0 => {
                WORKER.take();
                PostQuitMessage(0);
            }
            WM_WTSSESSION_CHANGE => match wp as u32 {
                WTS_SESSION_LOCK => set_mode(true, false),
                WTS_SESSION_UNLOCK => set_mode(PAUSED.get(), true),
                _ => (),
            },
            WM_POWERBROADCAST => {
                match wp as u32 {
                    PBT_APMSUSPEND => set_mode(true, false),
                    PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => set_mode(PAUSED.get(), true),
                    _ => (),
                }
                return 1;
            }
            id if id != 0 && id == TASKBAR_CREATED.get() => {
                if !notify(hwnd, NIM_ADD) && !notify(hwnd, NIM_MODIFY) {
                    PostQuitMessage(1);
                }
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        0
    }
}

fn window() -> io::Result<HWND> {
    unsafe {
        TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: GetModuleHandleW(null()),
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(io::Error::last_os_error());
        }
        // A hidden top-level window receives taskbar restart and power broadcasts.
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CLASS,
            w!("Keyglide"),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            class.hInstance,
            null(),
        );
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
        Ok(hwnd)
    }
}

fn messages(hwnd: HWND) -> io::Result<()> {
    if !notify(hwnd, NIM_ADD) {
        return Err(io::Error::other("Couldn't add the notification icon."));
    }
    WORKER.set(Some(Worker::start(false)?));
    let mut msg = MSG::default();
    unsafe {
        loop {
            match GetMessageW(&mut msg, null_mut(), 0, 0) {
                -1 => return Err(io::Error::last_os_error()),
                0 if msg.wParam != 0 => {
                    return Err(io::Error::other("Lost the tray icon or input thread."));
                }
                0 => return Ok(()),
                _ => {
                    DispatchMessageW(&msg);
                }
            }
        }
    }
}

pub fn run() -> io::Result<()> {
    unsafe {
        let mutex = CreateMutexW(null(), 0, w!("Local\\Keyglide.SingleInstance"));
        if mutex.is_null() {
            return Err(io::Error::last_os_error());
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(mutex);
            return Ok(());
        }
        let hwnd = window()?;
        let result = messages(hwnd);
        WORKER.take();
        notify(hwnd, NIM_DELETE);
        WTSUnRegisterSessionNotification(hwnd);
        DestroyWindow(hwnd);
        CloseHandle(mutex);
        result
    }
}

// Exercise the actual Windows shell and install both hooks in pass-through mode.
#[test]
#[ignore = "requires an interactive Windows session and briefly shows a paused tray icon"]
fn windows_smoke() {
    PAUSED.set(true);
    let hwnd = window().unwrap();
    unsafe {
        for (paused, label) in [(false, "&Pause"), (true, "&Resume")] {
            let popup = menu(paused);
            assert!(!popup.is_null());
            assert_eq!(GetMenuItemCount(popup), 3);
            assert_eq!(GetMenuItemID(popup, 2), EXIT as u32);
            let mut buf = [0; 32];
            let len = GetMenuStringW(popup, 0, buf.as_mut_ptr(), 32, MF_BYPOSITION);
            assert_eq!(String::from_utf16_lossy(&buf[..len as usize]), label);
            DestroyMenu(popup);
        }
        let worker = Worker::start(true).unwrap();
        assert!(worker.mode(true, false));
        assert!(notify(hwnd, NIM_ADD));
        let modified = notify(hwnd, NIM_MODIFY);
        let deleted = notify(hwnd, NIM_DELETE);
        drop(worker);
        WTSUnRegisterSessionNotification(hwnd);
        DestroyWindow(hwnd);
        assert!(modified && deleted);
    }
}
