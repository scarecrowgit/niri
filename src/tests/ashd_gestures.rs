//! ashd: touchpad and touchscreen gestures (`src/input/gesture_ext.rs`).

use std::time::Duration;

use client::{ClientId, LayerConfigureProps};
use niri_config::{Action, Config};
use smithay::backend::input::{InputEvent, InputTime, KeyState, Keycode, TouchSlot};
use smithay::reexports::wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;
use smithay::reexports::wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::Anchor;
use smithay::utils::{Logical, Point};
use wayland_client::protocol::wl_pointer;
use wayland_client::protocol::wl_surface::WlSurface;

use super::*;
use crate::input::gesture_ext::{TouchMode, TouchVerdict};
use crate::input::touch_overview_grab::TouchOverviewGrab;
use crate::tests::test_input_backend::{
    TestGestureEvent, TestInputBackend, TestKeyboardKeyEvent, TestTouchEvent,
};

const OUTPUT_SIZE: (u16, u16) = (1920, 1080);

fn config_with(mode: &str, extra: &str) -> Config {
    Config::parse_mem(&format!(
        r#"
        {extra}
        layout {{
            default-workspace-mode "{mode}"
            canvas {{
                default-zoom 0.5
                zoom-steps 0.25 0.5 1.0 2.0
            }}
        }}
        animations {{
            off
        }}
        "#
    ))
    .unwrap()
}

/// One output, one 400 × 300 window. On a canvas (zoom 0.5) the window is drawn at
/// (860, 465) with size 200 × 150.
fn set_up(mode: &str) -> (Fixture, ClientId, WlSurface) {
    set_up_with(mode, "")
}

/// [`set_up`] with more config (e.g. binds).
fn set_up_with(mode: &str, extra: &str) -> (Fixture, ClientId, WlSurface) {
    let mut f = Fixture::with_config(config_with(mode, extra));
    f.add_output(1, OUTPUT_SIZE);

    let id = f.add_client();
    let window = f.client(id).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(id);

    let window = f.client(id).window(&surface);
    window.attach_new_buffer();
    window.set_size(400, 300);
    window.ack_last_and_commit();
    f.double_roundtrip(id);
    f.niri_complete_animations();

    (f, id, surface)
}

const WINDOW: (f64, f64) = (900., 500.);
const PLANE: (f64, f64) = (400., 600.);

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn p(x: f64, y: f64) -> Point<f64, Logical> {
    Point::from((x, y))
}

fn slot(n: u32) -> TouchSlot {
    TouchSlot::from(Some(n))
}

fn offset(f: &mut Fixture) -> Point<f64, Logical> {
    let ws = f.niri().layout.active_workspace().unwrap();
    ws.canvas_transform().expect("canvas").offset
}

fn zoom(f: &mut Fixture) -> f64 {
    f.niri().layout.active_workspace().unwrap().canvas_zoom()
}

fn move_pointer(f: &mut Fixture, id: ClientId, (x, y): (f64, f64)) {
    let pointer = f.client(id).state.virtual_pointer();
    pointer.motion_absolute(
        0,
        x as u32,
        y as u32,
        u32::from(OUTPUT_SIZE.0),
        u32::from(OUTPUT_SIZE.1),
    );
    pointer.frame();
    f.double_roundtrip(id);
}

fn finger_scroll(f: &mut Fixture, id: ClientId, dx: f64, dy: f64) {
    let pointer = f.client(id).state.virtual_pointer();
    pointer.axis_source(wl_pointer::AxisSource::Finger);
    if dx != 0. {
        pointer.axis(0, wl_pointer::Axis::HorizontalScroll, dx);
    }
    if dy != 0. {
        pointer.axis(0, wl_pointer::Axis::VerticalScroll, dy);
    }
    pointer.frame();
    f.double_roundtrip(id);
}

fn finger_scroll_stop(f: &mut Fixture, id: ClientId) {
    let pointer = f.client(id).state.virtual_pointer();
    pointer.axis_source(wl_pointer::AxisSource::Finger);
    pointer.axis_stop(0, wl_pointer::Axis::VerticalScroll);
    pointer.axis_stop(0, wl_pointer::Axis::HorizontalScroll);
    pointer.frame();
    f.double_roundtrip(id);
}

fn last_size(f: &mut Fixture, id: ClientId, surface: &WlSurface) -> (i32, i32) {
    let window = f.client(id).window(surface);
    window
        .recent_configures()
        .last()
        .map(|c| c.size)
        .unwrap_or((0, 0))
}

// ---------------------------------------------------------------------------------------------
// Touchpad.
// ---------------------------------------------------------------------------------------------

#[test]
fn touchpad_vertical_three_finger_swipe_pans_canvas() {
    let (mut f, id, _) = set_up("canvas");
    move_pointer(&mut f, id, PLANE);
    let before = offset(&mut f);

    f.niri_state()
        .touchpad_swipe_decide_with(3, 1., 20., false, InputTime::now());
    let layout = &mut f.niri().layout;
    assert!(layout
        .canvas_pan_gesture_update(p(0., 30.), ms(10), true)
        .is_some());
    // Not a workspace switch.
    assert!(layout.workspace_switch_gesture_end(Some(true)).is_none());
    assert!(layout
        .canvas_pan_gesture_end(Some(ms(11)), Some(true))
        .is_some());
    f.niri_complete_animations();

    let after = offset(&mut f);
    assert!(after.y > before.y, "{before:?} → {after:?}");
}

#[test]
fn touchpad_four_finger_swipes_overview_and_workspaces() {
    for mode in ["canvas", "strip"] {
        let (mut f, id, _) = set_up(mode);
        move_pointer(&mut f, id, PLANE);

        // Up: no bind, so niri's own overview follows the fingers; down closes it. Nothing else
        // starts.
        f.niri_state()
            .touchpad_swipe_decide_with(4, 1., -20., false, InputTime::now());
        assert!(!f.niri().gesture_swipe_swallow);
        let layout = &mut f.niri().layout;
        assert!(layout.workspace_switch_gesture_end(None).is_none());
        assert_eq!(layout.overview_gesture_update(300., ms(10)), Some(true));
        assert!(layout.overview_gesture_end());
        assert!(layout.is_overview_open(), "{mode}");
        f.niri_state()
            .touchpad_swipe_decide_with(4, -1., 20., false, InputTime::now());
        assert!(!f.niri().gesture_swipe_swallow);
        let layout = &mut f.niri().layout;
        assert_eq!(layout.overview_gesture_update(-300., ms(20)), Some(true));
        assert!(layout.overview_gesture_end());
        assert!(!layout.is_overview_open(), "{mode}");

        // Left / right: the workspace switch, fed from the horizontal movement.
        f.niri_state()
            .touchpad_swipe_decide_with(4, -20., 1., false, InputTime::now());
        assert!(f.niri().gesture_swipe_ws_horizontal, "{mode}");
        assert!(f.niri().layout.canvas_pan_gesture_end(None, None).is_none());
        assert!(
            f.niri()
                .layout
                .workspace_switch_gesture_end(Some(true))
                .is_some(),
            "{mode}"
        );
        assert!(!f.niri().layout.is_overview_open());
    }
}

#[test]
fn touchpad_three_finger_swipe_on_strip_unchanged() {
    let (mut f, id, _) = set_up("strip");
    move_pointer(&mut f, id, PLANE);

    f.niri_state()
        .touchpad_swipe_decide_with(3, 20., 1., false, InputTime::now());
    assert!(f
        .niri()
        .layout
        .view_offset_gesture_end(Some(true))
        .is_some());

    f.niri_state()
        .touchpad_swipe_decide_with(3, 1., 20., false, InputTime::now());
    assert!(f
        .niri()
        .layout
        .workspace_switch_gesture_end(Some(true))
        .is_some());
}

#[test]
fn touchpad_mod_swipe_resizes_window_under_pointer() {
    for mode in ["canvas", "strip"] {
        let (mut f, id, surface) = set_up(mode);
        let pos = if mode == "canvas" {
            WINDOW
        } else {
            (960., 540.)
        };
        move_pointer(&mut f, id, pos);
        // The resize starts from the committed size (the test client keeps 400 × 300 whatever
        // it is configured to).
        let before = (400, 300);

        f.niri_state()
            .touchpad_swipe_decide_with(3, 20., 0., true, InputTime::now());
        assert!(f.niri().gesture_resize.is_some(), "{mode}");
        // Nothing else started.
        assert!(f.niri().layout.canvas_pan_gesture_end(None, None).is_none());
        assert!(f.niri().layout.view_offset_gesture_end(None).is_none());

        assert!(f.niri_state().gesture_resize_update(p(60., 40.)));
        f.double_roundtrip(id);
        let after = last_size(&mut f, id, &surface);
        assert!(after.0 > before.0, "{mode}: {before:?} → {after:?}");
        assert!(after.1 > before.1, "{mode}: {before:?} → {after:?}");

        assert!(f.niri_state().gesture_resize_end());
        assert!(f.niri().gesture_resize.is_none());
        // Ending twice (e.g. a cancelled gesture) is harmless.
        assert!(!f.niri_state().gesture_resize_end());
        assert!(!f.niri_state().gesture_resize_update(p(1., 1.)));
    }
}

#[test]
fn gesture_resize_survives_window_unmap() {
    let (mut f, id, surface) = set_up("canvas");
    move_pointer(&mut f, id, WINDOW);
    f.niri_state()
        .touchpad_swipe_decide_with(3, 20., 0., true, InputTime::now());
    assert!(f.niri().gesture_resize.is_some());

    let window = f.client(id).window(&surface);
    window.attach_null();
    window.commit();
    f.double_roundtrip(id);

    // The update notices and ends the resize; nothing panics.
    f.niri_state().gesture_resize_update(p(30., 30.));
    assert!(f.niri().gesture_resize.is_none());
    assert!(!f.niri_state().gesture_resize_end());
}

#[test]
fn finger_scroll_over_empty_plane_pans_canvas() {
    let (mut f, id, _) = set_up("canvas");
    move_pointer(&mut f, id, PLANE);
    let before = offset(&mut f);

    finger_scroll(&mut f, id, 10., 30.);
    assert!(f.niri().canvas_scroll_pan);
    finger_scroll(&mut f, id, 0., 30.);
    let after = offset(&mut f);
    // 60 view px at zoom 0.5 = 120 plane px, 10 → 20.
    assert!(
        (after.y - before.y - 120.).abs() < 1e-6,
        "{before:?} → {after:?}"
    );
    assert!(
        (after.x - before.x - 20.).abs() < 1e-6,
        "{before:?} → {after:?}"
    );

    finger_scroll_stop(&mut f, id);
    assert!(!f.niri().canvas_scroll_pan);
    assert!(f.niri().layout.canvas_pan_gesture_end(None, None).is_none());
}

#[test]
fn finger_scroll_over_window_goes_to_window() {
    let (mut f, id, surface) = set_up("canvas");
    move_pointer(&mut f, id, WINDOW);
    f.client(id).state.take_pointer_events(&surface);
    let before = offset(&mut f);

    finger_scroll(&mut f, id, 0., 30.);
    assert!(!f.niri().canvas_scroll_pan);
    assert_eq!(offset(&mut f), before);
    let events = f.client(id).state.take_pointer_events(&surface);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, client::PointerEvent::Axis { .. })),
        "{events:?}"
    );
}

#[test]
fn finger_scroll_on_strip_is_unchanged() {
    let (mut f, id, _) = set_up("strip");
    move_pointer(&mut f, id, (100., 100.));
    finger_scroll(&mut f, id, 0., 30.);
    assert!(!f.niri().canvas_scroll_pan);
}

