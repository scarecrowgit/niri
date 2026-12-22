//! ashd: pointer emulation for touches on clients without `wl_touch`.
//!
//! Some toolkits (GPUI: the ashd shell, Zed) never bind `wl_touch`, so touches on their
//! surfaces reach nobody. A single-finger touch that lands on a surface of such a client (and
//! that the touchscreen gestures leave to the client) is turned into a left-button mouse press
//! / drag / release through niri's normal pointer handlers, with the cursor kept hidden.
//!
//! The touchscreen loses contacts for 20–60 ms (see "Touchscreen recording" in
//! `ASHD-FORK.md`), so:
//! - A tap (lifted within [`TOUCH_TAP_TIME`] without moving [`TOUCH_TAP_SLOP`]) releases the button
//!   at once: the click is not delayed. A finger landing again within [`TOUCH_DROPOUT_GRACE`] is
//!   taken for the same finger and does nothing (no second click).
//! - Any other touch (a drag, a long press) keeps the button held for [`TOUCH_DROPOUT_GRACE`] after
//!   the finger lifted; a finger landing within it continues the drag (no new press).
//! - Touches starting within [`TOUCH_EMULATION_EDGE`] of an output edge (where the edge-swipe
//!   daemon listens) press nothing while they move: a tap there clicks when the finger lifts, a
//!   swipe from the edge sends nothing.

use std::time::Duration;

use smithay::backend::input::{
    AbsolutePositionEvent, ButtonState, Device, DeviceCapability, Event, InputBackend, InputTime,
    PointerButtonEvent, PointerMotionAbsoluteEvent, TouchSlot, UnusedEvent,
};
use smithay::output::Output;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::wayland_server::Resource as _;
use smithay::utils::{Logical, Point, SERIAL_COUNTER};
use smithay::wayland::shell::wlr_layer::Layer;

use super::backend_ext::NiriInputDevice;
use super::gesture_ext::{has_touch_grab, TOUCH_DROPOUT_GRACE};
use crate::niri::{PointerVisibility, State};

/// A touch that lifts within this time without moving [`TOUCH_TAP_SLOP`] is a tap: its button
/// release is sent at once.
pub const TOUCH_TAP_TIME: Duration = Duration::from_millis(250);

/// Movement (logical px) up to which a touch still counts as a tap.
pub const TOUCH_TAP_SLOP: f64 = 8.;

/// Touches starting this close (logical px) to an output edge only click as a tap on lift.
pub const TOUCH_EMULATION_EDGE: f64 = 16.;

const BTN_LEFT: u32 = 0x110;

/// The state of the emulated pointer.
#[derive(Debug)]
pub struct TouchPointer {
    /// The slot of the finger, or `None` while it is lifted (grace time).
    slot: Option<TouchSlot>,
    start: Point<f64, Logical>,
    pos: Point<f64, Logical>,
    down_time: Duration,
    /// Moved more than [`TOUCH_TAP_SLOP`] from the start.
    moved: bool,
    /// Started at an output edge: no press until the finger lifts.
    edge: bool,
    /// The button press was sent.
    pressed: bool,
    /// The button release was sent (a tap); a finger coming back is ignored.
    released: bool,
    /// The finger lifted at this time; the emulation ends after the grace time.
    lifted_at: Option<Duration>,
}

impl TouchPointer {
    /// Whether this was a tap so far (no movement, short).
    fn is_tap(&self, time: Duration) -> bool {
        !self.moved && time.saturating_sub(self.down_time) <= TOUCH_TAP_TIME
    }
}

// ---------------------------------------------------------------------------------------------
// Synthetic pointer events for niri's own pointer handlers.
// ---------------------------------------------------------------------------------------------

/// Input backend of the emulated pointer events.
pub struct EmulatedPointer;

#[derive(Debug, PartialEq, Eq, Hash, Clone)]
pub struct EmulatedPointerDevice;

/// A motion to a global position (`rel`: relative to the global bounding rectangle, which is
/// how niri maps an absolute motion of a device without an output) or a left-button event.
pub struct EmulatedPointerEvent {
    time: InputTime,
    rel: Point<f64, Logical>,
    state: ButtonState,
}

impl InputBackend for EmulatedPointer {
    type Device = EmulatedPointerDevice;

