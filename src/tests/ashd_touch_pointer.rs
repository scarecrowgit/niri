//! ashd: pointer emulation for touches on clients without `wl_touch`
//! (`src/input/touch_pointer.rs`).

use std::time::Duration;

use client::{ClientId, PointerEvent, TouchEvent};
use niri_config::Config;
use smithay::backend::input::{InputEvent, InputTime, KeyState, Keycode, TouchSlot};
use smithay::reexports::wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;
use smithay::reexports::wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::Anchor;
use smithay::utils::{Logical, Point};
use wayland_client::protocol::wl_surface::WlSurface;

use super::*;
use crate::input::touch_overview_grab::TouchOverviewGrab;
use crate::tests::client::LayerConfigureProps;
use crate::tests::test_input_backend::{TestInputBackend, TestKeyboardKeyEvent, TestTouchEvent};
use crate::window::mapped::MappedId;

const BTN_LEFT: u32 = 0x110;
const OUTPUT: (u16, u16) = (1920, 1109);

/// A touch-less client with a top-layer surface over the top 700 px (like the shell's bar /
/// overview), and a client with `wl_touch` with a top-layer surface over the bottom 300 px.
struct Setup {
    f: Fixture,
    touchless: (ClientId, WlSurface),
    touchy: (ClientId, WlSurface),
}

