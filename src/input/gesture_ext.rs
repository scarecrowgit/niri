//! ashd: touchpad and touchscreen gestures.
//!
//! - Touchpad: a 3-finger swipe on a canvas pans it in any direction; a 4-finger swipe opens /
//!   closes niri's overview with the fingers (up / down, unless a bind takes it) or switches
//!   workspaces (left / right); Mod + 3-finger swipe resizes the window under the pointer;
//!   two-finger scroll over the empty canvas plane pans the canvas.
//! - Touchscreen: native multi-finger gestures from the movement of the touch points, tolerant of
//!   touchscreens that lose contacts for a few frames (see [`TouchTracker`] for the rules).

use std::time::Duration;

use niri_config::{Bind, Trigger};
use smithay::backend::input::{AxisSource, InputTime, TouchSlot};
use smithay::desktop::Window;
use smithay::input::touch::{TouchDownGrab, TouchHandle};
use smithay::output::Output;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::utils::{IsAlive, Logical, Point};
use smithay::wayland::shell::wlr_layer::Layer;

use crate::input::move_grab::MoveGrab;
use crate::input::swipe_tracker::SwipeTracker;
use crate::input::touch_overview_grab::TouchOverviewGrab;
use crate::niri::{PointContents, State};
use crate::utils::ResizeEdge;

/// Swipe distance (libinput units) after which a touchpad swipe picks its direction. Copied from
/// GNOME Shell, like niri's own threshold.
pub const SWIPE_DECIDE_DISTANCE: f64 = 16.;

/// Touchpad swipe units per output width (matches niri's strip gesture and the canvas pan).
const TOUCHPAD_GESTURE_MOVEMENT: f64 = 1200.;

/// Centroid distance (logical px) after which a claimed touchscreen gesture picks its action.
pub const TOUCH_DECIDE_DISTANCE: f64 = 16.;

/// Distance (logical px) a single finger on the empty canvas plane must move to start a pan;
/// shorter touches stay taps.
pub const TOUCH_PLANE_DRAG_DISTANCE: f64 = 8.;

/// Touches starting this close (logical px) to an output edge never start a one-finger plane
/// pan: edge swipes belong to the userspace gesture daemon (shell panels).
pub const TOUCH_EDGE_MARGIN: f64 = 100.;

/// Relative change of the finger spread (as `|ln(ratio)|`) after which a touchscreen pinch
/// starts zooming. Keeps a 3-finger pan from wobbling the zoom.
pub const TOUCH_PINCH_DEAD_ZONE: f64 = 0.1;

/// Touchscreen contacts that vanish and come back within this time are the same touch: a
/// claimed gesture waits this long after its last finger lifted before it ends, and a finger
/// landing within it continues the gesture. Measured on the Surface Laptop 4 touchscreen
/// (`iptsd`, frames every 7 or 13 ms): single contacts vanish for 7–60 ms (60 ms twice in 99
/// dropouts) and all contacts at once for 7–47 ms in the middle of a drag, while separate
/// gestures were at least 247 ms apart. 80 ms is the longest dropout plus one 7 + 13 ms frame
/// pair; it is also how much later a released gesture ends (snaps, glides) than its last
/// finger lifted.
pub const TOUCH_DROPOUT_GRACE: Duration = Duration::from_millis(80);

/// A touch sequence with fewer than 4 fingers does not decide its gesture until this long after
/// its finger count last went up, even if it moved far enough: the device reports the fourth
/// finger of a 4-finger swipe up to a few frames late (seen on the laptop: a 4-finger swipe
/// decided as 3 fingers after 16 px). 50 ms is four to five frames (7 / 13 ms apart); the
/// movement of the wait is applied at the decision, so nothing is lost.
pub const TOUCH_SETTLE: Duration = Duration::from_millis(50);

/// A Mod + pinch resize follows only one axis when the change of the fingers' distance on it
/// is at least this many times the change on the other at the decision (16 px). Measured on the
/// recording: the vertical distance of two fingers of a horizontal drag drifts by up to about
/// 8 px over 5–10 frames (90th percentile 4–8 px); at 16 px of horizontal change a drift up to
/// 8 px still locks.
const TOUCH_RESIZE_AXIS_LOCK: f64 = 2.;

/// Fastest plausible movement of a finger (logical px per ms). A touch slot that moved faster
/// between two frames was handed to another finger by the device: measured real movement is
/// at most about 5.7 px/ms (quick swipes), slot hand-overs are 9–48 px/ms.
const TOUCH_MAX_SPEED: f64 = 8.;

/// Shortest frame interval assumed for [`TOUCH_MAX_SPEED`] (events with equal timestamps).
const TOUCH_MIN_FRAME_MS: f64 = 4.;

/// Fingers of one hand move together: a slot whose movement in one frame is this much (logical
/// px) longer than the others' (their median, or the other one of two) was handed to another
/// finger. Measured hand-overs make 55–100 px against 0–16 px of the other fingers; real
/// fingers of one swipe differ by at most about 40 px per frame.
const TOUCH_SWAP_DISTANCE: f64 = 48.;

/// A finger landing after all fingers of a claimed gesture vanished continues the movement of
/// the closest finger of the last frame if it is this close (logical px), or within twice the
/// distance the gesture moved at its last speed. Measured jumps across the all-up gaps: 16–47
/// px in the slow drag, 150 px at 4 px/ms in a quick swipe.
const TOUCH_BRIDGE_DISTANCE: f64 = 64.;

/// A touch sequence on which no event has arrived for this long is considered stale when a new
/// finger lands (lost events, e.g. a device removed mid-gesture), and is dropped.
const TOUCH_STALE: Duration = Duration::from_secs(5);

/// Movement, spread ratio and previous centroid of the fingers of one touchscreen step.
pub type TouchStep = (Point<f64, Logical>, f64, Point<f64, Logical>);

/// What a decided touchpad swipe does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwipeAction {
    /// Pan the canvas in 2D.
    CanvasPan,
    /// Scroll the strip (niri's horizontal 3-finger gesture).
    ViewOffset,
    /// Switch workspaces with the vertical movement.
    WorkspaceSwitch,
    /// Switch workspaces with the horizontal movement (4 fingers).
    WorkspaceSwitchHorizontal,
    /// Fire the `TouchpadSwipe4Up` bind (without one: open the overview with the fingers).
    SwipeUp,
    /// Fire the `TouchpadSwipe4Down` bind (without one: close the overview with the fingers).
    SwipeDown,
    /// Resize the window under the pointer (Mod held).
    Resize,
    /// Swallow the gesture.
    Ignore,
}

/// Decides a touchpad swipe from its finger count and the physical movement so far (`cx`,
/// `cy`: libinput deltas, not inverted by natural scrolling; negative `cy` is up).
pub fn classify_touchpad_swipe(
    fingers: u32,
    cx: f64,
    cy: f64,
    canvas: bool,
    overview: bool,
    mod_down: bool,
) -> SwipeAction {
    let horizontal = cx.abs() > cy.abs();
    match fingers {
        3 if mod_down && !overview => SwipeAction::Resize,
        3 if canvas && !overview => SwipeAction::CanvasPan,
        3 if horizontal => SwipeAction::ViewOffset,
        3 => SwipeAction::WorkspaceSwitch,
        4 if horizontal => SwipeAction::WorkspaceSwitchHorizontal,
        4 if cy < 0. => SwipeAction::SwipeUp,
        4 => SwipeAction::SwipeDown,
        _ => SwipeAction::Ignore,
    }
}

/// A Mod + two-finger touch on a window is a pinch (per-axis resize) when the change of the
/// fingers' distance is at least this many times their common movement at the decision, else a
/// corner drag. Measured on the recording: two fingers moving together change their distance by
/// up to about 8 px over 5–10 frames, so a drag reaching 16 px has a ratio of at most ~0.5; a
/// spread with one finger held still has a ratio of 2 (the centroid moves half the spread).
/// 1.5 keeps both clear of the line, and the ambiguous middle is a corner drag.
const TOUCH_SPREAD_RATIO: f64 = 1.5;

/// What a Mod + two-finger touch on a window does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModTwoFingerKind {
    /// The fingers move together: drag the edges / corner under them.
    CornerDrag,
    /// The fingers spread or pinch: per-axis pinch resize.
    Pinch,
}

/// Decides a Mod + two-finger touch from the common movement and the change of the per-axis
/// distance until the decision.
pub fn mod_two_finger_kind(
    movement: Point<f64, Logical>,
    spread: Point<f64, Logical>,
) -> ModTwoFingerKind {
    if length(spread) >= TOUCH_SPREAD_RATIO * length(movement) {
        ModTwoFingerKind::Pinch
    } else {
        ModTwoFingerKind::CornerDrag
    }
}

/// Which axes (width, height) a Mod + pinch resize follows, from the change of the fingers'
/// horizontal and vertical distance until the decision.
pub fn resize_axes(change: Point<f64, Logical>) -> (bool, bool) {
    let (x, y) = (change.x.abs(), change.y.abs());
    if x >= TOUCH_RESIZE_AXIS_LOCK * y {
        (true, false)
    } else if y >= TOUCH_RESIZE_AXIS_LOCK * x {
        (false, true)
    } else {
        (true, true)
    }
}

/// What a decided touchscreen gesture does (see [`classify_touch`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchKind {
    /// Pan (and pinch-zoom) the canvas.
    Canvas,
    /// Scroll the strip.
    StripHorizontal,
    /// Switch workspaces with the vertical movement.
    WorkspaceVertical,
    /// Switch workspaces with the horizontal movement.
    WorkspaceHorizontal,
    /// Fire the `TouchscreenSwipe4Up` bind (without one: open the overview with the fingers).
    SwipeUp,
    /// Fire the `TouchscreenSwipe4Down` bind (without one: close the overview with the fingers).
    SwipeDown,
    /// Resize the window under the fingers by the pinch scale.
    PinchResize,
    /// Nothing.
    Ignore,
}

