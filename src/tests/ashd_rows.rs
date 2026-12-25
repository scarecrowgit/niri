//! ashd: the overview in rows together with the rest of niri: input, IPC actions, drawing.

use std::time::Duration;

use niri_config::{Action, Config};
use niri_ipc::OverviewDirection;
use smithay::backend::allocator::Fourcc;
use smithay::backend::input::{InputEvent, InputTime, KeyState, Keycode, TouchSlot};
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::reexports::wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;
use smithay::reexports::wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::{
    Anchor, KeyboardInteractivity,
};
use smithay::utils::{Logical, Point, Rectangle, Scale, Size, Transform};
use wayland_client::protocol::wl_pointer::{self, ButtonState};
use wayland_client::protocol::wl_surface::WlSurface;

use super::client::{ClientId, LayerConfigureProps};
use super::*;
use crate::niri::{KeyboardFocus, State};
use crate::render_helpers::{render_to_vec, RenderCtx, RenderTarget};
use crate::tests::test_input_backend::{
    TestGestureEvent, TestInputBackend, TestKeyboardKeyEvent, TestTouchEvent,
};

const SIZE: (u16, u16) = (1920, 1080);

const ROWS: &str = r##"
    hotkey-overlay { skip-at-startup; }
    animations { off; }
    prefer-no-csd
    layout {
        gaps 12
        background-color "#204060"
        focus-ring { off; }
        focus-frame { stop "#ff0000"; }
        focus-beam;
    }
    overview {
        backdrop-color "#101010"
        rows { outline-color "#00ff00"; }
    }
"##;

/// Opens a window of this size. Returns its id.
fn map_window(f: &mut Fixture, id: ClientId, (width, height): (u16, u16)) -> u64 {
    let window = f.client(id).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(id);

    let window = f.client(id).window(&surface);
    window.attach_new_buffer();
    window.set_size(width, height);
    window.ack_last_and_commit();
    f.double_roundtrip(id);
    focus(f).unwrap()
}

/// Two workspaces: with windows 0 and 1, and with window 2. The focus is on 0.
fn set_up(config: &str) -> (Fixture, ClientId, [u64; 3]) {
    let mut f = Fixture::with_config(Config::parse_mem(config).unwrap());
    f.add_output(1, SIZE);
    let id = f.add_client();
    let first = map_window(&mut f, id, (800, 1056));
    let second = map_window(&mut f, id, (800, 1056));
    f.niri().layout.switch_workspace_down();
    let third = map_window(&mut f, id, (1000, 1056));
    f.niri().layout.switch_workspace(0);
    f.niri().layout.focus_column_first();
    f.niri().layout.open_overview();
    settle(&mut f, id);
    (f, id, [first, second, third])
}

fn settle(f: &mut Fixture, id: ClientId) {
    f.niri_complete_animations();
    f.double_roundtrip(id);
    f.niri_complete_animations();
    f.niri().update_render_elements(None);
}

fn focus(f: &mut Fixture) -> Option<u64> {
    f.niri().layout.focus().map(|mapped| mapped.id().get())
}

fn aim(f: &mut Fixture) -> Option<u64> {
    let aim = f.niri().layout.overview_aim();
    aim.map(|mapped| mapped.id().get())
}

fn is_open(f: &mut Fixture) -> bool {
    f.niri().layout.is_overview_open()
}

/// Where a window is on the screen.
fn rect(f: &mut Fixture, id: u64) -> Rectangle<f64, Logical> {
    let output = f.niri_output(1);
    let layout = &f.niri().layout;
    let mon = layout.monitor_for_output(&output).unwrap();
    let windows = layout.windows().map(|(_, mapped)| mapped);
    let window = windows.into_iter().find(|m| m.id().get() == id).unwrap();
    let mut rows = mon.rows_windows().into_iter();
    rows.find(|row| row.id == window.window).unwrap().rect
}

fn center(f: &mut Fixture, id: u64) -> Point<f64, Logical> {
    let rect = rect(f, id);
    rect.loc + rect.size.downscale(2.).to_point()
}

/// The middle of the box of the empty workspace at the end.
fn empty_box(f: &mut Fixture) -> Point<f64, Logical> {
    let output = f.niri_output(1);
    let mon = f.niri().layout.monitor_for_output(&output).unwrap();
    let cells = mon.rows_cells();
    let cell = cells.iter().max_by_key(|cell| cell.ws_idx).unwrap();
    cell.rect.loc + cell.rect.size.downscale(2.).to_point()
}

fn action(f: &mut Fixture, action: niri_ipc::Action) {
    let time = InputTime::now();
    f.niri_state().do_action(Action::from(action), false, time);
}