// ---------------------------------------------------------------------------------------------
// Touchscreen.
// ---------------------------------------------------------------------------------------------

fn touch_down(f: &mut Fixture, n: u32, pos: (f64, f64), t: u64) -> TouchVerdict {
    f.niri_state()
        .touch_gesture_down(slot(n), pos.into(), ms(t))
}

fn touch_move(f: &mut Fixture, n: u32, pos: (f64, f64), t: u64) -> TouchVerdict {
    f.niri_state()
        .touch_gesture_motion(slot(n), pos.into(), ms(t))
}

fn touch_up(f: &mut Fixture, n: u32, t: u64) -> TouchVerdict {
    f.niri_state().touch_gesture_up(slot(n), ms(t))
}

/// What the grace timer does when no finger came back after all lifted.
fn grace_expires(f: &mut Fixture) {
    f.niri_state().touch_gesture_grace_expired();
}

#[test]
fn touch_three_finger_drag_pans_canvas() {
    let (mut f, _, _) = set_up("canvas");
    let before = offset(&mut f);

    // The first finger lands on the window (delivered to it), so the second one does not
    // make a two-finger plane gesture; the third claims.
    assert_eq!(
        touch_down(&mut f, 0, (900., 500.), 1),
        TouchVerdict::Deliver
    );
    assert_eq!(
        touch_down(&mut f, 1, (400., 600.), 2),
        TouchVerdict::Deliver
    );
    assert_eq!(touch_down(&mut f, 2, (500., 600.), 3), TouchVerdict::Claim);

    for i in 1..=10u32 {
        let dy = 5. * f64::from(i);
        let t = 10 + u64::from(i) * 10;
        touch_move(&mut f, 1, (400., 600. + dy), t);
        touch_move(&mut f, 2, (500., 600. + dy), t);
        assert_eq!(
            touch_move(&mut f, 0, (900., 500. + dy), t),
            TouchVerdict::Swallow
        );
    }
    assert_eq!(f.niri().touch_tracker.mode, Some(TouchMode::Canvas));
    // The zoom stays put during a plain drag.
    assert_eq!(zoom(&mut f), 0.5);

    touch_up(&mut f, 0, 200);
    touch_up(&mut f, 1, 200);
    assert_eq!(touch_up(&mut f, 2, 200), TouchVerdict::Swallow);
    // The pan waits for fingers to come back before it ends.
    assert!(!f.niri().touch_tracker.is_idle());
    grace_expires(&mut f);
    assert!(f.niri().touch_tracker.is_idle());
    assert!(f.niri().layout.canvas_pan_gesture_end(None, None).is_none());
    f.niri_complete_animations();

    // Fingers moved down: the content moved down, the view up (plane y decreased), by the whole
    // movement since the claim (the last frame is sampled at the ups).
    let after = offset(&mut f);
    assert!(after.y < before.y - 90., "{before:?} → {after:?}");
}

#[test]
fn touch_one_finger_on_plane_pans_but_not_on_window() {
    let (mut f, _, _) = set_up("canvas");
    let before = offset(&mut f);

    // On the window: plain delivery.
    assert_eq!(touch_down(&mut f, 0, WINDOW, 1), TouchVerdict::Deliver);
    assert_eq!(
        touch_move(&mut f, 0, (950., 550.), 2),
        TouchVerdict::Deliver
    );
    assert_eq!(touch_up(&mut f, 0, 3), TouchVerdict::Deliver);
    assert_eq!(offset(&mut f), before);

    // Near the left edge: left alone for the edge-swipe daemon.
    assert_eq!(touch_down(&mut f, 0, (5., 600.), 4), TouchVerdict::Deliver);
    assert_eq!(
        touch_move(&mut f, 0, (300., 600.), 5),
        TouchVerdict::Deliver
    );
    assert_eq!(touch_up(&mut f, 0, 6), TouchVerdict::Deliver);
    assert_eq!(offset(&mut f), before);

    // On the plane: a short wiggle stays a tap, then the drag pans 1:1. (Well after the edge
    // touch: a touch within the dropout grace time of it would count as the same finger.)
    assert_eq!(touch_down(&mut f, 0, PLANE, 500), TouchVerdict::Deliver);
    assert_eq!(
        touch_move(&mut f, 0, (403., 600.), 501),
        TouchVerdict::Deliver
    );
    assert_eq!(
        touch_move(&mut f, 0, (420., 600.), 502),
        TouchVerdict::Claim
    );
    for i in 1..=16u32 {
        touch_move(
            &mut f,
            0,
            (420. + 5. * f64::from(i), 600.),
            502 + 8 * u64::from(i),
        );
    }
    // The plane follows the finger from where it was touched (the last move is sampled with
    // the next frame).
    let mid = offset(&mut f);
    assert!(
        (mid.x - (before.x - 95. / 0.5)).abs() < 1e-6,
        "{before:?} → {mid:?}"
    );
    touch_up(&mut f, 0, 2000);
    grace_expires(&mut f);
    assert!(f.niri().touch_tracker.is_idle());
}

#[test]
fn touch_two_finger_pinch_on_plane_zooms() {
    let (mut f, _, _) = set_up("canvas");
    assert_eq!(
        touch_down(&mut f, 0, (400., 600.), 1),
        TouchVerdict::Deliver
    );
    assert_eq!(touch_down(&mut f, 1, (500., 600.), 2), TouchVerdict::Claim);
    for i in 1..=10u32 {
        let d = 10. * f64::from(i);
        touch_move(&mut f, 0, (400. - d, 600.), 10 + 8 * u64::from(i));
        touch_move(&mut f, 1, (500. + d, 600.), 10 + 8 * u64::from(i));
    }
    assert!(zoom(&mut f) > 0.5, "zoom {}", zoom(&mut f));
    touch_up(&mut f, 0, 100);
    touch_up(&mut f, 1, 100);
    grace_expires(&mut f);
    assert!(f.niri().touch_tracker.is_idle());
    assert!(!f
        .niri()
        .layout
        .active_workspace()
        .unwrap()
        .has_canvas_zoom_gesture());
}

#[test]
fn touch_two_fingers_on_window_belong_to_app() {
    let (mut f, _, _) = set_up("canvas");
    assert_eq!(
        touch_down(&mut f, 0, (870., 480.), 1),
        TouchVerdict::Deliver
    );
    assert_eq!(
        touch_down(&mut f, 1, (1000., 580.), 2),
        TouchVerdict::Deliver
    );
    assert_eq!(
        touch_move(&mut f, 1, (1040., 600.), 3),
        TouchVerdict::Deliver
    );
    assert_eq!(zoom(&mut f), 0.5);
    touch_up(&mut f, 0, 4);
    touch_up(&mut f, 1, 4);
    assert!(f.niri().touch_tracker.is_idle());
}

#[test]
fn touch_three_finger_vertical_on_strip_switches_workspace() {
    let (mut f, _, _) = set_up("strip");
    for i in 0..3u32 {
        touch_down(&mut f, i, (600. + 100. * f64::from(i), 400.), 1);
    }
    for step in 1..=5u32 {
        let dy = 10. * f64::from(step);
        for i in 0..3u32 {
            touch_move(
                &mut f,
                i,
                (600. + 100. * f64::from(i), 400. + dy),
                1 + 15 * u64::from(step),
            );
        }
    }
    assert_eq!(f.niri().touch_tracker.mode, Some(TouchMode::StripVertical));
    // Cancel (libinput touch cancel) ends the gesture.
    f.niri_state().touch_gesture_cancel();
    assert!(f.niri().touch_tracker.is_idle());
    assert!(f
        .niri()
        .layout
        .workspace_switch_gesture_end(Some(false))
        .is_none());
}

#[test]
fn touch_gesture_survives_mode_toggle_and_odd_order() {
    let (mut f, _, _) = set_up("canvas");
    // Up and motion without down.
    assert_eq!(touch_up(&mut f, 5, 1), TouchVerdict::Deliver);
    assert_eq!(touch_move(&mut f, 5, PLANE, 1), TouchVerdict::Deliver);

    for i in 0..3u32 {
        touch_down(&mut f, i, (400. + 100. * f64::from(i), 600.), 2);
    }
    for step in 1..=3u32 {
        for i in 0..3u32 {
            let x = 400. + 100. * f64::from(i) + 10. * f64::from(step);
            touch_move(&mut f, i, (x, 600.), 2 + 25 * u64::from(step));
        }
    }
    // The last frame is sampled with the next one.
    for i in 0..3u32 {
        touch_move(&mut f, i, (440. + 100. * f64::from(i), 600.), 100);
    }
    assert_eq!(f.niri().touch_tracker.mode, Some(TouchMode::Canvas));

    // The workspace stops being a canvas mid-gesture.
    f.niri().layout.toggle_workspace_mode();
    for i in 0..3u32 {
        touch_move(&mut f, i, (700., 700.), 120);
    }
    for i in 0..3u32 {
        touch_up(&mut f, i, 130);
    }
    grace_expires(&mut f);
    assert!(f.niri().touch_tracker.is_idle());

    // A lost sequence does not block the touchscreen forever.
    for i in 0..3u32 {
        touch_down(&mut f, i, (400. + 100. * f64::from(i), 600.), 100);
    }
    assert!(f.niri().touch_tracker.claimed);
    assert_eq!(touch_down(&mut f, 0, WINDOW, 60_000), TouchVerdict::Deliver);
    assert!(!f.niri().touch_tracker.claimed);
}

#[test]
fn touch_decision_uses_most_fingers_seen() {
    // A 3-finger swipe on a strip whose third finger drops out just before the decision is
    // still a 3-finger swipe.
    let (mut f, _, _) = set_up("strip");
    for i in 0..3u32 {
        touch_down(&mut f, i, (600. + 100. * f64::from(i), 400.), 1);
    }
    touch_up(&mut f, 2, 8);
    for step in 1..=8u32 {
        let dx = 8. * f64::from(step);
        for i in 0..2u32 {
            touch_move(
                &mut f,
                i,
                (600. + 100. * f64::from(i) + dx, 400.),
                8 + 8 * u64::from(step),
            );
        }
    }
    assert_eq!(
        f.niri().touch_tracker.mode,
        Some(TouchMode::StripHorizontal)
    );
    assert_eq!(f.niri().touch_tracker.peak, 3);
    f.niri_state().touch_gesture_cancel();
    assert!(f.niri().touch_tracker.is_idle());
    assert!(f.niri().layout.view_offset_gesture_end(None).is_none());
}

#[test]
fn touch_gesture_continues_across_short_all_up_gap() {
    let (mut f, _, _) = set_up("strip");
    for i in 0..3u32 {
        touch_down(&mut f, i, (600. + 100. * f64::from(i), 400.), 1);
    }
    for step in 1..=8u32 {
        let dx = 8. * f64::from(step);
        for i in 0..3u32 {
            touch_move(
                &mut f,
                i,
                (600. + 100. * f64::from(i) + dx, 400.),
                1 + 8 * u64::from(step),
            );
        }
    }
    assert_eq!(
        f.niri().touch_tracker.mode,
        Some(TouchMode::StripHorizontal)
    );
    for i in 0..3u32 {
        touch_up(&mut f, i, 80);
    }
    // 20 ms later one finger is back: same gesture, swallowed.
    assert_eq!(
        touch_down(&mut f, 5, (700., 400.), 100),
        TouchVerdict::Swallow
    );
    assert_eq!(
        f.niri().touch_tracker.mode,
        Some(TouchMode::StripHorizontal)
    );
    touch_up(&mut f, 5, 110);
    // A touch well after the grace time (the timer did not run yet) starts a new sequence,
    // after ending the old gesture.
    assert_eq!(touch_down(&mut f, 0, WINDOW, 500), TouchVerdict::Deliver);
    assert!(!f.niri().touch_tracker.claimed);
    assert!(f.niri().layout.view_offset_gesture_end(None).is_none());
    touch_up(&mut f, 0, 510);
    assert!(f.niri().touch_tracker.is_idle());
}

