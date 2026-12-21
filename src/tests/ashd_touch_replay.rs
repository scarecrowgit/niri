//! ashd: replays a touchscreen recording from the real device through the touch handlers.
//!
//! `fixtures/surface-touch-trace.json` is the raw evdev stream of the Surface Laptop 4
//! touchscreen (the `iptsd` virtual device) while the user did gestures: one entry per
//! SYN_REPORT, `[t_seconds, {"<slot>": [x, y, tracking_id], ...}]`, listing the contacts that are
//! down in that frame (device units: x 0..9600, y 0..7200 over the 1664 × 1109 logical output).
//! It contains:
//!
//! - t = 0 .. 14.3 s: quick 3-finger swipes; the contact count flickers between 1, 2 and 3 every
//!   frame or two, the device sometimes hands a slot (same tracking id) to another finger, and all
//!   contacts vanish for 7–47 ms in the middle of some swipes.
//! - t = 33.26 .. 38.10 s: one slow 3-finger drag from left to right; single fingers drop out for
//!   7–33 ms (44 count changes) and come back, sometimes in another slot.
//! - t = 39.78 .. 42.93 s: one slow 1-finger drag from left to right (starting at the very left
//!   edge); after 1.2 s the finger vanishes 12 times for 7–13 ms between two frames.
//!
//! The replay turns frame-to-frame changes into libinput-style events: per frame, the slots in
//! ascending order, each with an up (contact gone), a down (new contact), or a motion (moved),
//! then a frame event. Events go through `State::process_input_event`, i.e. `on_touch_*`.

use std::time::Duration;

use niri_config::Config;
use serde_json::Value;
use smithay::backend::input::{InputEvent, InputTime, TouchSlot};
use smithay::utils::{Logical, Point};

use super::*;
use crate::layout::canvas::CanvasTransform;
use crate::tests::test_input_backend::{TestInputBackend, TestTouchEvent};

const TRACE: &str = include_str!("fixtures/surface-touch-trace.json");

/// The touchscreen's device units and the logical size of the output they map to.
const DEVICE_SIZE: (f64, f64) = (9600., 7200.);
const LOGICAL_SIZE: (f64, f64) = (1664., 1109.);

/// A per-frame change of the view larger than this is a jump: four times the largest real
/// movement of a finger between two frames in the slow drags (16 px), and above the largest
/// real 1-finger step (47 px across a 40 ms frame interval).
const ABSURD_STEP: f64 = 64.;

/// Fraction of the real travel the gesture must have been fed. The recognizer drops the
/// movement up to its decision (16 px), loses whatever a finger did while no finger was on the
/// screen and could not be bridged, and the reference (centroid of the first frame to the
/// centroid of the last one) is itself only approximate: the set of fingers differs between
/// these two frames, and one finger of the slow drag ran into the screen edge and stopped
/// there. 85 % leaves room for those, and is far above what the recognizer achieves when it
/// throws movement away on every finger-count change.
const MIN_TRAVEL: f64 = 0.85;
/// Upper bound, so that double counting (e.g. a bridged gap on top of the real movement) fails.
const MAX_TRAVEL: f64 = 1.15;

#[derive(Debug, Clone)]
pub(crate) struct Frame {
    pub t: f64,
    /// Slot, tracking id, logical position; sorted by slot.
    pub contacts: Vec<(u32, i64, Point<f64, Logical>)>,
}

/// The frames with `from <= t <= to`, converted to logical px and moved by `shift` (for other
/// test modules).
pub(crate) fn load_frames(from: f64, to: f64, shift: (f64, f64)) -> Vec<Frame> {
    load(from, to, shift)
}