fn move_pointer(f: &mut Fixture, id: ClientId, pos: Point<f64, Logical>) {
    let (width, height) = (u32::from(SIZE.0), u32::from(SIZE.1));
    let pointer = f.client(id).state.virtual_pointer();
    pointer.motion_absolute(0, pos.x as u32, pos.y as u32, width, height);
    pointer.frame();
    f.double_roundtrip(id);
}

const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;

fn button(f: &mut Fixture, id: ClientId, button: u32, state: ButtonState) {
    let pointer = f.client(id).state.virtual_pointer();
    pointer.button(0, button, state);
    pointer.frame();
    f.double_roundtrip(id);
}

fn click(f: &mut Fixture, id: ClientId, which: u32) {
    button(f, id, which, ButtonState::Pressed);
    button(f, id, which, ButtonState::Released);
}

/// Presses and releases a key by its evdev code.
fn key(f: &mut Fixture, code: u32) {
    for state in [KeyState::Pressed, KeyState::Released] {
        let event = TestKeyboardKeyEvent {
            time: InputTime::from_micros(0),
            code: Keycode::new(code + 8),
            state,
            count: 1,
        };
        f.niri_state()
            .process_input_event(InputEvent::<TestInputBackend>::Keyboard { event });
    }
}

const KEY_ESC: u32 = 1;
const KEY_ENTER: u32 = 28;
const KEY_UP: u32 = 103;
const KEY_LEFT: u32 = 105;
const KEY_RIGHT: u32 = 106;
const KEY_DOWN: u32 = 108;

#[test]
fn keys_choose_a_window() {
    let (mut f, id, [first, second, third]) = set_up(ROWS);
    assert_eq!(aim(&mut f), Some(first));
    key(&mut f, KEY_RIGHT);
    assert_eq!(aim(&mut f), Some(second));
    key(&mut f, KEY_RIGHT);
    assert_eq!(aim(&mut f), Some(third));
    key(&mut f, KEY_RIGHT);
    assert_eq!(aim(&mut f), Some(first));
    key(&mut f, KEY_LEFT);
    assert_eq!(aim(&mut f), Some(third));
    // There is one row.
    key(&mut f, KEY_UP);
    key(&mut f, KEY_DOWN);
    assert_eq!((aim(&mut f), focus(&mut f)), (Some(third), Some(first)));

    key(&mut f, KEY_ESC);
    assert!(!is_open(&mut f));
    settle(&mut f, id);
    assert_eq!((aim(&mut f), focus(&mut f)), (None, Some(first)));

    f.niri().layout.open_overview();
    settle(&mut f, id);
    key(&mut f, KEY_LEFT);
    key(&mut f, KEY_ENTER);
    assert!(!is_open(&mut f));
    assert_eq!(focus(&mut f), Some(third));
}

#[test]
fn keys_are_as_before_without_rows() {
    let config = ROWS.replace("rows {", "rows { off;");
    let (mut f, id, [first, second, _]) = set_up(&config);
    assert_eq!(aim(&mut f), None);
    key(&mut f, KEY_RIGHT);
    assert_eq!((aim(&mut f), focus(&mut f)), (None, Some(second)));
    key(&mut f, KEY_LEFT);
    assert_eq!(focus(&mut f), Some(first));
    // The new actions change nothing, except that one closes the overview.
    let direction = OverviewDirection::Right;
    action(&mut f, niri_ipc::Action::MoveOverviewAim { direction });
    action(
        &mut f,
        niri_ipc::Action::SetOverviewAim { id: Some(second) },
    );
    assert_eq!((aim(&mut f), focus(&mut f)), (None, Some(first)));
    action(&mut f, niri_ipc::Action::ConfirmOverview {});
    settle(&mut f, id);
    assert_eq!((is_open(&mut f), focus(&mut f)), (false, Some(first)));
}

