//! The hooks and timer share a dedicated message loop. Slow shell operations
//! (for example, Explorer restarting) can't block it.
use crate::{
    input::{self, Release},
    remap::{Action, Remap, Side},
};
use std::{
    cell::Cell,
    io,
    ptr::{null, null_mut},
    sync::mpsc,
    thread,
};
use windows_sys::Win32::{
    Foundation::*,
    System::{
        LibraryLoader::GetModuleHandleW, SystemInformation::GetTickCount,
        Threading::GetCurrentThreadId,
    },
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

thread_local! {
    static STATE: Cell<Remap> = Cell::new(Remap::default());
    static TIMER: Cell<usize> = const { Cell::new(0) };
    static RETRY: Cell<Option<Release>> = const { Cell::new(None) };
}

fn pressed(vk: u16) -> bool {
    unsafe { GetAsyncKeyState(vk as i32) < 0 }
}

#[cfg(not(test))]
fn send(events: &[INPUT]) -> u32 {
    unsafe {
        SendInput(
            events.len() as u32,
            events.as_ptr(),
            size_of::<INPUT>() as i32,
        )
    }
}

// Even tests of the full callback path can never type into a user's window.
#[cfg(test)]
thread_local! {
    static OUTPUT: std::cell::RefCell<Vec<INPUT>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn send(events: &[INPUT]) -> u32 {
    OUTPUT.with_borrow_mut(|out| out.extend_from_slice(events));
    events.len() as u32
}

fn retry_release() {
    if let Some(up) = RETRY.get()
        && send(&[up.input()]) == 1
    {
        RETRY.set(None);
    }
}

fn update_timer() {
    let needed = STATE.get().pending() || RETRY.get().is_some();
    let timer = TIMER.get();
    // Windows timers are approximate. The state machine checks elapsed time.
    unsafe {
        if needed && timer == 0 {
            TIMER.set(SetTimer(null_mut(), 0, 10, None));
        } else if !needed && timer != 0 {
            KillTimer(null_mut(), timer);
            TIMER.set(0);
        }
    }
}

fn apply(change: impl FnOnce(&mut Remap) -> Action, trigger: Option<INPUT>) -> bool {
    let mut state = STATE.get();
    let action = change(&mut state);
    STATE.set(state);
    if action == Action::Pass {
        return false;
    }
    // SendInput can re-enter a hook. State is committed before calling Windows.
    let result = input::deliver(action, trigger, send);
    if result.failed_down {
        let mut state = STATE.get();
        if action == Action::ToggleCaps {
            state.failed_toggle();
        } else {
            state.failed_down();
        }
        STATE.set(state);
    }
    if let Some(up) = result.retry {
        RETRY.set(Some(up));
        retry_release();
    }
    update_timer();
    result.block
}

fn keyboard(event: &KBDLLHOOKSTRUCT) -> bool {
    if event.flags & LLKHF_INJECTED != 0 {
        return false;
    }
    let down = event.flags & LLKHF_UP == 0;
    let vk = event.vkCode as u16;

    // A physical press takes over a release that Windows previously refused.
    let mut took_over = false;
    if let Some(up) = RETRY.get() {
        let matching = match up {
            Release::Esc => Some(VK_ESCAPE),
            Release::Ctrl(Side::Left) => Some(VK_LCONTROL),
            Release::Ctrl(Side::Right) => Some(VK_RCONTROL),
            // Physical Caps is remapped, so it can't release a stuck Caps Lock.
            Release::Caps => None,
        };
        if Some(vk) == matching {
            took_over = true;
            RETRY.set(None);
            update_timer();
        } else {
            retry_release();
        }
    }

    match vk {
        VK_CAPITAL => {
            let modified = [
                VK_SHIFT,
                VK_MENU,
                VK_CONTROL,
                VK_LWIN,
                VK_RWIN,
                VK_ESCAPE,
                VK_LBUTTON,
                VK_RBUTTON,
                VK_MBUTTON,
                VK_XBUTTON1,
                VK_XBUTTON2,
            ]
            .into_iter()
            .any(pressed)
                || RETRY.get().is_some();
            apply(|s| s.caps(down, event.time, modified), None)
        }
        VK_ESCAPE => {
            // Keep shortcuts such as Ctrl+Shift+Esc, Alt+Esc and Win+Esc. A real
            // Escape that takes over a stuck injected one must reach Windows.
            let modified = [VK_SHIFT, VK_MENU, VK_CONTROL, VK_LWIN, VK_RWIN]
                .into_iter()
                .any(pressed)
                || took_over;
            apply(|s| s.esc(down, modified), Some(input::replay(event)))
        }
        VK_LCONTROL | VK_RCONTROL => {
            let side = if vk == VK_LCONTROL {
                Side::Left
            } else {
                Side::Right
            };
            let block = apply(|s| s.ctrl(side, down), None);
            update_timer();
            block
        }
        _ if down && STATE.get().pending() => apply(Remap::chord, Some(input::replay(event))),
        _ => false,
    }
}

unsafe extern "system" fn key_proc(code: i32, msg: WPARAM, data: LPARAM) -> LRESULT {
    // Windows guarantees a KBDLLHOOKSTRUCT pointer only for HC_ACTION.
    unsafe {
        if code == HC_ACTION as i32 && keyboard(&*(data as *const KBDLLHOOKSTRUCT)) {
            return 1;
        }
        CallNextHookEx(null_mut(), code, msg, data)
    }
}

unsafe extern "system" fn mouse_proc(code: i32, msg: WPARAM, data: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 && STATE.get().pending() {
            let event = &*(data as *const MSLLHOOKSTRUCT);
            if event.flags & LLMHF_INJECTED == 0
                && let Some(input) = input::mouse(msg as u32, event.mouseData)
                && apply(Remap::chord, Some(input))
            {
                return 1;
            }
        }
        CallNextHookEx(null_mut(), code, msg, data)
    }
}

fn initialize(paused: bool) {
    let mut state = Remap::default();
    state.start(
        paused,
        pressed(VK_LCONTROL),
        pressed(VK_RCONTROL),
        pressed(VK_CAPITAL),
        pressed(VK_ESCAPE),
    );
    STATE.set(state);
}

struct Hook(HHOOK);

impl Hook {
    fn install(kind: WINDOWS_HOOK_ID, callback: HOOKPROC) -> io::Result<Self> {
        let hook = unsafe { SetWindowsHookExW(kind, callback, GetModuleHandleW(null()), 0) };
        if hook.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(hook))
        }
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        unsafe {
            UnhookWindowsHookEx(self.0);
        }
    }
}

