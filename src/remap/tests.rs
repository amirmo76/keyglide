use super::{Action::*, Side::*, *};

fn pending() -> Remap {
    let mut m = Remap::default();
    assert_eq!(m.caps(true, 0, false), Block);
    m
}

// Each quick press produces one Escape on release, with no delayed action.
#[test]
fn taps() {
    let mut m = pending();
    assert_eq!(m.caps(false, 1, false), Escape);
    assert_eq!(m.caps(true, 2, false), Block);
    assert_eq!(m.caps(false, 3, false), Escape);
    assert_eq!(m.caps(false, 4, false), Block);
    assert_eq!(m.timer(500), Pass);
}

// Holding Caps produces one matched Ctrl pair even with auto-repeat.
#[test]
fn hold_and_repeats() {
    let mut m = pending();
    assert_eq!(m.caps(true, 50, false), Block);
    assert_eq!(m.timer(HOLD_MS - 1), Pass);
    assert_eq!(m.timer(HOLD_MS), CtrlDown);
    assert_eq!(m.caps(true, 400, false), Block);
    assert_eq!(m.timer(401), Pass);
    assert_eq!(m.chord(), Pass);
    assert_eq!(m.caps(false, 500, false), CtrlUp(Left));
}

// A busy Windows message loop cannot turn a long hold into Escape.
#[test]
fn late_timer() {
    assert_eq!(pending().caps(false, HOLD_MS, false), Block);
    assert_eq!(pending().caps(false, HOLD_MS - 1, false), Escape);
}

// A short press still works when the Windows millisecond counter wraps.
#[test]
fn tick_wrap() {
    let mut m = Remap::default();
    m.caps(true, u32::MAX - 10, false);
    assert_eq!(m.caps(false, 10, false), Escape);
}

// Only the first shortcut input needs to be replayed after Ctrl.
#[test]
fn quick_chord_and_repeats() {
    let mut m = pending();
    assert_eq!(m.chord(), CtrlThenInput);
    assert_eq!(m.chord(), Pass);
    assert_eq!(m.timer(HOLD_MS), Pass);
    assert_eq!(m.caps(false, 12, false), CtrlUp(Left));
}

// Modifier overlap must never produce a modified Escape.
#[test]
fn already_modified() {
    let mut m = Remap::default();
    m.caps(true, 0, true);
    assert_eq!(m.caps(false, 15, false), Block);
    assert_eq!(pending().caps(false, 15, true), Block);
}

// A physical Ctrl held before Caps must stay down after Caps goes up.
#[test]
fn physical_first() {
    for side in [Left, Right] {
        let mut m = Remap::default();
        assert_eq!(m.ctrl(side, true), Pass);
        m.caps(true, 0, true);
        assert_eq!(m.chord(), Pass);
        assert_eq!(m.caps(false, 40, true), Block);
        assert_eq!(m.ctrl(side, false), Pass);
    }
}

// If real Ctrl comes up first, Caps carries it to the end of the hold.
#[test]
fn physical_released_first() {
    for side in [Left, Right] {
        let mut m = pending();
        assert_eq!(m.ctrl(side, true), Pass);
        assert_eq!(m.ctrl(side, false), Block);
        assert_eq!(m.caps(false, 20, false), CtrlUp(side));
    }
}

// A new physical left Ctrl takes ownership of an existing synthetic left Ctrl.
#[test]
fn real_ctrl_takes_over() {
    let mut m = pending();
    assert_eq!(m.chord(), CtrlThenInput);
    assert_eq!(m.ctrl(Left, true), Pass);
    assert_eq!(m.caps(false, 30, true), Block);
    assert_eq!(m.ctrl(Left, false), Pass);
}

// A physical right Ctrl stays independent from Keyglide's left Ctrl.
#[test]
fn opposite_side() {
    let mut m = pending();
    m.chord();
    assert_eq!(m.ctrl(Right, true), Pass);
    assert_eq!(m.caps(false, 30, true), CtrlUp(Left));
    assert_eq!(m.ctrl(Right, false), Pass);
}