/// Decides a claimed touchscreen gesture from the most fingers down at once (`peak`), the
/// movement until the decision (`acc`, negative `y` is up), whether it is over a canvas, and
/// whether it was claimed as a Mod + two-finger pinch on a window.
pub fn classify_touch(
    peak: usize,
    acc: Point<f64, Logical>,
    canvas: bool,
    mod_pinch: bool,
) -> TouchKind {
    let horizontal = acc.x.abs() > acc.y.abs();
    if mod_pinch {
        TouchKind::PinchResize
    } else if peak >= 4 {
        if horizontal {
            TouchKind::WorkspaceHorizontal
        } else if acc.y < 0. {
            TouchKind::SwipeUp
        } else {
            TouchKind::SwipeDown
        }
    } else if canvas {
        TouchKind::Canvas
    } else if peak == 3 {
        if horizontal {
            TouchKind::StripHorizontal
        } else {
            TouchKind::WorkspaceVertical
        }
    } else {
        TouchKind::Ignore
    }
}

/// An ongoing gesture resize (touchpad Mod + 3-finger swipe, Mod + pinch on the touchpad or the
/// touchscreen).
#[derive(Debug)]
pub struct GestureResize {
    pub window: Window,
    /// Accumulated view delta since the start.
    pub delta: Point<f64, Logical>,
    /// View pixels per gesture unit.
    pub factor: f64,
    /// Pinch resize: the window's size at the start in view pixels; the delta is set from the
    /// pinch scale instead of accumulated.
    pub base: Option<Point<f64, Logical>>,
}

/// What to do with a touch event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchVerdict {
    /// Deliver it as usual.
    Deliver,
    /// It belongs to a compositor gesture: do not deliver it.
    Swallow,
    /// A compositor gesture was just recognised: cancel the touch points already delivered to
    /// clients, and do not deliver this event.
    Claim,
}

/// The action of a claimed touchscreen gesture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TouchMode {
    /// Claimed, the action is not decided yet.
    Pending,
    /// Canvas pan (and pinch zoom with 2+ fingers).
    Canvas,
    /// Strip scroll.
    StripHorizontal,
    /// Workspace switch (vertical movement).
    StripVertical,
    /// Workspace switch (horizontal movement, 4 fingers).
    WorkspaceHorizontal,
    /// Window resize following the fingers' per-axis distance (Mod + two fingers on a window).
    PinchResize,
    /// Window resize dragging edges / a corner with the fingers' common movement (Mod + two
    /// fingers on a window moving together), like niri's Mod + right-button resize.
    CornerResize,
    /// niri's own overview opens or closes with the fingers (4-finger swipe up / down without a
    /// bind).
    Overview,
    /// A discrete swipe fired its bind; the rest is swallowed.
    Fired,
    /// Swallow the rest of the sequence.
    Ignore,
}

#[derive(Debug, Clone, Copy)]
pub struct TouchPoint {
    pub slot: TouchSlot,
    pub start: Point<f64, Logical>,
    pub pos: Point<f64, Logical>,
    /// Started on the empty canvas plane.
    pub plane: bool,
    /// Started on a window with Mod held (and a Mod + pinch may start).
    pub mod_window: bool,
    /// Was passed to the seat (`TouchHandle::down`).
    pub delivered: bool,
}

/// Touchscreen gesture recogniser.
///
/// Rules:
/// - A third finger down at once claims the sequence (fingers already delivered to clients are
///   cancelled).
/// - A second finger claims it when both fingers started on the empty canvas plane.
/// - A single finger that started on the empty canvas plane (not near an output edge) claims it
///   once it moved [`TOUCH_PLANE_DRAG_DISTANCE`]. A touch landing within [`TOUCH_DROPOUT_GRACE`]
///   after an unclaimed touch that could not start such a pan lifted cannot start one either (it is
///   the same finger flickering).
/// - In niri's overview only a fourth finger claims it.
/// - Once claimed, every touch is swallowed until all fingers are up and none came back within
///   [`TOUCH_DROPOUT_GRACE`]; a finger that comes back continues the same gesture.
/// - The action is decided when the movement reached [`TOUCH_DECIDE_DISTANCE`] or the spread
///   changed by the pinch dead zone, from the most fingers that were down at once in the sequence
///   ([`Self::peak`]), and kept until the end.
///
/// Movement is sampled per touch frame ([`Self::step`]): the mean movement of the fingers that
/// are down in both this and the previous frame, so fingers that drop out and come back (in the
/// same or another slot) neither add nor lose movement. Slot movements that are implausibly
/// fast, or far longer than the other fingers', are the device handing a slot to another
/// finger and are left out. After all fingers vanished, a finger coming back continues from
/// the closest finger of the last frame.
#[derive(Debug, Default)]
pub struct TouchTracker {
    pub points: Vec<TouchPoint>,
    pub claimed: bool,
    plane_candidate: bool,
    pub mode: Option<TouchMode>,
    /// Most fingers down at once in this sequence.
    pub peak: usize,
    /// All fingers of the claimed sequence are up since this time; it ends unless a finger
    /// comes back within [`TOUCH_DROPOUT_GRACE`].
    pub lifted_at: Option<Duration>,
    /// Finger positions at the last sample (touch frame), and its time.
    sample: Vec<(TouchSlot, Point<f64, Logical>)>,
    sample_time: Duration,
    /// The last sample that had fingers, while none is down (to bridge an all-up gap).
    lost: Vec<Point<f64, Logical>>,
    lost_time: Duration,
    /// Speed of the last step, logical px per ms.
    speed: f64,
    /// Slots with events since the last sample. An event for one of them starts a new frame.
    pending: Vec<TouchSlot>,
    /// An unclaimed sequence that could not start a one-finger plane pan ended at this time.
    no_pan_lift: Option<Duration>,
    /// Movement since the claim, for the decision.
    pub decide_acc: Point<f64, Logical>,
    /// The upward part of it over time, for the overview gesture.
    decide_up: SwipeTracker,
    pub decide_log_scale: f64,
    /// Canvas mode: pinch zoom state.
    pub zoom_log_scale: f64,
    pub zoom_active: bool,
    pub zoom_scale: f64,
    /// Claimed as a Mod + two-finger pinch on a window.
    pub mod_pinch: bool,
    /// When the peak finger count last went up.
    pub peak_time: Duration,
    /// Change of the fingers' per-axis extent (the horizontal / vertical distance of two
    /// fingers) in the last step, over the fingers present in both samples.
    pub last_extent_delta: Point<f64, Logical>,
    /// Extent change since the claim, for the decision of a Mod + pinch resize.
    pub decide_extent: Point<f64, Logical>,
    /// Mod + pinch resize: which axes follow the fingers (decided at the start).
    pub resize_axes: (bool, bool),
    pub last_time: Duration,
}

fn millis(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.
}

fn length(p: Point<f64, Logical>) -> f64 {
    p.x.hypot(p.y)
}

fn mean(points: impl IntoIterator<Item = Point<f64, Logical>>) -> Option<Point<f64, Logical>> {
    let (sum, n) = points
        .into_iter()
        .fold((Point::from((0., 0.)), 0usize), |(sum, n), p| {
            (sum + p, n + 1)
        });
    (n > 0).then(|| sum.downscale(n as f64))
}

/// Per-axis extent of the points: twice their mean distance from the centroid along each axis
/// (for two fingers, their horizontal and vertical distance).
fn extent(points: &[Point<f64, Logical>]) -> Point<f64, Logical> {
    let Some(c) = mean(points.iter().copied()) else {
        return Point::from((0., 0.));
    };
    let n = points.len() as f64;
    let (x, y) = points.iter().fold((0., 0.), |(x, y), p| {
        (x + (p.x - c.x).abs(), y + (p.y - c.y).abs())
    });
    Point::from((2. * x / n, 2. * y / n))
}

/// Mean distance of the points from their centroid.
fn spread(points: &[Point<f64, Logical>]) -> f64 {
    let Some(c) = mean(points.iter().copied()) else {
        return 0.;
    };
    points.iter().map(|p| length(*p - c)).sum::<f64>() / points.len() as f64
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    let n = values.len();
    if n % 2 == 1 {
        values[n / 2]
    } else {
        (values[n / 2 - 1] + values[n / 2]) / 2.
    }
}

/// Which of the per-slot movements of one frame (over `dt_ms`) belong to the finger that had
/// the slot before: not faster than [`TOUCH_MAX_SPEED`], and not [`TOUCH_SWAP_DISTANCE`] longer
/// than the movement of the other fingers.
fn trusted_moves(deltas: &[Point<f64, Logical>], dt_ms: f64) -> Vec<bool> {
    let max = TOUCH_MAX_SPEED * dt_ms.max(TOUCH_MIN_FRAME_MS);
    let mut keep: Vec<bool> = deltas.iter().map(|d| length(*d) <= max).collect();
    let kept: Vec<_> = deltas
        .iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|(d, _)| *d)
        .collect();
    let reference = match kept.len() {
        0 | 1 => return keep,
        2 => length(kept[0]).min(length(kept[1])),
        _ => length(Point::from((
            median(kept.iter().map(|d| d.x).collect()),
            median(kept.iter().map(|d| d.y).collect()),
        ))),
    };
    for (d, k) in deltas.iter().zip(&mut keep) {
        if *k && length(*d) - reference > TOUCH_SWAP_DISTANCE {
            *k = false;
        }
    }
    keep
}

impl TouchTracker {
    pub fn is_idle(&self) -> bool {
        self.points.is_empty() && !self.claimed
    }

