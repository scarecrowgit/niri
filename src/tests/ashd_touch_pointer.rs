//! ashd: pointer emulation for touches on clients without `wl_touch`
//! (`src/input/touch_pointer.rs`).

use std::time::Duration;

use client::{ClientId, PointerEvent, TouchEvent};
use niri_config::Config;
use smithay::backend::input::{InputEvent, InputTime, TouchSlot};
use smithay::reexports::wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;
use smithay::reexports::wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::Anchor;
use smithay::utils::{Logical, Point};
use wayland_client::protocol::wl_surface::WlSurface;

use super::*;
use crate::tests::client::LayerConfigureProps;
use crate::tests::test_input_backend::{TestInputBackend, TestTouchEvent};

const BTN_LEFT: u32 = 0x110;
const OUTPUT: (u16, u16) = (1920, 1109);

/// A touch-less client with a top-layer surface over the top 700 px (like the shell's bar /
/// overview), and a client with `wl_touch` with a top-layer surface over the bottom 300 px.
struct Setup {
    f: Fixture,
    touchless: (ClientId, WlSurface),
    touchy: (ClientId, WlSurface),
}

fn layer(f: &mut Fixture, id: ClientId, anchor: Anchor, height: u32) -> WlSurface {
    let layer = f.client(id).create_layer(None, Layer::Top, "");
    let surface = layer.surface.clone();
    layer.set_configure_props(LayerConfigureProps {
        anchor: Some(anchor | Anchor::Left | Anchor::Right),
        size: Some((0, height)),
        ..Default::default()
    });
    layer.commit();
    f.roundtrip(id);
    let layer = f.client(id).layer(&surface);
    layer.attach_new_buffer();
    layer.set_size(OUTPUT.0, height as u16);
    layer.ack_last_and_commit();
    f.double_roundtrip(id);
    surface
}

fn set_up() -> Setup {
    let config = Config::parse_mem("animations { off; }").unwrap();
    let mut f = Fixture::with_config(config);
    f.add_output(1, OUTPUT);

    let a = f.add_client();
    let b = f.add_client();
    f.client(b).state.bind_touch = true;
    // The seat gets touch now: the clients see the capability; only `b` binds wl_touch.
    f.niri().seat.add_touch();
    f.double_roundtrip(a);
    f.double_roundtrip(b);

    let sa = layer(&mut f, a, Anchor::Top, 700);
    let sb = layer(&mut f, b, Anchor::Bottom, 300);
    f.double_roundtrip(a);
    f.double_roundtrip(b);
    f.client(a).state.take_pointer_events(&sa);
    f.client(b).state.take_pointer_events(&sb);
    Setup {
        f,
        touchless: (a, sa),
        touchy: (b, sb),
    }
}

fn ev(t: u64, n: u32, x: f64, y: f64) -> TestTouchEvent {
    TestTouchEvent {
        time: InputTime::from_micros(t * 1000),
        slot: TouchSlot::from(Some(n)),
        x,
        y,
    }
}

fn send(f: &mut Fixture, event: InputEvent<TestInputBackend>) {
    f.niri_state().process_input_event(event);
}

fn down(f: &mut Fixture, t: u64, n: u32, x: f64, y: f64) {
    send(
        f,
        InputEvent::TouchDown {
            event: ev(t, n, x, y),
        },
    );
    send(
        f,
        InputEvent::TouchFrame {
            event: ev(t, 0, 0., 0.),
        },
    );
}

fn motion(f: &mut Fixture, t: u64, n: u32, x: f64, y: f64) {
    send(
        f,
        InputEvent::TouchMotion {
            event: ev(t, n, x, y),
        },
    );
    send(
        f,
        InputEvent::TouchFrame {
            event: ev(t, 0, 0., 0.),
        },
    );
}

fn up(f: &mut Fixture, t: u64, n: u32) {
    send(
        f,
        InputEvent::TouchUp {
            event: ev(t, n, 0., 0.),
        },
    );
    send(
        f,
        InputEvent::TouchFrame {
            event: ev(t, 0, 0., 0.),
        },
    );
}

fn pointer_events(s: &mut Setup) -> Vec<PointerEvent> {
    let (id, surface) = s.touchless.clone();
    s.f.double_roundtrip(id);
    s.f.client(id).state.take_pointer_events(&surface)
}

