//! ashd: hot corners under an overlay of the shell (`hot-corners-off-under-overlay`).

use niri_config::Config;
use smithay::reexports::wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;
use smithay::reexports::wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::{
    Anchor, KeyboardInteractivity,
};
use wayland_client::protocol::wl_pointer;
use wayland_client::protocol::wl_surface::WlSurface;

use super::*;
use crate::tests::client::{ClientId, LayerConfigureProps};

const ON: &str = "hot-corners-off-under-overlay";
const SCREEN: (u16, u16) = (1920, 1080);

const FULLSCREEN: &str = "hot-corners-over-fullscreen";

fn set_up(option: &str) -> (Fixture, ClientId) {
    set_up_with(option, "")
}

fn set_up_with(option: &str, extra: &str) -> (Fixture, ClientId) {
    let config = format!("animations {{ off; }}\ngestures {{ {option}; }}\n{extra}");
    let mut f = Fixture::with_config(Config::parse_mem(&config).unwrap());
    f.add_output(1, SCREEN);
    let id = f.add_client();
    move_pointer(&mut f, id, 900, 500);
    (f, id)
}

/// A surface from the bottom right corner of the screen on.
fn open_layer(
    f: &mut Fixture,
    id: ClientId,
    layer: Layer,
    keyboard: KeyboardInteractivity,
    (w, h): (u16, u16),
) -> WlSurface {
    let layer = f.client(id).create_layer(None, layer, "ashd-overlay-modal");
    let surface = layer.surface.clone();
    layer.set_configure_props(LayerConfigureProps {
        anchor: Some(Anchor::Bottom | Anchor::Right),
        size: Some((u32::from(w), u32::from(h))),
        exclusive_zone: Some(-1),
        kb_interactivity: Some(keyboard),
        ..Default::default()
    });
    layer.commit();
    f.roundtrip(id);

    let layer = f.client(id).layer(&surface);
    layer.attach_new_buffer();
    layer.set_size(w, h);
    layer.ack_last_and_commit();
    f.double_roundtrip(id);
    surface
}

/// The overlay of a screen capture.
fn open_capture(f: &mut Fixture, id: ClientId) -> WlSurface {
    let keyboard = KeyboardInteractivity::Exclusive;
    open_layer(f, id, Layer::Overlay, keyboard, SCREEN)
}

fn close(f: &mut Fixture, id: ClientId, surface: &WlSurface) {
    let layer = f.client(id).layer(surface);
    layer.attach_null();
    layer.commit();
    f.double_roundtrip(id);
}

fn move_pointer(f: &mut Fixture, id: ClientId, x: u32, y: u32) {
    let pointer = f.client(id).state.virtual_pointer();
    pointer.motion_absolute(0, x, y, u32::from(SCREEN.0), u32::from(SCREEN.1));
    pointer.frame();
    f.double_roundtrip(id);
}

fn button(f: &mut Fixture, id: ClientId, state: wl_pointer::ButtonState) {
    let pointer = f.client(id).state.virtual_pointer();
    pointer.button(0, 0x110, state);
    pointer.frame();
    f.double_roundtrip(id);
}

fn is_open(f: &mut Fixture) -> bool {
    f.niri().layout.is_overview_open()
}

/// Whether the pointer, coming from the middle, toggles the overview in the corner.
fn toggles(f: &mut Fixture, id: ClientId) -> bool {
    move_pointer(f, id, 900, 500);
    let before = is_open(f);
    move_pointer(f, id, 0, 0);
    is_open(f) != before
}

#[test]
fn a_capture_holds_the_hot_corner() {
    let (mut f, id) = set_up(ON);
    let surface = open_capture(&mut f, id);
    assert!(!toggles(&mut f, id));
    // The capture has the pointer there, as everywhere.
    let layer = f.niri().pointer_contents.layer.clone();
    assert!(layer.is_some());

    // The pointer that is still there when it goes does nothing. Coming again is something else.
    close(&mut f, id, &surface);
    move_pointer(&mut f, id, 0, 0);
    assert!(!is_open(&mut f));
    assert!(toggles(&mut f, id));
}