#[test]
fn touch_grace_timer_ends_gesture() {
    let (mut f, _, _) = set_up("canvas");
    for i in 0..3u32 {
        touch_down(&mut f, i, (400. + 100. * f64::from(i), 600.), 1);
    }
    for step in 1..=3u32 {
        for i in 0..3u32 {
            let x = 400. + 100. * f64::from(i) + 10. * f64::from(step);
            touch_move(&mut f, i, (x, 600.), 1 + 8 * u64::from(step));
        }
    }
    for i in 0..3u32 {
        touch_up(&mut f, i, 40);
    }
    assert!(f.niri().touch_tracker.claimed);
    // The real timer, through the event loop.
    std::thread::sleep(Duration::from_millis(200));
    f.state.server.dispatch();
    assert!(f.niri().touch_tracker.is_idle());
    assert!(f.niri().touch_grace_timer.is_none());
    assert!(f.niri().layout.canvas_pan_gesture_end(None, None).is_none());
}

// ---------------------------------------------------------------------------------------------
// 4-finger swipes (overview binds, horizontal workspace switch) and Mod + pinch resize.
// ---------------------------------------------------------------------------------------------

const LWIN: u32 = 125 + 8;

/// The largest size configured since the last look. The test client keeps its 400 × 300, so
/// the end of an interactive resize configures that size again; the resize shows in the
/// configures sent while it ran.
fn largest_configure(f: &mut Fixture, id: ClientId, surface: &WlSurface) -> (i32, i32) {
    let window = f.client(id).window(surface);
    window
        .recent_configures()
        .map(|c| c.size)
        .max_by_key(|(w, h)| w * h)
        .unwrap_or((0, 0))
}

/// The smallest non-zero size configured since the last look.
fn smallest_configure(f: &mut Fixture, id: ClientId, surface: &WlSurface) -> (i32, i32) {
    let window = f.client(id).window(surface);
    window
        .recent_configures()
        .map(|c| c.size)
        .filter(|(w, h)| *w > 0 && *h > 0)
        .min_by_key(|(w, h)| w * h)
        .unwrap_or((0, 0))
}

/// Presses or releases the Mod key (Super in the headless backend).
fn super_key(f: &mut Fixture, pressed: bool) {
    f.niri_state()
        .process_input_event(InputEvent::<TestInputBackend>::Keyboard {
            event: TestKeyboardKeyEvent {
                time: InputTime::from_micros(0),
                code: Keycode::new(LWIN),
                state: if pressed {
                    KeyState::Pressed
                } else {
                    KeyState::Released
                },
                count: 1,
            },
        });
}

fn gesture(t: u64, fingers: u32, dx: f64, dy: f64, scale: f64) -> TestGestureEvent {
    TestGestureEvent {
        time: InputTime::from_micros(t * 1000),
        fingers,
        dx,
        dy,
        scale,
        cancelled: false,
    }
}

/// Lands `fingers` on the touchpad, through the input handlers (at time 0).
fn touchpad_swipe_begin(f: &mut Fixture, fingers: u32) {
    f.niri_state()
        .process_input_event(InputEvent::<TestInputBackend>::GestureSwipeBegin {
            event: gesture(0, fingers, 0., 0., 1.),
        });
}

/// Update number `i` (from 1, every 8 ms) of a touchpad swipe through the input handlers.
fn touchpad_swipe_update(f: &mut Fixture, i: u32, fingers: u32, dx: f64, dy: f64) {
    f.niri_state()
        .process_input_event(InputEvent::<TestInputBackend>::GestureSwipeUpdate {
            event: gesture(u64::from(i) * 8, fingers, dx, dy, 1.),
        });
}

/// Lifts the fingers of a touchpad swipe instead of its update number `i`.
fn touchpad_swipe_end(f: &mut Fixture, i: u32, fingers: u32) {
    f.niri_state()
        .process_input_event(InputEvent::<TestInputBackend>::GestureSwipeEnd {
            event: gesture(u64::from(i) * 8, fingers, 0., 0., 1.),
        });
}

/// A touchpad swipe through the input handlers: `n` updates of (`dx`, `dy`).
fn touchpad_swipe(f: &mut Fixture, fingers: u32, n: u32, dx: f64, dy: f64) {
    touchpad_swipe_begin(f, fingers);
    for i in 1..=n {
        touchpad_swipe_update(f, i, fingers, dx, dy);
    }
    touchpad_swipe_end(f, n + 1, fingers);
}

/// A touchpad pinch through the input handlers, through the given scales; with a client, a
/// roundtrip before the end (configures are sent on refresh, after the pinch's last update).
fn touchpad_pinch(f: &mut Fixture, scales: &[f64], client: Option<ClientId>) {
    let state = f.niri_state();
    state.process_input_event(InputEvent::<TestInputBackend>::GesturePinchBegin {
        event: gesture(0, 2, 0., 0., 1.),
    });
    for (i, scale) in scales.iter().enumerate() {
        // Movement too: it must not move the window.
        state.process_input_event(InputEvent::<TestInputBackend>::GesturePinchUpdate {
            event: gesture(8 * (i as u64 + 1), 2, 7., 3., *scale),
        });
    }
    if let Some(id) = client {
        f.double_roundtrip(id);
    }
    let state = f.niri_state();
    state.process_input_event(InputEvent::<TestInputBackend>::GesturePinchEnd {
        event: gesture(8 * (scales.len() as u64 + 1), 2, 0., 0., 1.),
    });
}

fn active_ws_idx(f: &mut Fixture) -> usize {
    let output = f.niri_output(1);
    f.niri()
        .layout
        .monitor_for_output(&output)
        .unwrap()
        .active_workspace_idx()
}

/// A bind that changes the column width by a fixed amount, to count how often it ran.
const WIDTH_BINDS: &str = r#"
    binds {
        TouchpadSwipe4Up { set-column-width "+100"; }
        TouchscreenSwipe4Up { set-column-width "+100"; }
    }
"#;

#[test]
fn touchpad_four_finger_swipe_up_fires_bind_once() {
    let (mut f, id, surface) = set_up_with("strip", WIDTH_BINDS);
    move_pointer(&mut f, id, (960., 540.));
    let before = last_size(&mut f, id, &surface).0;
    // Up (negative dy), in 30 updates.
    touchpad_swipe(&mut f, 4, 30, 0.5, -5.);
    f.double_roundtrip(id);
    let after = last_size(&mut f, id, &surface).0;
    assert_eq!(after - before, 100, "{before} -> {after}");
    // The bind ran instead of niri's overview; nothing else started.
    assert!(!f.niri().layout.is_overview_open());
    assert!(!f.niri().gesture_swipe_swallow);
    assert!(f.niri().layout.workspace_switch_gesture_end(None).is_none());
}

#[test]
fn touchpad_four_finger_swipes_without_binds_use_niri_overview() {
    let (mut f, id, _) = set_up("canvas");
    move_pointer(&mut f, id, PLANE);
    touchpad_swipe(&mut f, 4, 30, 0., -5.);
    assert!(f.niri().layout.is_overview_open());
    touchpad_swipe(&mut f, 4, 30, 0., 5.);
    assert!(!f.niri().layout.is_overview_open());
    // A canvas did not pan meanwhile.
    assert!(f.niri().layout.canvas_pan_gesture_end(None, None).is_none());
}

#[test]
fn four_finger_swipes_work_over_a_fullscreen_window() {
    let (mut f, id, surface) = set_up("strip");
    let window = f.niri().layout.focus().unwrap().window.clone();
    f.niri().layout.set_fullscreen(&window, true);
    f.double_roundtrip(id);
    let window = f.client(id).window(&surface);
    window.set_size(OUTPUT_SIZE.0, OUTPUT_SIZE.1);
    window.ack_last_and_commit();
    f.double_roundtrip(id);
    f.niri_complete_animations();
    move_pointer(&mut f, id, WINDOW);
    let output = f.niri_output(1);
    let mon = f.niri().layout.monitor_for_output(&output).unwrap();
    assert!(mon.render_above_top_layer());

    touchpad_swipe(&mut f, 4, 20, 0., -10.);
    assert!(f.niri().layout.is_overview_open());
    f.niri_complete_animations();
    touchpad_swipe(&mut f, 4, 20, 0., 10.);
    assert!(!f.niri().layout.is_overview_open());
}

/// How far the overview is open on the output: 0 closed, 1 open.
fn overview_progress(f: &mut Fixture) -> f64 {
    let output = f.niri_output(1);
    f.niri()
        .layout
        .monitor_for_output(&output)
        .unwrap()
        .overview_progress_value()
        .unwrap_or(0.)
}

/// Swipe distance from the closed to the open overview (`OVERVIEW_GESTURE_MOVEMENT`).
const OVERVIEW_SWIPE: f64 = 300.;

#[track_caller]
fn assert_progress(f: &mut Fixture, expected: f64) {
    let progress = overview_progress(f);
    assert!(
        (progress - expected).abs() < 1e-9,
        "progress {progress}, expected {expected}"
    );
}

#[test]
fn four_finger_swipe_follows_the_fingers() {
    for mode in ["canvas", "strip"] {
        let (mut f, id, _) = set_up(mode);
        move_pointer(&mut f, id, PLANE);
        touchpad_swipe_begin(&mut f, 4);
        // Not decided yet.
        touchpad_swipe_update(&mut f, 1, 4, 0., -10.);
        assert_progress(&mut f, 0.);
        // Decided: all the movement so far counts, once.
        touchpad_swipe_update(&mut f, 2, 4, 0., -10.);
        assert_progress(&mut f, 20. / OVERVIEW_SWIPE);
        touchpad_swipe_update(&mut f, 3, 4, 0., -30.);
        assert_progress(&mut f, 50. / OVERVIEW_SWIPE);
        // And back a little.
        touchpad_swipe_update(&mut f, 4, 4, 0., 5.);
        assert_progress(&mut f, 45. / OVERVIEW_SWIPE);
    }
}

#[test]
fn four_finger_swipe_taken_back_closes() {
    let (mut f, id, _) = set_up("strip");
    move_pointer(&mut f, id, PLANE);
    touchpad_swipe_begin(&mut f, 4);
    for i in 1..=20 {
        touchpad_swipe_update(&mut f, i, 4, 0., -10.);
    }
    assert!(overview_progress(&mut f) > 0.5);
    for i in 21..=40 {
        touchpad_swipe_update(&mut f, i, 4, 0., 10.);
    }
    touchpad_swipe_end(&mut f, 41, 4);
    f.niri_complete_animations();
    assert!(!f.niri().layout.is_overview_open());
    assert_progress(&mut f, 0.);
}