#[test]
fn actions_of_the_shell() {
    let (mut f, id, [first, second, third]) = set_up(ROWS);
    // As the shell does it while the user searches.
    let search = |f: &mut Fixture, ids: Option<Vec<u64>>, query: Option<&str>| {
        let query = query.map(String::from);
        action(f, niri_ipc::Action::SetOverviewHighlight { ids, query });
        f.double_roundtrip(id);
    };
    search(&mut f, Some(vec![third, second]), Some("w"));
    assert_eq!(aim(&mut f), Some(second));
    let direction = OverviewDirection::Down;
    action(&mut f, niri_ipc::Action::MoveOverviewAim { direction });
    let direction = OverviewDirection::Right;
    action(&mut f, niri_ipc::Action::MoveOverviewAim { direction });
    assert_eq!(aim(&mut f), Some(third));
    search(&mut f, Some(vec![]), Some("www"));
    assert_eq!(aim(&mut f), None);
    search(&mut f, None, None);
    assert_eq!(aim(&mut f), Some(first));

    // An id without a window changes nothing.
    action(&mut f, niri_ipc::Action::SetOverviewAim { id: Some(third) });
    action(&mut f, niri_ipc::Action::SetOverviewAim { id: Some(9999) });
    assert_eq!(aim(&mut f), Some(third));

    // What works on the focused window works on the aimed one, which stays aimed.
    action(
        &mut f,
        niri_ipc::Action::MoveWindowToWorkspaceUp { focus: true },
    );
    settle(&mut f, id);
    assert_eq!((aim(&mut f), focus(&mut f)), (Some(third), Some(third)));
    let mon_windows = |f: &mut Fixture| {
        let output = f.niri_output(1);
        let mon = f.niri().layout.monitor_for_output(&output).unwrap();
        mon.active_workspace_ref().windows().count()
    };
    assert_eq!(mon_windows(&mut f), 3);
    assert!(is_open(&mut f));

    action(
        &mut f,
        niri_ipc::Action::SetOverviewAim { id: Some(second) },
    );
    action(&mut f, niri_ipc::Action::ConfirmOverview {});
    assert_eq!((is_open(&mut f), focus(&mut f)), (false, Some(second)));
}

#[test]
fn the_shell_as_it_is_now_keeps_working() {
    // It knows nothing of the aim: arrows are the actions for the focus, and Enter focuses the
    // window that it has chosen and closes the overview.
    let (mut f, id, [first, second, third]) = set_up(ROWS);
    action(&mut f, niri_ipc::Action::FocusColumnRight {});
    assert_eq!((aim(&mut f), focus(&mut f)), (Some(second), Some(second)));
    action(&mut f, niri_ipc::Action::FocusWindowOrWorkspaceDown {});
    f.double_roundtrip(id);
    assert_eq!((aim(&mut f), focus(&mut f)), (Some(third), Some(third)));
    action(&mut f, niri_ipc::Action::FocusWindow { id: first });
    action(&mut f, niri_ipc::Action::CloseOverview {});
    settle(&mut f, id);
    assert_eq!((is_open(&mut f), focus(&mut f)), (false, Some(first)));
}

#[test]
fn the_pointer_aims_and_clicks() {
    let (mut f, id, [first, second, third]) = set_up(ROWS);
    let on = center(&mut f, third);
    move_pointer(&mut f, id, on);
    assert_eq!((aim(&mut f), focus(&mut f)), (Some(third), Some(first)));

    // Nothing to scroll with the right button.
    click(&mut f, id, RIGHT);
    assert!(is_open(&mut f));
    let pointer = f.niri().seat.get_pointer().unwrap();
    assert!(!pointer.is_grabbed());

    click(&mut f, id, LEFT);
    assert!(!is_open(&mut f));
    assert_eq!(focus(&mut f), Some(third));

    // On the box of the empty workspace.
    f.niri().layout.open_overview();
    settle(&mut f, id);
    let on = empty_box(&mut f);
    move_pointer(&mut f, id, on);
    click(&mut f, id, LEFT);
    assert!(!is_open(&mut f));
    assert_eq!(focus(&mut f), None);

    // On the backdrop.
    f.niri().layout.switch_workspace(0);
    f.niri().layout.open_overview();
    settle(&mut f, id);
    let before = focus(&mut f);
    assert!(before == Some(first) || before == Some(second));
    move_pointer(&mut f, id, Point::from((10., 1000.)));
    click(&mut f, id, LEFT);
    assert_eq!((is_open(&mut f), focus(&mut f)), (false, before));
}

#[test]
fn a_click_in_a_hot_corner_is_not_one_on_the_backdrop() {
    let corner = Point::from((0., 0.));
    let away = Point::from((10., 1000.));

    // The top left one is on by default. It opens the overview, and the click changes nothing.
    let (mut f, id, _) = set_up(ROWS);
    f.niri().layout.close_overview();
    settle(&mut f, id);
    move_pointer(&mut f, id, away);
    move_pointer(&mut f, id, corner);
    assert!(is_open(&mut f));
    settle(&mut f, id);
    click(&mut f, id, LEFT);
    assert!(is_open(&mut f));
    // One pixel beside it is the backdrop.
    move_pointer(&mut f, id, Point::from((2., 0.)));
    click(&mut f, id, LEFT);
    assert!(!is_open(&mut f));

    // A corner that is off is the backdrop too.
    for corners in ["off", "top-right"] {
        let config = format!("{ROWS}\ngestures {{ hot-corners {{ {corners}; }}; }}");
        let (mut f, id, _) = set_up(&config);
        move_pointer(&mut f, id, corner);
        assert!(is_open(&mut f));
        click(&mut f, id, LEFT);
        assert!(!is_open(&mut f), "{corners}");
    }
}

