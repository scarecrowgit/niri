//! ashd: edge panels revealed over a fullscreen window (`edge-reveal`), client level.

use std::collections::HashMap;

use niri_config::Config;
use niri_ipc::{Edge, Event};
use smithay::desktop::{layer_map_for_output, LayerSurface};
use smithay::reexports::wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;
use smithay::reexports::wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::{
    Anchor, KeyboardInteractivity,
};
use wayland_client::protocol::wl_pointer;
use wayland_client::protocol::wl_surface::WlSurface;

use super::*;
use crate::niri::PointerVisibility;
use crate::tests::client::{ClientId, LayerConfigureProps};

const OUTPUT_SIZE: (u16, u16) = (1920, 1079);

fn set_up(extra: &str) -> (Fixture, ClientId) {
    let config = Config::parse_mem(&format!(
        r#"
        animations {{
            off
        }}
        edge-reveal {{
            on
            dwell-ms 0
            hide-delay-ms 0
            {extra}
        }}
        "#
    ))
    .unwrap();
    let mut f = Fixture::with_config(config);
    f.add_output(1, OUTPUT_SIZE);
    let id = f.add_client();
    (f, id)
}

fn open_window(f: &mut Fixture, id: ClientId) -> WlSurface {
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
    surface
}

/// A rail along the left edge: top layer, exclusive zone 64.
fn open_rail(f: &mut Fixture, id: ClientId, namespace: &str) {
    let layer = f.client(id).create_layer(None, Layer::Top, namespace);
    let surface = layer.surface.clone();
    layer.set_configure_props(LayerConfigureProps {
        anchor: Some(Anchor::Left | Anchor::Top | Anchor::Bottom),
        size: Some((64, 0)),
        exclusive_zone: Some(64),
        ..Default::default()
    });
    layer.commit();
    f.roundtrip(id);

    let layer = f.client(id).layer(&surface);
    layer.attach_new_buffer();
    layer.set_size(64, OUTPUT_SIZE.1);
    layer.ack_last_and_commit();
    f.double_roundtrip(id);
}

fn rail(f: &mut Fixture) -> LayerSurface {
    let output = f.niri_output(1);
    let map = layer_map_for_output(&output);
    let surface = map.layers().next().unwrap().clone();
    surface
}

fn fullscreen_focused(f: &mut Fixture, id: ClientId, surface: &WlSurface) {
    let window = f.niri().layout.focus().unwrap().window.clone();
    f.niri().layout.set_fullscreen(&window, true);
    f.double_roundtrip(id);
    // The client acks the fullscreen configure.
    let window = f.client(id).window(surface);
    window.set_size(OUTPUT_SIZE.0, OUTPUT_SIZE.1);
    window.ack_last_and_commit();
    f.double_roundtrip(id);
    f.niri_complete_animations();
    f.double_roundtrip(id);
}

fn move_pointer(f: &mut Fixture, id: ClientId, x: u32, y: u32) {
    let pointer = f.client(id).state.virtual_pointer();
    pointer.motion_absolute(0, x, y, u32::from(OUTPUT_SIZE.0), u32::from(OUTPUT_SIZE.1));
    pointer.frame();
    f.double_roundtrip(id);
}

fn button(f: &mut Fixture, id: ClientId, pressed: bool) {
    let state = if pressed {
        wl_pointer::ButtonState::Pressed
    } else {
        wl_pointer::ButtonState::Released
    };
    let pointer = f.client(id).state.virtual_pointer();
    pointer.button(0, 0x110, state);
    pointer.frame();
    f.double_roundtrip(id);
}

/// Placement of the rail after the slide animation settled.
fn rail_placement(f: &mut Fixture) -> Option<crate::edge_reveal::Placement> {
    let rail = rail(f);
    let niri = f.niri();
    niri.clock.set_complete_instantly(true);
    niri.update_edge_reveal_placements(None);
    niri.clock.set_complete_instantly(false);
    niri.edge_reveal.placement(&rail)
}

fn covered(f: &mut Fixture) -> bool {
    let output = f.niri_output(1);
    f.niri()
        .layout
        .monitor_for_output(&output)
        .unwrap()
        .render_above_top_layer()
}

fn pointer_on_rail(f: &mut Fixture) -> bool {
    let rail = rail(f);
    f.niri().pointer_contents.layer.as_ref() == Some(&rail)
}