fn layer(f: &mut Fixture, id: ClientId, kind: Layer, anchor: Anchor, height: u32) -> WlSurface {
    let layer = f.client(id).create_layer(None, kind, "");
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

    let sa = layer(&mut f, a, Layer::Top, Anchor::Top, 700);
    let sb = layer(&mut f, b, Layer::Top, Anchor::Bottom, 300);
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

// ---------------------------------------------------------------------------------------------
// In the overview.
// ---------------------------------------------------------------------------------------------

/// The open overview with two windows of a client with `wl_touch` side by side, the second one
/// active, and over it a surface of a touch-less client that covers the whole output but takes
/// input only in `region`, like the shell's search field. By default that is a small rectangle
/// in the middle of the first (not active) window.
struct Overview {
    s: Setup,
    region: (i32, i32, i32, i32),
    /// On the surface, with the first window under it.
    on_surface: (f64, f64),
    /// On the first window, left and right of the region.
    left: (f64, f64),
    right: (f64, f64),
    windows: [MappedId; 2],
}

fn set_up_overview(kind: Layer) -> Overview {
    set_up_overview_with(kind, "", None)
}

fn set_up_overview_with(
    kind: Layer,
    config: &str,
    region: Option<(i32, i32, i32, i32)>,
) -> Overview {
    let config = Config::parse_mem(&format!("animations {{ off; }}\n{config}")).unwrap();
    let mut f = Fixture::with_config(config);
    f.add_output(1, OUTPUT);
    let a = f.add_client();
    let b = f.add_client();
    f.client(b).state.bind_touch = true;
    f.niri().seat.add_touch();
    f.double_roundtrip(a);
    f.double_roundtrip(b);

    let windows = [(); 2].map(|()| {
        let window = f.client(b).create_window();
        let surface = window.surface.clone();
        window.commit();
        f.roundtrip(b);
        let window = f.client(b).window(&surface);
        window.attach_new_buffer();
        window.set_size(800, 600);
        window.ack_last_and_commit();
        f.double_roundtrip(b);
        surface
    });
    let mut ids: Vec<_> = f.niri().layout.windows().map(|(_, m)| m.id()).collect();
    ids.sort_by_key(|id| id.get());
    let ids: [MappedId; 2] = ids.try_into().unwrap();
    f.niri().layout.open_overview();
    f.niri_complete_animations();
    assert_eq!(f.niri().layout.focus().unwrap().id(), ids[1]);

    // Where the overview shows the first window.
    let points: Vec<_> = (0..OUTPUT.0 / 10)
        .flat_map(|x| (0..OUTPUT.1 / 10).map(move |y| (i32::from(x) * 10, i32::from(y) * 10)))
        .filter(|(x, y)| {
            let pos = (f64::from(*x), f64::from(*y)).into();
            let window = f.niri().window_under(pos);
            window.is_some_and(|mapped| mapped.id() == ids[0])
        })
        .collect();
    let (x0, x1) = (
        points.iter().map(|p| p.0).min().unwrap(),
        points.iter().map(|p| p.0).max().unwrap(),
    );
    let (y0, y1) = (
        points.iter().map(|p| p.1).min().unwrap(),
        points.iter().map(|p| p.1).max().unwrap(),
    );
    assert!(x1 - x0 > 200 && y1 - y0 > 100, "{x0}..{x1} {y0}..{y1}");
    let (cx, cy) = ((x0 + x1) / 2, (y0 + y1) / 2);
    let region = region.unwrap_or((cx - 50, cy - 20, 100, 40));

    let sa = layer(&mut f, a, kind, Anchor::Top, u32::from(OUTPUT.1));
    f.client(a).state.set_input_region(&sa, region);
    f.client(a).layer(&sa).commit();
    f.double_roundtrip(a);
    f.client(a).state.take_pointer_events(&sa);

    let mid = f64::from(cy);
    Overview {
        s: Setup {
            f,
            touchless: (a, sa),
            touchy: (b, windows[0].clone()),
        },
        region,
        on_surface: (f64::from(cx), mid),
        left: (f64::from(cx - 80), mid),
        right: (f64::from(cx + 80), mid),
        windows: ids,
    }
}

impl Overview {
    fn is_open(&mut self) -> bool {
        self.s.f.niri().layout.is_overview_open()
    }

    fn active(&mut self) -> MappedId {
        self.s.f.niri().layout.focus().unwrap().id()
    }

    /// The overview is open and the second window active, as at the start; it has no touch.
    #[track_caller]
    fn assert_untouched(&mut self) {
        assert!(self.is_open());
        assert_eq!(self.active(), self.windows[1]);
        assert!(!self.overview_has_touch());
    }

    fn overview_has_touch(&mut self) -> bool {
        let touch = self.s.f.niri().seat.get_touch().unwrap();
        touch
            .with_grab(|_, grab| grab.as_any().is::<TouchOverviewGrab>())
            .unwrap_or(false)
    }
}

fn click_at((x, y): (f64, f64)) -> [PointerEvent; 3] {
    let button = |pressed| PointerEvent::Button {
        button: BTN_LEFT,
        pressed,
    };
    [PointerEvent::Enter { x, y }, button(true), button(false)]
}

#[test]
fn overview_tap_on_the_shell_is_a_click() {
    for kind in [Layer::Overlay, Layer::Top] {
        let mut o = set_up_overview(kind);
        let (x, y) = o.on_surface;
        down(&mut o.s.f, 10, 0, x, y);
        o.assert_untouched();
        up(&mut o.s.f, 60, 0);
        assert_eq!(pointer_events(&mut o.s), click_at((x, y)), "{kind:?}");
        grace_over(&mut o.s.f);
        assert_eq!(pointer_events(&mut o.s), [PointerEvent::Leave], "{kind:?}");
        o.assert_untouched();
        assert!(!o.s.f.niri().pointer_visibility.is_visible());
    }
}

#[test]
fn overview_tap_on_the_shell_while_a_swipe_opens_it_is_a_click() {
    let mut o = set_up_overview(Layer::Overlay);
    o.s.f.niri().layout.close_overview();
    o.s.f.niri_complete_animations();
    let layout = &mut o.s.f.niri().layout;
    layout.overview_gesture_begin();
    layout.overview_gesture_update(150., Duration::from_millis(1));
    let mut monitors = o.s.f.niri().layout.monitors();
    let progress = monitors.next().unwrap().overview_progress_value();
    assert!(progress.is_some_and(|x| 0.4 < x && x < 0.6), "{progress:?}");
    drop(monitors);
    assert!(o.is_open());
    let (x, y) = o.on_surface;
    down(&mut o.s.f, 10, 0, x, y);
    up(&mut o.s.f, 60, 0);
    assert_eq!(pointer_events(&mut o.s), click_at((x, y)));
    o.assert_untouched();
}

#[test]
fn overview_tap_while_typing_is_a_click() {
    // The search field: keys hide the cursor, before the tap and during it.
    let config = "cursor { hide-when-typing; }";
    let mut o = set_up_overview_with(Layer::Overlay, config, None);
    let key = |f: &mut Fixture, t: u64| {
        for state in [KeyState::Pressed, KeyState::Released] {
            send(
                f,
                InputEvent::Keyboard {
                    event: TestKeyboardKeyEvent {
                        time: InputTime::from_micros(t * 1000),
                        code: Keycode::new(30 + 8),
                        state,
                        count: 1,
                    },
                },
            );
        }
    };
    key(&mut o.s.f, 5);
    let (x, y) = o.on_surface;
    down(&mut o.s.f, 10, 0, x, y);
    key(&mut o.s.f, 30);
    let mut events = pointer_events(&mut o.s);
    up(&mut o.s.f, 60, 0);
    events.extend(pointer_events(&mut o.s));
    assert_eq!(events, click_at((x, y)));
    o.assert_untouched();
}

#[test]
fn overview_drag_from_the_shell_stays_with_it() {
    // Over a window and through the hot corner.
    let mut o = set_up_overview(Layer::Overlay);
    let (x, y) = o.on_surface;
    down(&mut o.s.f, 10, 0, x, y);
    let path = [(x + 20., y), o.right, (0., 0.), o.left];
    // Longer than the long press that drags a window.
    for (i, (x, y)) in (1..).zip(path) {
        motion(&mut o.s.f, 10 + 200 * i, 0, x, y);
        o.assert_untouched();
    }
    up(&mut o.s.f, 900, 0);
    let events = pointer_events(&mut o.s);
    let motions: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            PointerEvent::Motion { x, y } => Some((*x, *y)),
            _ => None,
        })
        .collect();
    assert_eq!(motions, path, "{events:?}");
    assert_eq!(buttons(&events), [true], "{events:?}");
    grace_over(&mut o.s.f);
    assert_eq!(buttons(&pointer_events(&mut o.s)), [false]);
    o.assert_untouched();
}