// Pausing or exiting releases owned Ctrl once, swallowing any leftover Caps repeats.
#[test]
fn cleanup() {
    let mut m = pending();
    m.chord();
    assert_eq!(m.pause(true), CtrlUp(Left));
    assert_eq!(m.pause(true), Block);
    assert_eq!(m.caps(true, 300, false), Block);
    assert_eq!(m.caps(false, 350, false), Block);
    assert_eq!(m.caps(true, 400, false), Pass);
    assert_eq!(m.pause(false), Block);
    assert_eq!(m.caps(false, 410, false), Pass);
}

// A fast pause/resume during a tap cancels the tap entirely.
#[test]
fn cancel_tap() {
    let mut m = pending();
    m.pause(true);
    m.pause(false);
    assert_eq!(m.caps(false, 100, false), Block);
    assert_eq!(m.timer(400), Pass);
}

// Failed injection cannot generate an unmatched Ctrl release or Escape.
#[test]
fn rejected_ctrl() {
    let mut m = pending();
    m.chord();
    m.failed_down();
    assert_eq!(m.caps(false, 10, false), Block);
}

// Each physical Escape press toggles Caps Lock exactly once, ignoring auto-repeat.
#[test]
fn esc_toggles_caps() {
    let mut m = Remap::default();
    assert_eq!(m.esc(true, false), ToggleCaps);
    assert_eq!(m.esc(true, false), Block);
    assert_eq!(m.esc(false, false), Block);
    assert_eq!(m.esc(true, false), ToggleCaps);
    assert_eq!(m.esc(false, false), Block);
    assert_eq!(m.esc(false, false), Pass);
    assert!(!m.pending());
}

// Escape shortcuts and paused presses keep the real key, repeats and release included.
#[test]
fn esc_native() {
    let mut m = Remap::default();
    assert_eq!(m.esc(true, true), Pass);
    assert_eq!(m.esc(true, false), Pass);
    assert_eq!(m.esc(false, false), Pass);
    m.pause(true);
    assert_eq!(m.esc(true, false), Pass);
    assert_eq!(m.esc(false, false), Pass);
    m.pause(false);
    assert_eq!(m.esc(true, false), ToggleCaps);
}

// An Escape already held at startup isn't toggled by its auto-repeat.
#[test]
fn esc_held_at_start() {
    let mut m = Remap::default();
    m.start(false, false, false, false, true);
    assert_eq!(m.esc(true, false), Pass);
    assert_eq!(m.esc(false, false), Pass);
    assert_eq!(m.esc(true, false), ToggleCaps);
}

// Caps+Esc is a quick Ctrl+Esc. Escape during a Ctrl hold is also left alone.
#[test]
fn esc_with_caps() {
    let mut m = pending();
    assert_eq!(m.esc(true, false), CtrlThenInput);
    assert_eq!(m.esc(true, true), Pass);
    assert_eq!(m.esc(false, true), Pass);
    assert_eq!(m.esc(true, true), Pass);
    assert_eq!(m.esc(false, true), Pass);
    assert_eq!(m.caps(false, 30, false), CtrlUp(Left));

    let mut m = pending();
    assert_eq!(m.timer(HOLD_MS), CtrlDown);
    assert_eq!(m.esc(true, false), Pass);
    assert_eq!(m.esc(false, false), Pass);
    assert_eq!(m.caps(false, 400, false), CtrlUp(Left));
}

// Pausing mid-press still swallows the rest of a toggled Escape press.
#[test]
fn esc_pause_mid_press() {
    let mut m = Remap::default();
    assert_eq!(m.esc(true, false), ToggleCaps);
    assert_eq!(m.pause(true), Block);
    assert_eq!(m.esc(true, false), Block);
    assert_eq!(m.esc(false, false), Block);
    assert_eq!(m.esc(true, false), Pass);
}

// If Windows refuses the Caps Lock press, the real Escape goes through untouched.
#[test]
fn esc_rejected_toggle() {
    let mut m = Remap::default();
    assert_eq!(m.esc(true, false), ToggleCaps);
    m.failed_toggle();
    assert_eq!(m.esc(true, false), Pass);
    assert_eq!(m.esc(false, false), Pass);
    assert_eq!(m.esc(true, false), ToggleCaps);
}