#[test]
fn edge_push_reveals_and_leaving_hides() {
    let (mut f, id) = set_up("");
    open_rail(&mut f, id, "rail");
    let win = open_window(&mut f, id);
    fullscreen_focused(&mut f, id, &win);
    assert!(covered(&mut f));
    // Covered and slid out: not drawn.
    move_pointer(&mut f, id, 900, 500);
    assert_eq!(rail_placement(&mut f), None);
    assert!(!pointer_on_rail(&mut f));

    // Against the left edge: the rail is drawn above the fullscreen window and gets the pointer.
    move_pointer(&mut f, id, 0, 500);
    let placement = rail_placement(&mut f).unwrap();
    assert!(placement.above);
    assert_eq!(placement.offset.x, 0.);
    move_pointer(&mut f, id, 30, 500);
    assert!(pointer_on_rail(&mut f));

    // Clicking on it keeps it.
    button(&mut f, id, true);
    button(&mut f, id, false);
    assert!(rail_placement(&mut f).is_some());

    // Away from it: slides out.
    move_pointer(&mut f, id, 900, 500);
    f.double_roundtrip(id);
    assert_eq!(rail_placement(&mut f), None);
    assert!(!pointer_on_rail(&mut f));
}

#[test]
fn edge_with_a_dwell_of_its_own() {
    // The left edge waits, whatever `dwell-ms` (0 here) says.
    let (mut f, id) = set_up("left-dwell-ms 60000");
    open_rail(&mut f, id, "rail");
    let win = open_window(&mut f, id);
    fullscreen_focused(&mut f, id, &win);
    move_pointer(&mut f, id, 0, 500);
    f.double_roundtrip(id);
    assert_eq!(rail_placement(&mut f), None);

    // Another edge's dwell does not concern it.
    let (mut f, id) = set_up("bottom-dwell-ms 60000");
    open_rail(&mut f, id, "rail");
    let win = open_window(&mut f, id);
    fullscreen_focused(&mut f, id, &win);
    move_pointer(&mut f, id, 0, 500);
    assert!(rail_placement(&mut f).is_some_and(|p| p.above));
}

#[test]
fn held_button_blocks_the_reveal() {
    let (mut f, id) = set_up("");
    open_rail(&mut f, id, "rail");
    let win = open_window(&mut f, id);
    fullscreen_focused(&mut f, id, &win);

    // A drag (button held) reaching the edge doesn't reveal.
    move_pointer(&mut f, id, 900, 500);
    button(&mut f, id, true);
    move_pointer(&mut f, id, 0, 500);
    f.double_roundtrip(id);
    assert_eq!(rail_placement(&mut f), None);

    // Released at the edge: now it does.
    button(&mut f, id, false);
    f.double_roundtrip(id);
    assert!(rail_placement(&mut f).is_some_and(|p| p.above));
}