#[test]
fn overview_tap_beside_the_input_region_is_the_overviews() {
    let mut o = set_up_overview(Layer::Overlay);
    let (x, y) = o.left;
    down(&mut o.s.f, 10, 0, x, y);
    assert!(o.overview_has_touch());
    up(&mut o.s.f, 60, 0);
    // The window under the finger, as without the surface.
    assert!(!o.is_open());
    assert_eq!(o.active(), o.windows[0]);
    assert_eq!(pointer_events(&mut o.s), []);
}

#[test]
fn overview_drag_over_the_shell_stays_the_overviews() {
    // A scroll, and a window dragged after a long press.
    for start in [20, 600] {
        let mut o = set_up_overview(Layer::Overlay);
        let (left, right) = (o.left, o.right);
        down(&mut o.s.f, 10, 0, left.0, left.1);
        motion(&mut o.s.f, start, 0, left.0 + 1., left.1);
        for i in 1..=16u32 {
            let x = left.0 + 10. * f64::from(i);
            motion(&mut o.s.f, start + 8 * u64::from(i), 0, x, left.1);
            assert!(o.overview_has_touch(), "{start} {i}");
            assert!(o.s.f.niri().touch_pointer.is_none());
        }
        // Back, to lift over the surface.
        motion(&mut o.s.f, start + 140, 0, (left.0 + right.0) / 2., left.1);
        up(&mut o.s.f, start + 150, 0);
        assert!(o.is_open(), "{start}");
        assert_eq!(pointer_events(&mut o.s), [], "{start}");
    }
}