const MODE: u32 = WM_APP + 2;
const RESET: u32 = WM_APP + 3;

pub struct Worker {
    id: u32,
    thread: Option<thread::JoinHandle<()>>,
}

impl Worker {
    pub fn start(paused: bool) -> io::Result<Self> {
        let (tx, rx) = mpsc::channel::<io::Result<u32>>();
        let thread = thread::Builder::new().name("input".into()).spawn(move || {
            initialize(paused);
            let hooks = (|| {
                let mouse = Hook::install(WH_MOUSE_LL, Some(mouse_proc))?;
                let keys = Hook::install(WH_KEYBOARD_LL, Some(key_proc))?;
                Ok((mouse, keys))
            })();
            let _hooks = match hooks {
                Ok(pair) => pair,
                Err(e) => {
                    let _ = tx.send(Err(e));
                    return;
                }
            };
            let mut msg = MSG::default();
            unsafe {
                // Ensure the thread's message queue exists before publishing its ID.
                PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
                if tx.send(Ok(GetCurrentThreadId())).is_err() {
                    return;
                }
                while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                    match msg.message {
                        WM_TIMER if msg.wParam == TIMER.get() => {
                            retry_release();
                            apply(|s| s.timer(GetTickCount()), None);
                            update_timer();
                        }
                        MODE => {
                            apply(|s| s.pause(msg.wParam != 0), None);
                        }
                        RESET => {
                            apply(|s| s.pause(true), None);
                            retry_release();
                            initialize(msg.wParam != 0);
                        }
                        _ => {
                            DispatchMessageW(&msg);
                        }
                    }
                }
                apply(|s| s.pause(true), None);
                retry_release();
            }
        })?;
        let id = rx
            .recv()
            .map_err(|_| io::Error::other("Input thread stopped"))??;
        Ok(Self {
            id,
            thread: Some(thread),
        })
    }

    pub fn mode(&self, paused: bool, reset: bool) -> bool {
        unsafe {
            PostThreadMessageW(
                self.id,
                if reset { RESET } else { MODE },
                paused as usize,
                0,
            ) != 0
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        unsafe {
            PostThreadMessageW(self.id, WM_QUIT, 0, 0);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

// Simulate a 5 ms chord through the actual hook logic, including repeats,
// an unrelated key release and the injected Ctrl coming back to the hook.
#[test]
fn callback_sequence() {
    let key = |vk: u16, flags, time| {
        keyboard(&KBDLLHOOKSTRUCT {
            vkCode: vk.into(),
            flags,
            time,
            ..Default::default()
        })
    };
    STATE.set(Remap::default());
    assert!(key(VK_CAPITAL, 0, 100));
    assert_ne!(TIMER.get(), 0);
    assert!(!key(VK_A, LLKHF_UP, 101));
    assert!(!key(VK_LCONTROL, LLKHF_INJECTED, 102));
    assert!(key(VK_C, 0, 105));
    assert_eq!(TIMER.get(), 0);
    assert!(!key(VK_C, 0, 106));
    assert!(!key(VK_C, LLKHF_UP, 107));
    assert!(key(VK_CAPITAL, LLKHF_UP, 108));
    let keys: Vec<_> = OUTPUT
        .take()
        .into_iter()
        .map(|event| unsafe { (event.Anonymous.ki.wVk, event.Anonymous.ki.dwFlags) })
        .collect();
    assert_eq!(
        keys,
        [(VK_LCONTROL, 0), (VK_C, 0), (VK_LCONTROL, KEYEVENTF_KEYUP)]
    );
}

// Escape toggles Caps Lock through the actual hook logic: one injected Caps Lock
// press per physical press, with repeats and the release swallowed. Keyglide's
// own injected Escape (from a Caps tap) is never turned back into Caps Lock.
#[test]
fn escape_callback() {
    let key = |vk: u16, flags, time| {
        keyboard(&KBDLLHOOKSTRUCT {
            vkCode: vk.into(),
            flags,
            time,
            ..Default::default()
        })
    };
    let output = || -> Vec<_> {
        OUTPUT
            .take()
            .into_iter()
            .map(|event| unsafe { (event.Anonymous.ki.wVk, event.Anonymous.ki.dwFlags) })
            .collect()
    };
    STATE.set(Remap::default());
    RETRY.set(None);
    OUTPUT.take();
    assert!(key(VK_ESCAPE, 0, 100));
    assert!(key(VK_ESCAPE, 0, 130));
    assert!(key(VK_ESCAPE, LLKHF_UP, 140));
    assert!(!key(VK_CAPITAL, LLKHF_INJECTED, 101));
    assert!(!key(VK_ESCAPE, LLKHF_INJECTED, 150));
    assert!(!key(VK_ESCAPE, LLKHF_INJECTED | LLKHF_UP, 151));
    assert_eq!(output(), [(VK_CAPITAL, 0), (VK_CAPITAL, KEYEVENTF_KEYUP)]);
    assert_eq!(TIMER.get(), 0);

    // Caps+Esc stays a quick Ctrl+Esc and doesn't toggle Caps Lock.
    assert!(key(VK_CAPITAL, 0, 200));
    assert!(key(VK_ESCAPE, 0, 205));
    assert!(!key(VK_ESCAPE, LLKHF_UP, 210));
    assert!(key(VK_CAPITAL, LLKHF_UP, 215));
    assert_eq!(
        output(),
        [
            (VK_LCONTROL, 0),
            (VK_ESCAPE, 0),
            (VK_LCONTROL, KEYEVENTF_KEYUP)
        ]
    );

    // When paused, Escape is just Escape.
    apply(|s| s.pause(true), None);
    assert!(!key(VK_ESCAPE, 0, 300));
    assert!(!key(VK_ESCAPE, LLKHF_UP, 310));
    assert!(output().is_empty());
}