#[test]
fn namespace_filter() {
    let (mut f, id) = set_up(r#"namespace "^ashd-rail$""#);
    open_rail(&mut f, id, "other-panel");
    let win = open_window(&mut f, id);
    fullscreen_focused(&mut f, id, &win);
    move_pointer(&mut f, id, 0, 500);
    assert_eq!(rail_placement(&mut f), None);
}

#[test]
fn not_covered_is_untouched() {
    let (mut f, id) = set_up("");
    open_rail(&mut f, id, "rail");
    open_window(&mut f, id);
    assert!(!covered(&mut f));
    move_pointer(&mut f, id, 0, 500);
    // Drawn exactly as upstream: no placement at all.
    assert_eq!(rail_placement(&mut f), None);
    move_pointer(&mut f, id, 30, 500);
    assert!(pointer_on_rail(&mut f));
}

#[test]
fn off_by_default() {
    let config = Config::parse_mem("animations { off; }").unwrap();
    let mut f = Fixture::with_config(config);
    f.add_output(1, OUTPUT_SIZE);
    let id = f.add_client();
    open_rail(&mut f, id, "rail");
    let win = open_window(&mut f, id);
    fullscreen_focused(&mut f, id, &win);
    move_pointer(&mut f, id, 0, 500);
    assert_eq!(rail_placement(&mut f), None);
    move_pointer(&mut f, id, 30, 500);
    assert!(!pointer_on_rail(&mut f));
}

// What the event stream says (`Event::EdgeRevealChanged`).

/// A bar along the bottom edge: top layer, exclusive zone 52, over the whole width.
fn open_bar(f: &mut Fixture, id: ClientId) {
    let layer = f.client(id).create_layer(None, Layer::Top, "bar");
    let surface = layer.surface.clone();
    layer.set_configure_props(LayerConfigureProps {
        anchor: Some(Anchor::Left | Anchor::Right | Anchor::Bottom),
        size: Some((0, 52)),
        exclusive_zone: Some(52),
        ..Default::default()
    });
    layer.commit();
    f.roundtrip(id);

    let layer = f.client(id).layer(&surface);
    layer.attach_new_buffer();
    layer.set_size(OUTPUT_SIZE.0, 52);
    layer.ack_last_and_commit();
    f.double_roundtrip(id);
}

/// The pointer to the last half pixel of the output's height.
fn move_to_bottom(f: &mut Fixture, id: ClientId, x: u32) {
    let (w, h) = (u32::from(OUTPUT_SIZE.0), u32::from(OUTPUT_SIZE.1));
    let pointer = f.client(id).state.virtual_pointer();
    pointer.motion_absolute(0, x * 2, h * 2 - 1, w * 2, h * 2);
    pointer.frame();
    f.double_roundtrip(id);
}

/// A popup of the shell in the middle of the screen: overlay layer, holds the keyboard.
fn open_popup(f: &mut Fixture, id: ClientId) -> WlSurface {
    let layer = f.client(id).create_layer(None, Layer::Overlay, "popup");
    let surface = layer.surface.clone();
    layer.set_configure_props(LayerConfigureProps {
        size: Some((300, 200)),
        kb_interactivity: Some(KeyboardInteractivity::Exclusive),
        ..Default::default()
    });
    layer.commit();
    f.roundtrip(id);

    let layer = f.client(id).layer(&surface);
    layer.attach_new_buffer();
    layer.set_size(300, 200);
    layer.ack_last_and_commit();
    f.double_roundtrip(id);
    surface
}

fn close_popup(f: &mut Fixture, id: ClientId, surface: &WlSurface) {
    let layer = f.client(id).layer(surface);
    layer.layer_surface.destroy();
    layer.surface.destroy();
    f.double_roundtrip(id);
    f.double_roundtrip(id);
}

/// A client of the event stream.
struct Listener {
    events: async_channel::Receiver<Event>,
    edges: HashMap<String, Vec<Edge>>,
}

impl Listener {
    fn connect(f: &mut Fixture) -> Self {
        let (first, events) = f.niri().ipc_server.as_ref().unwrap().subscribe();
        let mut edges = HashMap::new();
        for event in first {
            if let Event::EdgeRevealChanged { output, edges: e } = event {
                assert!(edges.insert(output, e).is_none(), "an output is told once");
            }
        }
        Self { events, edges }
    }

    /// The events since the last call, by the edges they tell.
    fn news(&mut self) -> Vec<Vec<Edge>> {
        let mut news = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            if let Event::EdgeRevealChanged { output, edges } = event {
                self.edges.insert(output, edges.clone());
                news.push(edges);
            }
        }
        news
    }

    /// What the client believes now, after checking it against the screen.
    fn now(&mut self, f: &mut Fixture) -> Vec<Edge> {
        self.news();
        let output = f.niri_output(1);
        let told = self.edges[&output.name()].clone();

        let niri = f.niri();
        niri.clock.set_complete_instantly(true);
        niri.update_edge_reveal_placements(None);
        niri.clock.set_complete_instantly(false);
        let map = layer_map_for_output(&output);
        let mut drawn: Vec<Edge> = map
            .layers_on(smithay::wayland::shell::wlr_layer::Layer::Top)
            .filter(|s| niri.edge_reveal.placement(s).is_some_and(|p| p.above))
            .map(|s| niri.edge_panel_edge(s).unwrap().into())
            .collect();
        drawn.sort_by_key(|e| *e as u8);
        assert_eq!(told, drawn, "told and drawn over the window");
        told
    }
}