#[test]
fn a_drag_moves_a_window_in_any_direction() {
    // To the side it would scroll the strip if there was anything to scroll.
    let (mut f, id, [first, _, third]) = set_up(ROWS);
    let (from, to) = (center(&mut f, first), center(&mut f, third));
    move_pointer(&mut f, id, from);
    button(&mut f, id, LEFT, ButtonState::Pressed);
    move_pointer(&mut f, id, from + Point::from((40., 0.)));
    let output = f.niri_output(1);
    let to_end = rect(&mut f, third).size.w / 2. - 3.;
    move_pointer(&mut f, id, to + Point::from((to_end, 0.)));
    let layout = &f.niri().layout;
    assert!(layout.interactive_move_is_moving_above_output(&output));
    button(&mut f, id, LEFT, ButtonState::Released);
    settle(&mut f, id);
    assert!(is_open(&mut f));
    let mon = f.niri().layout.monitor_for_output(&output).unwrap();
    let windows = mon.rows_windows();
    let of_second: Vec<_> = windows.iter().filter(|w| w.ws_idx == 1).collect();
    assert_eq!(of_second.len(), 2);
    assert_eq!(of_second[1].column, 1);
    let ws = &mon
        .windows()
        .map(|m| (m.id().get(), m.window.clone()))
        .collect::<Vec<_>>();
    let moved = ws.iter().find(|(id, _)| *id == first).unwrap();
    assert_eq!(of_second[1].id, moved.1);
}

fn axis(f: &mut Fixture, id: ClientId, source: wl_pointer::AxisSource, dy: f64, v120: i32) {
    let pointer = f.client(id).state.virtual_pointer();
    pointer.axis_source(source);
    let axis = wl_pointer::Axis::VerticalScroll;
    if v120 != 0 {
        pointer.axis_discrete(0, axis, dy, v120 / 120);
    } else if dy != 0. {
        pointer.axis(0, axis, dy);
    } else {
        pointer.axis_stop(0, axis);
    }
    pointer.frame();
    f.double_roundtrip(id);
}

#[test]
fn wheel_and_touchpad_move_the_aim() {
    let (mut f, id, [first, second, third]) = set_up(ROWS);
    move_pointer(&mut f, id, Point::from((10., 1000.)));
    axis(&mut f, id, wl_pointer::AxisSource::Wheel, 15., 120);
    assert_eq!(aim(&mut f), Some(second));
    axis(&mut f, id, wl_pointer::AxisSource::Wheel, 15., 120);
    assert_eq!(aim(&mut f), Some(third));
    axis(&mut f, id, wl_pointer::AxisSource::Wheel, -15., -120);
    assert_eq!(aim(&mut f), Some(second));

    // Two fingers, up and down: there is no other row. What is left of a movement is forgotten
    // when the fingers are lifted.
    axis(&mut f, id, wl_pointer::AxisSource::Finger, 150., 0);
    assert_eq!(aim(&mut f), Some(second));
    assert!(f.niri().overview_aim_swipe.is_some());
    axis(&mut f, id, wl_pointer::AxisSource::Finger, 0., 0);
    assert!(f.niri().overview_aim_swipe.is_none());

    // Three fingers to the side.
    let gesture = |t: u64, dx: f64| TestGestureEvent {
        time: InputTime::from_micros(t * 1000),
        fingers: 3,
        dx,
        dy: 0.,
        scale: 1.,
        cancelled: false,
    };
    let state = f.niri_state();
    state.process_input_event(InputEvent::<TestInputBackend>::GestureSwipeBegin {
        event: gesture(0, 0.),
    });
    for (t, dx) in [(8, 20.), (16, 60.), (24, 60.)] {
        state.process_input_event(InputEvent::<TestInputBackend>::GestureSwipeUpdate {
            event: gesture(t, dx),
        });
    }
    state.process_input_event(InputEvent::<TestInputBackend>::GestureSwipeEnd {
        event: gesture(32, 0.),
    });
    assert_eq!(aim(&mut f), Some(third));
    assert!(f.niri().overview_aim_swipe.is_none());
    assert_eq!(focus(&mut f), Some(first));
    let output = f.niri_output(1);
    let mon = f.niri().layout.monitor_for_output(&output).unwrap();
    assert!(!mon.has_workspace_switch_gesture());
}