fn buttons(events: &[PointerEvent]) -> Vec<bool> {
    events
        .iter()
        .filter_map(|e| match e {
            PointerEvent::Button { button, pressed } if *button == BTN_LEFT => Some(*pressed),
            _ => None,
        })
        .collect()
}

/// The emulation's grace time runs out (what its timer does).
fn grace_over(f: &mut Fixture) {
    f.niri_state().touch_pointer_grace_expired();
}

#[test]
fn tap_on_touchless_client_is_a_click() {
    let mut s = set_up();
    down(&mut s.f, 10, 0, 400., 300.);
    up(&mut s.f, 60, 0);
    let events = pointer_events(&mut s);
    // Enter at the surface-local position, press, release right away (no waiting), leave.
    assert_eq!(
        events,
        [
            PointerEvent::Enter { x: 400., y: 300. },
            PointerEvent::Button {
                button: BTN_LEFT,
                pressed: true
            },
            PointerEvent::Button {
                button: BTN_LEFT,
                pressed: false
            },
        ],
        "{events:?}"
    );
    grace_over(&mut s.f);
    // Then the pointer leaves: no hover stays behind.
    assert_eq!(pointer_events(&mut s), [PointerEvent::Leave]);
    assert!(s.f.niri().touch_pointer.is_none());
    // The cursor stays hidden.
    assert!(!s.f.niri().pointer_visibility.is_visible());
}

#[test]
fn drag_on_touchless_client_moves_while_pressed() {
    let mut s = set_up();
    down(&mut s.f, 10, 0, 400., 300.);
    for i in 1..=5u32 {
        motion(
            &mut s.f,
            10 + 8 * u64::from(i),
            0,
            400. + 10. * f64::from(i),
            300.,
        );
    }
    assert!(!s.f.niri().pointer_visibility.is_visible());
    up(&mut s.f, 60, 0);
    let events = pointer_events(&mut s);
    // Held through the grace time after the lift.
    assert_eq!(buttons(&events), [true], "{events:?}");
    let motions: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            PointerEvent::Motion { x, .. } => Some(*x),
            _ => None,
        })
        .collect();
    assert_eq!(motions, [410., 420., 430., 440., 450.]);
    grace_over(&mut s.f);
    let events = pointer_events(&mut s);
    assert_eq!(
        events,
        [
            PointerEvent::Button {
                button: BTN_LEFT,
                pressed: false
            },
            PointerEvent::Leave,
        ]
    );
}

#[test]
fn touch_capable_client_gets_touch_not_pointer() {
    let mut s = set_up();
    let (b, sb) = s.touchy.clone();
    // The bottom layer starts at y = 809.
    down(&mut s.f, 10, 0, 500., 900.);
    motion(&mut s.f, 18, 0, 520., 900.);
    up(&mut s.f, 26, 0);
    s.f.double_roundtrip(b);
    let touch = s.f.client(b).state.take_touch_events(&sb);
    assert_eq!(
        touch,
        [
            TouchEvent::Down {
                id: 0,
                x: 500.,
                y: 91.
            },
            TouchEvent::Motion {
                id: 0,
                x: 520.,
                y: 91.
            },
            TouchEvent::Up { id: 0 },
        ]
    );
    assert_eq!(s.f.client(b).state.take_pointer_events(&sb), []);
    assert!(pointer_events(&mut s).is_empty());
    assert!(s.f.niri().touch_pointer.is_none());
}

#[test]
fn claimed_sequence_is_not_a_click() {
    let mut s = set_up();
    down(&mut s.f, 10, 0, 400., 300.);
    // Two more fingers: a compositor gesture claims the sequence.
    down(&mut s.f, 18, 1, 500., 300.);
    down(&mut s.f, 26, 2, 600., 300.);
    assert!(s.f.niri().touch_tracker.claimed);
    assert!(s.f.niri().touch_pointer.is_none());
    for n in 0..3 {
        up(&mut s.f, 40, n);
    }
    s.f.niri_state().touch_gesture_grace_expired();
    let events = pointer_events(&mut s);
    // Pressed, then the pointer left while the button was held: no release on the surface,
    // so the press never became a click.
    assert_eq!(buttons(&events), [true], "{events:?}");
    assert_eq!(events.last(), Some(&PointerEvent::Leave), "{events:?}");
    assert!(!s.f.niri().seat.get_pointer().unwrap().is_grabbed());
}