/// Rail and bar, a window, and a client that listens.
fn listening(extra: &str) -> (Fixture, ClientId, WlSurface, Listener) {
    let (mut f, id) = set_up(extra);
    open_rail(&mut f, id, "rail");
    open_bar(&mut f, id);
    let win = open_window(&mut f, id);
    // (it starts in the corner)
    move_pointer(&mut f, id, 900, 500);
    let listener = Listener::connect(&mut f);
    (f, id, win, listener)
}

#[test]
fn events_say_what_is_revealed_once_per_change() {
    let (mut f, id, win, mut l) = listening("");
    fullscreen_focused(&mut f, id, &win);
    assert_eq!(l.news(), Vec::<Vec<Edge>>::new(), "nothing was revealed");

    move_pointer(&mut f, id, 0, 500);
    move_pointer(&mut f, id, 30, 500);
    move_pointer(&mut f, id, 32, 510);
    assert_eq!(l.news(), [vec![Edge::Left]]);
    assert_eq!(l.now(&mut f), [Edge::Left]);

    move_pointer(&mut f, id, 900, 500);
    f.double_roundtrip(id);
    assert_eq!(l.news(), [vec![]]);
    assert_eq!(l.now(&mut f), []);
}

#[test]
fn an_event_comes_with_the_start_of_a_slide() {
    let (mut f, id, win, mut l) = listening("");
    fullscreen_focused(&mut f, id, &win);
    move_pointer(&mut f, id, 900, 500);

    // Slides that take their time from here on.
    let slow = "edge-reveal { on; dwell-ms 0; hide-delay-ms 0; }\n\
        animations { edge-reveal { duration-ms 1000; curve \"linear\"; }; }";
    f.niri_state()
        .reload_config(Ok(Config::parse_mem(slow).unwrap()));
    f.double_roundtrip(id);
    let output = f.niri_output(1);

    move_pointer(&mut f, id, 0, 500);
    assert!(f.niri().edge_reveal_animating(&output));
    assert_eq!(l.news(), [vec![Edge::Left]]);

    // Away before it is there: it turns back.
    move_pointer(&mut f, id, 900, 500);
    f.double_roundtrip(id);
    assert!(f.niri().edge_reveal_animating(&output));
    assert_eq!(l.news(), [vec![]]);
}

#[test]
fn every_output_is_told_on_connecting() {
    let (mut f, id, win, _) = listening("");
    f.add_output(2, OUTPUT_SIZE);
    f.double_roundtrip(id);
    let first = f.niri_output(1).name();
    let second = f.niri_output(2).name();

    let l = Listener::connect(&mut f);
    let none = HashMap::from([(first.clone(), vec![]), (second.clone(), vec![])]);
    assert_eq!(l.edges, none);

    fullscreen_focused(&mut f, id, &win);
    // (the position is on both outputs side by side, so that this is the first one's left edge)
    move_pointer(&mut f, id, 0, 500);
    let l = Listener::connect(&mut f);
    let left = HashMap::from([(first, vec![Edge::Left]), (second, vec![])]);
    assert_eq!(l.edges, left);

    // Without `edge-reveal` the answer is the same as with nothing revealed, not silence.
    let mut f = Fixture::new();
    f.add_output(1, OUTPUT_SIZE);
    let id = f.add_client();
    f.double_roundtrip(id);
    let l = Listener::connect(&mut f);
    assert_eq!(l.edges.into_values().collect::<Vec<_>>(), [vec![]]);
}

#[test]
fn a_new_output_is_told_to_who_listens() {
    let (mut f, id, _, mut l) = listening("");
    f.add_output(2, OUTPUT_SIZE);
    f.double_roundtrip(id);
    assert_eq!(l.news(), [vec![]]);
    assert_eq!(l.edges.len(), 2);
}

/// The pointer rests where the bar is, and the window under it goes fullscreen: the bar comes back
/// without the pointer having moved.
#[test]
fn fullscreen_under_a_pointer_at_the_edge() {
    let (mut f, id, win, mut l) = listening("");
    move_to_bottom(&mut f, id, 900);
    assert_eq!(l.now(&mut f), []);
    fullscreen_focused(&mut f, id, &win);
    assert_eq!(l.now(&mut f), [Edge::Bottom]);
}