fn touch(f: &mut Fixture, t: u64, pos: Option<Point<f64, Logical>>, is_down: bool) {
    let event = |pos: Point<f64, Logical>| TestTouchEvent {
        time: InputTime::from_micros(t * 1000),
        slot: TouchSlot::from(Some(0)),
        x: pos.x,
        y: pos.y,
    };
    let state = f.niri_state();
    state.process_input_event(match pos {
        Some(pos) if is_down => InputEvent::<TestInputBackend>::TouchDown { event: event(pos) },
        Some(pos) => InputEvent::TouchMotion { event: event(pos) },
        None => InputEvent::TouchUp {
            event: event(Point::default()),
        },
    });
    state.process_input_event(InputEvent::<TestInputBackend>::TouchFrame {
        event: event(Point::default()),
    });
}

#[test]
fn a_finger_taps_and_drags() {
    let (mut f, id, [first, _, third]) = set_up(ROWS);
    f.niri().seat.add_touch();

    // A movement does nothing.
    let on = center(&mut f, third);
    touch(&mut f, 0, Some(on), true);
    touch(&mut f, 20, Some(on - Point::from((200., 0.))), false);
    touch(&mut f, 1000, Some(on - Point::from((210., 0.))), false);
    touch(&mut f, 1020, None, false);
    settle(&mut f, id);
    assert!(is_open(&mut f));
    assert_eq!(focus(&mut f), Some(first));
    assert_eq!(center(&mut f, third), on);

    // A long press takes the window along.
    touch(&mut f, 2000, Some(on), true);
    touch(&mut f, 2700, Some(on + Point::from((1., 0.))), false);
    let to = empty_box(&mut f);
    touch(&mut f, 2720, Some(to), false);
    let output = f.niri_output(1);
    let layout = &f.niri().layout;
    assert!(layout.interactive_move_is_moving_above_output(&output));
    touch(&mut f, 2740, None, false);
    settle(&mut f, id);
    assert!(is_open(&mut f));

    // Beside everything, and on a window.
    touch(&mut f, 4000, Some(Point::from((5., 1000.))), true);
    touch(&mut f, 4020, None, false);
    assert!(!is_open(&mut f));
    f.niri().layout.open_overview();
    settle(&mut f, id);
    let on = center(&mut f, first);
    touch(&mut f, 5000, Some(on), true);
    touch(&mut f, 5020, None, false);
    assert!(!is_open(&mut f));
    assert_eq!(focus(&mut f), Some(first));
}

fn map_layer(f: &mut Fixture, id: ClientId, layer: Layer, size: (u16, u16)) -> WlSurface {
    let layer = f.client(id).create_layer(None, layer, "surface");
    let surface = layer.surface.clone();
    layer.set_configure_props(LayerConfigureProps {
        anchor: Some(Anchor::Top),
        size: Some((u32::from(size.0), u32::from(size.1))),
        kb_interactivity: Some(KeyboardInteractivity::None),
        ..Default::default()
    });
    layer.commit();
    f.roundtrip(id);
    let layer = f.client(id).layer(&surface);
    layer.attach_new_buffer();
    layer.set_size(size.0, size.1);
    layer.ack_last_and_commit();
    f.double_roundtrip(id);
    surface
}

#[test]
fn panels_over_the_rows_keep_their_input() {
    let (mut f, id, [first, _, third]) = set_up(ROWS);
    map_layer(&mut f, id, Layer::Top, (1920, 1080));
    let on = center(&mut f, third);
    move_pointer(&mut f, id, on);
    assert_eq!(aim(&mut f), Some(first));
    click(&mut f, id, LEFT);
    click(&mut f, id, RIGHT);
    assert!(is_open(&mut f));
}

/// How the shell's search surface covers the overview: it is as large as the screen, over
/// everything, and has the keyboard.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Search {
    /// It is not there.
    None,
    /// It takes input only where its field is.
    Field,
    /// It takes input everywhere, as before its first frame is complete.
    Everywhere,
}

/// [`set_up`] on an output with this scale, under the search surface.
fn set_up_with_search(config: &str, scale: f64, search: Search) -> (Fixture, ClientId, [u64; 3]) {
    let config = format!("{config}\noutput \"headless-1\" {{ scale {scale}; }}");
    let (mut f, id, windows) = set_up(&config);
    let output = f.niri_output(1);
    assert_eq!(output.current_scale().fractional_scale(), scale);
    let size = screen(&mut f);
    if search != Search::None {
        let layer = f
            .client(id)
            .create_layer(None, Layer::Overlay, "ashd-overlay-modal");
        let surface = layer.surface.clone();
        layer.set_configure_props(LayerConfigureProps {
            anchor: Some(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right),
            size: Some((0, 0)),
            exclusive_zone: Some(-1),
            kb_interactivity: Some(KeyboardInteractivity::Exclusive),
            ..Default::default()
        });
        layer.commit();
        f.roundtrip(id);
        if search == Search::Field {
            let region = (96, 32, size.w as i32 - 128, 52);
            f.client(id).state.set_input_region(&surface, region);
        }
        let layer = f.client(id).layer(&surface);
        layer.attach_new_buffer();
        layer.set_size(size.w as u16, size.h as u16);
        layer.ack_last_and_commit();
        f.double_roundtrip(id);
        assert!(matches!(
            f.niri().keyboard_focus,
            KeyboardFocus::LayerShell { .. }
        ));
    }
    (f, id, windows)
}