/// The frames with `from <= t <= to`, converted to logical px and moved by `shift`.
fn load(from: f64, to: f64, shift: (f64, f64)) -> Vec<Frame> {
    let trace: Value = serde_json::from_str(TRACE).unwrap();
    let mut frames = Vec::new();
    // evdev only reports changed axes; the recorder lost a value once (y of a new contact that
    // landed on the same row): a slot keeps its last value, as in the kernel.
    let mut last: std::collections::HashMap<u32, (f64, f64)> = Default::default();
    for frame in trace["frames"].as_array().unwrap() {
        let t = frame[0].as_f64().unwrap();
        let mut contacts = Vec::new();
        for (slot, v) in frame[1].as_object().unwrap() {
            let slot: u32 = slot.parse().unwrap();
            let prev = last.get(&slot).copied();
            let x = v[0].as_f64().or(prev.map(|p| p.0)).unwrap();
            let y = v[1].as_f64().or(prev.map(|p| p.1)).unwrap();
            last.insert(slot, (x, y));
            let tid = v[2].as_i64().unwrap();
            let pos = Point::from((
                x * LOGICAL_SIZE.0 / DEVICE_SIZE.0 + shift.0,
                y * LOGICAL_SIZE.1 / DEVICE_SIZE.1 + shift.1,
            ));
            contacts.push((slot, tid, pos));
        }
        contacts.sort_by_key(|c| c.0);
        if (from..=to).contains(&t) {
            frames.push(Frame { t, contacts });
        }
    }
    assert!(!frames.is_empty());
    frames
}

fn centroid(frame: &Frame) -> Point<f64, Logical> {
    let n = frame.contacts.len() as f64;
    let sum = frame
        .contacts
        .iter()
        .fold(Point::from((0., 0.)), |acc, c| acc + c.2);
    sum.downscale(n)
}

/// Centroid of the last frame with contacts minus that of the first.
fn centroid_travel(frames: &[Frame]) -> Point<f64, Logical> {
    let mut down = frames.iter().filter(|f| !f.contacts.is_empty());
    let first = down.next().unwrap();
    let last = down.next_back().unwrap();
    centroid(last) - centroid(first)
}

fn event(t: f64, slot: u32, pos: Point<f64, Logical>) -> TestTouchEvent {
    TestTouchEvent {
        time: InputTime::from_micros((t * 1e6).round() as u64),
        slot: TouchSlot::from(Some(slot)),
        x: pos.x,
        y: pos.y,
    }
}

/// Sends the frames as libinput would, calling `sample` after each frame.
fn replay(f: &mut Fixture, frames: &[Frame], mut sample: impl FnMut(&mut Fixture, &Frame)) {
    let mut prev: Vec<(u32, i64, Point<f64, Logical>)> = Vec::new();
    for frame in frames {
        let mut slots: Vec<u32> = prev.iter().chain(&frame.contacts).map(|c| c.0).collect();
        slots.sort_unstable();
        slots.dedup();

        let mut events: Vec<InputEvent<TestInputBackend>> = Vec::new();
        for slot in slots {
            let old = prev.iter().find(|c| c.0 == slot);
            let new = frame.contacts.iter().find(|c| c.0 == slot);
            let ev = |pos: Point<f64, Logical>| event(frame.t, slot, pos);
            match (old, new) {
                (Some(_), None) => events.push(InputEvent::TouchUp {
                    event: ev((0., 0.).into()),
                }),
                (None, Some(new)) => events.push(InputEvent::TouchDown { event: ev(new.2) }),
                (Some(old), Some(new)) if old.1 != new.1 => {
                    events.push(InputEvent::TouchUp { event: ev(old.2) });
                    events.push(InputEvent::TouchDown { event: ev(new.2) });
                }
                (Some(old), Some(new)) if old.2 != new.2 => {
                    events.push(InputEvent::TouchMotion { event: ev(new.2) });
                }
                _ => (),
            }
        }
        if !events.is_empty() {
            events.push(InputEvent::TouchFrame {
                event: event(frame.t, 0, (0., 0.).into()),
            });
        }
        for ev in events {
            f.niri_state().process_input_event(ev);
        }
        prev = frame.contacts.clone();
        sample(f, frame);
    }
}

