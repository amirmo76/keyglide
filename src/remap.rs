//! Pure decisions. No timers, Windows calls or input injection here.

pub const HOLD_MS: u32 = 180;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Pass,
    Block,
    Escape,
    CtrlDown,
    // Suppress the original and submit both events in one ordered batch.
    CtrlThenInput,
    CtrlUp(Side),
    // Send a complete Caps Lock press in place of a physical Escape press.
    ToggleCaps,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Caps {
    #[default]
    Idle,
    Pending(u32),
    Holding,
    // A pause or resume in mid-press must not split the press between modes.
    SuppressUntilUp,
    NativeUntilUp,
}

// Escape toggles Caps Lock once per physical press, ignoring auto-repeat.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Esc {
    #[default]
    Idle,
    Toggled,
    // Shortcuts, Caps chords and paused presses keep the real Escape key.
    NativeUntilUp,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Remap {
    caps: Caps,
    esc: Esc,
    paused: bool,
    physical: [bool; 2],
    owned: Option<Side>,
    can_tap: bool,
}

impl Remap {
    pub fn pending(&self) -> bool {
        matches!(self.caps, Caps::Pending(_))
    }

    pub fn start(
        &mut self,
        paused: bool,
        left: bool,
        right: bool,
        caps_down: bool,
        esc_down: bool,
    ) {
        self.paused = paused;
        self.physical = [left, right];
        self.caps = if caps_down {
            Caps::NativeUntilUp
        } else {
            Caps::Idle
        };
        self.esc = if esc_down {
            Esc::NativeUntilUp
        } else {
            Esc::Idle
        };
    }

    pub fn esc(&mut self, down: bool, modifier_down: bool) -> Action {
        use Esc::*;
        if !down {
            return match std::mem::take(&mut self.esc) {
                Toggled => Action::Block,
                _ => Action::Pass,
            };
        }
        if self.esc == Idle {
            if self.pending() {
                // Caps+Esc is a quick Ctrl+Esc, like any other key.
                self.esc = NativeUntilUp;
                return self.chord();
            }
            if self.paused || modifier_down || self.caps != Caps::Idle {
                self.esc = NativeUntilUp;
            } else {
                self.esc = Toggled;
                return Action::ToggleCaps;
            }
        }
        if self.esc == Toggled {
            Action::Block
        } else {
            Action::Pass
        }
    }

    pub fn caps(&mut self, down: bool, now: u32, modifier_down: bool) -> Action {
        use Action::*;
        use Caps::*;
        if down {
            if self.caps == Idle {
                if self.paused {
                    self.caps = NativeUntilUp;
                } else if self.physical.contains(&true) {
                    self.caps = Holding;
                } else {
                    self.caps = Pending(now);
                    self.can_tap = !modifier_down;
                }
            }
            return if self.caps == NativeUntilUp {
                Pass
            } else {
                Block
            };
        }

        match std::mem::take(&mut self.caps) {
            NativeUntilUp => Pass,
            Idle if self.paused => Pass,
            Pending(start)
                if self.can_tap && !modifier_down && now.wrapping_sub(start) < HOLD_MS =>
            {
                Escape
            }
            Holding => self.release(),
            // Also covers a late timer. Never emit Escape for a long press.
            _ => Block,
        }
    }

    pub fn timer(&mut self, now: u32) -> Action {
        if let Caps::Pending(start) = self.caps
            && now.wrapping_sub(start) >= HOLD_MS
        {
            self.hold();
            return Action::CtrlDown;
        }
        Action::Pass
    }

    fn hold(&mut self) {
        self.caps = Caps::Holding;
        self.owned = Some(Side::Left);
    }

    pub fn chord(&mut self) -> Action {
        if self.pending() {
            self.hold();
            Action::CtrlThenInput
        } else {
            Action::Pass
        }
    }

    pub fn ctrl(&mut self, side: Side, down: bool) -> Action {
        self.physical[side as usize] = down;
        if down {
            if self.pending() {
                self.caps = Caps::Holding;
            }
            // The real key can now supply Ctrl, even after Caps is released.
            if self.owned == Some(side) {
                self.owned = None;
            }
        } else if self.caps == Caps::Holding
            && self.owned.is_none()
            && !self.physical.contains(&true)
        {
            // Keep the last physical Ctrl logically pressed until Caps goes up.
            self.owned = Some(side);
            return Action::Block;
        }
        Action::Pass
    }

    fn release(&mut self) -> Action {
        self.owned.take().map_or(Action::Block, Action::CtrlUp)
    }

    pub fn pause(&mut self, paused: bool) -> Action {
        self.paused = paused;
        if self.pending() || self.caps == Caps::Holding {
            self.caps = Caps::SuppressUntilUp;
        }
        self.release()
    }

    // Windows refused the Caps Lock press, so the real Escape goes through.
    pub fn failed_toggle(&mut self) {
        self.esc = Esc::NativeUntilUp;
    }

    pub fn failed_down(&mut self) {
        self.owned = None;
        self.caps = Caps::SuppressUntilUp;
    }
}

#[cfg(test)]
mod tests;