#[test]
fn four_finger_swipe_down_closes_gradually() {
    let (mut f, id, _) = set_up("strip");
    move_pointer(&mut f, id, PLANE);
    f.niri().layout.open_overview();
    f.niri_complete_animations();
    touchpad_swipe_begin(&mut f, 4);
    for i in 1..=6 {
        touchpad_swipe_update(&mut f, i, 4, 0., 10.);
    }
    assert_progress(&mut f, 1. - 60. / OVERVIEW_SWIPE);
    for i in 7..=20 {
        touchpad_swipe_update(&mut f, i, 4, 0., 10.);
    }
    touchpad_swipe_end(&mut f, 21, 4);
    f.niri_complete_animations();
    assert!(!f.niri().layout.is_overview_open());
}

#[test]
fn four_finger_swipe_with_nothing_to_do_changes_nothing() {
    // Down with the overview closed.
    let (mut f, id, _) = set_up("strip");
    move_pointer(&mut f, id, PLANE);
    touchpad_swipe_begin(&mut f, 4);
    for i in 1..=10 {
        touchpad_swipe_update(&mut f, i, 4, 0., 10.);
        // Not even for a moment: this is what clients hear about.
        assert!(!f.niri().layout.is_overview_open());
        assert_progress(&mut f, 0.);
    }
    touchpad_swipe_end(&mut f, 11, 4);
    assert!(!f.niri().layout.is_overview_open());

    // Up with the overview open: the rubber band at most.
    f.niri().layout.open_overview();
    f.niri_complete_animations();
    touchpad_swipe_begin(&mut f, 4);
    for i in 1..=10 {
        touchpad_swipe_update(&mut f, i, 4, 0., -10.);
        assert!(f.niri().layout.is_overview_open());
        let progress = overview_progress(&mut f);
        assert!((1. ..1.05).contains(&progress), "{progress}");
    }
    touchpad_swipe_end(&mut f, 11, 4);
    f.niri_complete_animations();
    assert!(f.niri().layout.is_overview_open());
    assert_progress(&mut f, 1.);
}

fn touch_event(t: u64, n: u32, x: f64, y: f64) -> TestTouchEvent {
    TestTouchEvent {
        time: InputTime::from_micros(t * 1000),
        slot: slot(n),
        x,
        y,
    }
}

/// Four fingers side by side at height `y` land on the touchscreen, through `on_touch_*`.
fn four_fingers_down(f: &mut Fixture, t: u64, y: f64) {
    let state = f.niri_state();
    for n in 0..4 {
        state.process_input_event(InputEvent::<TestInputBackend>::TouchDown {
            event: touch_event(t, n, 1300. + 100. * f64::from(n), y),
        });
    }
    state.process_input_event(InputEvent::<TestInputBackend>::TouchFrame {
        event: touch_event(t, 0, 0., 0.),
    });
}

/// The fingers of [`four_fingers_down`] move to height `y` in one touch frame.
fn four_fingers_move(f: &mut Fixture, t: u64, y: f64) {
    let state = f.niri_state();
    for n in 0..4 {
        state.process_input_event(InputEvent::<TestInputBackend>::TouchMotion {
            event: touch_event(t, n, 1300. + 100. * f64::from(n), y),
        });
    }
    state.process_input_event(InputEvent::<TestInputBackend>::TouchFrame {
        event: touch_event(t, 0, 0., 0.),
    });
}

/// The fingers of [`four_fingers_down`] lift.
fn four_fingers_up(f: &mut Fixture, t: u64) {
    let state = f.niri_state();
    for n in 0..4 {
        state.process_input_event(InputEvent::<TestInputBackend>::TouchUp {
            event: touch_event(t, n, 0., 0.),
        });
    }
    state.process_input_event(InputEvent::<TestInputBackend>::TouchFrame {
        event: touch_event(t, 0, 0., 0.),
    });
}

#[test]
fn touch_four_finger_swipe_follows_the_fingers() {
    for mode in ["canvas", "strip"] {
        let (mut f, _, _) = set_up(mode);
        f.niri().seat.add_touch();
        four_fingers_down(&mut f, 1, 800.);
        // Not decided yet.
        four_fingers_move(&mut f, 9, 790.);
        assert_progress(&mut f, 0.);
        // Decided: all the movement so far counts, once.
        four_fingers_move(&mut f, 17, 780.);
        assert_eq!(f.niri().touch_tracker.mode, Some(TouchMode::Overview));
        assert_progress(&mut f, 20. / OVERVIEW_SWIPE);
        four_fingers_move(&mut f, 25, 750.);
        assert_progress(&mut f, 50. / OVERVIEW_SWIPE);
        // A quick flick: half the way is not needed.
        for i in 1..=5u32 {
            four_fingers_move(&mut f, 25 + 8 * u64::from(i), 750. - 10. * f64::from(i));
        }
        four_fingers_up(&mut f, 73);
        grace_expires(&mut f);
        f.niri_complete_animations();
        assert!(f.niri().layout.is_overview_open(), "{mode}");
        assert_progress(&mut f, 1.);
        assert!(f.niri().touch_tracker.is_idle());
    }
}

#[test]
fn touch_four_finger_swipe_taken_back_closes() {
    let (mut f, _, _) = set_up("strip");
    f.niri().seat.add_touch();
    four_fingers_down(&mut f, 1, 800.);
    for i in 1..=20u32 {
        four_fingers_move(&mut f, 1 + 8 * u64::from(i), 800. - 10. * f64::from(i));
    }
    assert!(overview_progress(&mut f) > 0.5);
    for i in 1..=20u32 {
        four_fingers_move(&mut f, 161 + 8 * u64::from(i), 600. + 10. * f64::from(i));
    }
    four_fingers_up(&mut f, 329);
    grace_expires(&mut f);
    f.niri_complete_animations();
    assert!(!f.niri().layout.is_overview_open());
}

#[test]
fn touch_four_finger_swipe_survives_a_dropout() {
    // The touchscreen loses all contacts for a few frames; the overview is already open
    // then, which must not end the swipe that is opening it.
    let (mut f, _, _) = set_up("strip");
    f.niri().seat.add_touch();
    four_fingers_down(&mut f, 1, 800.);
    for i in 1..=5u32 {
        four_fingers_move(&mut f, 1 + 8 * u64::from(i), 800. - 10. * f64::from(i));
    }
    assert_progress(&mut f, 50. / OVERVIEW_SWIPE);
    four_fingers_up(&mut f, 49);
    four_fingers_down(&mut f, 73, 750.);
    assert_eq!(f.niri().touch_tracker.mode, Some(TouchMode::Overview));
    four_fingers_move(&mut f, 81, 740.);
    assert_progress(&mut f, 60. / OVERVIEW_SWIPE);
}

#[test]
fn touch_four_finger_swipe_down_with_the_overview_closed_changes_nothing() {
    let (mut f, _, _) = set_up("strip");
    f.niri().seat.add_touch();
    four_fingers_down(&mut f, 1, 300.);
    for i in 1..=10u32 {
        four_fingers_move(&mut f, 1 + 8 * u64::from(i), 300. + 10. * f64::from(i));
        assert!(!f.niri().layout.is_overview_open());
        assert_progress(&mut f, 0.);
    }
    assert_eq!(f.niri().touch_tracker.mode, Some(TouchMode::Ignore));
    four_fingers_up(&mut f, 89);
    grace_expires(&mut f);
    assert!(!f.niri().layout.is_overview_open());
}

/// Finger `n` lands, in a touch frame of its own, through `on_touch_*`.
fn finger_down(f: &mut Fixture, t: u64, n: u32, (x, y): (f64, f64)) {
    let state = f.niri_state();
    state.process_input_event(InputEvent::<TestInputBackend>::TouchDown {
        event: touch_event(t, n, x, y),
    });
    state.process_input_event(InputEvent::<TestInputBackend>::TouchFrame {
        event: touch_event(t, n, x, y),
    });
}

/// The first `count` fingers of [`hand`] move to `by` from where they landed, in one frame.
fn hand_move(f: &mut Fixture, t: u64, count: u32, first: (f64, f64), by: (f64, f64)) {
    let state = f.niri_state();
    for n in 0..count {
        let (x, y) = hand(first, n);
        state.process_input_event(InputEvent::<TestInputBackend>::TouchMotion {
            event: touch_event(t, n, x + by.0, y + by.1),
        });
    }
    state.process_input_event(InputEvent::<TestInputBackend>::TouchFrame {
        event: touch_event(t, 0, 0., 0.),
    });
}

/// The first `count` fingers lift one after the other, 3 ms apart.
fn hand_up(f: &mut Fixture, t: u64, count: u32) {
    let state = f.niri_state();
    for n in 0..count {
        let t = t + 3 * u64::from(n);
        state.process_input_event(InputEvent::<TestInputBackend>::TouchUp {
            event: touch_event(t, n, 0., 0.),
        });
        state.process_input_event(InputEvent::<TestInputBackend>::TouchFrame {
            event: touch_event(t, n, 0., 0.),
        });
    }
}

/// Where finger `n` of a hand lands whose first finger is at `first`.
fn hand((x, y): (f64, f64), n: u32) -> (f64, f64) {
    (x + 90. * f64::from(n), y)
}

/// The first `count` fingers land one after the other, 4 ms apart, the first one at time `t`.
fn hand_down(f: &mut Fixture, t: u64, count: u32, first: (f64, f64)) {
    for n in 0..count {
        finger_down(f, t + 4 * u64::from(n), n, hand(first, n));
    }
}

/// The overview, open, with a touchscreen: the active workspace 0 is empty, workspace 1 below
/// has the window. Returns a point on the window.
fn set_up_overview() -> (Fixture, ClientId, (f64, f64)) {
    let (mut f, id, on_window) = set_up_overview_with("");
    assert_eq!(active_ws_idx(&mut f), 0);
    (f, id, on_window)
}

fn set_up_overview_with(extra: &str) -> (Fixture, ClientId, (f64, f64)) {
    let (mut f, id, _) = set_up_with("strip", extra);
    f.niri().seat.add_touch();
    f.niri().layout.move_to_workspace_down(false);
    f.niri().layout.open_overview();
    f.niri_complete_animations();
    let on_window = (0..192)
        .flat_map(|x| (0..108).map(move |y| (f64::from(x) * 10. + 5., f64::from(y) * 10. + 5.)))
        .find(|pos| f.niri().window_under((*pos).into()).is_some())
        .expect("the window shows in the overview");
    (f, id, on_window)
}

/// Nothing but the overview: no touch grab, no gesture of another kind left behind, the
/// workspace with the window not activated.
#[track_caller]
fn assert_only_overview(f: &mut Fixture) {
    assert!(!f.niri().seat.get_touch().unwrap().is_grabbed());
    let output = f.niri_output(1);
    let mon = f.niri().layout.monitor_for_output(&output).unwrap();
    assert!(!mon.has_workspace_switch_gesture());
    assert!(!mon
        .active_workspace_ref()
        .scrolling()
        .has_view_offset_gesture());
    assert_eq!(mon.active_workspace_idx(), 0);
}

fn touch_drags_window(f: &mut Fixture) -> bool {
    let touch = f.niri().seat.get_touch().unwrap();
    touch
        .with_grab(|_, grab| {
            grab.as_any()
                .downcast_ref::<TouchOverviewGrab>()
                .is_some_and(TouchOverviewGrab::is_move)
        })
        .unwrap_or(false)
}