    type KeyboardKeyEvent = UnusedEvent;
    type PointerAxisEvent = UnusedEvent;
    type PointerButtonEvent = EmulatedPointerEvent;
    type PointerMotionEvent = UnusedEvent;
    type PointerMotionAbsoluteEvent = EmulatedPointerEvent;

    type GestureSwipeBeginEvent = UnusedEvent;
    type GestureSwipeUpdateEvent = UnusedEvent;
    type GestureSwipeEndEvent = UnusedEvent;
    type GesturePinchBeginEvent = UnusedEvent;
    type GesturePinchUpdateEvent = UnusedEvent;
    type GesturePinchEndEvent = UnusedEvent;
    type GestureHoldBeginEvent = UnusedEvent;
    type GestureHoldEndEvent = UnusedEvent;

    type TouchDownEvent = UnusedEvent;
    type TouchUpEvent = UnusedEvent;
    type TouchMotionEvent = UnusedEvent;
    type TouchCancelEvent = UnusedEvent;
    type TouchFrameEvent = UnusedEvent;
    type TabletToolAxisEvent = UnusedEvent;
    type TabletToolProximityEvent = UnusedEvent;
    type TabletToolTipEvent = UnusedEvent;
    type TabletToolButtonEvent = UnusedEvent;

    type SwitchToggleEvent = UnusedEvent;

    type SpecialEvent = UnusedEvent;
}

impl Device for EmulatedPointerDevice {
    fn id(&self) -> String {
        String::from("ashd-touch-pointer")
    }

    fn name(&self) -> String {
        String::from("touch pointer emulation")
    }

    fn has_capability(&self, capability: DeviceCapability) -> bool {
        matches!(capability, DeviceCapability::Pointer)
    }

    fn usb_id(&self) -> Option<(u32, u32)> {
        None
    }

    fn syspath(&self) -> Option<std::path::PathBuf> {
        None
    }
}

impl NiriInputDevice for EmulatedPointerDevice {
    fn output(&self, _state: &State) -> Option<Output> {
        None
    }
}

impl Event<EmulatedPointer> for EmulatedPointerEvent {
    fn time(&self) -> InputTime {
        self.time
    }

    fn device(&self) -> EmulatedPointerDevice {
        EmulatedPointerDevice
    }
}

impl AbsolutePositionEvent<EmulatedPointer> for EmulatedPointerEvent {
    fn x(&self) -> f64 {
        self.rel.x
    }

    fn y(&self) -> f64 {
        self.rel.y
    }

    fn x_transformed(&self, _width: i32) -> f64 {
        self.rel.x
    }

    fn y_transformed(&self, _height: i32) -> f64 {
        self.rel.y
    }
}

impl PointerMotionAbsoluteEvent<EmulatedPointer> for EmulatedPointerEvent {}

impl PointerButtonEvent<EmulatedPointer> for EmulatedPointerEvent {
    fn button_code(&self) -> u32 {
        BTN_LEFT
    }

    fn state(&self) -> ButtonState {
        self.state
    }
}

fn input_time(time: Duration) -> InputTime {
    InputTime::from_micros(time.as_micros() as u64)
}

impl State {
    /// Whether a touch at `pos` lands on a surface of a client that cannot receive touch (it has
    /// no `wl_touch` on the seat), where the pointer should be emulated.
    fn touch_needs_pointer(&self, pos: Point<f64, Logical>) -> bool {
        if self.niri.is_locked()
            || self.niri.screenshot_ui.is_open()
            || self.niri.window_mru_ui.is_open()
            || self.niri.exit_confirm_dialog.is_open()
        {
            return false;
        }
        let Some(touch) = self.niri.seat.get_touch() else {
            return false;
        };
        if has_touch_grab(&touch) {
            return false;
        }
        let Some(pointer) = self.niri.seat.get_pointer() else {
            return false;
        };
        if pointer.is_grabbed() {
            // A mouse button is held or a pointer grab runs: leave the pointer alone.
            return false;
        }
        let under = self.niri.contents_under(pos);
        // In the open overview only the top and overlay layers are not part of its picture.
        if under.overview {
            return false;
        }
        // Not the wallpaper (the empty plane belongs to the touch gestures), nor what is drawn with
        // the workspaces while the overview closes.
        let is_overview_on_screen = self.niri.layout.is_overview_on_screen();
        if under.layer.as_ref().is_some_and(|layer| {
            layer.layer() == Layer::Background
                || layer.layer() == Layer::Bottom && is_overview_on_screen
        }) {
            return false;
        }
        let Some((surface, _)) = under.surface else {
            return false;
        };
        let Some(client) = surface.client() else {
            return false;
        };
        let has_touch = touch.client_touch(&client).next().is_some();
        !has_touch
    }