fn screen(f: &mut Fixture) -> Size<f64, Logical> {
    crate::utils::output_size(&f.niri_output(1))
}

/// Moves the pointer on an output of any scale.
fn point_at(f: &mut Fixture, id: ClientId, pos: Point<f64, Logical>) {
    let size = screen(f);
    let pointer = f.client(id).state.virtual_pointer();
    pointer.motion_absolute(0, pos.x as u32, pos.y as u32, size.w as u32, size.h as u32);
    pointer.frame();
    f.double_roundtrip(id);
}

/// How far the overview is open.
fn progress(f: &mut Fixture) -> f64 {
    f.niri().layout.advance_animations();
    let output = f.niri_output(1);
    let mon = f.niri().layout.monitor_for_output(&output).unwrap();
    mon.overview_progress_value().unwrap_or(0.)
}

/// Moves so many fingers over the touchpad by `delta` in ten steps. Returns the progress after
/// each.
fn touchpad(f: &mut Fixture, fingers: u32, delta: (f64, f64)) -> Vec<f64> {
    let gesture = |step: u32, (dx, dy): (f64, f64)| TestGestureEvent {
        time: InputTime::from_micros(u64::from(step) * 16_000),
        fingers,
        dx,
        dy,
        scale: 1.,
        cancelled: false,
    };
    type Event = InputEvent<TestInputBackend>;
    let event = gesture(0, (0., 0.));
    f.niri_state()
        .process_input_event(Event::GestureSwipeBegin { event });
    let mut on_the_way = vec![];
    for step in 1..=10 {
        let event = gesture(step, (delta.0 / 10., delta.1 / 10.));
        f.niri_state()
            .process_input_event(Event::GestureSwipeUpdate { event });
        on_the_way.push(progress(f));
    }
    let event = gesture(11, (0., 0.));
    f.niri_state()
        .process_input_event(Event::GestureSwipeEnd { event });
    on_the_way
}

const SEARCHES: [Search; 3] = [Search::None, Search::Field, Search::Everywhere];

/// How many fingers libinput may see of the four of a hand.
const HAND: [u32; 2] = [4, 3];

#[test]
fn a_hand_on_the_touchpad_closes_the_rows() {
    for (scale, search) in [1., 1.5].into_iter().flat_map(|s| SEARCHES.map(|x| (s, x))) {
        let (mut f, id, [first, _, third]) = set_up_with_search(ROWS, scale, search);
        let size = screen(&mut f);
        let places = [
            center(&mut f, third),
            // The backdrop, and the search field.
            Point::from((20., size.h - 10.)),
            Point::from((size.w / 2., 50.)),
        ];
        for (pad, place) in HAND
            .into_iter()
            .flat_map(|pad| places.map(|place| (pad, place)))
        {
            let case = format!("{scale} {search:?} {pad:?} {place:?}");
            point_at(&mut f, id, place);
            assert_eq!(progress(&mut f), 1., "{case}");

            // It follows the fingers, a little to the side too.
            let way = touchpad(&mut f, pad, (20., 200.));
            assert!(way.windows(2).all(|x| x[1] <= x[0]), "{case}: {way:?}");
            assert!(
                (way[9] - (1. - 200. / 300.)).abs() < 1e-6,
                "{case}: {way:?}"
            );
            assert!(!is_open(&mut f), "{case}");
            settle(&mut f, id);
            assert_eq!(progress(&mut f), 0., "{case}");
            assert_eq!(focus(&mut f), Some(first), "{case}");

            f.niri().layout.open_overview();
            settle(&mut f, id);
        }

        // Up there is nothing to do.
        for pad in HAND {
            touchpad(&mut f, pad, (0., -200.));
            settle(&mut f, id);
            assert_eq!((is_open(&mut f), progress(&mut f)), (true, 1.));
        }
    }
}