#[test]
fn overview_second_finger_beside_the_shell_is_the_overviews() {
    let mut o = set_up_overview(Layer::Overlay);
    let (x, y) = o.on_surface;
    down(&mut o.s.f, 10, 0, x, y);
    let (x, y) = o.left;
    down(&mut o.s.f, 300, 1, x, y);
    assert!(o.overview_has_touch());
    up(&mut o.s.f, 340, 1);
    assert!(!o.is_open());
    assert_eq!(o.active(), o.windows[0]);
    // The first finger still holds the button.
    assert_eq!(buttons(&pointer_events(&mut o.s)), [true]);
    up(&mut o.s.f, 400, 0);
    grace_over(&mut o.s.f);
    assert_eq!(buttons(&pointer_events(&mut o.s)), [false]);
}

/// Four fingers land 4 ms apart, the first one at `first`, go down 200 px and lift.
fn four_finger_swipe_down(f: &mut Fixture, first: (f64, f64)) {
    let x = |n: u32| first.0 + 90. * f64::from(n);
    for n in 0..4 {
        down(f, 10 + 4 * u64::from(n), n, x(n), first.1);
    }
    for i in 1..=20u32 {
        let t = 22 + 8 * u64::from(i);
        let y = first.1 + 10. * f64::from(i);
        for n in 0..4 {
            let event = ev(t, n, x(n), y);
            send(f, InputEvent::TouchMotion { event });
        }
        let event = ev(t, 0, 0., 0.);
        send(f, InputEvent::TouchFrame { event });
    }
    for n in 0..4 {
        up(f, 190, n);
    }
    f.niri_state().touch_gesture_grace_expired();
    f.niri_complete_animations();
}

#[test]
fn overview_four_fingers_from_the_shell_close_it() {
    // The first finger on the search field and the others beside it, all of them on a bar, and
    // on a bar at the very edge, where nothing is pressed before the finger lifts.
    let bar = Some((0, 0, i32::from(OUTPUT.0), 60));
    for (region, y, pressed) in [
        (None, None, &[true][..]),
        (bar, Some(40.), &[true]),
        (bar, Some(5.), &[]),
    ] {
        let mut o = set_up_overview_with(Layer::Overlay, "", region);
        let first = y.map_or(o.on_surface, |y| (600., y));
        four_finger_swipe_down(&mut o.s.f, first);
        assert!(!o.is_open(), "{:?}", o.region);
        assert_eq!(o.active(), o.windows[1]);
        assert!(!o.s.f.niri().seat.get_touch().unwrap().is_grabbed());
        assert!(!o.s.f.niri().seat.get_pointer().unwrap().is_grabbed());
        assert!(o.s.f.niri().touch_pointer.is_none());
        // Never a release: no click.
        let events = pointer_events(&mut o.s);
        assert_eq!(buttons(&events), pressed, "{events:?}");
        if !pressed.is_empty() {
            assert_eq!(events.last(), Some(&PointerEvent::Leave), "{events:?}");
        }
    }
}

#[test]
fn overview_touch_on_bottom_and_background_is_the_overviews() {
    for kind in [Layer::Bottom, Layer::Background] {
        let everywhere = (0, 0, i32::from(OUTPUT.0), i32::from(OUTPUT.1));
        let mut o = set_up_overview_with(kind, "", Some(everywhere));
        let (x, y) = o.on_surface;
        down(&mut o.s.f, 10, 0, x, y);
        assert!(o.overview_has_touch(), "{kind:?}");
        up(&mut o.s.f, 60, 0);
        assert!(!o.is_open(), "{kind:?}");
        assert_eq!(o.active(), o.windows[0], "{kind:?}");
        assert_eq!(pointer_events(&mut o.s), [], "{kind:?}");
    }
}