#[test]
fn touch_four_finger_swipe_down_closes_gradually() {
    let (mut f, _, on_window) = set_up_overview();
    // The first finger lands on the window: a tap there would activate it.
    hand_down(&mut f, 1, 4, on_window);
    assert_only_overview(&mut f);
    assert_progress(&mut f, 1.);
    hand_move(&mut f, 21, 4, on_window, (0., 10.));
    hand_move(&mut f, 29, 4, on_window, (0., 20.));
    assert_eq!(f.niri().touch_tracker.mode, Some(TouchMode::Overview));
    assert_progress(&mut f, 1. - 20. / OVERVIEW_SWIPE);
    for i in 3..=20u32 {
        hand_move(
            &mut f,
            13 + 8 * u64::from(i),
            4,
            on_window,
            (0., 10. * f64::from(i)),
        );
    }
    assert!(f.niri().layout.is_overview_open());
    assert_progress(&mut f, 1. - 200. / OVERVIEW_SWIPE);
    hand_up(&mut f, 181, 4);
    grace_expires(&mut f);
    f.niri_complete_animations();
    assert!(!f.niri().layout.is_overview_open());
    assert_progress(&mut f, 0.);
    assert_only_overview(&mut f);
    assert!(f.niri().touch_tracker.is_idle());
}

#[test]
fn touch_four_finger_swipe_down_taken_back_stays_open() {
    let (mut f, _, on_window) = set_up_overview();
    hand_down(&mut f, 1, 4, on_window);
    for i in 1..=20u32 {
        let y = 10. * f64::from(i);
        hand_move(&mut f, 13 + 8 * u64::from(i), 4, on_window, (0., y));
    }
    assert!(overview_progress(&mut f) < 0.5);
    for i in 1..=20u32 {
        let y = 200. - 10. * f64::from(i);
        hand_move(&mut f, 173 + 8 * u64::from(i), 4, on_window, (0., y));
    }
    hand_up(&mut f, 341, 4);
    grace_expires(&mut f);
    f.niri_complete_animations();
    assert!(f.niri().layout.is_overview_open());
    assert_progress(&mut f, 1.);
    assert_only_overview(&mut f);
}

#[test]
fn touch_four_finger_swipe_down_flick_closes() {
    let (mut f, _, on_window) = set_up_overview();
    hand_down(&mut f, 1, 4, on_window);
    // Less than half the way, but fast.
    for i in 1..=5u32 {
        let y = 20. * f64::from(i);
        hand_move(&mut f, 13 + 8 * u64::from(i), 4, on_window, (0., y));
    }
    assert!(overview_progress(&mut f) > 0.6);
    hand_up(&mut f, 61, 4);
    grace_expires(&mut f);
    f.niri_complete_animations();
    assert!(!f.niri().layout.is_overview_open());
    assert_only_overview(&mut f);
}

#[test]
fn touch_four_finger_swipe_down_in_the_overview_fires_bind_once() {
    let (mut f, id, surface) = set_up_with(
        "strip",
        r#"
        binds {
            TouchscreenSwipe4Down { set-column-width "+100"; }
        }
        "#,
    );
    f.niri().seat.add_touch();
    let before = last_size(&mut f, id, &surface).0;
    f.niri().layout.open_overview();
    f.niri_complete_animations();
    let first = (700., 400.);
    hand_down(&mut f, 1, 4, first);
    for i in 1..=20u32 {
        let y = 10. * f64::from(i);
        hand_move(&mut f, 13 + 8 * u64::from(i), 4, first, (0., y));
    }
    assert_eq!(f.niri().touch_tracker.mode, Some(TouchMode::Fired));
    hand_up(&mut f, 181, 4);
    grace_expires(&mut f);
    f.double_roundtrip(id);
    let after = last_size(&mut f, id, &surface).0;
    assert_eq!(after - before, 100, "{before} -> {after}");
    // The bind ran instead of closing the overview.
    assert!(f.niri().layout.is_overview_open());
    assert_progress(&mut f, 1.);
}

#[test]
fn touch_four_finger_swipe_down_survives_a_dropout() {
    let (mut f, _, on_window) = set_up_overview();
    hand_down(&mut f, 1, 4, on_window);
    // All contacts vanish for a few frames before the swipe is decided, and again after.
    hand_move(&mut f, 21, 4, on_window, (0., 10.));
    hand_up(&mut f, 29, 4);
    hand_down(&mut f, 50, 4, (on_window.0, on_window.1 + 10.));
    assert_only_overview(&mut f);
    for i in 2..=6u32 {
        let y = 10. * f64::from(i);
        hand_move(&mut f, 54 + 8 * u64::from(i), 4, on_window, (0., y));
    }
    assert_progress(&mut f, 1. - 60. / OVERVIEW_SWIPE);
    hand_up(&mut f, 110, 4);
    hand_down(&mut f, 131, 4, (on_window.0, on_window.1 + 60.));
    hand_move(&mut f, 151, 4, on_window, (0., 80.));
    assert_eq!(f.niri().touch_tracker.mode, Some(TouchMode::Overview));
    assert_progress(&mut f, 1. - 80. / OVERVIEW_SWIPE);
    assert_only_overview(&mut f);
}

#[test]
fn touch_four_finger_swipe_down_ends_the_scroll_of_the_first_finger() {
    // The first finger is quick enough to start switching workspaces before the others land.
    // That ends where it began, however fast the finger was.
    let (mut f, _, on_window) = set_up_overview();
    f.niri().clock.set_unadjusted(ms(33));
    finger_down(&mut f, 1, 0, on_window);
    for i in 1..=3u32 {
        let y = -15. * f64::from(i);
        hand_move(&mut f, 1 + 8 * u64::from(i), 1, on_window, (0., y));
    }
    let output = f.niri_output(1);
    let mon = f.niri().layout.monitor_for_output(&output).unwrap();
    assert!(mon.has_workspace_switch_gesture());
    for n in 1..4 {
        finger_down(&mut f, 27 + 2 * u64::from(n), n, hand(on_window, n));
    }
    assert_only_overview(&mut f);
    assert!(f.niri().layout.is_overview_open());
}

#[test]
fn touch_four_finger_horizontal_swipe_in_the_overview_does_nothing() {
    let (mut f, _, on_window) = set_up_overview();
    hand_down(&mut f, 1, 4, on_window);
    for i in 1..=20u32 {
        let x = 10. * f64::from(i);
        hand_move(&mut f, 13 + 8 * u64::from(i), 4, on_window, (x, 0.));
    }
    assert_eq!(f.niri().touch_tracker.mode, Some(TouchMode::Ignore));
    hand_up(&mut f, 181, 4);
    grace_expires(&mut f);
    assert!(f.niri().layout.is_overview_open());
    assert_progress(&mut f, 1.);
    assert_only_overview(&mut f);
}

#[test]
fn touch_up_to_three_fingers_in_the_overview_are_unchanged() {
    for count in 1..=3 {
        // A vertical swipe switches workspaces with the first finger.
        let (mut f, _, _) = set_up_overview();
        let first = (700., 1000.);
        hand_down(&mut f, 1, count, first);
        assert!(!f.niri().touch_tracker.claimed, "{count}");
        for i in 1..=18u32 {
            let y = -40. * f64::from(i);
            hand_move(&mut f, 13 + 8 * u64::from(i), count, first, (0., y));
        }
        let output = f.niri_output(1);
        let mon = f.niri().layout.monitor_for_output(&output).unwrap();
        assert!(mon.has_workspace_switch_gesture(), "{count}");
        hand_up(&mut f, 165, count);
        assert_eq!(active_ws_idx(&mut f), 1, "{count}");
        assert!(f.niri().layout.is_overview_open(), "{count}");
        assert!(!f.niri().touch_tracker.claimed, "{count}");

        // A tap on a window picks it.
        let (mut f, _, on_window) = set_up_overview();
        hand_down(&mut f, 1, count, on_window);
        hand_up(&mut f, 40, count);
        assert_eq!(active_ws_idx(&mut f), 1, "{count}");
        assert!(!f.niri().layout.is_overview_open(), "{count}");
    }
}

#[test]
fn touch_window_drag_in_the_overview_wins_over_four_fingers() {
    let (mut f, _, on_window) = set_up_overview();
    finger_down(&mut f, 1, 0, on_window);
    // Long press, then the drag.
    hand_move(&mut f, 520, 1, on_window, (0., 1.));
    assert!(touch_drags_window(&mut f));
    for i in 1..=5u32 {
        let y = -30. * f64::from(i);
        hand_move(&mut f, 520 + 8 * u64::from(i), 1, on_window, (0., y));
    }
    for n in 1..5 {
        finger_down(&mut f, 565 + 4 * u64::from(n), n, hand(on_window, n));
        assert!(touch_drags_window(&mut f), "finger {n}");
    }
    assert!(!f.niri().touch_tracker.claimed);
    for i in 1..=10u32 {
        let y = -150. + 10. * f64::from(i);
        hand_move(&mut f, 585 + 8 * u64::from(i), 5, on_window, (0., y));
    }
    assert!(touch_drags_window(&mut f));
    let output = f.niri_output(1);
    assert!(f
        .niri()
        .layout
        .interactive_move_is_moving_above_output(&output));
    assert_progress(&mut f, 1.);
    hand_up(&mut f, 680, 5);
    assert!(!f
        .niri()
        .layout
        .interactive_move_is_moving_above_output(&output));
    assert!(f.niri().layout.is_overview_open());
}

#[test]
fn touch_window_drag_in_the_overview_goes_on_when_the_highlight_changes() {
    let (mut f, _, on_window) = set_up_overview();
    finger_down(&mut f, 1, 0, on_window);
    hand_move(&mut f, 520, 1, on_window, (0., 1.));
    assert!(touch_drags_window(&mut f));
    let action = Action::SetOverviewHighlight(Some(vec![]), None);
    f.niri_state().do_action(action, false, InputTime::now());
    assert!(touch_drags_window(&mut f));
}

#[test]
fn touch_four_finger_pinch_in_the_overview_is_no_swipe() {
    let (mut f, _, on_window) = set_up_overview();
    hand_down(&mut f, 1, 4, on_window);
    // The fingers spread, and the hand sinks a little.
    for i in 1..=20u32 {
        let t = 20 + 8 * u64::from(i);
        let state = f.niri_state();
        for n in 0..4 {
            let (x, y) = hand(on_window, n);
            let spread = (f64::from(n) - 1.5) * 8. * f64::from(i);
            state.process_input_event(InputEvent::<TestInputBackend>::TouchMotion {
                event: touch_event(t, n, x + spread, y + 0.4 * f64::from(i)),
            });
        }
        state.process_input_event(InputEvent::<TestInputBackend>::TouchFrame {
            event: touch_event(t, 0, 0., 0.),
        });
        assert_progress(&mut f, 1.);
    }
    hand_up(&mut f, 200, 4);
    grace_expires(&mut f);
    f.niri_complete_animations();
    assert!(f.niri().layout.is_overview_open());
    assert_only_overview(&mut f);
}

#[test]
fn touch_four_finger_swipe_cancelled_leaves_nothing_behind() {
    let (mut f, _, on_window) = set_up_overview();
    hand_down(&mut f, 1, 4, on_window);
    for i in 1..=10u32 {
        let by = (0., 10. * f64::from(i));
        hand_move(&mut f, 20 + 8 * u64::from(i), 4, on_window, by);
    }
    assert!(overview_progress(&mut f) < 1.);
    f.niri_state()
        .process_input_event(InputEvent::<TestInputBackend>::TouchCancel {
            event: touch_event(110, 0, 0., 0.),
        });
    f.niri_complete_animations();
    // It ends as if the fingers had lifted there.
    assert!(!f.niri().touch_tracker.claimed);
    assert!(!f.niri().seat.get_touch().unwrap().is_grabbed());
    assert!(!f.niri().layout.are_animations_ongoing(None));
    let is_open = f.niri().layout.is_overview_open();
    assert_eq!(overview_progress(&mut f), if is_open { 1. } else { 0. });
}