#[test]
fn a_hand_on_the_touchpad_opens_the_rows() {
    // Over a window, where three fingers are not enough.
    for scale in [1., 1.5] {
        let (mut f, id, _) = set_up_with_search(ROWS, scale, Search::None);
        f.niri().layout.close_overview();
        settle(&mut f, id);
        let size = screen(&mut f);
        point_at(&mut f, id, Point::from((size.w / 2., size.h / 2.)));
        let way = touchpad(&mut f, 4, (-20., -200.));
        assert!((way[9] - 200. / 300.).abs() < 1e-6, "{scale} {way:?}");
        assert!(is_open(&mut f), "{scale}");
        settle(&mut f, id);
        for pad in HAND {
            f.niri().layout.close_overview();
            settle(&mut f, id);
            touchpad(&mut f, pad, (0., -200.));
            assert_eq!(is_open(&mut f), pad == 4, "{scale} {pad}");
            settle(&mut f, id);
        }
    }
}

#[test]
fn fingers_choose_a_window_under_the_search_surface() {
    for (scale, search) in [1., 1.5].into_iter().flat_map(|s| SEARCHES.map(|x| (s, x))) {
        let (mut f, id, [first, second, third]) = set_up_with_search(ROWS, scale, search);
        let case = format!("{scale} {search:?}");
        let size = screen(&mut f);
        point_at(&mut f, id, Point::from((20., size.h - 10.)));
        // Three to the side; the first bit of the way decides.
        touchpad(&mut f, 3, (150., 0.));
        assert_eq!(aim(&mut f), Some(second), "{case}");
        touchpad(&mut f, 3, (150., 10.));
        assert_eq!(aim(&mut f), Some(third), "{case}");
        touchpad(&mut f, 3, (-150., 0.));
        assert_eq!(aim(&mut f), Some(second), "{case}");
        // Four to the side do nothing.
        touchpad(&mut f, 4, (150., 0.));
        assert_eq!(aim(&mut f), Some(second), "{case}");
        assert_eq!((is_open(&mut f), progress(&mut f)), (true, 1.), "{case}");

        // Two fingers scroll what is under the pointer: a surface that takes all input gets it.
        let pointer = f.client(id).state.virtual_pointer();
        pointer.axis_source(wl_pointer::AxisSource::Finger);
        pointer.axis(0, wl_pointer::Axis::HorizontalScroll, -120.);
        pointer.frame();
        f.double_roundtrip(id);
        axis(&mut f, id, wl_pointer::AxisSource::Finger, 0., 0);
        let expected = match search {
            Search::Everywhere => second,
            _ => first,
        };
        assert_eq!(aim(&mut f), Some(expected), "{case}");
        assert_eq!(focus(&mut f), Some(first), "{case}");
    }
}

struct Picture(Vec<u8>);

impl Picture {
    fn at(&self, x: f64, y: f64) -> [u8; 3] {
        let idx = (y as usize * usize::from(SIZE.0) + x as usize) * 4;
        [self.0[idx], self.0[idx + 1], self.0[idx + 2]]
    }
}

fn with_elements<T>(
    f: &mut Fixture,
    draw: impl FnOnce(&mut GlesRenderer, &[crate::niri::OutputRenderElements<GlesRenderer>]) -> T,
) -> T {
    f.niri().update_render_elements(None);
    let output = f.niri_output(1);
    let State { backend, niri, .. } = f.niri_state();
    let render = |renderer: &mut GlesRenderer| {
        let ctx = RenderCtx {
            renderer,
            target: RenderTarget::Output,
            xray: None,
        };
        let elements = niri.render_to_vec(ctx, &output, false);
        draw(renderer, &elements)
    };
    backend.headless().with_primary_renderer(render).unwrap()
}

fn draw(f: &mut Fixture) -> Picture {
    let pixels = with_elements(f, |renderer, elements| {
        render_to_vec(
            renderer,
            Size::from((i32::from(SIZE.0), i32::from(SIZE.1))),
            Scale::from(1.),
            Transform::Normal,
            Fourcc::Abgr8888,
            elements.iter().rev(),
        )
    });
    Picture(pixels.unwrap())
}

fn set_up_drawing(config: &str) -> (Fixture, ClientId, [u64; 3]) {
    let mut f = Fixture::with_config(Config::parse_mem(config).unwrap());
    f.niri_state().backend.headless().add_renderer().unwrap();
    f.add_output(1, SIZE);
    let id = f.add_client();
    // A wallpaper.
    map_layer(&mut f, id, Layer::Background, (1920, 1080));
    let first = map_window(&mut f, id, (800, 1056));
    let second = map_window(&mut f, id, (800, 1056));
    f.niri().layout.switch_workspace_down();
    let third = map_window(&mut f, id, (1000, 1056));
    f.niri().layout.switch_workspace(0);
    f.niri().layout.focus_column_first();
    settle(&mut f, id);
    (f, id, [first, second, third])
}