#[test]
fn overview_tap_at_the_edge_picks_no_window_once_the_surface_is_gone() {
    for stays in [true, false] {
        let everywhere = (0, 0, i32::from(OUTPUT.0), i32::from(OUTPUT.1));
        let mut o = set_up_overview_with(Layer::Overlay, "", Some(everywhere));
        // A strip that is longer than the screen.
        let (b, _) = o.s.touchy.clone();
        for _ in 0..6 {
            let window = o.s.f.client(b).create_window();
            let surface = window.surface.clone();
            window.commit();
            o.s.f.roundtrip(b);
            let window = o.s.f.client(b).window(&surface);
            window.attach_new_buffer();
            window.set_size(1800, 900);
            window.ack_last_and_commit();
            o.s.f.double_roundtrip(b);
        }
        o.s.f.niri_complete_animations();
        let active = o.active();
        let on_window = |f: &mut Fixture, y: &f64| {
            let output = f.niri_output(1);
            let layout = &f.niri().layout;
            layout.window_under(&output, (3., *y).into()).is_some()
        };
        let y = (0..100).map(|y| f64::from(y) * 10. + 20.);
        let y = y.into_iter().find(|y| on_window(&mut o.s.f, y)).unwrap();

        // Nothing is pressed at the edge before the finger lifts.
        down(&mut o.s.f, 10, 0, 3., y);
        assert_eq!(pointer_events(&mut o.s), []);
        let (id, surface) = o.s.touchless.clone();
        if !stays {
            let layer = o.s.f.client(id).layer(&surface);
            layer.attach_null();
            layer.commit();
            o.s.f.double_roundtrip(id);
        }
        up(&mut o.s.f, 60, 0);
        if stays {
            assert_eq!(pointer_events(&mut o.s), click_at((3., y)));
        }
        grace_over(&mut o.s.f);
        assert!(o.is_open(), "{stays}");
        assert_eq!(o.active(), active, "{stays}");
    }
}

#[test]
fn touch_on_a_bottom_surface_while_the_overview_closes_is_no_click() {
    let everywhere = (0, 0, i32::from(OUTPUT.0), i32::from(OUTPUT.1));
    let mut o = set_up_overview_with(Layer::Bottom, "", Some(everywhere));
    let config = "animations { overview-open-close { duration-ms 1000; curve \"linear\"; }; }";
    let config = Config::parse_mem(config).unwrap();
    o.s.f.niri_state().reload_config(Ok(config));
    o.s.f.niri().layout.close_overview();
    // It is drawn smaller, with the workspaces.
    let (_, y) = o.on_surface;
    down(&mut o.s.f, 10, 0, 1900., y);
    up(&mut o.s.f, 60, 0);
    grace_over(&mut o.s.f);
    assert_eq!(pointer_events(&mut o.s), []);
    o.s.f.niri_complete_animations();
    down(&mut o.s.f, 1000, 0, 1900., y);
    up(&mut o.s.f, 1060, 0);
    assert_eq!(pointer_events(&mut o.s), click_at((1900., y)));
}

#[test]
fn overview_closing_under_the_finger_ends_the_press_on_the_shell() {
    // The surface stays (a bar), or goes away with the overview (the search field).
    for stays in [true, false] {
        let mut o = set_up_overview(Layer::Overlay);
        let (x, y) = o.on_surface;
        down(&mut o.s.f, 10, 0, x, y);
        assert_eq!(buttons(&pointer_events(&mut o.s)), [true]);
        o.s.f.niri().layout.close_overview();
        o.s.f.niri_complete_animations();
        if !stays {
            let (id, surface) = o.s.touchless.clone();
            let layer = o.s.f.client(id).layer(&surface);
            layer.attach_null();
            layer.commit();
            o.s.f.double_roundtrip(id);
        }
        motion(&mut o.s.f, 300, 0, x + 5., y);
        up(&mut o.s.f, 310, 0);
        grace_over(&mut o.s.f);
        let events = pointer_events(&mut o.s);
        if stays {
            assert_eq!(buttons(&events), [false], "{events:?}");
        }
        assert!(!o.s.f.niri().seat.get_pointer().unwrap().is_grabbed());
        // Nothing for the window that is there now.
        assert_eq!(o.active(), o.windows[1], "{stays}");
        let (id, window) = o.s.touchy.clone();
        o.s.f.double_roundtrip(id);
        let events = o.s.f.client(id).state.take_pointer_events(&window);
        assert!(buttons(&events).is_empty(), "{events:?}");
    }
}