    fn touch_near_edge(&self, pos: Point<f64, Logical>) -> bool {
        let Some((output, within)) = self.niri.output_under(pos) else {
            return false;
        };
        self.niri
            .global_space
            .output_geometry(output)
            .is_some_and(|geo| {
                let (w, h) = (f64::from(geo.size.w), f64::from(geo.size.h));
                let m = TOUCH_EMULATION_EDGE;
                within.x < m || within.y < m || within.x > w - m || within.y > h - m
            })
    }

    /// Sends an emulated pointer motion to `pos` through niri's pointer handler, without
    /// showing the cursor or triggering the hot corner.
    fn touch_pointer_motion(&mut self, pos: Point<f64, Logical>, time: Duration) {
        let Some(bbox) = self.global_bounding_rectangle() else {
            return;
        };
        let event = EmulatedPointerEvent {
            time: input_time(time),
            rel: pos - bbox.loc.to_f64(),
            state: ButtonState::Released,
        };
        // A touch is not a mouse moved into the hot corner.
        self.niri.pointer_inside_hot_corner = true;
        self.on_pointer_motion_absolute::<EmulatedPointer>(event);
        self.niri.pointer_inside_hot_corner = false;
        self.niri.pointer_visibility = PointerVisibility::Hidden;
    }

    fn touch_pointer_button(&mut self, state: ButtonState, time: Duration) {
        let event = EmulatedPointerEvent {
            time: input_time(time),
            rel: Point::from((0., 0.)),
            state,
        };
        self.on_pointer_button::<EmulatedPointer>(event);
        self.niri.pointer_visibility = PointerVisibility::Hidden;
    }

    /// Takes the pointer focus off the touched surface (no hover stays behind) and keeps the
    /// pointer hidden, as after any touch.
    fn touch_pointer_leave(&mut self) {
        self.niri.pointer_visibility = PointerVisibility::Disabled;
        let location = self.niri.seat.get_pointer().unwrap().current_location();
        self.move_cursor(location);
    }

    /// A finger landed (after the touch gestures left it to the client). Returns whether the
    /// touch is handled by the pointer emulation (and must not be delivered as touch).
    pub fn touch_pointer_down(
        &mut self,
        slot: TouchSlot,
        pos: Point<f64, Logical>,
        time: Duration,
    ) -> bool {
        if let Some(emu) = &self.niri.touch_pointer {
            match emu.lifted_at {
                Some(lifted) if time.saturating_sub(lifted) <= TOUCH_DROPOUT_GRACE => {
                    // The same finger, back after the device lost it for a moment.
                    debug!(
                        "touch pointer: finger back after {} ms",
                        time.saturating_sub(lifted).as_millis()
                    );
                    self.touch_pointer_timer_cancel();
                    let emu = self.niri.touch_pointer.as_mut().unwrap();
                    emu.slot = Some(slot);
                    emu.lifted_at = None;
                    if emu.pressed && !emu.released {
                        self.touch_pointer_move(pos, time);
                    }
                    return true;
                }
                Some(lifted) => self.touch_pointer_finish(lifted),
                // One emulated pointer at a time: other fingers go their usual way.
                None => return false,
            }
        }

        if !self.touch_needs_pointer(pos) {
            return false;
        }
        let edge = self.touch_near_edge(pos);
        debug!("touch pointer: emulating a pointer (edge: {edge})");
        self.niri.touch_pointer = Some(TouchPointer {
            slot: Some(slot),
            start: pos,
            pos,
            down_time: time,
            moved: false,
            edge,
            pressed: false,
            released: false,
            lifted_at: None,
        });
        if !edge {
            self.touch_pointer_motion(pos, time);
            self.touch_pointer_button(ButtonState::Pressed, time);
            self.niri.touch_pointer.as_mut().unwrap().pressed = true;
        }
        true
    }

    fn touch_pointer_move(&mut self, pos: Point<f64, Logical>, time: Duration) {
        let Some(emu) = &mut self.niri.touch_pointer else {
            return;
        };
        emu.pos = pos;
        let d = pos - emu.start;
        if d.x.hypot(d.y) > TOUCH_TAP_SLOP {
            emu.moved = true;
        }
        if emu.edge && !emu.pressed {
            if emu.moved {
                // A swipe from the edge: the edge-swipe daemon's, nothing for the client.
                debug!("touch pointer: edge swipe, not emulated");
                emu.released = true;
            }
            return;
        }
        if emu.pressed && !emu.released {
            self.touch_pointer_motion(pos, time);
        }
    }