#[test]
fn key_toggle_during_an_overview_swipe_wins() {
    // On the touchpad.
    let (mut f, _, _) = set_up("strip");
    touchpad_swipe_begin(&mut f, 4);
    for i in 1..=10 {
        touchpad_swipe_update(&mut f, i, 4, 0., -10.);
    }
    assert!(f.niri().layout.is_overview_open());
    f.niri_state()
        .do_action(Action::ToggleOverview, false, InputTime::now());
    f.niri_complete_animations();
    assert_progress(&mut f, 0.);
    // The rest of the swipe does nothing.
    for i in 11..=20 {
        touchpad_swipe_update(&mut f, i, 4, 0., -10.);
    }
    touchpad_swipe_end(&mut f, 21, 4);
    f.niri_complete_animations();
    assert_progress(&mut f, 0.);
    assert_eq!(f.niri().gesture_swipe_fingers, 0);

    // On the touchscreen.
    let (mut f, _, on_window) = set_up_overview();
    hand_down(&mut f, 1, 4, on_window);
    for i in 1..=5u32 {
        let by = (0., 10. * f64::from(i));
        hand_move(&mut f, 20 + 8 * u64::from(i), 4, on_window, by);
    }
    f.niri_state()
        .do_action(Action::CloseOverview, false, InputTime::now());
    f.niri_complete_animations();
    for i in 6..=10u32 {
        let by = (0., 10. * f64::from(i));
        hand_move(&mut f, 20 + 8 * u64::from(i), 4, on_window, by);
    }
    hand_up(&mut f, 110, 4);
    grace_expires(&mut f);
    f.niri_complete_animations();
    assert_progress(&mut f, 0.);
}

/// [`set_up_overview`] with a hidden workspace and, along the right edge, a panel that hides the
/// windows dropped on it, like the scratchpad of the shell. Also returns a point on the panel.
fn set_up_overview_and_scratchpad() -> (Fixture, ClientId, (f64, f64), (f64, f64)) {
    let config = r#"
        workspace "scratch" { hidden; }
        layer-rule {
            match namespace="^scratchpad$"
            hide-dropped-windows true
        }
    "#;
    let (mut f, id, on_window) = set_up_overview_with(config);
    let layer = f.client(id).create_layer(None, Layer::Top, "scratchpad");
    let surface = layer.surface.clone();
    layer.set_configure_props(LayerConfigureProps {
        anchor: Some(Anchor::Right | Anchor::Top | Anchor::Bottom),
        size: Some((200, 0)),
        ..Default::default()
    });
    layer.commit();
    f.roundtrip(id);
    let layer = f.client(id).layer(&surface);
    layer.attach_new_buffer();
    layer.set_size(200, 1080);
    layer.ack_last_and_commit();
    f.double_roundtrip(id);
    (f, id, on_window, (1800., 540.))
}

/// The finger holds the window, drags it to `to` and stays there until everything is in place.
fn touch_drag_to(f: &mut Fixture, on_window: (f64, f64), to: (f64, f64)) {
    finger_down(f, 1, 0, on_window);
    hand_move(f, 520, 1, on_window, (0., 1.));
    assert!(touch_drags_window(f));
    let by = (to.0 - on_window.0, to.1 - on_window.1);
    hand_move(f, 540, 1, on_window, by);
    hand_move(f, 560, 1, on_window, by);
    f.niri().advance_animations();
    f.niri_complete_animations();
    f.niri().update_render_elements(None);
}

/// Whether the workspaces of the first output have parted for the dragged window.
fn have_workspaces_parted(f: &mut Fixture) -> bool {
    let output = f.niri_output(1);
    let mon = f.niri().layout.monitor_for_output(&output).unwrap();
    let workspaces = mon.workspaces_with_render_geo_cull(false);
    let tops: Vec<f64> = workspaces.map(|(_, geo)| geo.loc.y).collect();
    let distances: Vec<f64> = tops.windows(2).map(|tops| tops[1] - tops[0]).collect();
    distances.iter().any(|x| (x - distances[0]).abs() > 10.)
        || (distances[0] - tops[1] + tops[0]).abs() > 10.
}

fn is_window_hidden(f: &mut Fixture) -> bool {
    let mut workspaces = f.niri().layout.workspaces();
    let (_, _, ws) = workspaces.find(|(_, _, ws)| ws.has_windows()).unwrap();
    ws.is_hidden()
}

#[test]
fn touch_window_drag_in_the_overview_to_the_scratchpad_hides_it() {
    let (mut f, id, on_window, on_panel) = set_up_overview_and_scratchpad();
    // The mouse is somewhere else.
    move_pointer(&mut f, id, (400., 540.));
    touch_drag_to(&mut f, on_window, on_panel);
    // The panel shows that it takes the window, and nothing makes room for it.
    assert!(f.niri().drop_hint.is_some());
    assert!(!have_workspaces_parted(&mut f));

    hand_up(&mut f, 700, 1);
    f.niri_complete_animations();
    assert!(is_window_hidden(&mut f));
    assert!(f.niri().layout.is_overview_open());
    f.niri().update_render_elements(None);
    assert!(f.niri().drop_hint.is_none());
}

#[test]
fn touch_window_drag_in_the_overview_ignores_a_mouse_over_the_scratchpad() {
    let (mut f, id, on_window, on_panel) = set_up_overview_and_scratchpad();
    move_pointer(&mut f, id, on_panel);
    // The gap between the first two workspaces.
    let output = f.niri_output(1);
    let mon = f.niri().layout.monitor_for_output(&output).unwrap();
    let (_, second) = mon.workspaces_with_render_geo().nth(1).unwrap();
    let gap = (960., second.loc.y - 10.);
    touch_drag_to(&mut f, on_window, gap);
    assert!(f.niri().drop_hint.is_none());
    assert!(have_workspaces_parted(&mut f));

    hand_up(&mut f, 700, 1);
    f.niri_complete_animations();
    assert!(!is_window_hidden(&mut f));
}

/// Short vertical four-finger swipes that end soon after their direction was decided (16 units):
/// a slow nudge at 100 units per second, and a flick at 1500.
const SLOW_NUDGE: ShortSwipe = ShortSwipe {
    interval: 10,
    step: 1.,
    steps: 17,
};
const SHORT_FLICK: ShortSwipe = ShortSwipe {
    interval: 8,
    step: 12.,
    steps: 2,
};

#[derive(Debug, Clone, Copy)]
struct ShortSwipe {
    /// Milliseconds between the updates, and from the last one to the release.
    interval: u64,
    /// Movement of one update.
    step: f64,
    steps: u32,
}

/// Makes the short swipe on an open (`open`) or closed overview, on the touchscreen or the
/// touchpad, towards the other state. Returns whether the overview is open afterwards.
fn overview_open_after(swipe: ShortSwipe, touchscreen: bool, open: bool) -> bool {
    let (mut f, id, _) = set_up_overview();
    if !open {
        f.niri().layout.close_overview();
        f.niri_complete_animations();
    }
    move_pointer(&mut f, id, PLANE);
    let ShortSwipe {
        interval,
        step,
        steps,
    } = swipe;
    let dy = if open { step } else { -step };
    let released = 13 + interval * u64::from(steps + 1);
    // The touchpad gesture ends "now".
    f.niri().clock.set_unadjusted(ms(released));

    if touchscreen {
        let first = (700., 500.);
        hand_down(&mut f, 1, 4, first);
        for i in 1..=steps {
            let t = 13 + interval * u64::from(i);
            hand_move(&mut f, t, 4, first, (0., dy * f64::from(i)));
        }
        assert_eq!(f.niri().touch_tracker.mode, Some(TouchMode::Overview));
    } else {
        let state = f.niri_state();
        state.process_input_event(InputEvent::<TestInputBackend>::GestureSwipeBegin {
            event: gesture(13, 4, 0., 0., 1.),
        });
        for i in 1..=steps {
            state.process_input_event(InputEvent::<TestInputBackend>::GestureSwipeUpdate {
                event: gesture(13 + interval * u64::from(i), 4, 0., dy, 1.),
            });
        }
    }
    let moved = dy * f64::from(steps) / OVERVIEW_SWIPE;
    assert_progress(&mut f, if open { 1. - moved } else { -moved });

    if touchscreen {
        hand_up(&mut f, released, 4);
        grace_expires(&mut f);
    } else {
        f.niri_state()
            .process_input_event(InputEvent::<TestInputBackend>::GestureSwipeEnd {
                event: gesture(released, 4, 0., 0., 1.),
            });
    }
    f.niri_complete_animations();
    f.niri().layout.is_overview_open()
}

#[test]
fn four_finger_slow_nudge_gesture_leaves_the_overview_as_it_was() {
    let mut wrong = Vec::new();
    for touchscreen in [false, true] {
        for open in [false, true] {
            if overview_open_after(SLOW_NUDGE, touchscreen, open) != open {
                wrong.push((touchscreen, open));
            }
        }
    }
    assert!(wrong.is_empty(), "flipped (touchscreen, open): {wrong:?}");
}

#[test]
fn four_finger_short_flick_gesture_opens_and_closes_the_overview() {
    let mut wrong = Vec::new();
    for touchscreen in [false, true] {
        for open in [false, true] {
            if overview_open_after(SHORT_FLICK, touchscreen, open) == open {
                wrong.push((touchscreen, open));
            }
        }
    }
    assert!(wrong.is_empty(), "ignored (touchscreen, open): {wrong:?}");
}

#[test]
fn touchpad_four_finger_horizontal_swipe_switches_workspace() {
    for mode in ["canvas", "strip"] {
        let (mut f, id, _) = set_up(mode);
        move_pointer(&mut f, id, PLANE);
        assert_eq!(active_ws_idx(&mut f), 0);
        // The test device has no natural scrolling: fingers right = the next workspace (with
        // natural scrolling, fingers left).
        touchpad_swipe(&mut f, 4, 40, 10., 0.5);
        assert_eq!(active_ws_idx(&mut f), 1, "{mode}");
        assert!(!f.niri().layout.is_overview_open());
        touchpad_swipe(&mut f, 4, 40, -10., 0.5);
        assert_eq!(active_ws_idx(&mut f), 0, "{mode}");
    }
}

#[test]
fn touch_four_finger_swipe_up_fires_bind_once() {
    let (mut f, id, surface) = set_up_with("strip", WIDTH_BINDS);
    let before = last_size(&mut f, id, &surface).0;
    for i in 0..4u32 {
        touch_down(&mut f, i, (600. + 100. * f64::from(i), 700.), 1);
    }
    for step in 1..=20u32 {
        for i in 0..4u32 {
            let y = 700. - 10. * f64::from(step);
            touch_move(
                &mut f,
                i,
                (600. + 100. * f64::from(i), y),
                1 + 8 * u64::from(step),
            );
        }
    }
    assert_eq!(f.niri().touch_tracker.mode, Some(TouchMode::Fired));
    for i in 0..4u32 {
        touch_up(&mut f, i, 200);
    }
    grace_expires(&mut f);
    f.double_roundtrip(id);
    let after = last_size(&mut f, id, &surface).0;
    assert_eq!(after - before, 100, "{before} -> {after}");
    assert!(!f.niri().layout.is_overview_open());
}