#[test]
fn a_hot_corner_is_back_as_soon_as_the_capture_is_gone() {
    let (mut f, id) = set_up(ON);
    let surface = open_capture(&mut f, id);
    close(&mut f, id, &surface);
    assert!(toggles(&mut f, id));
}

#[test]
fn a_region_dragged_to_the_hot_corner_is_not_lost() {
    // A held button keeps the corner off in any case. The next motion after it does not.
    for (option, opens_after) in [(ON, false), ("hot-corners {}", true)] {
        let (mut f, id) = set_up(option);
        open_capture(&mut f, id);
        button(&mut f, id, wl_pointer::ButtonState::Pressed);
        assert!(!toggles(&mut f, id));
        button(&mut f, id, wl_pointer::ButtonState::Released);
        move_pointer(&mut f, id, 0, 0);
        assert_eq!(is_open(&mut f), opens_after);
    }
}

#[test]
fn without_the_option_the_hot_corner_works_over_a_capture() {
    let (mut f, id) = set_up("hot-corners {}");
    open_capture(&mut f, id);
    assert!(toggles(&mut f, id));
}

#[test]
fn only_an_overlay_with_the_keyboard_for_itself_holds_the_hot_corner() {
    for (layer, keyboard) in [
        (Layer::Overlay, KeyboardInteractivity::None),
        (Layer::Overlay, KeyboardInteractivity::OnDemand),
        (Layer::Top, KeyboardInteractivity::Exclusive),
    ] {
        let (mut f, id) = set_up(ON);
        assert!(toggles(&mut f, id));
        assert!(toggles(&mut f, id));
        open_layer(&mut f, id, layer, keyboard, SCREEN);
        assert!(toggles(&mut f, id), "{layer:?} {keyboard:?}");
    }
}

#[test]
fn a_search_field_over_the_overview_does_not_hold_the_hot_corner() {
    let (mut f, id) = set_up(ON);
    // The corner opens the overview, and the field comes. It goes when the overview closes.
    assert!(toggles(&mut f, id) && is_open(&mut f));
    let keyboard = KeyboardInteractivity::Exclusive;
    let surface = open_layer(&mut f, id, Layer::Overlay, keyboard, (400, 60));
    move_pointer(&mut f, id, 0, 0);
    assert!(is_open(&mut f));
    assert!(toggles(&mut f, id) && !is_open(&mut f));
    // The pointer rests in the corner while the field goes: nothing opens again.
    move_pointer(&mut f, id, 0, 0);
    close(&mut f, id, &surface);
    move_pointer(&mut f, id, 0, 0);
    assert!(!is_open(&mut f));

    // A capture of the open overview keeps it open.
    assert!(toggles(&mut f, id) && is_open(&mut f));
    open_capture(&mut f, id);
    assert!(!toggles(&mut f, id));
}

/// A fullscreen window with the focus, and the pointer over it.
fn open_fullscreen(f: &mut Fixture, id: ClientId) -> WlSurface {
    let window = f.client(id).create_window();
    let surface = window.surface.clone();
    window.set_fullscreen(None);
    window.commit();
    f.roundtrip(id);
    let window = f.client(id).window(&surface);
    window.attach_new_buffer();
    window.set_size(SCREEN.0, SCREEN.1);
    window.ack_last_and_commit();
    f.double_roundtrip(id);
    f.niri_complete_animations();
    f.double_roundtrip(id);

    let output = f.niri_output(1);
    let mon = f.niri().layout.monitor_for_output(&output).unwrap();
    assert!(mon.render_above_top_layer());
    move_pointer(f, id, 900, 500);
    surface
}

