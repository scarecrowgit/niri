//! ashd: the overview together with the rest of niri.

use niri_config::Config;
use smithay::output::Output;
use wayland_client::protocol::wl_surface::WlSurface;

use super::client::ClientId;
use super::*;
use crate::niri::{Niri, RedrawState};
use crate::protocols::ext_workspace::ExtWorkspaceHandler as _;

fn is_redraw_queued(niri: &mut Niri, output: &Output) -> bool {
    let state = niri.output_state.get_mut(output).unwrap();
    // Leaves it idle for the next check.
    matches!(std::mem::take(&mut state.redraw_state), RedrawState::Queued)
}

#[test]
fn overview_zoom_redraws_the_other_outputs_on_hotplug() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    f.add_output(2, (1280, 720));
    let (first, second) = (f.niri_output(1), f.niri_output(2));
    f.niri().layout.open_overview();
    f.niri_complete_animations();

    // The first output stays where it is, but its workspaces may be other ones now.
    is_redraw_queued(f.niri(), &first);
    f.niri().remove_output(&second);
    assert!(is_redraw_queued(f.niri(), &first));

    f.add_output(3, (1280, 720));
    assert!(is_redraw_queued(f.niri(), &first));
}

/// Two outputs with the overview open. The first one has a strip of three windows as wide as the
/// output, the second one is empty. Returns the window in the last column.
fn set_up_wide_strip(config: &str) -> (Fixture, ClientId, WlSurface) {
    let mut f = Fixture::with_config(Config::parse_mem(config).unwrap());
    f.add_output(1, (1920, 1080));
    f.add_output(2, (1920, 1080));
    f.niri_focus_output(1);

    let id = f.add_client();
    let mut last = None;
    for _ in 0..3 {
        let window = f.client(id).create_window();
        let surface = window.surface.clone();
        window.commit();
        f.roundtrip(id);

        let window = f.client(id).window(&surface);
        window.attach_new_buffer();
        window.set_size(1920, 500);
        window.ack_last_and_commit();
        f.double_roundtrip(id);
        last = Some(surface);
    }

    f.niri().layout.open_overview();
    f.niri_complete_animations();
    f.double_roundtrip(id);
    (f, id, last.unwrap())
}

fn drag_to_second_output(f: &mut Fixture, id: ClientId) {
    let (first, second) = (f.niri_output(1), f.niri_output(2));
    let layout = &mut f.niri().layout;
    let window = layout.focus().unwrap().window.clone();
    let pos = (960., 540.).into();
    assert!(layout.interactive_move_begin(window.clone(), &first, pos));
    layout.interactive_move_update(&window, (5000., 0.).into(), second.clone(), pos);
    assert!(layout.interactive_move_is_moving_above_output(&second));
    f.niri_complete_animations();
    f.double_roundtrip(id);
}

/// How many frames an output has drawn.
fn frames(f: &mut Fixture, output: &Output) -> u32 {
    f.niri().output_state[output].frame_callback_sequence
}

/// Runs `change`, which takes a column away from the first output, and checks that this output
/// draws its new overview zoom although only the event loop runs afterwards.
#[track_caller]
fn check_first_output_draws_its_new_zoom(
    prepare: impl Fn(&mut Fixture, ClientId),
    change: impl Fn(&mut Fixture, ClientId, &WlSurface),
) {
    // Without animations the zoom is at its target before anything could see it move.
    for config in ["", "animations { off; }"] {
        let (mut f, id, surface) = set_up_wide_strip(config);
        prepare(&mut f, id);

        let output = f.niri_output(1);
        let zoom = |f: &mut Fixture| {
            let mon = f.niri().layout.monitor_for_output(&output).unwrap();
            mon.overview_zoom()
        };
        let (frames_before, zoom_before) = (frames(&mut f, &output), zoom(&mut f));

        change(&mut f, id, &surface);
        f.double_roundtrip(id);
        assert!(
            frames(&mut f, &output) > frames_before,
            "not redrawn, config {config:?}"
        );
        f.niri_complete_animations();
        assert_ne!(zoom(&mut f), zoom_before);
    }
}

#[test]
fn overview_zoom_redraws_the_output_a_destroyed_window_was_dragged_from() {
    check_first_output_draws_its_new_zoom(drag_to_second_output, |f, id, surface| {
        let window = f.client(id).window(surface);
        window.xdg_toplevel.destroy();
        window.xdg_surface.destroy();
    });
}

#[test]
fn overview_zoom_redraws_the_output_an_unmapped_window_was_dragged_from() {
    check_first_output_draws_its_new_zoom(drag_to_second_output, |f, id, surface| {
        let window = f.client(id).window(surface);
        window.attach_null();
        window.commit();
    });
}

#[test]
fn overview_zoom_redraws_when_a_window_asks_for_fullscreen_on_another_output() {
    check_first_output_draws_its_new_zoom(
        |_, _| (),
        |f, id, surface| {
            let output = f.client(id).output("headless-2");
            f.client(id).window(surface).set_fullscreen(Some(&output));
        },
    );
}

#[test]
fn overview_zoom_redraws_when_a_bar_assigns_a_workspace_to_another_output() {
    check_first_output_draws_its_new_zoom(
        |_, _| (),
        |f, _, _| {
            let (first, second) = (f.niri_output(1), f.niri_output(2));
            let mon = f.niri().layout.monitor_for_output(&first).unwrap();
            let ws_id = mon.active_workspace_ref().id();
            f.niri_state().assign_workspace(ws_id, second);
        },
    );
}