#[test]
fn touch_four_finger_swipe_up_without_bind_opens_niri_overview() {
    let (mut f, _, _) = set_up("canvas");
    for i in 0..4u32 {
        touch_down(&mut f, i, (400. + 100. * f64::from(i), 700.), 1);
    }
    for step in 1..=5u32 {
        for i in 0..4u32 {
            let y = 700. - 10. * f64::from(step);
            touch_move(
                &mut f,
                i,
                (400. + 100. * f64::from(i), y),
                1 + 8 * u64::from(step),
            );
        }
    }
    assert!(f.niri().layout.is_overview_open());
    // Not a canvas pan, although on the plane.
    assert!(f.niri().layout.canvas_pan_gesture_end(None, None).is_none());
    for i in 0..4u32 {
        touch_up(&mut f, i, 100);
    }
    grace_expires(&mut f);
    assert!(f.niri().touch_tracker.is_idle());
}

#[test]
fn touch_four_finger_horizontal_swipe_switches_workspace() {
    let (mut f, _, _) = set_up("strip");
    for i in 0..4u32 {
        touch_down(&mut f, i, (1300. + 100. * f64::from(i), 300.), 1);
    }
    // Fingers left: the next workspace.
    for step in 1..=40u32 {
        for i in 0..4u32 {
            let x = 1300. + 100. * f64::from(i) - 20. * f64::from(step);
            touch_move(&mut f, i, (x, 300.), 1 + 8 * u64::from(step));
        }
    }
    assert_eq!(
        f.niri().touch_tracker.mode,
        Some(TouchMode::WorkspaceHorizontal)
    );
    for i in 0..4u32 {
        touch_up(&mut f, i, 400);
    }
    grace_expires(&mut f);
    assert_eq!(active_ws_idx(&mut f), 1);
}

#[test]
fn touchpad_mod_pinch_resizes_window_under_pointer() {
    for mode in ["canvas", "strip"] {
        let (mut f, id, surface) = set_up(mode);
        let pos = if mode == "canvas" {
            WINDOW
        } else {
            (960., 540.)
        };
        move_pointer(&mut f, id, pos);
        let zoom_before = (mode == "canvas").then(|| zoom(&mut f));
        let offset_before = (mode == "canvas").then(|| offset(&mut f));

        f.double_roundtrip(id);
        last_size(&mut f, id, &surface);
        super_key(&mut f, true);
        touchpad_pinch(&mut f, &[1.1, 1.3, 1.5], Some(id));
        super_key(&mut f, false);
        f.double_roundtrip(id);
        let size = largest_configure(&mut f, id, &surface);
        eprintln!("{mode}: Mod + pinch 1.5 on 400 × 300 -> {size:?}");
        assert!(f.niri().gesture_resize.is_none());
        assert!(!f.niri().pinch_resize);
        if mode == "canvas" {
            // Floating on the canvas: both axes by the scale.
            assert_eq!(size, (600, 450), "{mode}");
            // Not a zoom, not a pan.
            assert_eq!(Some(zoom(&mut f)), zoom_before);
            assert_eq!(Some(offset(&mut f)), offset_before);
        } else {
            assert!(size.0 > 400, "{mode}: {size:?}");
        }

        // Pinch in: smaller than the 400 × 300 the pinch starts from.
        super_key(&mut f, true);
        touchpad_pinch(&mut f, &[0.9, 0.8], Some(id));
        super_key(&mut f, false);
        f.double_roundtrip(id);
        let after = smallest_configure(&mut f, id, &surface);
        eprintln!("{mode}: Mod + pinch 0.8 -> {after:?}");
        assert!(after.0 < 400, "{mode}: {after:?}");
    }
}

#[test]
fn touchpad_pinch_without_mod_or_over_plane() {
    let (mut f, id, surface) = set_up("canvas");
    // Over a window without Mod: the application's (no zoom, no resize).
    move_pointer(&mut f, id, WINDOW);
    last_size(&mut f, id, &surface);
    touchpad_pinch(&mut f, &[1.5, 2.], Some(id));
    f.double_roundtrip(id);
    assert_eq!(zoom(&mut f), 0.5);
    assert!(largest_configure(&mut f, id, &surface).0 <= 400);

    // Over the empty plane: zooms, with and without Mod.
    move_pointer(&mut f, id, PLANE);
    touchpad_pinch(&mut f, &[1.5, 2.], Some(id));
    let z1 = zoom(&mut f);
    assert!(z1 > 0.5, "{z1}");
    super_key(&mut f, true);
    touchpad_pinch(&mut f, &[0.8, 0.5], Some(id));
    super_key(&mut f, false);
    let z2 = zoom(&mut f);
    assert!(z2 < z1, "{z1} -> {z2}");
    f.double_roundtrip(id);
    assert!(largest_configure(&mut f, id, &surface).0 <= 400);
}

#[test]
fn touchpad_mod_pinch_survives_window_unmap() {
    let (mut f, id, surface) = set_up("canvas");
    move_pointer(&mut f, id, WINDOW);
    super_key(&mut f, true);
    let state = f.niri_state();
    state.process_input_event(InputEvent::<TestInputBackend>::GesturePinchBegin {
        event: gesture(0, 2, 0., 0., 1.),
    });
    assert!(f.niri().pinch_resize);

    let window = f.client(id).window(&surface);
    window.attach_null();
    window.commit();
    f.double_roundtrip(id);

    let state = f.niri_state();
    state.process_input_event(InputEvent::<TestInputBackend>::GesturePinchUpdate {
        event: gesture(8, 2, 0., 0., 1.5),
    });
    state.process_input_event(InputEvent::<TestInputBackend>::GesturePinchEnd {
        event: gesture(16, 2, 0., 0., 1.),
    });
    super_key(&mut f, false);
    assert!(f.niri().gesture_resize.is_none());
    assert!(!f.niri().pinch_resize);
}

/// Two fingers on the canvas window (drawn at (860, 465), 200 × 150, zoom 0.5), spreading
/// apart by `spread` (x, y) in total over 10 frames 8 ms apart, each finger by half; `jitter`
/// adds an alternating vertical wobble to one finger.
fn touch_pinch_on_window(f: &mut Fixture, spread: (f64, f64), jitter: f64) {
    touch_down(f, 0, (930., 510.), 1);
    touch_down(f, 1, (990., 560.), 2);
    for step in 1..=10u32 {
        let k = f64::from(step) / 10.;
        let (dx, dy) = (spread.0 * k / 2., spread.1 * k / 2.);
        let wobble = if step % 2 == 0 { jitter } else { -jitter };
        let t = 2 + 8 * u64::from(step);
        touch_move(f, 0, (930. - dx, 510. - dy + wobble), t);
        touch_move(f, 1, (990. + dx, 560. + dy), t);
    }
}

/// A Mod + pinch on the canvas window; returns the largest size configured while it ran (the
/// window is 400 × 300, drawn at zoom 0.5: 1 view px = 2 px of window).
fn mod_pinch_size(spread: (f64, f64), jitter: f64) -> (i32, i32) {
    let (mut f, id, surface) = set_up("canvas");
    f.double_roundtrip(id);
    last_size(&mut f, id, &surface);
    super_key(&mut f, true);
    touch_pinch_on_window(&mut f, spread, jitter);
    assert_eq!(f.niri().touch_tracker.mode, Some(TouchMode::PinchResize));
    touch_up(&mut f, 0, 200);
    touch_up(&mut f, 1, 200);
    // Still resizing within the grace time.
    assert!(f.niri().gesture_resize.is_some());
    f.double_roundtrip(id);
    let size = largest_configure(&mut f, id, &surface);
    grace_expires(&mut f);
    super_key(&mut f, false);
    assert!(f.niri().gesture_resize.is_none());
    assert_eq!(zoom(&mut f), 0.5);
    size
}

#[test]
fn touch_mod_pinch_resizes_per_axis() {
    // Sideways by 50 view px: 100 px wider, height unchanged.
    let size = mod_pinch_size((50., 0.), 0.);
    assert_eq!(size, (500, 300), "horizontal");
    // Vertically: only the height.
    let size = mod_pinch_size((0., 40.), 0.);
    assert_eq!(size, (400, 380), "vertical");
    // Diagonal: both.
    let size = mod_pinch_size((40., 40.), 0.);
    assert_eq!(size, (480, 380), "diagonal");
    // Pinch in sideways: narrower.
    let size = mod_pinch_size((-30., 0.), 0.);
    // (The largest configure is the start; check the end of the gesture separately.)
    assert!(size.0 <= 400 && size.1 == 300, "{size:?}");
}

#[test]
fn touch_mod_pinch_axis_lock_ignores_jitter() {
    // A sideways pinch with the measured vertical wobble (up to 8 px between frames of one
    // finger): the height stays.
    let size = mod_pinch_size((50., 0.), 4.);
    assert_eq!(size.1, 300, "{size:?}");
    assert!(size.0 >= 490, "{size:?}");
}

#[test]
fn touch_mod_pinch_dropout_does_not_jump() {
    let (mut f, id, surface) = set_up("canvas");
    f.double_roundtrip(id);
    last_size(&mut f, id, &surface);
    super_key(&mut f, true);
    touch_pinch_on_window(&mut f, (40., 0.), 0.);
    // Fingers at 910 and 1010 (distance 100). Finger 1 drops out, comes back in another slot
    // 30 px further out, and both go on spreading by 10 px.
    touch_up(&mut f, 1, 90);
    touch_move(&mut f, 0, (905., 510.), 98);
    touch_down(&mut f, 7, (1040., 560.), 110);
    touch_move(&mut f, 0, (900., 510.), 118);
    touch_move(&mut f, 7, (1045., 560.), 118);
    touch_move(&mut f, 0, (895., 510.), 126);
    f.double_roundtrip(id);
    let size = largest_configure(&mut f, id, &surface);
    // 40 px before the dropout, then 5 (finger 0 alone moves: no change of distance counted)
    // and 10 after the return: 50 view px = 100 px, not the 30 px of the return on top.
    assert_eq!(size, (500, 300), "{size:?}");
    super_key(&mut f, false);
}

#[test]
fn touch_pinch_on_window_without_mod_goes_to_app() {
    let (mut f, id, surface) = set_up("canvas");
    f.double_roundtrip(id);
    last_size(&mut f, id, &surface);
    assert_eq!(
        touch_down(&mut f, 0, (900., 520.), 1),
        TouchVerdict::Deliver
    );
    assert_eq!(
        touch_down(&mut f, 1, (1000., 540.), 2),
        TouchVerdict::Deliver
    );
    assert_eq!(
        touch_move(&mut f, 1, (1040., 540.), 10),
        TouchVerdict::Deliver
    );
    touch_up(&mut f, 0, 20);
    touch_up(&mut f, 1, 20);
    assert!(f.niri().touch_tracker.is_idle());
    f.double_roundtrip(id);
    assert!(largest_configure(&mut f, id, &surface).0 <= 400);
    assert_eq!(zoom(&mut f), 0.5);
}

#[test]
fn touch_mod_pinch_survives_window_unmap() {
    let (mut f, id, surface) = set_up("canvas");
    super_key(&mut f, true);
    touch_pinch_on_window(&mut f, (30., 0.), 0.);
    assert_eq!(f.niri().touch_tracker.mode, Some(TouchMode::PinchResize));

    let window = f.client(id).window(&surface);
    window.attach_null();
    window.commit();
    f.double_roundtrip(id);

    for step in 1..=5u32 {
        let t = 100 + 8 * u64::from(step);
        touch_move(&mut f, 0, (850. - 5. * f64::from(step), 520.), t);
        touch_move(&mut f, 1, (1050. + 5. * f64::from(step), 540.), t);
    }
    assert_eq!(f.niri().touch_tracker.mode, Some(TouchMode::Ignore));
    touch_up(&mut f, 0, 200);
    touch_up(&mut f, 1, 200);
    grace_expires(&mut f);
    super_key(&mut f, false);
    assert!(f.niri().gesture_resize.is_none());
    assert!(f.niri().touch_tracker.is_idle());
}