#[test]
fn a_hot_corner_works_over_a_fullscreen_window_with_the_option() {
    for (option, works) in [(FULLSCREEN, true), ("hot-corners {}", false), (ON, false)] {
        let (mut f, id) = set_up(option);
        open_fullscreen(&mut f, id);
        assert_eq!(toggles(&mut f, id), works, "{option}");
        if works {
            // Staying there does nothing, coming again closes it, and staying nothing again.
            move_pointer(&mut f, id, 0, 0);
            assert!(is_open(&mut f));
            assert!(toggles(&mut f, id) && !is_open(&mut f));
            f.niri_complete_animations();
            move_pointer(&mut f, id, 0, 0);
            assert!(!is_open(&mut f));
        }
    }
}

#[test]
fn a_hot_corner_leaves_a_constrained_pointer_alone() {
    for lock in [false, true] {
        let (mut f, id) = set_up(FULLSCREEN);
        let surface = open_fullscreen(&mut f, id);
        f.client(id).state.constrain_pointer(&surface, lock);
        f.double_roundtrip(id);
        assert!(f.niri().is_pointer_constrained());
        assert!(!toggles(&mut f, id));

        f.client(id).state.release_pointer();
        f.double_roundtrip(id);
        assert!(!f.niri().is_pointer_constrained());
        // Not from where it is, but the next time.
        move_pointer(&mut f, id, 0, 0);
        assert!(!is_open(&mut f));
        assert!(toggles(&mut f, id));
    }
}

#[test]
fn a_capture_holds_the_hot_corner_over_a_fullscreen_window() {
    // One that covers the screen, and one that has only the keyboard there.
    for size in [SCREEN, (400, 60)] {
        let (mut f, id) = set_up(&format!("{ON}; {FULLSCREEN}"));
        open_fullscreen(&mut f, id);
        let keyboard = KeyboardInteractivity::Exclusive;
        let surface = open_layer(&mut f, id, Layer::Overlay, keyboard, size);
        assert!(!toggles(&mut f, id), "{size:?}");
        close(&mut f, id, &surface);
        move_pointer(&mut f, id, 0, 0);
        assert!(!is_open(&mut f));
        assert!(toggles(&mut f, id));
    }
}

/// The panels at the edges have come out or gone.
fn settle_edges(f: &mut Fixture) {
    let niri = f.niri();
    niri.clock.set_complete_instantly(true);
    niri.update_edge_reveal_placements(None);
    niri.clock.set_complete_instantly(false);
}

#[test]
fn a_hot_corner_and_the_edge_reveal_leave_each_other_alone() {
    let edges = "edge-reveal { on; dwell-ms 0; hide-delay-ms 0; }";
    let (mut f, id) = set_up_with(FULLSCREEN, edges);
    let layer = f.client(id).create_layer(None, Layer::Top, "ashd-rail");
    let rail = layer.surface.clone();
    layer.set_configure_props(LayerConfigureProps {
        anchor: Some(Anchor::Left | Anchor::Top | Anchor::Bottom),
        size: Some((64, 0)),
        exclusive_zone: Some(64),
        ..Default::default()
    });
    layer.commit();
    f.roundtrip(id);
    let layer = f.client(id).layer(&rail);
    layer.attach_new_buffer();
    layer.set_size(64, SCREEN.1);
    layer.ack_last_and_commit();
    f.double_roundtrip(id);
    open_fullscreen(&mut f, id);

    // Along the edge the rail comes out, and has the pointer up to the corner.
    move_pointer(&mut f, id, 0, 500);
    settle_edges(&mut f);
    move_pointer(&mut f, id, 30, 500);
    assert!(f.niri().pointer_contents.layer.is_some());
    move_pointer(&mut f, id, 0, 0);
    assert!(f.niri().pointer_contents.layer.is_some());
    assert!(!is_open(&mut f));

    // Straight to the corner it is the overview.
    move_pointer(&mut f, id, 900, 500);
    settle_edges(&mut f);
    assert!(toggles(&mut f, id) && is_open(&mut f));
}