    /// A finger moved. Returns whether it is the emulated one.
    pub fn touch_pointer_motion_event(
        &mut self,
        slot: TouchSlot,
        pos: Point<f64, Logical>,
        time: Duration,
    ) -> bool {
        if self
            .niri
            .touch_pointer
            .as_ref()
            .is_none_or(|emu| emu.slot != Some(slot))
        {
            return false;
        }
        self.touch_pointer_move(pos, time);
        true
    }

    /// A finger lifted. Returns whether it is the emulated one.
    pub fn touch_pointer_up(&mut self, slot: TouchSlot, time: Duration) -> bool {
        let Some(emu) = &mut self.niri.touch_pointer else {
            return false;
        };
        if emu.slot != Some(slot) {
            return false;
        }
        emu.slot = None;
        emu.lifted_at = Some(time);
        let tap = emu.is_tap(time);
        if emu.edge && !emu.pressed && !emu.released {
            // A tap at the edge: click now, unless the surface is gone in the meantime.
            let pos = emu.pos;
            emu.released = true;
            if self.touch_needs_pointer(pos) {
                self.niri.touch_pointer.as_mut().unwrap().pressed = true;
                self.touch_pointer_motion(pos, time);
                self.touch_pointer_button(ButtonState::Pressed, time);
                self.touch_pointer_button(ButtonState::Released, time);
            }
        } else if tap && emu.pressed && !emu.released {
            // A tap: the click right away.
            emu.released = true;
            self.touch_pointer_button(ButtonState::Released, time);
        }
        // Wait for the same finger to come back before ending (releasing a held button).
        self.touch_pointer_timer_start();
        true
    }

    /// Ends the emulation: releases a held button (with `lifted` as its time) and takes the
    /// pointer off the surface.
    fn touch_pointer_finish(&mut self, lifted: Duration) {
        self.touch_pointer_timer_cancel();
        let Some(emu) = self.niri.touch_pointer.take() else {
            return;
        };
        if emu.pressed && !emu.released {
            debug!("touch pointer: released");
            self.touch_pointer_button(ButtonState::Released, lifted);
        }
        if emu.pressed {
            self.touch_pointer_leave();
        }
    }

    /// The grace time after the finger lifted is over.
    pub fn touch_pointer_grace_expired(&mut self) {
        let lifted = self
            .niri
            .touch_pointer
            .as_ref()
            .and_then(|emu| emu.lifted_at);
        if let Some(lifted) = lifted {
            self.touch_pointer_finish(lifted);
        }
    }

    /// A touch gesture claimed the sequence (or the touch was cancelled): the client must not
    /// get a click. The pointer leaves the surface while the button is held (a grab is
    /// dropped), then the button is released with no focus: the press never becomes a click.
    pub fn touch_pointer_cancel(&mut self) {
        self.touch_pointer_timer_cancel();
        let Some(emu) = self.niri.touch_pointer.take() else {
            return;
        };
        debug!("touch pointer: cancelled");
        if emu.pressed && !emu.released {
            let pointer = self.niri.seat.get_pointer().unwrap();
            let time = InputTime::now();
            pointer.unset_grab(self, SERIAL_COUNTER.next_serial(), time);
            self.touch_pointer_leave();
            let t = Duration::from_micros(time.micros());
            self.touch_pointer_button(ButtonState::Released, t);
            self.niri.pointer_visibility = PointerVisibility::Disabled;
        }
    }

    fn touch_pointer_timer_start(&mut self) {
        self.touch_pointer_timer_cancel();
        let timer = Timer::from_duration(TOUCH_DROPOUT_GRACE);
        let token = self
            .niri
            .event_loop
            .insert_source(timer, |_, _, state| {
                state.niri.touch_pointer_timer = None;
                state.touch_pointer_grace_expired();
                TimeoutAction::Drop
            })
            .unwrap();
        self.niri.touch_pointer_timer = Some(token);
    }

    fn touch_pointer_timer_cancel(&mut self) {
        if let Some(token) = self.niri.touch_pointer_timer.take() {
            self.niri.event_loop.remove(token);
        }
    }
}