#[test]
fn egl_rows_are_drawn_over_the_plain_backdrop() {
    let (mut f, id, [first, second, third]) = set_up_drawing(ROWS);
    f.niri().layout.open_overview();
    settle(&mut f, id);
    let picture = draw(&mut f);
    let backdrop = [0x10, 0x10, 0x10];

    // Nothing of the workspaces is left between the windows.
    let (left, right) = (rect(&mut f, first), rect(&mut f, second));
    let gap = (left.loc.x + left.size.w + right.loc.x) / 2.;
    // Away from the frame, whose edge may be here.
    let gap = f64::max(gap, right.loc.x - 2.);
    assert_eq!(picture.at(gap, left.loc.y + 200.), backdrop);
    assert_eq!(picture.at(5., 5.), backdrop);
    assert_eq!(picture.at(1900., 1000.), backdrop);

    // The aimed one has the frame, the other ones have the line.
    let line = [0, 0xff, 0];
    for id in [second, third] {
        let rect = rect(&mut f, id);
        let y = rect.loc.y.round();
        assert_eq!(picture.at(rect.loc.x + 50., y), line);
        assert_ne!(picture.at(rect.loc.x + 50., y + 2.), line);
        assert_ne!(picture.at(rect.loc.x + 50., y - 1.), line);
    }
    let above = |picture: &Picture, rect: Rectangle<f64, Logical>| {
        let rows =
            (0..3).map(|dy| picture.at(rect.loc.x + 50., rect.loc.y.round() - 2. + dy as f64));
        rows.map(|[r, g, b]| i32::from(r) - i32::from(g.max(b)))
            .max()
            .unwrap()
    };
    let rects = [first, third].map(|id| rect(&mut f, id));
    assert!(above(&picture, rects[0]) > 100);

    // A title under each window, and a number.
    let has_text = |picture: &Picture, area: Rectangle<f64, Logical>| {
        let mut pixels = (0..area.size.h as usize).flat_map(|y| {
            let xs = 0..area.size.w as usize;
            xs.map(move |x| (area.loc.x + x as f64, area.loc.y + y as f64))
        });
        pixels.any(|(x, y)| picture.at(x, y)[1] > 0x60)
    };
    let below = rects[1].loc + Point::from((0., rects[1].size.h + 10.));
    assert!(has_text(
        &picture,
        Rectangle::new(below, Size::from((100., 20.)))
    ));
    let number = below - Point::from((40., 0.));
    assert!(has_text(
        &picture,
        Rectangle::new(number, Size::from((30., 20.)))
    ));

    // The aim moves the frame.
    action(&mut f, niri_ipc::Action::SetOverviewAim { id: Some(third) });
    settle(&mut f, id);
    let picture = draw(&mut f);
    assert!(above(&picture, rects[1]) > 100 && above(&picture, rects[0]) < 50);

    // On the desktop again it is all as before.
    f.niri().layout.close_overview();
    settle(&mut f, id);
    assert_ne!(draw(&mut f).at(5., 500.), backdrop);
}

#[test]
fn egl_the_backdrop_comes_over_the_background() {
    let config = ROWS.replace(
        "animations { off; }",
        r#"animations { overview-open-close { duration-ms 1000; curve "linear"; }; }"#,
    );
    let (mut f, id, _) = set_up_drawing(&config);
    let desktop = draw(&mut f).at(5., 5.);
    f.niri().layout.open_overview();
    settle(&mut f, id);
    f.niri().layout.close_overview();
    let mut last = 0;
    for step in 0..=10u32 {
        let now = f.niri().clock.now_unadjusted();
        if step > 0 {
            f.niri()
                .clock
                .set_unadjusted(now + Duration::from_millis(100));
        }
        f.niri().advance_animations();
        let [_, _, blue] = draw(&mut f).at(3., 3.);
        assert!(blue >= last, "{blue} after {last}");
        last = blue;
    }
    settle(&mut f, id);
    assert_eq!(draw(&mut f).at(5., 5.), desktop);
}

#[test]
fn egl_rows_at_rest_have_no_damage() {
    let (mut f, id, [_, second, _]) = set_up_drawing(ROWS);
    f.niri().layout.open_overview();
    settle(&mut f, id);
    let size = Size::from((i32::from(SIZE.0), i32::from(SIZE.1)));
    let mut tracker = OutputDamageTracker::new(size, 1., Transform::Normal);
    let mut damage = |f: &mut Fixture| {
        with_elements(f, |_, elements| {
            let (damage, _) = tracker.damage_output(1, elements).unwrap();
            damage.map_or(0, |damage| damage.len())
        })
    };
    damage(&mut f);
    damage(&mut f);
    for _ in 0..3 {
        assert_eq!(damage(&mut f), 0);
        assert!(!f.niri().layout.are_animations_ongoing(None));
    }
    action(
        &mut f,
        niri_ipc::Action::SetOverviewAim { id: Some(second) },
    );
    assert!(damage(&mut f) > 0);
}