#[test]
fn two_edges_in_a_corner() {
    let (mut f, id, win, mut l) = listening("");
    fullscreen_focused(&mut f, id, &win);
    move_pointer(&mut f, id, 900, 500);

    // Into the corner at once.
    move_to_bottom(&mut f, id, 0);
    assert_eq!(l.now(&mut f), [Edge::Left, Edge::Bottom]);
    move_pointer(&mut f, id, 900, 500);
    f.double_roundtrip(id);
    assert_eq!(l.now(&mut f), []);

    // The bar first, then along it to its left end: the pointer is on the bar all the time.
    move_to_bottom(&mut f, id, 900);
    assert_eq!(l.now(&mut f), [Edge::Bottom]);
    move_to_bottom(&mut f, id, 0);
    assert_eq!(l.now(&mut f), [Edge::Left, Edge::Bottom]);
}

/// A hidden cursor is on no surface, but it still rests at the edge.
#[test]
fn a_hidden_cursor_at_the_edge() {
    let (mut f, id, win, mut l) = listening("");
    move_to_bottom(&mut f, id, 900);
    f.niri().pointer_visibility = PointerVisibility::Disabled;
    f.double_roundtrip(id);
    fullscreen_focused(&mut f, id, &win);
    assert!(f.niri().pointer_contents.layer.is_none());
    assert_eq!(l.now(&mut f), [Edge::Bottom]);
}

#[test]
fn a_popup_over_a_revealed_panel() {
    let (mut f, id, win, mut l) = listening("");
    fullscreen_focused(&mut f, id, &win);
    move_to_bottom(&mut f, id, 900);
    assert_eq!(l.now(&mut f), [Edge::Bottom]);

    // Opened and closed with the cursor hidden at the edge: the panel stays, whatever the
    // surfaces heard about the pointer.
    f.niri().pointer_visibility = PointerVisibility::Disabled;
    let popup = open_popup(&mut f, id);
    assert_eq!(l.now(&mut f), [Edge::Bottom]);
    close_popup(&mut f, id, &popup);
    assert_eq!(l.now(&mut f), [Edge::Bottom]);
    assert_eq!(l.news(), Vec::<Vec<Edge>>::new());

    // The popup holds the panel when the pointer is away, and lets it go when it closes.
    let popup = open_popup(&mut f, id);
    move_pointer(&mut f, id, 1700, 300);
    f.double_roundtrip(id);
    assert_eq!(l.now(&mut f), [Edge::Bottom]);
    close_popup(&mut f, id, &popup);
    assert_eq!(l.now(&mut f), []);
}

#[test]
fn another_edge_under_an_open_popup() {
    let (mut f, id, win, mut l) = listening("");
    fullscreen_focused(&mut f, id, &win);
    move_to_bottom(&mut f, id, 900);
    let _popup = open_popup(&mut f, id);
    move_pointer(&mut f, id, 0, 500);
    assert_eq!(l.now(&mut f), [Edge::Left, Edge::Bottom]);
}

/// Panels that nothing covers are in sight, not revealed; that nothing covers them is told first.
#[test]
fn the_overview_and_leaving_fullscreen_take_the_reveal_back() {
    let (mut f, id, win, mut l) = listening("");
    fullscreen_focused(&mut f, id, &win);
    move_to_bottom(&mut f, id, 900);
    assert_eq!(l.now(&mut f), [Edge::Bottom]);

    f.niri().layout.open_overview();
    f.niri_complete_animations();
    f.double_roundtrip(id);
    let mut order = Vec::new();
    while let Ok(event) = l.events.try_recv() {
        match event {
            Event::OverviewOpenedOrClosed { is_open } => order.push(format!("overview {is_open}")),
            Event::EdgeRevealChanged { edges, .. } => order.push(format!("{edges:?}")),
            _ => (),
        }
    }
    assert_eq!(order, ["overview true", "[]"]);

    // Closed again over the window, with the pointer still at the edge.
    f.niri().layout.close_overview();
    f.niri_complete_animations();
    f.double_roundtrip(id);
    assert_eq!(l.now(&mut f), [Edge::Bottom]);

    let window = f.niri().layout.focus().unwrap().window.clone();
    f.niri().layout.set_fullscreen(&window, false);
    f.double_roundtrip(id);
    let window = f.client(id).window(&win);
    window.set_size(400, 300);
    window.ack_last_and_commit();
    f.double_roundtrip(id);
    f.niri_complete_animations();
    f.double_roundtrip(id);
    assert!(!covered(&mut f));
    assert_eq!(l.now(&mut f), []);
}