/// Lets a touch gesture that is waiting for fingers to come back run out (real time, through
/// the event loop, like on the device).
fn wait_for_release(f: &mut Fixture) {
    std::thread::sleep(Duration::from_millis(300));
    f.state.server.dispatch();
}

fn config(mode: &str) -> Config {
    Config::parse_mem(&format!(
        r#"
        layout {{
            default-workspace-mode "{mode}"
            canvas {{
                default-zoom 1.0
            }}
        }}
        animations {{
            off
        }}
        "#
    ))
    .unwrap()
}

/// One output of the given logical size with a touchscreen, and `windows` windows.
fn set_up(mode: &str, size: (u16, u16), windows: usize) -> Fixture {
    let mut f = Fixture::with_config(config(mode));
    f.add_output(1, size);
    f.niri().seat.add_touch();

    if windows > 0 {
        let id = f.add_client();
        // Windows of a client that takes touch (else touches on them become pointer clicks).
        f.client(id).state.bind_touch = true;
        f.double_roundtrip(id);
        for _ in 0..windows {
            let window = f.client(id).create_window();
            let surface = window.surface.clone();
            window.commit();
            f.roundtrip(id);

            let window = f.client(id).window(&surface);
            window.attach_new_buffer();
            window.set_size(600, 400);
            window.ack_last_and_commit();
            f.double_roundtrip(id);
        }
        f.niri_complete_animations();
    }
    f
}

const OUTPUT: (u16, u16) = (1664, 1109);

/// One sample per frame: whether the gesture under test runs, and a position it moves.
#[derive(Debug, Clone, Copy)]
struct Sample {
    t: f64,
    active: bool,
    pos: Point<f64, Logical>,
    canvas: Option<CanvasTransform>,
}

/// Number of times the gesture started, the movement it got while it ran (from its first to
/// its last active sample), and the largest change between two consecutive active samples.
fn analyse(samples: &[Sample]) -> (usize, Point<f64, Logical>, f64) {
    let mut begins = 0;
    let mut was_active = false;
    let mut first = None;
    let mut last = None;
    let mut max_step: f64 = 0.;
    let mut prev: Option<Point<f64, Logical>> = None;
    for s in samples {
        if s.active && !was_active {
            begins += 1;
            prev = None;
        }
        if s.active {
            first.get_or_insert(s.pos);
            last = Some(s.pos);
            if let Some(p) = prev {
                let d = s.pos - p;
                max_step = max_step.max(d.x.hypot(d.y));
            }
            prev = Some(s.pos);
        }
        was_active = s.active;
    }
    let moved = match (first, last) {
        (Some(a), Some(b)) => b - a,
        _ => Point::from((0., 0.)),
    };
    (begins, moved, max_step)
}

fn strip_sample(f: &mut Fixture, frame: &Frame) -> Sample {
    // While a gesture owns the touch, the fingers that were delivered before the claim have
    // been cancelled at the client: smithay's implicit touch-down grab (the client's focus) is
    // gone.
    if f.niri().touch_tracker.claimed {
        let touch = f.niri().seat.get_touch().unwrap();
        assert!(
            !touch.is_grabbed(),
            "{:.3}: touch points not cancelled",
            frame.t
        );
    }
    let ws = f.niri().layout.active_workspace().unwrap();
    let scrolling = ws.scrolling();
    Sample {
        t: frame.t,
        active: scrolling.has_view_offset_gesture(),
        pos: Point::from((scrolling.view_pos(), 0.)),
        canvas: None,
    }
}

fn canvas_sample(f: &mut Fixture, frame: &Frame) -> Sample {
    let ws = f.niri().layout.active_workspace().unwrap();
    Sample {
        t: frame.t,
        active: ws.has_canvas_pan_gesture(None),
        pos: Point::from((0., 0.)),
        canvas: Some(ws.canvas_transform().expect("canvas")),
    }
}