    /// Whether a new touch at `time` finds a sequence on which nothing happened for too long.
    pub fn is_stale(&self, time: Duration) -> bool {
        !self.is_idle() && time.saturating_sub(self.last_time) > TOUCH_STALE
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Whether an event for `slot` starts a new touch frame (the slot already had one since the
    /// last sample), for callers that get no frame events.
    pub fn is_new_frame(&self, slot: TouchSlot) -> bool {
        self.pending.contains(&slot)
    }

    fn take_sample(&mut self, time: Duration) {
        self.sample = self.points.iter().map(|p| (p.slot, p.pos)).collect();
        self.sample_time = time;
        self.pending.clear();
    }

    fn claim(&mut self, time: Duration, reason: &str) {
        debug!(
            "touch gesture: claimed by {reason} ({} fingers down)",
            self.points.len()
        );
        self.claimed = true;
        self.plane_candidate = false;
        self.mode = Some(TouchMode::Pending);
        self.decide_acc = Point::from((0., 0.));
        self.decide_up = SwipeTracker::new();
        self.decide_up.push(0., time);
        self.decide_log_scale = 0.;
        self.zoom_log_scale = 0.;
        self.zoom_active = false;
        self.zoom_scale = 1.;
        self.decide_extent = Point::from((0., 0.));
        self.last_extent_delta = Point::from((0., 0.));
        self.lost.clear();
        self.speed = 0.;
        self.take_sample(time);
    }

    /// A finger landed. `plane`: on the empty plane of a canvas; `edge`: near an output edge;
    /// `allow`: compositor gestures may start now (no grab, overview, lock, ...).
    pub fn down(
        &mut self,
        slot: TouchSlot,
        pos: Point<f64, Logical>,
        time: Duration,
        plane: bool,
        edge: bool,
        allow: bool,
    ) -> TouchVerdict {
        self.down_with(slot, pos, time, plane, edge, allow, false)
    }

    /// [`Self::down`]; `mod_window`: on a window with Mod held, where a Mod + pinch may start
    /// (also while the first finger's Mod + touch window move runs).
    #[allow(clippy::too_many_arguments)]
    pub fn down_with(
        &mut self,
        slot: TouchSlot,
        pos: Point<f64, Logical>,
        time: Duration,
        plane: bool,
        edge: bool,
        allow: bool,
        mod_window: bool,
    ) -> TouchVerdict {
        if self.is_stale(time) {
            self.reset();
        }
        self.last_time = time;
        self.points.retain(|p| p.slot != slot);
        self.pending.push(slot);

        if self.claimed {
            if let Some(lifted) = self.lifted_at.take() {
                debug!(
                    "touch gesture: finger back after {:.0} ms, continuing {:?}",
                    millis(time.saturating_sub(lifted)),
                    self.mode,
                );
            } else {
                trace!("touch gesture: finger down, {} down", self.points.len() + 1);
            }
            self.points.push(TouchPoint {
                slot,
                start: pos,
                pos,
                plane,
                mod_window: false,
                delivered: false,
            });
            if self.points.len() > self.peak {
                self.peak = self.points.len();
                self.peak_time = time;
            }
            return TouchVerdict::Swallow;
        }

        let all_plane = plane && self.points.iter().all(|p| p.plane);
        let n = self.points.len() + 1;
        // Mod + two fingers on a window: a pinch resize, decided by the first finger's window.
        let mod_pinch = n == 2 && mod_window && self.points.iter().all(|p| p.mod_window);
        let claim = mod_pinch || (allow && (n >= 3 || (n == 2 && all_plane)));
        self.points.push(TouchPoint {
            slot,
            start: pos,
            pos,
            plane,
            mod_window,
            delivered: !claim,
        });
        if n > self.peak {
            self.peak = n;
            self.peak_time = time;
        }

        if claim {
            let reason = if mod_pinch {
                "Mod + two fingers on a window"
            } else if n >= 3 {
                "a third finger"
            } else {
                "two fingers on the plane"
            };
            self.mod_pinch = mod_pinch;
            self.claim(time, reason);
            TouchVerdict::Claim
        } else {
            // The same finger coming back after the device lost it for a moment.
            let flicker = self
                .no_pan_lift
                .is_some_and(|lift| time.saturating_sub(lift) <= TOUCH_DROPOUT_GRACE);
            self.plane_candidate = allow && n == 1 && plane && !edge && !flicker;
            TouchVerdict::Deliver
        }
    }

    /// Claims the sequence with a finger that [`Self::down_with`] just said to deliver.
    fn claim_last_finger(&mut self, time: Duration) {
        if let Some(point) = self.points.last_mut() {
            point.delivered = false;
        }
        self.claim(time, "a fourth finger in the overview");
    }

    pub fn motion(
        &mut self,
        slot: TouchSlot,
        pos: Point<f64, Logical>,
        time: Duration,
    ) -> TouchVerdict {
        self.last_time = time;
        let Some(point) = self.points.iter_mut().find(|p| p.slot == slot) else {
            return if self.claimed {
                TouchVerdict::Swallow
            } else {
                TouchVerdict::Deliver
            };
        };
        point.pos = pos;
        let moved = point.pos - point.start;
        if !self.pending.contains(&slot) {
            self.pending.push(slot);
        }

        if self.claimed {
            if point.delivered {
                // Already cancelled; nothing more goes to the client.
                point.delivered = false;
            }
            return TouchVerdict::Swallow;
        }

        if self.plane_candidate
            && self.points.len() == 1
            && length(moved) >= TOUCH_PLANE_DRAG_DISTANCE
        {
            // Pan from the touch-down point, so the plane follows the finger exactly.
            let start = self.points[0].start;
            self.points[0].pos = start;
            self.claim(time, "a one-finger drag on the plane");
            self.points[0].pos = pos;
            return TouchVerdict::Claim;
        }

        TouchVerdict::Deliver
    }

    /// A finger lifted. Returns the verdict and whether no finger is down any more.
    pub fn up(&mut self, slot: TouchSlot, time: Duration) -> (TouchVerdict, bool) {
        self.last_time = time;
        self.points.retain(|p| p.slot != slot);
        if !self.pending.contains(&slot) {
            self.pending.push(slot);
        }
        let ended = self.points.is_empty();

        if self.claimed {
            if ended {
                // The caller ends the gesture unless a finger comes back in time.
                trace!("touch gesture: all fingers up, waiting for them to come back");
                self.lifted_at = Some(time);
            }
            return (TouchVerdict::Swallow, ended);
        }

        if ended {
            let no_pan = !self.plane_candidate;
            self.reset();
            self.no_pan_lift = no_pan.then_some(time);
        } else {
            self.plane_candidate = false;
        }
        (TouchVerdict::Deliver, ended)
    }

    /// Takes a sample of the fingers (at the end of a touch frame) and returns the movement
    /// since the previous one, the spread ratio and the previous centroid of the fingers that
    /// gave the movement; `None` without fingers.
    pub fn step(&mut self, time: Duration) -> Option<TouchStep> {
        self.last_extent_delta = Point::from((0., 0.));
        let prev = std::mem::take(&mut self.sample);
        let prev_time = self.sample_time;
        self.take_sample(time);
        if self.sample.is_empty() {
            if !prev.is_empty() {
                self.lost = prev.into_iter().map(|(_, pos)| pos).collect();
                self.lost_time = prev_time;
            }
            return None;
        }

        let pairs: Vec<_> = self
            .sample
            .iter()
            .filter_map(|(slot, pos)| {
                let (_, old) = prev.iter().find(|(s, _)| s == slot)?;
                Some((*old, *pos))
            })
            .collect();

        if pairs.is_empty() {
            // No finger of the previous frame is still down: all fingers vanished for a moment
            // or all slots changed. Continue from the closest finger of the last frame.
            let (from, from_time) = if prev.is_empty() {
                (std::mem::take(&mut self.lost), self.lost_time)
            } else {
                (prev.into_iter().map(|(_, pos)| pos).collect(), prev_time)
            };
            self.lost.clear();
            let now: Vec<_> = self.sample.iter().map(|(_, pos)| *pos).collect();
            let centroid = mean(now.iter().copied()).unwrap();
            let limit =
                TOUCH_BRIDGE_DISTANCE.max(2. * self.speed * millis(time.saturating_sub(from_time)));
            let moves = now.iter().filter_map(|pos| {
                let closest = from
                    .iter()
                    .min_by(|a, b| length(**a - *pos).total_cmp(&length(**b - *pos)))?;
                let d = *pos - *closest;
                (length(d) <= limit).then_some(d)
            });
            let delta = mean(moves).unwrap_or(Point::from((0., 0.)));
            trace!(
                "touch gesture: bridged {:.0} ms without fingers: {delta:?}",
                millis(time.saturating_sub(from_time)),
            );
            return Some((delta, 1., centroid - delta));
        }

        let dt = millis(time.saturating_sub(prev_time));
        let deltas: Vec<_> = pairs.iter().map(|(old, new)| *new - *old).collect();
        let keep = trusted_moves(&deltas, dt);
        let kept: Vec<_> = pairs
            .iter()
            .zip(&keep)
            .filter(|(_, k)| **k)
            .map(|(p, _)| *p)
            .collect();
        if kept.len() < pairs.len() {
            trace!("touch gesture: ignoring slot hand-over(s) among moves {deltas:?}");
        }

        let old: Vec<_> = kept.iter().map(|(old, _)| *old).collect();
        let new: Vec<_> = kept.iter().map(|(_, new)| *new).collect();
        let Some(prev_centroid) = mean(old.iter().copied()) else {
            let centroid = mean(self.sample.iter().map(|(_, pos)| *pos)).unwrap();
            return Some((Point::from((0., 0.)), 1., centroid));
        };
        let delta = mean(new.iter().copied()).unwrap() - prev_centroid;
        let (old_spread, new_spread) = (spread(&old), spread(&new));
        if kept.len() >= 2 {
            self.last_extent_delta = extent(&new) - extent(&old);
        }
        let ratio = if kept.len() >= 2 && old_spread > 1. && new_spread > 1. {
            new_spread / old_spread
        } else {
            1.
        };
        self.speed = length(delta) / dt.max(TOUCH_MIN_FRAME_MS);
        Some((delta, ratio, prev_centroid))
    }

    /// Forgets the events since the last sample (unclaimed sequences need no movement).
    pub fn skip_sample(&mut self) {
        self.pending.clear();
    }

    /// The delivered touch points were cancelled at the client.
    pub fn mark_cancelled(&mut self) {
        for point in &mut self.points {
            point.delivered = false;
        }
    }

    pub fn delivered_slots(&self) -> Vec<(TouchSlot, Point<f64, Logical>)> {
        self.points
            .iter()
            .filter(|p| p.delivered)
            .map(|p| (p.slot, p.pos))
            .collect()
    }
}

/// Whether the contents under a point are the empty plane (no window, no layer surface other
/// than a background one such as a wallpaper).
pub(super) fn is_empty_plane(contents: &PointContents) -> bool {
    contents.window.is_none()
        && contents
            .layer
            .as_ref()
            .is_none_or(|layer| layer.layer() == Layer::Background)
}

/// Whether a touch grab of niri's own (Mod+touch move, overview touch, DnD) is active.
///
/// Smithay holds an implicit `TouchDownGrab` while a finger delivered to a client is down (it
/// keeps the touch focus): that one does not count. Counting it made every multi-finger claim
/// impossible, since the first finger of such a gesture is always delivered.
pub fn has_touch_grab(handle: &TouchHandle<State>) -> bool {
    handle.is_grabbed()
        && !handle
            .with_grab(|_, grab| grab.as_any().is::<TouchDownGrab<State>>())
            .unwrap_or(false)
}

impl State {
    fn gesture_mod_down(&self) -> bool {
        let mod_key = self.backend.mod_key(&self.niri.config.borrow());
        let mods = self.niri.seat.get_keyboard().unwrap().modifier_state();
        super::modifiers_from_state(mods).contains(mod_key.to_modifiers())
    }

    /// Starts the action of a touchpad swipe once it moved far enough (`cx`, `cy`: physical
    /// movement, not inverted by natural scrolling).
    pub fn touchpad_swipe_decide(&mut self, fingers: u32, cx: f64, cy: f64, time: InputTime) {
        let mod_down = self.gesture_mod_down();
        self.touchpad_swipe_decide_with(fingers, cx, cy, mod_down, time);
    }

    pub fn touchpad_swipe_decide_with(
        &mut self,
        fingers: u32,
        cx: f64,
        cy: f64,
        mod_down: bool,
        time: InputTime,
    ) {
        self.niri.gesture_swipe_swallow = false;
        self.niri.gesture_swipe_ws_horizontal = false;
        let Some(output) = self.niri.output_under_cursor() else {
            self.niri.gesture_swipe_swallow = true;
            return;
        };
        let overview = self.niri.layout.is_overview_open();
        let ws = if overview {
            self.niri
                .workspace_under_cursor(true)
                .map(|(output, ws)| (output, ws.id(), ws.is_canvas()))
        } else {
            // We don't want to accidentally "catch" the wrong workspace during animations.
            self.niri.layout.monitor_for_output(&output).map(|mon| {
                let ws = mon.active_workspace_ref();
                (output.clone(), ws.id(), ws.is_canvas())
            })
        };
        let canvas = ws.as_ref().is_some_and(|(_, _, canvas)| *canvas);

        let mut action = classify_touchpad_swipe(fingers, cx, cy, canvas, overview, mod_down);
        // In rows there is nothing to scroll and no way to a workspace. Three fingers move the aim
        // to the sides. Up and down they do what four do: of four that go down the touchpad may
        // see only three, as the lowest one looks like a resting thumb to libinput.
        if self.niri.layout.is_overview_in_rows() {
            match action {
                SwipeAction::ViewOffset => {
                    debug!("touchpad swipe: {fingers} fingers, decided to move the aim");
                    self.niri.overview_aim_swipe = Some(Default::default());
                    return;
                }
                SwipeAction::WorkspaceSwitch if cy < 0. => action = SwipeAction::SwipeUp,
                SwipeAction::WorkspaceSwitch => action = SwipeAction::SwipeDown,
                SwipeAction::WorkspaceSwitchHorizontal => action = SwipeAction::Ignore,
                _ => (),
            }
        }
        if action == SwipeAction::Resize {
            let factor = self.touchpad_gesture_factor(&output);
            if !self.gesture_resize_begin(None, factor) {
                action = SwipeAction::Ignore;
            }
        }
        if action == SwipeAction::CanvasPan {
            let started = ws
                .as_ref()
                .is_some_and(|(_, id, _)| self.niri.layout.canvas_pan_gesture_begin(*id, true));
            if !started {
                action = classify_touchpad_swipe(fingers, cx, cy, false, overview, false);
            }
        }
        match action {
            SwipeAction::ViewOffset => {
                if let Some((output, ws_id, _)) = ws {
                    if let Some((ws_idx, _)) = self.niri.layout.find_workspace_by_id(ws_id) {
                        self.niri
                            .layout
                            .view_offset_gesture_begin(&output, Some(ws_idx), true);
                    }
                }
            }
            SwipeAction::WorkspaceSwitch => {
                self.niri
                    .layout
                    .workspace_switch_gesture_begin(&output, true);
            }
            SwipeAction::WorkspaceSwitchHorizontal => {
                self.niri
                    .layout
                    .workspace_switch_gesture_begin(&output, true);
                self.niri.gesture_swipe_ws_horizontal = true;
            }
            SwipeAction::SwipeUp | SwipeAction::SwipeDown => {
                let up = action == SwipeAction::SwipeUp;
                let trigger = if up {
                    Trigger::TouchpadSwipe4Up
                } else {
                    Trigger::TouchpadSwipe4Down
                };
                if self.swipe_trigger_has_bind(trigger) {
                    self.fire_swipe_trigger(trigger, time);
                    self.niri.gesture_swipe_swallow = true;
                } else {
                    let moved = std::mem::take(&mut self.niri.gesture_swipe_undecided_up);
                    self.niri.gesture_swipe_swallow = !self.overview_swipe_begin(up, moved);
                }
            }
            SwipeAction::Ignore => self.niri.gesture_swipe_swallow = true,
            SwipeAction::CanvasPan | SwipeAction::Resize => (),
        }
        debug!("touchpad swipe: {fingers} fingers, decided {action:?}");
    }

    fn swipe_trigger_bind(&mut self, trigger: Trigger) -> Option<Bind> {
        let mod_key = self.backend.mod_key(&self.niri.config.borrow());
        let mods = self.niri.seat.get_keyboard().unwrap().modifier_state();
        self.find_pointer_bind(mod_key, trigger, mods)
    }

    /// Whether a bind is configured for the swipe `trigger` (with the current modifiers).
    /// Without one the swipe drives niri's own overview.
    pub fn swipe_trigger_has_bind(&mut self, trigger: Trigger) -> bool {
        self.swipe_trigger_bind(trigger).is_some()
    }

    /// Runs the bind of a discrete swipe `trigger` (once).
    pub fn fire_swipe_trigger(&mut self, trigger: Trigger, time: InputTime) {
        if let Some(bind) = self.swipe_trigger_bind(trigger) {
            debug!("gesture trigger {trigger:?} fired: bind {:?}", bind.action);
            self.handle_bind(bind, true, time);
        }
    }

    /// Starts opening or closing niri's own overview with the fingers, which `moved` this much
    /// until their direction was decided. `false` for a swipe down with the overview closed: it
    /// has nothing to close, and the gesture would report the overview as open until it ends.
    fn overview_swipe_begin(&mut self, up: bool, moved: SwipeTracker) -> bool {
        if !up && !self.niri.layout.is_overview_open() {
            return false;
        }
        self.niri.layout.overview_gesture_begin_with(moved);
        self.niri.queue_redraw_all();
        true
    }

    fn touchpad_gesture_factor(&self, output: &Output) -> f64 {
        let width = self
            .niri
            .global_space
            .output_geometry(output)
            .map_or(1200., |geo| f64::from(geo.size.w));
        (width / TOUCHPAD_GESTURE_MOVEMENT).max(0.1)
    }

    /// Starts a gesture resize of `window`, or of the window under the pointer, or of the
    /// focused window. Grows to the right and bottom.
    pub fn gesture_resize_begin(&mut self, window: Option<Window>, factor: f64) -> bool {
        self.gesture_resize_begin_edges(window, factor, ResizeEdge::RIGHT | ResizeEdge::BOTTOM)
    }

    /// [`Self::gesture_resize_begin`] moving the given `edges` (like niri's Mod + right-button
    /// resize).
    pub fn gesture_resize_begin_edges(
        &mut self,
        window: Option<Window>,
        factor: f64,
        edges: ResizeEdge,
    ) -> bool {
        self.gesture_resize_end();

        let window = window
            .or_else(|| {
                let pos = self.niri.seat.get_pointer()?.current_location();
                self.niri.contents_under(pos).window.map(|(w, _)| w)
            })
            .or_else(|| self.niri.layout.focus().map(|m| m.window.clone()));
        let Some(window) = window else {
            return false;
        };

        self.niri.layout.activate_window(&window);
        if !self
            .niri
            .layout
            .interactive_resize_begin(window.clone(), edges)
        {
            return false;
        }
        self.niri.gesture_resize = Some(GestureResize {
            window,
            delta: Point::from((0., 0.)),
            factor,
            base: None,
        });
        self.niri.queue_redraw_all();
        true
    }

    /// Starts a pinch resize of `window` (see [`Self::gesture_resize_begin`] for `None`): the
    /// window's size follows the pinch scale ([`Self::gesture_resize_scale`]).
    pub fn gesture_resize_begin_pinch(&mut self, window: Option<Window>) -> bool {
        if !self.gesture_resize_begin(window, 1.) {
            return false;
        }
        let resize = self.niri.gesture_resize.as_mut().unwrap();
        let Some(base) = self
            .niri
            .layout
            .interactive_resize_view_size(&resize.window)
        else {
            self.gesture_resize_end();
            return false;
        };
        resize.base = Some(base);
        true
    }

    /// Touchpad pinch begin: Mod + pinch over a window resizes it; on a strip workspace Mod +
    /// pinch with no window under the pointer resizes the focused window. Over the empty canvas
    /// plane the pinch zooms instead (`canvas_pinch_begin`), Mod or not. Returns whether the
    /// pinch resizes.
    pub fn touchpad_pinch_resize_begin(&mut self) -> bool {
        if self.niri.is_locked()
            || self.niri.layout.is_overview_open()
            || self.niri.screenshot_ui.is_open()
            || self.niri.window_mru_ui.is_open()
            || self.niri.pointer_over_top_layer()
            || !self.gesture_mod_down()
        {
            return false;
        }
        let window = self
            .niri
            .pointer_contents
            .window
            .as_ref()
            .map(|(w, _)| w.clone());
        if window.is_none() && self.niri.canvas_under_cursor().is_some() {
            return false;
        }
        let window = window.or_else(|| self.niri.layout.focus().map(|m| m.window.clone()));
        if window.is_none() || !self.gesture_resize_begin_pinch(window) {
            return false;
        }
        debug!("touchpad pinch: Mod + pinch resizes a window");
        self.niri.pinch_resize = true;
        true
    }

    /// Sets a pinch resize to `scale` times the size at its start (both axes). Returns whether
    /// one is ongoing.
    pub fn gesture_resize_scale(&mut self, scale: f64) -> bool {
        let Some(resize) = &mut self.niri.gesture_resize else {
            return false;
        };
        let Some(base) = resize.base else {
            return false;
        };
        if !resize.window.alive() {
            self.gesture_resize_end();
            return true;
        }
        resize.delta = base.upscale(scale.clamp(0.05, 20.) - 1.);
        let (window, delta) = (resize.window.clone(), resize.delta);
        if !self.niri.layout.interactive_resize_update(&window, delta) {
            self.gesture_resize_end();
        }
        self.niri.queue_redraw_all();
        true
    }

    /// Feeds a gesture resize with `delta` gesture units. Returns whether one is ongoing.
    pub fn gesture_resize_update(&mut self, delta: Point<f64, Logical>) -> bool {
        let Some(resize) = &mut self.niri.gesture_resize else {
            return false;
        };
        if resize.base.is_some() {
            // A pinch resize: movement does not resize (or move) the window.
            return true;
        }
        if !resize.window.alive() {
            self.gesture_resize_end();
            return true;
        }
        resize.delta += delta.upscale(resize.factor);
        let (window, delta) = (resize.window.clone(), resize.delta);
        if !self.niri.layout.interactive_resize_update(&window, delta) {
            self.gesture_resize_end();
        }
        self.niri.queue_redraw_all();
        true
    }

    /// Ends a gesture resize. Returns whether one was ongoing.
    pub fn gesture_resize_end(&mut self) -> bool {
        let Some(resize) = self.niri.gesture_resize.take() else {
            return false;
        };
        self.niri.layout.interactive_resize_end(&resize.window);
        self.niri.queue_redraw_all();
        true
    }

    /// Two-finger touchpad scroll over the empty canvas plane pans the canvas, until the scroll
    /// stops. Returns whether the event was consumed.
    pub fn canvas_scroll_pan(
        &mut self,
        source: AxisSource,
        horizontal: f64,
        vertical: f64,
        timestamp: Duration,
        in_overview: bool,
        no_mods: bool,
    ) -> bool {
        let stop = horizontal == 0. && vertical == 0.;
        if self.niri.canvas_scroll_pan {
            if stop || source != AxisSource::Finger {
                self.niri.canvas_scroll_pan = false;
                let time = stop.then_some(timestamp);
                if let Some(Some(output)) =
                    self.niri.layout.canvas_pan_gesture_end(time, Some(false))
                {
                    self.niri.queue_redraw(&output);
                }
                return stop;
            }
            let delta = self.scroll_pan_delta(horizontal, vertical);
            match self
                .niri
                .layout
                .canvas_pan_gesture_update(delta, timestamp, false)
            {
                Some(output) => {
                    if let Some(output) = output {
                        self.niri.queue_redraw(&output);
                    }
                    return true;
                }
                None => {
                    // The workspace went away or stopped being a canvas.
                    self.niri.canvas_scroll_pan = false;
                    return false;
                }
            }
        }

        if source != AxisSource::Finger
            || stop
            || !no_mods
            || in_overview
            || self.niri.is_locked()
            || self.niri.screenshot_ui.is_open()
            || self.niri.window_mru_ui.is_open()
        {
            return false;
        }
        let Some(pointer) = self.niri.seat.get_pointer() else {
            return false;
        };
        let contents = self.niri.contents_under(pointer.current_location());
        if contents.overview || !is_empty_plane(&contents) {
            return false;
        }
        let Some((_, ws_id, _)) = self.niri.canvas_under_cursor() else {
            return false;
        };
        if !self.niri.layout.canvas_pan_gesture_begin(ws_id, false) {
            return false;
        }
        self.niri.canvas_scroll_pan = true;
        let delta = self.scroll_pan_delta(horizontal, vertical);
        if let Some(Some(output)) = self
            .niri
            .layout
            .canvas_pan_gesture_update(delta, timestamp, false)
        {
            self.niri.queue_redraw(&output);
        }
        true
    }

    fn scroll_pan_delta(&self, horizontal: f64, vertical: f64) -> Point<f64, Logical> {
        let (h, v) = self
            .niri
            .config
            .borrow()
            .input
            .touchpad
            .scroll_factor
            .map_or((1., 1.), |x| x.h_v_factors());
        Point::from((horizontal * h, vertical * v))
    }

    // ---------------------------------------------------------------------------------------
    // Touchscreen.
    // ---------------------------------------------------------------------------------------

    /// Whether `pos` is on the empty plane of a canvas, and whether it is near an output edge.
    fn touch_plane_info(&self, pos: Point<f64, Logical>) -> (bool, bool) {
        let Some((output, pos_within)) = self.niri.output_under(pos) else {
            return (false, false);
        };
        let edge = self
            .niri
            .global_space
            .output_geometry(output)
            .is_some_and(|geo| {
                let (w, h) = (f64::from(geo.size.w), f64::from(geo.size.h));
                let m = TOUCH_EDGE_MARGIN;
                pos_within.x < m || pos_within.y < m || pos_within.x > w - m || pos_within.y > h - m
            });
        let canvas = self
            .niri
            .layout
            .canvas_workspace_under(output, pos_within)
            .is_some();
        let contents = self.niri.contents_under(pos);
        let plane = canvas && !contents.overview && is_empty_plane(&contents);
        (plane, edge)
    }

    fn touch_gestures_allowed(&self) -> bool {
        self.touch_gestures_allowed_except_grab() && !self.touch_is_grabbed()
    }

    fn touch_is_grabbed(&self) -> bool {
        self.niri
            .seat
            .get_touch()
            .is_some_and(|handle| has_touch_grab(&handle))
    }

    fn touch_gestures_allowed_except_grab(&self) -> bool {
        !(self.touch_gestures_blocked_by_ui() || self.niri.layout.is_overview_open())
    }

    fn touch_gestures_blocked_by_ui(&self) -> bool {
        self.niri.is_locked()
            || self.niri.screenshot_ui.is_open()
            || self.niri.window_mru_ui.is_open()
            || self.niri.exit_confirm_dialog.is_open()
    }

    /// In the overview niri handles the touch, but the fourth finger that just landed claims it
    /// for a four-finger swipe, unless the first one is dragging a window (or another grab
    /// runs). On `true` the caller cancels niri's grab, which then ends without side effects.
    fn touch_overview_take_over(&mut self, time: Duration) -> bool {
        if self.niri.touch_tracker.points.len() < 4
            || !self.niri.layout.is_overview_open()
            || self.touch_gestures_blocked_by_ui()
        {
            return false;
        }
        let Some(handle) = self.niri.seat.get_touch() else {
            return false;
        };
        let free = !has_touch_grab(&handle)
            || handle
                .with_grab(|_, grab| {
                    grab.as_any()
                        .downcast_ref::<TouchOverviewGrab>()
                        .is_some_and(|grab| grab.take_over(time))
                })
                .unwrap_or(false);
        if free {
            self.niri.touch_tracker.claim_last_finger(time);
        }
        free
    }

    /// Whether a touch at `pos` may be part of a Mod + pinch resize: Mod held, on a window,
    /// and no grab but the implicit one or the Mod + touch window move of the first finger
    /// (which the claim ends).
    fn touch_mod_window(&self, pos: Point<f64, Logical>) -> bool {
        self.gesture_mod_down()
            && self.touch_gestures_allowed_except_grab()
            && self.niri.seat.get_touch().is_none_or(|handle| {
                !has_touch_grab(&handle)
                    || handle
                        .with_grab(|_, grab| grab.as_any().is::<MoveGrab>())
                        .unwrap_or(false)
            })
            && self.niri.contents_under(pos).window.is_some()
    }

    /// Samples the movement when an event for `slot` shows that a new touch frame began
    /// without a frame event.
    fn touch_gesture_flush_for(&mut self, slot: TouchSlot, time: Duration) {
        if self.niri.touch_tracker.is_new_frame(slot) {
            self.touch_gesture_frame(time);
        }
    }

    pub fn touch_gesture_down(
        &mut self,
        slot: TouchSlot,
        pos: Point<f64, Logical>,
        time: Duration,
    ) -> TouchVerdict {
        let allow = self.touch_gestures_allowed();
        let (plane, edge) = if allow {
            self.touch_plane_info(pos)
        } else {
            (false, false)
        };
        if self.niri.touch_tracker.is_stale(time) {
            // Events were lost (e.g. a device removed mid-gesture): start over.
            self.touch_gesture_end(None, "stale (no touch event for 5 s)");
        }
        if let Some(lifted) = self.niri.touch_tracker.lifted_at {
            // The overview does not end a gesture: it may be open because of this very one.
            let go_on = !self.touch_gestures_blocked_by_ui() && !self.touch_is_grabbed();
            let gap = time.saturating_sub(lifted);
            if gap > TOUCH_DROPOUT_GRACE {
                // The grace timer did not get to run before this event.
                self.touch_gesture_end(Some(lifted), "lifted (grace time over)");
            } else if !go_on {
                self.touch_gesture_end(Some(lifted), "lifted (gestures not allowed now)");
            } else {
                self.touch_grace_timer_cancel();
            }
        }
        let mod_window = self.touch_mod_window(pos);
        self.touch_gesture_flush_for(slot, time);
        let verdict = self
            .niri
            .touch_tracker
            .down_with(slot, pos, time, plane, edge, allow, mod_window);
        if verdict == TouchVerdict::Deliver && self.touch_overview_take_over(time) {
            return TouchVerdict::Claim;
        }
        verdict
    }

    pub fn touch_gesture_motion(
        &mut self,
        slot: TouchSlot,
        pos: Point<f64, Logical>,
        time: Duration,
    ) -> TouchVerdict {
        self.touch_gesture_flush_for(slot, time);
        self.niri.touch_tracker.motion(slot, pos, time)
    }

    pub fn touch_gesture_up(&mut self, slot: TouchSlot, time: Duration) -> TouchVerdict {
        self.touch_gesture_flush_for(slot, time);
        let (verdict, ended) = self.niri.touch_tracker.up(slot, time);
        if ended && self.niri.touch_tracker.claimed {
            self.touch_grace_timer_start();
        }
        verdict
    }

    /// End of a touch frame: applies the movement of a claimed sequence.
    pub fn touch_gesture_frame(&mut self, time: Duration) {
        if self.niri.touch_tracker.claimed {
            self.touch_gesture_step(time);
        } else {
            self.niri.touch_tracker.skip_sample();
        }
    }

    /// Cancels the touchscreen gesture (libinput touch cancel, device removed).
    pub fn touch_gesture_cancel(&mut self) {
        self.touch_gesture_end(None, "cancelled");
    }

    /// No finger came back within the grace time after all lifted: ends the gesture with the
    /// release time of the last finger. Called by the grace timer.
    pub fn touch_gesture_grace_expired(&mut self) {
        if let Some(lifted) = self.niri.touch_tracker.lifted_at {
            self.touch_gesture_end(Some(lifted), "lifted");
        }
    }

    fn touch_grace_timer_start(&mut self) {
        self.touch_grace_timer_cancel();
        let timer = Timer::from_duration(TOUCH_DROPOUT_GRACE);
        let token = self
            .niri
            .event_loop
            .insert_source(timer, |_, _, state| {
                state.niri.touch_grace_timer = None;
                state.touch_gesture_grace_expired();
                TimeoutAction::Drop
            })
            .unwrap();
        self.niri.touch_grace_timer = Some(token);
    }

    fn touch_grace_timer_cancel(&mut self) {
        if let Some(token) = self.niri.touch_grace_timer.take() {
            self.niri.event_loop.remove(token);
        }
    }

    /// Ends whatever the sequence was doing and resets the recogniser; glides / snaps with a
    /// release time, stops in place without one.
    fn touch_gesture_end(&mut self, release: Option<Duration>, reason: &str) {
        self.touch_grace_timer_cancel();
        let tracker = std::mem::take(&mut self.niri.touch_tracker);
        if !tracker.claimed {
            return;
        }
        debug!(
            "touch gesture: finished {:?} ({reason}; peak {} fingers)",
            tracker.mode, tracker.peak
        );
        let layout = &mut self.niri.layout;
        match tracker.mode {
            Some(TouchMode::Canvas) => {
                layout.canvas_pan_gesture_end(release, Some(false));
                if tracker.zoom_active {
                    layout.canvas_zoom_gesture_end();
                }
            }
            Some(TouchMode::StripHorizontal) => {
                layout.view_offset_gesture_end_at(Some(false), release);
            }
            Some(TouchMode::StripVertical) | Some(TouchMode::WorkspaceHorizontal) => {
                layout.workspace_switch_gesture_end_at(Some(false), release);
            }
            Some(TouchMode::PinchResize | TouchMode::CornerResize) => {
                self.gesture_resize_end();
            }
            Some(TouchMode::Overview) => {
                layout.overview_gesture_end_at(release);
            }
            Some(TouchMode::Pending | TouchMode::Ignore | TouchMode::Fired) | None => (),
        }
        self.niri.queue_redraw_all();
    }

    /// Applies the movement of a claimed sequence since the last frame.
    fn touch_gesture_step(&mut self, time: Duration) {
        let Some((mut delta, ratio, prev_centroid)) = self.niri.touch_tracker.step(time) else {
            return;
        };
        let mut extent_delta = self.niri.touch_tracker.last_extent_delta;

        if self.niri.touch_tracker.mode == Some(TouchMode::Pending) {
            let t = &mut self.niri.touch_tracker;
            t.decide_acc += delta;
            t.decide_up.push(-delta.y, time);
            t.decide_log_scale += ratio.ln();
            t.decide_extent += extent_delta;
            let ready = if t.mod_pinch {
                // A Mod + two-finger resize decides on their common movement (corner drag) or
                // the change of their distance (pinch), whichever reaches the distance first.
                length(t.decide_acc).max(length(t.decide_extent)) >= TOUCH_DECIDE_DISTANCE
            } else {
                let moved = length(t.decide_acc) >= TOUCH_DECIDE_DISTANCE;
                // Four fingers only swipe.
                let pinched = t.peak < 4 && t.decide_log_scale.abs() >= TOUCH_PINCH_DEAD_ZONE;
                // Fingers of one hand land within a few frames; the device reports some late.
                // Wait for them so that a 4-finger swipe is not taken for 3 fingers.
                let settled = t.peak >= 4 || time.saturating_sub(t.peak_time) >= TOUCH_SETTLE;
                (moved || pinched) && settled
            };
            if !ready {
                return;
            }
            let acc = t.decide_acc;
            self.touch_gesture_decide(acc, prev_centroid, time);
            // The movement withheld until the decision is applied now, so nothing is lost.
            match self.niri.touch_tracker.mode {
                Some(
                    TouchMode::Canvas
                    | TouchMode::StripHorizontal
                    | TouchMode::StripVertical
                    | TouchMode::WorkspaceHorizontal,
                ) => delta = acc,
                // The gesture began with it (`decide_up`).
                Some(TouchMode::Overview) => delta = Point::from((0., 0.)),
                Some(TouchMode::PinchResize) => {
                    extent_delta = self.niri.touch_tracker.decide_extent;
                }
                Some(TouchMode::CornerResize) => delta = acc,
                _ => (),
            }
        }

        let mode = self.niri.touch_tracker.mode;
        match mode {
            Some(TouchMode::Canvas) => self.touch_canvas_step(delta, ratio, prev_centroid, time),
            Some(TouchMode::StripHorizontal) => {
                match self
                    .niri
                    .layout
                    .view_offset_gesture_update(-delta.x, time, false)
                {
                    Some(Some(output)) => self.niri.queue_redraw(&output),
                    Some(None) => (),
                    None => self.touch_gesture_lost(),
                }
            }
            Some(TouchMode::StripVertical) | Some(TouchMode::WorkspaceHorizontal) => {
                // Fingers up / left: the next workspace.
                let d = if mode == Some(TouchMode::StripVertical) {
                    -delta.y
                } else {
                    -delta.x
                };
                match self
                    .niri
                    .layout
                    .workspace_switch_gesture_update(d, time, false)
                {
                    Some(Some(output)) => self.niri.queue_redraw(&output),
                    Some(None) => (),
                    None => self.touch_gesture_lost(),
                }
            }
            Some(TouchMode::Overview) => {
                // Fingers up: more open.
                match self.niri.layout.overview_gesture_update(-delta.y, time) {
                    Some(true) => self.niri.queue_redraw_all(),
                    Some(false) => (),
                    None => self.touch_gesture_lost(),
                }
            }
            Some(TouchMode::CornerResize) => {
                // The grabbed edges / corner follow the fingers, 1:1 in view pixels.
                if self.niri.gesture_resize.is_none() || !self.gesture_resize_update(delta) {
                    self.touch_gesture_lost();
                }
            }
            Some(TouchMode::PinchResize) => {
                // Width follows the horizontal distance of the fingers, height the vertical
                // one, 1:1 in view pixels, on the axes locked at the start; their common
                // movement is ignored.
                let (w, h) = self.niri.touch_tracker.resize_axes;
                let d = Point::from((
                    if w { extent_delta.x } else { 0. },
                    if h { extent_delta.y } else { 0. },
                ));
                if self.niri.gesture_resize.is_none() || !self.gesture_resize_update(d) {
                    self.touch_gesture_lost();
                }
            }
            Some(TouchMode::Pending | TouchMode::Ignore | TouchMode::Fired) | None => (),
        }
    }

    /// The layout gesture of the claimed sequence went away (workspace switched or closed,
    /// window gone, ...): swallow the rest.
    fn touch_gesture_lost(&mut self) {
        debug!(
            "touch gesture: {:?} ended by the layout, ignoring the rest of the touch",
            self.niri.touch_tracker.mode
        );
        self.niri.touch_tracker.mode = Some(TouchMode::Ignore);
    }

    fn touch_gesture_decide(
        &mut self,
        acc: Point<f64, Logical>,
        centroid: Point<f64, Logical>,
        time: Duration,
    ) {
        let fingers = self.niri.touch_tracker.peak;
        let mod_pinch = self.niri.touch_tracker.mod_pinch;
        let under = self
            .niri
            .output_under(centroid)
            .map(|(o, p)| (o.clone(), p));
        let mut mode = TouchMode::Ignore;
        let mut why = "no output under the fingers";

        if let Some((output, pos_within)) = under {
            let canvas_ws = self
                .niri
                .layout
                .canvas_workspace_under(&output, pos_within)
                .map(|(id, _)| id);
            let kind = classify_touch(fingers, acc, canvas_ws.is_some(), mod_pinch);
            let input_time = InputTime::from_micros(time.as_micros() as u64);
            let vertical = matches!(kind, TouchKind::SwipeUp | TouchKind::SwipeDown);
            match kind {
                _ if !vertical && self.niri.layout.is_overview_open() => {
                    why = "in the overview only vertical 4-finger swipes work";
                }
                TouchKind::PinchResize => {
                    // The window under the fingers, else under the first finger.
                    let window = self
                        .niri
                        .contents_under(centroid)
                        .window
                        .or_else(|| {
                            let first = self.niri.touch_tracker.points.first()?.start;
                            self.niri.contents_under(first).window
                        })
                        .map(|(w, _)| w);
                    why = "no window to resize under the fingers";
                    let t = &self.niri.touch_tracker;
                    let drag = mod_two_finger_kind(t.decide_acc, t.decide_extent)
                        == ModTwoFingerKind::CornerDrag;
                    if window.is_some() && drag {
                        // Edges picked like niri's Mod + right-button resize, from where the
                        // fingers' centroid landed.
                        let landed = mean(t.points.iter().take(2).map(|p| p.start));
                        let edges = landed
                            .and_then(|landed| {
                                let (output, within) = self.niri.output_under(landed)?;
                                self.niri.layout.resize_edges_under(output, within)
                            })
                            .unwrap_or(ResizeEdge::empty());
                        why = "no edge to resize under the fingers";
                        if !edges.is_empty() && self.gesture_resize_begin_edges(window, 1., edges) {
                            mode = TouchMode::CornerResize;
                            debug!("touch gesture: Mod + two-finger drag resizes edges {edges:?}");
                        }
                    } else if window.is_some() && self.gesture_resize_begin(window, 1.) {
                        mode = TouchMode::PinchResize;
                        let t = &mut self.niri.touch_tracker;
                        t.resize_axes = resize_axes(t.decide_extent);
                        debug!(
                            "touch gesture: Mod + pinch resize, axes (width, height) {:?}",
                            t.resize_axes
                        );
                    }
                }
                TouchKind::SwipeUp | TouchKind::SwipeDown => {
                    let trigger = if kind == TouchKind::SwipeUp {
                        Trigger::TouchscreenSwipe4Up
                    } else {
                        Trigger::TouchscreenSwipe4Down
                    };
                    why = "no overview to close";
                    if self.swipe_trigger_has_bind(trigger) {
                        self.fire_swipe_trigger(trigger, input_time);
                        mode = TouchMode::Fired;
                    } else {
                        let moved = std::mem::take(&mut self.niri.touch_tracker.decide_up);
                        if self.overview_swipe_begin(kind == TouchKind::SwipeUp, moved) {
                            mode = TouchMode::Overview;
                        }
                    }
                }
                TouchKind::WorkspaceHorizontal => {
                    self.niri
                        .layout
                        .workspace_switch_gesture_begin(&output, false);
                    mode = TouchMode::WorkspaceHorizontal;
                }
                TouchKind::Canvas => {
                    why = "the canvas refused the pan";
                    if let Some(ws_id) = canvas_ws {
                        if self.niri.layout.canvas_pan_gesture_begin(ws_id, false) {
                            mode = TouchMode::Canvas;
                        }
                    }
                }
                TouchKind::StripHorizontal => {
                    let ws_id = self
                        .niri
                        .layout
                        .monitor_for_output(&output)
                        .map(|mon| mon.active_workspace_ref().id());
                    let idx = ws_id
                        .and_then(|id| self.niri.layout.find_workspace_by_id(id))
                        .map(|(idx, _)| idx);
                    why = "no workspace for the strip scroll";
                    if let Some(idx) = idx {
                        self.niri
                            .layout
                            .view_offset_gesture_begin(&output, Some(idx), false);
                        mode = TouchMode::StripHorizontal;
                    }
                }
                TouchKind::WorkspaceVertical => {
                    self.niri
                        .layout
                        .workspace_switch_gesture_begin(&output, false);
                    mode = TouchMode::StripVertical;
                }
                TouchKind::Ignore => why = "a strip gesture needs 3 fingers",
            }
        }
        if mode == TouchMode::Ignore {
            debug!(
                "touch gesture: decided Ignore ({why}; peak {fingers} fingers, moved {:.0},{:.0})",
                acc.x, acc.y
            );
        } else {
            debug!(
                "touch gesture: decided {mode:?} (peak {fingers} fingers, {} down, moved {:.0},{:.0})",
                self.niri.touch_tracker.points.len(),
                acc.x,
                acc.y
            );
        }
        self.niri.touch_tracker.mode = Some(mode);
    }

    fn touch_canvas_step(
        &mut self,
        delta: Point<f64, Logical>,
        ratio: f64,
        prev_centroid: Point<f64, Logical>,
        time: Duration,
    ) {
        if ratio != 1. {
            let anchor = self
                .niri
                .output_under(prev_centroid)
                .and_then(|(output, pos)| self.niri.layout.canvas_workspace_under(output, pos));
            let t = &mut self.niri.touch_tracker;
            t.zoom_log_scale += ratio.ln();
            if !t.zoom_active && t.zoom_log_scale.abs() >= TOUCH_PINCH_DEAD_ZONE {
                if let Some((ws_id, _)) = anchor {
                    if self.niri.layout.canvas_zoom_gesture_begin(ws_id) {
                        debug!("touch gesture: pinch zoom started");
                        let t = &mut self.niri.touch_tracker;
                        t.zoom_active = true;
                        t.zoom_scale = 1.;
                    }
                }
            } else if t.zoom_active {
                t.zoom_scale *= ratio;
                let scale = t.zoom_scale;
                if let Some(Some(output)) = self
                    .niri
                    .layout
                    .canvas_zoom_gesture_update(scale, anchor.map(|(_, a)| a))
                {
                    self.niri.queue_redraw(&output);
                }
            }
        }

        // The plane follows the fingers: the view moves against them.
        match self.niri.layout.canvas_pan_gesture_update(
            Point::from((-delta.x, -delta.y)),
            time,
            false,
        ) {
            Some(Some(output)) => self.niri.queue_redraw(&output),
            Some(None) => (),
            None => self.touch_gesture_lost(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(n: u32) -> TouchSlot {
        TouchSlot::from(Some(n))
    }

    fn p(x: f64, y: f64) -> Point<f64, Logical> {
        Point::from((x, y))
    }

    const T: Duration = Duration::from_millis(1);

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn close(a: Point<f64, Logical>, b: Point<f64, Logical>) -> bool {
        length(a - b) < 1e-9
    }

    #[test]
    fn touchpad_classification() {
        use SwipeAction::*;
        // Canvas: any direction pans; strip keeps niri's split.
        assert_eq!(
            classify_touchpad_swipe(3, 20., 1., true, false, false),
            CanvasPan
        );
        assert_eq!(
            classify_touchpad_swipe(3, 1., 20., true, false, false),
            CanvasPan
        );
        assert_eq!(
            classify_touchpad_swipe(3, 20., 1., false, false, false),
            ViewOffset
        );
        assert_eq!(
            classify_touchpad_swipe(3, 1., 20., false, false, false),
            WorkspaceSwitch
        );
        // Overview keeps niri's behaviour, also over a canvas.
        assert_eq!(
            classify_touchpad_swipe(3, 1., 20., true, true, false),
            WorkspaceSwitch
        );
        assert_eq!(
            classify_touchpad_swipe(3, 20., 1., true, true, true),
            ViewOffset
        );
        // Mod: resize on both kinds.
        assert_eq!(
            classify_touchpad_swipe(3, 1., 20., true, false, true),
            Resize
        );
        assert_eq!(
            classify_touchpad_swipe(3, 20., 1., false, false, true),
            Resize
        );
        // 4 fingers, on both kinds (and with Mod): up / down fire the swipe binds (physical
        // direction, negative y is up), left / right switch workspaces.
        for canvas in [false, true] {
            for mod_down in [false, true] {
                let c = |cx, cy| classify_touchpad_swipe(4, cx, cy, canvas, false, mod_down);
                assert_eq!(c(1., -20.), SwipeUp);
                assert_eq!(c(-1., 20.), SwipeDown);
                assert_eq!(c(-20., 1.), WorkspaceSwitchHorizontal);
                assert_eq!(c(20., -1.), WorkspaceSwitchHorizontal);
            }
        }
        assert_eq!(
            classify_touchpad_swipe(5, 1., 20., false, false, false),
            Ignore
        );
    }

    #[test]
    fn touchscreen_classification() {
        use TouchKind::*;
        let up = p(2., -20.);
        let down = p(-2., 20.);
        let left = p(-20., 2.);
        let right = p(20., -2.);
        // 3 fingers: unchanged (canvas pan, strip scroll / workspace switch).
        for acc in [up, down, left, right] {
            assert_eq!(classify_touch(3, acc, true, false), Canvas);
        }
        assert_eq!(classify_touch(3, left, false, false), StripHorizontal);
        assert_eq!(classify_touch(3, up, false, false), WorkspaceVertical);
        // 4 fingers (and more), on both kinds: swipe binds and the horizontal switch.
        for peak in [4, 5, 6] {
            for canvas in [false, true] {
                assert_eq!(classify_touch(peak, up, canvas, false), SwipeUp);
                assert_eq!(classify_touch(peak, down, canvas, false), SwipeDown);
                assert_eq!(
                    classify_touch(peak, left, canvas, false),
                    WorkspaceHorizontal
                );
                assert_eq!(
                    classify_touch(peak, right, canvas, false),
                    WorkspaceHorizontal
                );
            }
        }
        // 1 and 2 fingers: canvas only.
        assert_eq!(classify_touch(2, up, true, false), Canvas);
        assert_eq!(classify_touch(2, up, false, false), Ignore);
        // A Mod + two-finger pinch on a window resizes, whatever else happened.
        for peak in [2, 3, 4] {
            assert_eq!(classify_touch(peak, up, true, true), PinchResize);
            assert_eq!(classify_touch(peak, left, false, true), PinchResize);
        }
    }

    #[test]
    fn mod_two_finger_kind_drag_or_pinch() {
        use ModTwoFingerKind::*;
        // Together, with the recorded drift of the distance: a drag.
        assert_eq!(mod_two_finger_kind(p(16., 0.), p(0., 8.)), CornerDrag);
        assert_eq!(mod_two_finger_kind(p(-12., 12.), p(5., 5.)), CornerDrag);
        // Symmetric spread, or one finger held: a pinch.
        assert_eq!(mod_two_finger_kind(p(0., 1.), p(16., 0.)), Pinch);
        assert_eq!(mod_two_finger_kind(p(8., 0.), p(16., 0.)), Pinch);
        // Ambiguous: a drag.
        assert_eq!(mod_two_finger_kind(p(12., 0.), p(16., 0.)), CornerDrag);
    }

    #[test]
    fn mod_pinch_claims_on_a_window_only() {
        // Mod + two fingers on a window.
        let mut t = TouchTracker::default();
        t.down_with(slot(0), p(10., 10.), T, false, false, true, true);
        assert_eq!(
            t.down_with(slot(1), p(60., 10.), T, false, false, false, true),
            TouchVerdict::Claim
        );
        assert!(t.mod_pinch);
        // Without Mod (or with one finger off the window): delivered.
        let mut t = TouchTracker::default();
        t.down_with(slot(0), p(10., 10.), T, false, false, true, false);
        assert_eq!(
            t.down_with(slot(1), p(60., 10.), T, false, false, true, false),
            TouchVerdict::Deliver
        );
        let mut t = TouchTracker::default();
        t.down_with(slot(0), p(10., 10.), T, false, false, true, true);
        assert_eq!(
            t.down_with(slot(1), p(60., 10.), T, false, false, true, false),
            TouchVerdict::Deliver
        );
        assert!(!t.mod_pinch);
    }

    #[test]
    fn third_finger_claims() {
        let mut t = TouchTracker::default();
        assert_eq!(
            t.down(slot(0), p(10., 10.), T, false, false, true),
            TouchVerdict::Deliver
        );
        assert_eq!(
            t.down(slot(1), p(50., 10.), T, false, false, true),
            TouchVerdict::Deliver
        );
        assert_eq!(t.motion(slot(1), p(55., 10.), T), TouchVerdict::Deliver);
        assert_eq!(
            t.down(slot(2), p(90., 10.), T, false, false, true),
            TouchVerdict::Claim
        );
        assert!(t.claimed);
        // The two delivered fingers are the ones to cancel.
        let delivered: Vec<_> = t.delivered_slots().into_iter().map(|(s, _)| s).collect();
        assert_eq!(delivered, vec![slot(0), slot(1)]);
        assert_eq!(
            t.down(slot(3), p(120., 10.), T, false, false, true),
            TouchVerdict::Swallow
        );
        assert_eq!(t.peak, 4);
        assert_eq!(t.motion(slot(0), p(20., 10.), T), TouchVerdict::Swallow);
        assert_eq!(t.up(slot(0), T), (TouchVerdict::Swallow, false));
        assert_eq!(t.up(slot(1), T), (TouchVerdict::Swallow, false));
        assert_eq!(t.up(slot(2), T), (TouchVerdict::Swallow, false));
        assert_eq!(t.lifted_at, None);
        // The last finger: the sequence waits for fingers to come back.
        assert_eq!(t.up(slot(3), ms(7)), (TouchVerdict::Swallow, true));
        assert_eq!(t.lifted_at, Some(ms(7)));
        assert!(t.claimed);
        // One comes back: same sequence, still swallowed.
        assert_eq!(
            t.down(slot(5), p(30., 10.), ms(20), false, false, true),
            TouchVerdict::Swallow
        );
        assert_eq!(t.lifted_at, None);
        assert_eq!(t.peak, 4);
    }

    #[test]
    fn no_claim_when_not_allowed() {
        let mut t = TouchTracker::default();
        for i in 0..4 {
            let v = t.down(slot(i), p(10. * f64::from(i), 0.), T, true, false, false);
            assert_eq!(v, TouchVerdict::Deliver);
        }
        assert!(!t.claimed);
        assert_eq!(t.motion(slot(0), p(100., 100.), T), TouchVerdict::Deliver);
    }

    #[test]
    fn two_plane_fingers_claim_but_not_on_window() {
        let mut t = TouchTracker::default();
        t.down(slot(0), p(200., 200.), T, true, false, true);
        assert_eq!(
            t.down(slot(1), p(300., 200.), T, true, false, true),
            TouchVerdict::Claim
        );

        let mut t = TouchTracker::default();
        t.down(slot(0), p(200., 200.), T, true, false, true);
        assert_eq!(
            t.down(slot(1), p(300., 200.), T, false, false, true),
            TouchVerdict::Deliver
        );
        // The first finger is no longer a plane drag candidate.
        assert_eq!(t.motion(slot(0), p(260., 260.), T), TouchVerdict::Deliver);
        assert!(!t.claimed);
    }

    #[test]
    fn one_finger_plane_drag() {
        let mut t = TouchTracker::default();
        assert_eq!(
            t.down(slot(0), p(200., 200.), ms(10), true, false, true),
            TouchVerdict::Deliver
        );
        assert_eq!(
            t.motion(slot(0), p(203., 200.), ms(17)),
            TouchVerdict::Deliver
        );
        assert_eq!(
            t.motion(slot(0), p(210., 200.), ms(24)),
            TouchVerdict::Claim
        );
        // The first step covers the whole movement since the touch-down.
        let (delta, ratio, _) = t.step(ms(24)).unwrap();
        assert_eq!(delta, p(10., 0.));
        assert_eq!(ratio, 1.);
        assert_eq!(
            t.motion(slot(0), p(215., 205.), ms(31)),
            TouchVerdict::Swallow
        );
        assert_eq!(t.step(ms(31)).unwrap().0, p(5., 5.));
    }

    #[test]
    fn edge_touch_is_not_a_plane_drag() {
        let mut t = TouchTracker::default();
        t.down(slot(0), p(2., 200.), T, true, true, true);
        assert_eq!(t.motion(slot(0), p(100., 200.), T), TouchVerdict::Deliver);
        assert!(!t.claimed);
    }

    #[test]
    fn flicker_of_an_edge_touch_does_not_start_a_plane_drag() {
        let mut t = TouchTracker::default();
        t.down(slot(0), p(2., 200.), ms(0), true, true, true);
        t.motion(slot(0), p(150., 200.), ms(100));
        assert_eq!(t.up(slot(0), ms(107)), (TouchVerdict::Deliver, true));
        // Back 13 ms later, away from the edge: still the edge swipe.
        assert_eq!(
            t.down(slot(0), p(170., 200.), ms(120), true, false, true),
            TouchVerdict::Deliver
        );
        assert_eq!(
            t.motion(slot(0), p(300., 200.), ms(127)),
            TouchVerdict::Deliver
        );
        assert!(!t.claimed);
        t.up(slot(0), ms(134));
        // A real new touch later is a candidate again.
        t.down(slot(0), p(400., 200.), ms(400), true, false, true);
        assert_eq!(
            t.motion(slot(0), p(420., 200.), ms(407)),
            TouchVerdict::Claim
        );
    }

    #[test]
    fn dropout_neither_adds_nor_loses_movement() {
        let mut t = TouchTracker::default();
        for i in 0..3 {
            t.down(slot(i), p(100. * f64::from(i), 0.), T, false, false, true);
        }
        assert!(t.claimed);
        let mut total = p(0., 0.);
        // All three move 10 px per frame.
        for i in 0..3 {
            t.motion(slot(i), p(100. * f64::from(i) + 10., 0.), ms(10));
        }
        total += t.step(ms(10)).unwrap().0;
        // Finger 2 drops out; the others go on.
        t.up(slot(2), ms(20));
        for i in 0..2 {
            t.motion(slot(i), p(100. * f64::from(i) + 20., 0.), ms(20));
        }
        total += t.step(ms(20)).unwrap().0;
        // It comes back in another slot, further along: no jump.
        t.down(slot(7), p(230., 0.), ms(30), false, false, true);
        for i in 0..2 {
            t.motion(slot(i), p(100. * f64::from(i) + 30., 0.), ms(30));
        }
        let (d, ratio, _) = t.step(ms(30)).unwrap();
        assert!(close(d, p(10., 0.)), "{d:?}");
        assert_eq!(ratio, 1.);
        total += d;
        // And moves with the others.
        t.motion(slot(0), p(40., 0.), ms(40));
        t.motion(slot(1), p(140., 0.), ms(40));
        t.motion(slot(7), p(240., 0.), ms(40));
        total += t.step(ms(40)).unwrap().0;
        assert!(close(total, p(40., 0.)), "{total:?}");
        assert_eq!(t.peak, 3);
    }

    #[test]
    fn slot_handed_to_another_finger_is_ignored() {
        let mut t = TouchTracker::default();
        for i in 0..3 {
            t.down(slot(i), p(100. * f64::from(i), 0.), T, false, false, true);
        }
        // Slot 2 now reports a finger 300 px away; the others moved 5 px.
        t.motion(slot(0), p(5., 0.), ms(8));
        t.motion(slot(1), p(105., 0.), ms(8));
        t.motion(slot(2), p(-100., 0.), ms(8));
        let (d, ratio, _) = t.step(ms(8)).unwrap();
        assert!(close(d, p(5., 0.)), "{d:?}");
        assert_eq!(ratio, 1.);

        // Two fingers: the long one of two very different moves.
        let mut t = TouchTracker::default();
        t.down(slot(0), p(0., 0.), T, true, false, true);
        t.down(slot(1), p(100., 0.), T, true, false, true);
        assert!(t.claimed);
        t.motion(slot(0), p(3., 0.), ms(14));
        t.motion(slot(1), p(100., 99.), ms(14));
        let (d, _, _) = t.step(ms(14)).unwrap();
        assert!(close(d, p(3., 0.)), "{d:?}");
    }

    #[test]
    fn all_up_gap_is_bridged() {
        let mut t = TouchTracker::default();
        t.down(slot(0), p(200., 200.), ms(0), true, false, true);
        t.motion(slot(0), p(220., 200.), ms(10));
        assert!(t.claimed);
        t.step(ms(10));
        t.motion(slot(0), p(230., 200.), ms(20));
        assert_eq!(t.step(ms(20)).unwrap().0, p(10., 0.));
        assert_eq!(t.up(slot(0), ms(27)), (TouchVerdict::Swallow, true));
        assert!(t.step(ms(27)).is_none());
        // Back after 13 ms, 20 px further: the pan goes on by those 20 px.
        assert_eq!(
            t.down(slot(0), p(250., 200.), ms(40), true, false, true),
            TouchVerdict::Swallow
        );
        assert_eq!(t.step(ms(40)).unwrap().0, p(20., 0.));
        // A finger far away is not the same one.
        t.up(slot(0), ms(47));
        t.step(ms(47));
        t.down(slot(0), p(900., 600.), ms(60), true, false, true);
        assert_eq!(t.step(ms(60)).unwrap().0, p(0., 0.));
    }

    #[test]
    fn spread_ratio() {
        let mut t = TouchTracker::default();
        t.down(slot(0), p(0., 0.), T, true, false, true);
        t.down(slot(1), p(100., 0.), T, true, false, true);
        assert!(t.claimed);
        t.motion(slot(1), p(140., 0.), ms(10));
        let (_, ratio, _) = t.step(ms(10)).unwrap();
        assert!((ratio - 1.4).abs() < 1e-9);
    }

    #[test]
    fn stale_sequence_is_dropped() {
        let mut t = TouchTracker::default();
        for i in 0..3 {
            t.down(slot(i), p(0., 0.), T, false, false, true);
        }
        assert!(t.claimed);
        // The ups were lost; a new touch much later starts over.
        let later = T + Duration::from_secs(60);
        assert_eq!(
            t.down(slot(0), p(0., 0.), later, false, false, true),
            TouchVerdict::Deliver
        );
        assert!(!t.claimed);
        assert_eq!(t.points.len(), 1);
    }

    #[test]
    fn up_without_down_does_not_panic() {
        let mut t = TouchTracker::default();
        assert_eq!(t.up(slot(7), T), (TouchVerdict::Deliver, true));
        assert_eq!(t.motion(slot(7), p(1., 1.), T), TouchVerdict::Deliver);
        assert!(t.step(T).is_none());
    }
}