#[test]
fn dropout_does_not_release_the_button() {
    let mut s = set_up();
    down(&mut s.f, 10, 0, 400., 300.);
    motion(&mut s.f, 18, 0, 420., 300.);
    // The device loses the finger for 20 ms; it comes back in another slot, further along.
    up(&mut s.f, 25, 0);
    down(&mut s.f, 45, 3, 440., 300.);
    motion(&mut s.f, 53, 3, 450., 300.);
    let events = pointer_events(&mut s);
    assert_eq!(buttons(&events), [true], "{events:?}");
    up(&mut s.f, 60, 3);
    grace_over(&mut s.f);
    let events = pointer_events(&mut s);
    assert_eq!(buttons(&events), [false], "{events:?}");
}

#[test]
fn flicker_of_a_tap_is_one_click() {
    let mut s = set_up();
    down(&mut s.f, 10, 0, 400., 300.);
    up(&mut s.f, 40, 0);
    // The same finger back for a moment.
    down(&mut s.f, 53, 0, 401., 300.);
    up(&mut s.f, 80, 0);
    grace_over(&mut s.f);
    let events = pointer_events(&mut s);
    assert_eq!(buttons(&events), [true, false], "{events:?}");
}

#[test]
fn edge_swipe_sends_nothing_edge_tap_clicks() {
    let mut s = set_up();
    // From the very left edge inward: the edge-swipe daemon's.
    down(&mut s.f, 10, 0, 2., 300.);
    for i in 1..=10u32 {
        motion(
            &mut s.f,
            10 + 8 * u64::from(i),
            0,
            2. + 20. * f64::from(i),
            300.,
        );
    }
    up(&mut s.f, 100, 0);
    grace_over(&mut s.f);
    assert!(buttons(&pointer_events(&mut s)).is_empty());

    // A tap at the edge clicks when the finger lifts.
    down(&mut s.f, 500, 0, 3., 300.);
    up(&mut s.f, 540, 0);
    let events = pointer_events(&mut s);
    assert_eq!(buttons(&events), [true, false], "{events:?}");
    grace_over(&mut s.f);
}

#[test]
fn grace_timer_releases_through_event_loop() {
    let mut s = set_up();
    down(&mut s.f, 10, 0, 400., 300.);
    motion(&mut s.f, 18, 0, 430., 300.);
    up(&mut s.f, 26, 0);
    std::thread::sleep(Duration::from_millis(200));
    s.f.state.server.dispatch();
    assert!(s.f.niri().touch_pointer.is_none());
    let events = pointer_events(&mut s);
    assert_eq!(buttons(&events), [true, false], "{events:?}");
}

#[test]
fn replayed_one_finger_drag_is_one_press_and_release() {
    // The recorded 1-finger drag (12 moments with no finger down for 7–13 ms), moved 200 px
    // away from the left edge, over the touch-less surface.
    let mut s = set_up();
    let frames = crate::tests::ashd_touch_replay::load_frames(39.5, 43., (200., 0.));
    let mut prev: Option<(u32, Point<f64, Logical>)> = None;
    for frame in &frames {
        let t = (frame.t * 1000.) as u64;
        let now = frame.contacts.first().map(|c| (c.0, c.2));
        match (prev, now) {
            (None, Some((n, p))) => down(&mut s.f, t, n, p.x, p.y),
            (Some((n, _)), None) => up(&mut s.f, t, n),
            (Some((a, _)), Some((b, p))) if a != b => {
                up(&mut s.f, t, a);
                down(&mut s.f, t, b, p.x, p.y);
            }
            (Some((_, a)), Some((n, b))) if a != b => motion(&mut s.f, t, n, b.x, b.y),
            _ => (),
        }
        prev = now;
    }
    grace_over(&mut s.f);
    let events = pointer_events(&mut s);
    assert_eq!(buttons(&events), [true, false]);
    let motions = events
        .iter()
        .filter(|e| matches!(e, PointerEvent::Motion { .. }))
        .count();
    assert!(motions > 100, "{motions}");
}