/// Sets the position of each canvas sample to where the plane point that was under the
/// fingers' centroid when the pan began is shown: the plane follows the fingers (also while
/// they zoom around their centroid), so this point moves with them.
fn follow_plane_point(samples: &mut [Sample], frames: &[Frame]) {
    let Some(first) = samples.iter().position(|s| s.active) else {
        return;
    };
    let tr = samples[first].canvas.unwrap();
    let plane = tr.offset + centroid(&frames[first]).downscale(tr.zoom);
    for s in samples {
        let tr = s.canvas.unwrap();
        s.pos = (plane - tr.offset).upscale(tr.zoom);
    }
}

/// Final zoom of the canvas samples.
fn last_zoom(samples: &[Sample]) -> f64 {
    samples.last().and_then(|s| s.canvas).map_or(1., |c| c.zoom)
}

fn report(samples: &[Sample]) -> String {
    let changes: Vec<_> = samples
        .windows(2)
        .filter(|w| w[0].active != w[1].active)
        .map(|w| format!("{:.3}:{}", w[1].t, if w[1].active { "on" } else { "off" }))
        .collect();
    format!("gesture on/off at {changes:?}")
}

fn assert_travel(what: &str, fed: f64, real: f64) {
    let ratio = fed / real;
    eprintln!(
        "{what}: fed {fed:.1} px of {real:.1} px ({:.1} %)",
        ratio * 100.
    );
    assert!(
        (MIN_TRAVEL..=MAX_TRAVEL).contains(&ratio),
        "{what}: the gesture got {fed:.1} px of {real:.1} px real travel ({:.0} %)",
        ratio * 100.
    );
}

#[test]
fn slow_three_finger_drag_scrolls_strip_once() {
    let mut f = set_up("strip", OUTPUT, 6);
    let frames = load(33., 38.5, (0., 0.));
    let real = centroid_travel(&frames).x;

    let mut samples = Vec::new();
    replay(&mut f, &frames, |f, frame| {
        samples.push(strip_sample(f, frame))
    });
    let (begins, moved, max_step) = analyse(&samples);
    let report = report(&samples);

    assert_eq!(begins, 1, "{report}");
    // Fingers to the right: the view moves left.
    assert_travel("strip", -moved.x, real);
    assert!(
        max_step <= ABSURD_STEP,
        "jump of {max_step:.1} px; {report}"
    );

    wait_for_release(&mut f);
    let ws = f.niri().layout.active_workspace().unwrap();
    assert!(!ws.scrolling().has_view_offset_gesture(), "{report}");
}

#[test]
fn slow_three_finger_drag_pans_canvas_once() {
    let mut f = set_up("canvas", OUTPUT, 0);
    let frames = load(33., 38.5, (0., 0.));
    let real = centroid_travel(&frames).x;

    let mut samples = Vec::new();
    replay(&mut f, &frames, |f, frame| {
        samples.push(canvas_sample(f, frame))
    });
    follow_plane_point(&mut samples, &frames);
    let (begins, moved, max_step) = analyse(&samples);
    let report = report(&samples);

    assert_eq!(begins, 1, "{report}");
    // The plane follows the fingers: the view moves the other way (zoom 1).
    eprintln!("canvas: zoom at the end {:.3}", last_zoom(&samples));
    assert_travel("canvas", moved.x, real);
    assert!(moved.y.abs() < 0.1 * real, "{moved:?}");
    assert!(
        max_step <= ABSURD_STEP,
        "jump of {max_step:.1} px; {report}"
    );

    wait_for_release(&mut f);
    let ws = f.niri().layout.active_workspace().unwrap();
    assert!(!ws.has_canvas_pan_gesture(None), "{report}");
}