#[test]
fn touch_mod_pinch_through_handlers_ends_window_move() {
    // Through `on_touch_*`: with Mod, the first finger on a window starts niri's touch window
    // move; the second finger claims the pinch, which ends the move.
    let (mut f, id, surface) = set_up("canvas");
    // A client that takes touch (a touch-less one gets an emulated pointer instead).
    f.client(id).state.bind_touch = true;
    f.niri().seat.add_touch();
    f.double_roundtrip(id);
    last_size(&mut f, id, &surface);
    let ev = |t: u64, n: u32, x: f64, y: f64| TestTouchEvent {
        time: InputTime::from_micros(t * 1000),
        slot: slot(n),
        x,
        y,
    };
    super_key(&mut f, true);
    let state = f.niri_state();
    state.process_input_event(InputEvent::<TestInputBackend>::TouchDown {
        event: ev(1, 0, 900., 520.),
    });
    state.process_input_event(InputEvent::<TestInputBackend>::TouchFrame {
        event: ev(1, 0, 0., 0.),
    });
    let touch = state.niri.seat.get_touch().unwrap();
    assert!(touch.is_grabbed(), "Mod + touch on a window: window move");
    state.process_input_event(InputEvent::<TestInputBackend>::TouchDown {
        event: ev(9, 1, 1000., 540.),
    });
    state.process_input_event(InputEvent::<TestInputBackend>::TouchFrame {
        event: ev(9, 0, 0., 0.),
    });
    assert!(state.niri.touch_tracker.claimed);
    assert!(!touch.is_grabbed(), "the move ended");
    for step in 1..=10u32 {
        let d = 5. * f64::from(step);
        let t = 9 + 8 * u64::from(step);
        state.process_input_event(InputEvent::<TestInputBackend>::TouchMotion {
            event: ev(t, 0, 900. - d, 520.),
        });
        state.process_input_event(InputEvent::<TestInputBackend>::TouchMotion {
            event: ev(t, 1, 1000. + d, 540.),
        });
        state.process_input_event(InputEvent::<TestInputBackend>::TouchFrame {
            event: ev(t, 0, 0., 0.),
        });
    }
    assert_eq!(state.niri.touch_tracker.mode, Some(TouchMode::PinchResize));
    for n in 0..2 {
        state.process_input_event(InputEvent::<TestInputBackend>::TouchUp {
            event: ev(120, n, 0., 0.),
        });
    }
    state.process_input_event(InputEvent::<TestInputBackend>::TouchFrame {
        event: ev(120, 0, 0., 0.),
    });
    f.double_roundtrip(id);
    let size = largest_configure(&mut f, id, &surface);
    f.niri_state().touch_gesture_grace_expired();
    super_key(&mut f, false);
    // A sideways pinch: wider, same height.
    assert!(size.0 > 400 && size.1 == 300, "{size:?}");
    // The window did not move away from under the fingers (the move ended at the claim).
    assert!(f.niri().gesture_resize.is_none());
}

#[test]
fn touch_late_fourth_finger_is_still_four_fingers() {
    // Three fingers land and swipe up 16 px within 24 ms; the device reports the fourth finger
    // 30 ms after the third: still a 4-finger swipe (overview), not a workspace switch.
    let (mut f, _, _) = set_up("strip");
    for i in 0..3u32 {
        touch_down(&mut f, i, (600. + 100. * f64::from(i), 700.), 1);
    }
    for step in 1..=3u32 {
        for i in 0..3u32 {
            let y = 700. - 8. * f64::from(step);
            touch_move(
                &mut f,
                i,
                (600. + 100. * f64::from(i), y),
                1 + 8 * u64::from(step),
            );
        }
    }
    assert_eq!(f.niri().touch_tracker.mode, Some(TouchMode::Pending));
    touch_down(&mut f, 3, (900., 680.), 31);
    for step in 4..=10u32 {
        for i in 0..4u32 {
            let y = 700. - 8. * f64::from(step);
            touch_move(
                &mut f,
                i,
                (600. + 100. * f64::from(i), y),
                1 + 8 * u64::from(step),
            );
        }
    }
    assert_eq!(f.niri().touch_tracker.mode, Some(TouchMode::Overview));
    assert!(f.niri().layout.is_overview_open());
    let output = f.niri_output(1);
    let mon = f.niri().layout.monitor_for_output(&output).unwrap();
    assert!(!mon.has_workspace_switch_gesture());
}

#[test]
fn touch_three_finger_swipe_waits_settle_without_losing_movement() {
    // A genuine 3-finger swipe: decided as 3 fingers once the settle time is over, and the
    // strip got the whole movement since the claim (nothing withheld is lost).
    let (mut f, _, _) = set_up("strip");
    let before = f
        .niri()
        .layout
        .active_workspace()
        .unwrap()
        .scrolling()
        .view_pos();
    for i in 0..3u32 {
        touch_down(&mut f, i, (600. + 100. * f64::from(i), 700.), 1);
    }
    for step in 1..=12u32 {
        for i in 0..3u32 {
            let x = 600. + 100. * f64::from(i) + 10. * f64::from(step);
            touch_move(&mut f, i, (x, 700.), 1 + 8 * u64::from(step));
        }
        if step == 5 {
            // 41 ms after the third finger, 40 px moved: still waiting.
            assert_eq!(f.niri().touch_tracker.mode, Some(TouchMode::Pending));
        }
    }
    assert_eq!(
        f.niri().touch_tracker.mode,
        Some(TouchMode::StripHorizontal)
    );
    // The last frame is sampled with the next event; 11 frames of 10 px went in.
    let after = f
        .niri()
        .layout
        .active_workspace()
        .unwrap()
        .scrolling()
        .view_pos();
    assert!((before - after - 110.).abs() < 1e-6, "{before} -> {after}");
    f.niri_state().touch_gesture_cancel();
}

/// Mod + two fingers at `a` and `b` (view px) on the canvas window (drawn at (860, 465),
/// 200 × 150, zoom 0.5) moving together by `by` in 10 frames, with an optional alternating
/// change of their distance (`jitter` px); returns the tracker mode and the largest / smallest
/// configured size while it ran.
fn mod_two_finger_drag(
    a: (f64, f64),
    b: (f64, f64),
    by: (f64, f64),
    jitter: f64,
) -> (Option<TouchMode>, (i32, i32), (i32, i32)) {
    let (mut f, id, surface) = set_up("canvas");
    f.double_roundtrip(id);
    last_size(&mut f, id, &surface);
    super_key(&mut f, true);
    touch_down(&mut f, 0, a, 1);
    touch_down(&mut f, 1, b, 2);
    for step in 1..=10u32 {
        let k = f64::from(step) / 10.;
        let (dx, dy) = (by.0 * k, by.1 * k);
        let j = if step % 2 == 0 { jitter } else { 0. };
        let t = 2 + 8 * u64::from(step);
        touch_move(&mut f, 0, (a.0 + dx - j, a.1 + dy), t);
        touch_move(&mut f, 1, (b.0 + dx, b.1 + dy), t);
    }
    let mode = f.niri().touch_tracker.mode;
    touch_up(&mut f, 0, 200);
    touch_up(&mut f, 1, 200);
    f.double_roundtrip(id);
    let window = f.client(id).window(&surface);
    let sizes: Vec<_> = window
        .recent_configures()
        .map(|c| c.size)
        .filter(|(w, h)| *w > 0 && *h > 0)
        .collect();
    grace_expires(&mut f);
    super_key(&mut f, false);
    assert!(f.niri().gesture_resize.is_none());
    let largest = sizes
        .iter()
        .copied()
        .max_by_key(|(w, h)| w * h)
        .unwrap_or((0, 0));
    let smallest = sizes
        .iter()
        .copied()
        .min_by_key(|(w, h)| w * h)
        .unwrap_or((0, 0));
    (mode, largest, smallest)
}

#[test]
fn touch_mod_two_finger_drag_moves_bottom_right_corner() {
    // Near the bottom-right corner, moving together by (60, 40) view px = (120, 80) window px.
    let (mode, size, _) = mod_two_finger_drag((1035., 590.), (1050., 600.), (60., 40.), 0.);
    assert_eq!(mode, Some(TouchMode::CornerResize));
    assert_eq!(size, (520, 380));
}

#[test]
fn touch_mod_two_finger_drag_moves_top_left_corner() {
    // Near the top-left corner, moving up-left: that corner follows, the window grows.
    let (mode, size, _) = mod_two_finger_drag((868., 472.), (880., 478.), (-30., -20.), 0.);
    assert_eq!(mode, Some(TouchMode::CornerResize));
    assert_eq!(size, (460, 340));
    // Moving down-right from there shrinks it (the right / bottom edges stay).
    let (_, _, small) = mod_two_finger_drag((868., 472.), (880., 478.), (30., 20.), 0.);
    assert_eq!(small, (340, 260));
}

#[test]
fn touch_mod_two_finger_drag_near_right_edge_changes_width_only() {
    let (mode, size, _) = mod_two_finger_drag((1048., 535.), (1052., 545.), (40., 30.), 0.);
    assert_eq!(mode, Some(TouchMode::CornerResize));
    assert_eq!(size, (480, 300));
}

#[test]
fn touch_mod_two_finger_drag_jitter_stays_a_drag() {
    // The distance of the fingers wobbles by 6 px (above the recording's typical drift)
    // while they move together: still a corner drag.
    let (mode, size, _) = mod_two_finger_drag((1035., 590.), (1050., 600.), (60., 40.), 6.);
    assert_eq!(mode, Some(TouchMode::CornerResize));
    assert!(size.0 >= 510 && size.1 >= 375, "{size:?}");
}

#[test]
fn touch_mod_two_finger_drag_dropout_does_not_jump() {
    let (mut f, id, surface) = set_up("canvas");
    f.double_roundtrip(id);
    last_size(&mut f, id, &surface);
    super_key(&mut f, true);
    touch_down(&mut f, 0, (1035., 590.), 1);
    touch_down(&mut f, 1, (1050., 600.), 2);
    for step in 1..=5u32 {
        let d = 6. * f64::from(step);
        let t = 2 + 8 * u64::from(step);
        touch_move(&mut f, 0, (1035. + d, 590.), t);
        touch_move(&mut f, 1, (1050. + d, 600.), t);
    }
    assert_eq!(f.niri().touch_tracker.mode, Some(TouchMode::CornerResize));
    // Finger 1 drops out; finger 0 goes on 6 px; finger 1 comes back in another slot 40 px
    // further; then both 6 px more.
    touch_up(&mut f, 1, 50);
    touch_move(&mut f, 0, (1071., 590.), 58);
    touch_down(&mut f, 4, (1120., 600.), 66);
    touch_move(&mut f, 0, (1077., 590.), 74);
    touch_move(&mut f, 4, (1126., 600.), 74);
    touch_move(&mut f, 0, (1080., 590.), 82);
    f.double_roundtrip(id);
    let size = largest_configure(&mut f, id, &surface);
    // 30 + 6 (finger 0 alone: its movement) + 6 = 42 view px = 84 px wider, no 40 px jump.
    assert_eq!(size, (484, 300), "{size:?}");
    super_key(&mut f, false);
}
