//! Build Windows input packets. Only the first key or mouse event in a fast
//! shortcut needs to be replayed. Its physical release passes through normally.
use crate::remap::{Action, Side};
use windows_sys::Win32::UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*};

fn key(vk: u16, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

pub fn replay(event: &KBDLLHOOKSTRUCT) -> INPUT {
    let vk = event.vkCode as u16;
    let mut flags = if event.flags & LLKHF_EXTENDED != 0 {
        KEYEVENTF_EXTENDEDKEY
    } else {
        0
    };
    // Preserve the physical key across keyboard layouts. Pause has a special scan sequence.
    if event.scanCode != 0 && vk != VK_PAUSE && vk != VK_SNAPSHOT {
        flags |= KEYEVENTF_SCANCODE;
    }
    key(vk, event.scanCode as u16, flags)
}

pub fn mouse(message: u32, data: u32) -> Option<INPUT> {
    let (flags, value) = match message {
        WM_LBUTTONDOWN => (MOUSEEVENTF_LEFTDOWN, 0),
        WM_RBUTTONDOWN => (MOUSEEVENTF_RIGHTDOWN, 0),
        WM_MBUTTONDOWN => (MOUSEEVENTF_MIDDLEDOWN, 0),
        WM_XBUTTONDOWN => (MOUSEEVENTF_XDOWN, data >> 16),
        WM_MOUSEWHEEL => (MOUSEEVENTF_WHEEL, (data as i32 >> 16) as u32),
        WM_MOUSEHWHEEL => (MOUSEEVENTF_HWHEEL, (data as i32 >> 16) as u32),
        _ => return None,
    };
    Some(INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                mouseData: value,
                ..Default::default()
            },
        },
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Release {
    Ctrl(Side),
    Esc,
    Caps,
}

impl Release {
    pub fn input(self) -> INPUT {
        match self {
            Self::Ctrl(Side::Left) => key(VK_LCONTROL, 0x1d, KEYEVENTF_KEYUP),
            Self::Ctrl(Side::Right) => {
                key(VK_RCONTROL, 0x1d, KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY)
            }
            Self::Esc => key(VK_ESCAPE, 1, KEYEVENTF_KEYUP),
            Self::Caps => key(VK_CAPITAL, 0x3a, KEYEVENTF_KEYUP),
        }
    }
}

#[derive(Default)]
pub struct Result {
    pub block: bool,
    pub failed_down: bool,
    pub retry: Option<Release>,
}

pub fn deliver(action: Action, trigger: Option<INPUT>, send: impl Fn(&[INPUT]) -> u32) -> Result {
    use Action::*;
    let mut result = Result {
        block: action != Pass,
        ..Default::default()
    };
    let ctrl = key(VK_LCONTROL, 0x1d, 0);
    match action {
        Pass | Block => (),
        CtrlDown => result.failed_down = send(&[ctrl]) == 0,
        CtrlThenInput => {
            if let Some(input) = trigger {
                let count = send(&[ctrl, input]);
                result.failed_down = count == 0;
                // If Windows rejected the replay, let the original event through.
                result.block = count == 2;
            }
        }
        CtrlUp(side) => {
            let release = Release::Ctrl(side);
            if send(&[release.input()]) == 0 {
                result.retry = Some(release);
            }
        }
        Escape => {
            if send(&[key(VK_ESCAPE, 1, 0), Release::Esc.input()]) == 1 {
                result.retry = Some(Release::Esc);
            }
        }
        ToggleCaps => match send(&[key(VK_CAPITAL, 0x3a, 0), Release::Caps.input()]) {
            // Nothing was sent: let the original Escape through instead.
            0 => {
                result.failed_down = true;
                result.block = false;
            }
            1 => result.retry = Some(Release::Caps),
            _ => (),
        },
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    // The captured batch puts Ctrl before an extended key and retains its scan code.
    #[test]
    fn ordered_keyboard_batch() {
        let arrow = replay(&KBDLLHOOKSTRUCT {
            vkCode: VK_RIGHT.into(),
            scanCode: 0x4d,
            flags: LLKHF_EXTENDED,
            ..Default::default()
        });
        let result = deliver(Action::CtrlThenInput, Some(arrow), |batch| unsafe {
            assert_eq!(batch.len(), 2);
            assert_eq!(batch[0].Anonymous.ki.wVk, VK_LCONTROL);
            assert_eq!(batch[0].Anonymous.ki.dwFlags, 0);
            assert_eq!(batch[1].Anonymous.ki.wScan, 0x4d);
            assert_eq!(
                batch[1].Anonymous.ki.dwFlags,
                KEYEVENTF_EXTENDEDKEY | KEYEVENTF_SCANCODE
            );
            2
        });
        assert!(result.block);
    }

    // Mouse motion never starts a chord. Signed scrolling and side buttons survive replay.
    #[test]
    fn mouse_shortcuts() {
        assert!(mouse(WM_MOUSEMOVE, 0).is_none());
        assert!(mouse(WM_LBUTTONUP, 0).is_none());
        for (msg, value, flag) in [
            (WM_MOUSEWHEEL, -120i32, MOUSEEVENTF_WHEEL),
            (WM_MOUSEHWHEEL, 120, MOUSEEVENTF_HWHEEL),
            (WM_XBUTTONDOWN, 2, MOUSEEVENTF_XDOWN),
            (WM_LBUTTONDOWN, 0, MOUSEEVENTF_LEFTDOWN),
        ] {
            let event = mouse(msg, (value as u32) << 16);
            let result = deliver(Action::CtrlThenInput, event, |batch| unsafe {
                assert_eq!(batch[0].Anonymous.ki.wVk, VK_LCONTROL);
                assert_eq!(batch[1].r#type, INPUT_MOUSE);
                assert_eq!(batch[1].Anonymous.mi.dwFlags, flag);
                assert_eq!(batch[1].Anonymous.mi.mouseData as i32, value);
                2
            });
            assert!(result.block);
        }
    }

    // Escape down and up are sent together, with recovery if only down succeeds.
    #[test]
    fn escape_batch() {
        let result = deliver(Action::Escape, None, |batch| unsafe {
            assert_eq!(batch[0].Anonymous.ki.wVk, VK_ESCAPE);
            assert_eq!(batch[0].Anonymous.ki.dwFlags, 0);
            assert_eq!(batch[1].Anonymous.ki.wVk, VK_ESCAPE);
            assert_eq!(batch[1].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
            1
        });
        assert_eq!(result.retry, Some(Release::Esc));
    }

    // Escape becomes one complete Caps Lock press, with recovery if only down succeeds.
    #[test]
    fn caps_toggle_batch() {
        let result = deliver(Action::ToggleCaps, None, |batch| unsafe {
            assert_eq!(batch.len(), 2);
            assert_eq!(batch[0].Anonymous.ki.wVk, VK_CAPITAL);
            assert_eq!(batch[0].Anonymous.ki.wScan, 0x3a);
            assert_eq!(batch[0].Anonymous.ki.dwFlags, 0);
            assert_eq!(batch[1].Anonymous.ki.wVk, VK_CAPITAL);
            assert_eq!(batch[1].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
            2
        });
        assert!(result.block && !result.failed_down && result.retry.is_none());
        let result = deliver(Action::ToggleCaps, None, |_| 1);
        assert!(result.block);
        assert_eq!(result.retry, Some(Release::Caps));
        // If Windows refuses it entirely, the user still gets their Escape.
        let result = deliver(Action::ToggleCaps, None, |_| 0);
        assert!(result.failed_down && !result.block && result.retry.is_none());
    }

    // A blocked SendInput must not swallow the user's original shortcut key.
    #[test]
    fn refused_input() {
        let r = deliver(Action::CtrlThenInput, mouse(WM_LBUTTONDOWN, 0), |_| 0);
        assert!(r.failed_down && !r.block);
        let r = deliver(Action::CtrlUp(Side::Right), None, |_| 0);
        assert_eq!(r.retry, Some(Release::Ctrl(Side::Right)));
    }
}