#[test]
fn slow_one_finger_drag_on_plane_pans_canvas_once() {
    // The recorded drag starts at the very left edge (x = 0), where a one-finger touch is left
    // to the edge-swipe daemon (see the next test). Moved 200 px to the right, onto the plane,
    // on a wider output so that it still fits.
    let mut f = set_up("canvas", (1920, 1109), 0);
    let frames = load(39.5, 43., (200., 0.));
    let real = centroid_travel(&frames).x;

    let mut samples = Vec::new();
    replay(&mut f, &frames, |f, frame| {
        samples.push(canvas_sample(f, frame))
    });
    follow_plane_point(&mut samples, &frames);
    let (begins, moved, max_step) = analyse(&samples);
    let report = report(&samples);

    assert_eq!(begins, 1, "{report}");
    assert_travel("one-finger pan", moved.x, real);
    assert!(
        max_step <= ABSURD_STEP,
        "jump of {max_step:.1} px; {report}"
    );

    wait_for_release(&mut f);
    let ws = f.niri().layout.active_workspace().unwrap();
    assert!(!ws.has_canvas_pan_gesture(None), "{report}");
}

#[test]
fn one_finger_drag_from_edge_is_left_to_clients() {
    let mut f = set_up("canvas", OUTPUT, 0);
    let frames = load(39.5, 43., (0., 0.));
    let before = f
        .niri()
        .layout
        .active_workspace()
        .unwrap()
        .canvas_transform();

    let mut samples = Vec::new();
    replay(&mut f, &frames, |f, frame| {
        samples.push(canvas_sample(f, frame))
    });
    assert!(samples.iter().all(|s| !s.active), "{}", report(&samples));
    wait_for_release(&mut f);
    let after = f
        .niri()
        .layout
        .active_workspace()
        .unwrap()
        .canvas_transform();
    assert_eq!(before.map(|t| t.offset), after.map(|t| t.offset));
    assert!(f.niri().touch_tracker.is_idle());
}

#[test]
fn quick_flickery_horizontal_swipe_scrolls_strip_once() {
    let mut f = set_up("strip", OUTPUT, 6);
    let frames = load(12.4, 14.3, (0., 0.));
    let real = centroid_travel(&frames).x;

    let mut samples = Vec::new();
    replay(&mut f, &frames, |f, frame| {
        samples.push(strip_sample(f, frame))
    });
    let (begins, moved, max_step) = analyse(&samples);
    let report = report(&samples);

    assert_eq!(begins, 1, "{report}");
    // Quick swipe: the device swaps fingers between slots here, so the reference is rougher.
    let ratio = -moved.x / real;
    eprintln!("quick swipe: fed {:.1} px of {real:.1} px", -moved.x);
    assert!(
        (0.7..=MAX_TRAVEL).contains(&ratio),
        "fed {:.1} of {real:.1} px; {report}",
        -moved.x
    );
    assert!(
        max_step <= ABSURD_STEP,
        "jump of {max_step:.1} px; {report}"
    );

    wait_for_release(&mut f);
    let ws = f.niri().layout.active_workspace().unwrap();
    assert!(!ws.scrolling().has_view_offset_gesture(), "{report}");
}

#[test]
fn quick_vertical_swipe_with_gaps_switches_workspace_once() {
    // Starts with one finger (delivered to the window under it), a third finger claims, then
    // all fingers vanish twice (7 ms and 47 ms) before the swipe ends.
    let mut f = set_up("strip", OUTPUT, 1);
    let frames = load(8.85, 9.4, (0., 0.));
    let output = f.niri_output(1);

    let mut samples = Vec::new();
    replay(&mut f, &frames, |f, frame| {
        let mon = f.niri().layout.monitor_for_output(&output).unwrap();
        samples.push(Sample {
            t: frame.t,
            active: mon.has_workspace_switch_gesture(),
            pos: Point::from((0., 0.)),
            canvas: None,
        });
    });
    let (begins, _, _) = analyse(&samples);
    let report = report(&samples);
    assert_eq!(begins, 1, "{report}");
    // Still the same gesture after the gaps, up to the last frame with a finger down.
    let last_down = frames
        .iter()
        .rposition(|fr| !fr.contacts.is_empty())
        .unwrap();
    assert!(samples[last_down].active, "{report}");

    wait_for_release(&mut f);
    let mon = f.niri().layout.monitor_for_output(&output).unwrap();
    assert!(!mon.has_workspace_switch_gesture(), "{report}");
    assert!(f.niri().touch_tracker.is_idle());
}
