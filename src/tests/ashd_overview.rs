//! ashd: the overview together with the rest of niri.

use std::time::Duration;

use niri_config::{Action, Config};
use smithay::backend::allocator::Fourcc;
use smithay::backend::input::InputTime;
use smithay::backend::renderer::element::{Element as _, Id};
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::renderer::Color32F;
use smithay::desktop::Window;
use smithay::output::Output;
use smithay::reexports::wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;
use smithay::reexports::wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::{
    Anchor, KeyboardInteractivity,
};
use smithay::utils::{Physical, Point, Rectangle, Scale, Size, Transform};
use wayland_client::protocol::wl_pointer;
use wayland_client::protocol::wl_surface::WlSurface;

use super::client::{ClientId, LayerConfigureProps};
use super::*;
use crate::layout::tile::TileRenderElement;
use crate::layout::Layout;
use crate::niri::{KeyboardFocus, Niri, RedrawState, State};
use crate::protocols::ext_workspace::ExtWorkspaceHandler as _;
use crate::render_helpers::xray::XrayPos;
use crate::render_helpers::{render_to_vec, RenderCtx, RenderTarget};
use crate::window::Mapped;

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

/// Opens a window of this size.
fn map_window(f: &mut Fixture, id: ClientId, (width, height): (u16, u16)) -> WlSurface {
    let window = f.client(id).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(id);

    let window = f.client(id).window(&surface);
    window.attach_new_buffer();
    window.set_size(width, height);
    window.ack_last_and_commit();
    f.double_roundtrip(id);
    surface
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
        last = Some(map_window(&mut f, id, (1920, 500)));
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

#[test]
fn overview_redraws_when_a_bar_assigns_a_workspace_and_the_zoom_stays() {
    let mut f = Fixture::with_config(Config::parse_mem("animations { off; }").unwrap());
    f.add_output(1, (1920, 1080));
    f.add_output(2, (1920, 1080));
    f.niri_focus_output(1);
    let id = f.add_client();
    for idx in 0..4 {
        f.niri().layout.switch_workspace(idx);
        map_window(&mut f, id, (400, 400));
    }
    f.niri().layout.open_overview();
    f.niri_complete_animations();
    f.double_roundtrip(id);

    // Three rows are in sight before and after.
    let (first, second) = (f.niri_output(1), f.niri_output(2));
    let zoom = |f: &mut Fixture| {
        let mon = f.niri().layout.monitor_for_output(&first).unwrap();
        mon.overview_zoom()
    };
    let (frames_before, zoom_before) = (frames(&mut f, &first), zoom(&mut f));
    let mon = f.niri().layout.monitor_for_output(&first).unwrap();
    let ws_id = mon.active_workspace_ref().id();
    f.niri_state().assign_workspace(ws_id, second);
    f.double_roundtrip(id);
    assert_eq!(zoom(&mut f), zoom_before);
    assert!(frames(&mut f, &first) > frames_before);
}

/// Drags the focused window of the first output over the gap between two workspaces of the second
/// one, and lets the parting there finish. Returns the window.
fn drag_over_gap_of_second_output(f: &mut Fixture, id: ClientId) -> Window {
    let window = f.niri().layout.focus().unwrap().window.clone();
    drag_to_second_output(f, id);
    let second = f.niri_output(2);
    let layout = &mut f.niri().layout;
    let mon = layout.monitor_for_output(&second).unwrap();
    let first_ws = mon.workspaces_render_geo().next().unwrap();
    let below = (960., first_ws.loc.y + first_ws.size.h + 5.).into();
    layout.interactive_move_update(&window, (0., 0.).into(), second, below);
    f.niri().advance_animations();
    f.niri_complete_animations();
    window
}

/// How far the workspaces of the second output are from where they are without a parting.
fn second_output_parting(f: &mut Fixture) -> f64 {
    let second = f.niri_output(2);
    let mon = f.niri().layout.monitor_for_output(&second).unwrap();
    // Without one there is as much room above the first gap as below the last workspace.
    let mut geo = mon.workspaces_with_render_geo_cull(false);
    let first = geo.next().unwrap().1;
    let last = geo.last().map_or(first, |(_, geo)| geo);
    let above = first.loc.y - first.size.h * 0.1;
    let below = 1080. - last.loc.y - last.size.h;
    ((above - below) / 2.).abs()
}

#[test]
fn parting_redraws_the_output_the_dragged_window_left() {
    for config in ["", "animations { off; }"] {
        let (mut f, id, _) = set_up_wide_strip(config);
        let window = drag_over_gap_of_second_output(&mut f, id);
        assert!(second_output_parting(&mut f) > 10.);

        let (first, second) = (f.niri_output(1), f.niri_output(2));
        is_redraw_queued(f.niri(), &second);
        let layout = &mut f.niri().layout;
        let pos = (960., 540.).into();
        layout.interactive_move_update(&window, (0., 0.).into(), first, pos);
        f.niri().advance_animations();
        assert!(is_redraw_queued(f.niri(), &second), "config {config:?}");
        f.niri_complete_animations();
        assert!(second_output_parting(&mut f) < 2.);
    }
}

#[test]
fn parting_redraws_and_closes_when_the_client_closes_the_dragged_window() {
    for config in ["", "animations { off; }"] {
        for unmap in [false, true] {
            let (mut f, id, surface) = set_up_wide_strip(config);
            drag_over_gap_of_second_output(&mut f, id);
            assert!(second_output_parting(&mut f) > 10.);

            let second = f.niri_output(2);
            let frames_before = frames(&mut f, &second);
            let window = f.client(id).window(&surface);
            if unmap {
                window.attach_null();
                window.commit();
            } else {
                window.xdg_toplevel.destroy();
                window.xdg_surface.destroy();
            }
            f.double_roundtrip(id);
            assert!(frames(&mut f, &second) > frames_before);
            f.niri_complete_animations();
            assert!(second_output_parting(&mut f) < 2.);
        }
    }
}

const LABELS: &str = "overview { workspace-label; }";

/// A fixture that can render, with these workspaces and an empty one after them.
fn set_up_labels(config: &str, names: &[&str], size: (u16, u16)) -> Fixture {
    let workspaces: String = names
        .iter()
        .map(|name| format!("workspace {name:?}\n"))
        .collect();
    let config = Config::parse_mem(&format!("{config}\n{workspaces}")).unwrap();
    let mut f = Fixture::with_config(config);
    f.niri_state().backend.headless().add_renderer().unwrap();
    f.add_output(1, size);
    f
}

/// Shows the overview opened up to `progress` by a gesture.
fn open_overview_to(f: &mut Fixture, progress: f64) {
    let output = f.niri_output(1);
    let layout = &mut f.niri().layout;
    let progress_now = |layout: &Layout<Mapped>| {
        let mon = layout.monitor_for_output(&output).unwrap();
        mon.overview_progress_value()
    };
    if progress_now(layout).is_none() {
        layout.overview_gesture_begin();
    }
    let delta = (progress - progress_now(layout).unwrap()) * 300.;
    layout.overview_gesture_update(delta, Duration::ZERO);
    let now = progress_now(layout).unwrap();
    assert!((now - progress).abs() < 1e-6, "{now} instead of {progress}");
    f.niri().advance_animations();
}

#[derive(Debug, Clone, PartialEq)]
struct Label {
    id: Id,
    /// In physical pixels.
    geo: Rectangle<f64, Physical>,
    alpha: f32,
}

/// The labels that the first output draws, from top to bottom.
fn labels(f: &mut Fixture) -> Vec<Label> {
    let output = f.niri_output(1);
    let scale = Scale::from(output.current_scale().fractional_scale());
    let State { backend, niri, .. } = f.niri_state();
    let mon = niri.layout.monitor_for_output(&output).unwrap();
    let mut labels = Vec::new();
    let render = |renderer: &mut GlesRenderer| {
        mon.render_workspace_labels(renderer, &mut |elem| {
            labels.push(Label {
                id: elem.id().clone(),
                geo: elem.geometry(scale).to_f64(),
                alpha: elem.alpha(),
            });
        });
    };
    backend.headless().with_primary_renderer(render).unwrap();
    labels
}

/// Where the workspaces of the first output are, in physical pixels.
fn workspaces(f: &mut Fixture) -> Vec<Rectangle<f64, Physical>> {
    let output = f.niri_output(1);
    let scale = output.current_scale().fractional_scale();
    let mon = f.niri().layout.monitor_for_output(&output).unwrap();
    let workspaces = mon.workspaces_with_render_geo_cull(false);
    workspaces
        .map(|(_, geo)| geo.to_physical_precise_round(scale))
        .collect()
}

/// Checks that every label is in the gap above its workspace, at the left edge.
#[track_caller]
fn assert_in_gaps(labels: &[Label], workspaces: &[Rectangle<f64, Physical>]) {
    let gap = workspaces[1].loc.y - workspaces[0].loc.y - workspaces[0].size.h;
    for (label, ws) in std::iter::zip(labels, workspaces) {
        let (geo, bottom) = (label.geo, label.geo.loc.y + label.geo.size.h);
        assert_eq!(geo.loc.x, ws.loc.x);
        assert!(geo.size.w > 0. && geo.size.w <= ws.size.w);
        assert!(bottom <= ws.loc.y, "{geo:?} covers {ws:?}");
        assert!(ws.loc.y - gap <= geo.loc.y, "{geo:?} above the gap {gap}");
    }
}

#[test]
fn egl_overview_labels_are_in_the_gaps_at_any_zoom() {
    for (size, scale) in [
        ((1920, 1080), 1.),
        ((2256, 1504), 1.5),
        ((1280, 720), 1.),
        ((3840, 2160), 1.75),
    ] {
        let config = format!("{LABELS}\noutput \"headless-1\" {{ scale {scale}; }}");
        let mut f = set_up_labels(&config, &["one", "two"], size);
        assert_eq!(labels(&mut f), []);

        open_overview_to(&mut f, 1.);
        let open = labels(&mut f);
        // The third workspace starts right below the screen, its label is still in sight.
        assert_eq!(open.len(), 3, "{size:?}");
        assert!(open.iter().all(|label| label.alpha == 1.));
        assert_in_gaps(&open, &workspaces(&mut f));
        // The first workspace is the active one, so its label has to be in sight.
        assert!(open[0].geo.loc.y >= 0.);

        // They keep their size and get transparent on the way.
        open_overview_to(&mut f, 0.5);
        let half = labels(&mut f);
        assert_in_gaps(&half, &workspaces(&mut f));
        assert_eq!(half[0].geo.size, open[0].geo.size);
        assert_eq!(half[0].id, open[0].id);
        assert!((half[0].alpha - 0.5).abs() < 0.001);
    }
}

#[test]
fn egl_overview_labels_that_do_not_fit_in_the_gap_are_not_drawn() {
    // The gaps are about 11 px high.
    let mut f = set_up_labels(LABELS, &["one", "two"], (640, 360));
    // Nor do they flash up on the way, where the gaps are higher.
    for progress in [0.2, 0.5, 0.8, 1.] {
        open_overview_to(&mut f, progress);
        assert_eq!(labels(&mut f), [], "{progress}");
    }
}

#[test]
fn egl_overview_labels_are_cut_at_the_width_of_the_workspace() {
    let long = "a very long name ".repeat(40);
    let mut f = set_up_labels(LABELS, &[&long], (1920, 1080));
    open_overview_to(&mut f, 1.);
    let label = labels(&mut f).remove(0);
    let ws = workspaces(&mut f)[0];
    assert!(label.geo.size.w <= ws.size.w);
    // It uses the room there is.
    assert!(label.geo.size.w > ws.size.w * 0.95);

    // Opening the overview does not draw the text again on every frame.
    for step in 1..=20 {
        open_overview_to(&mut f, f64::from(step) / 20.);
        assert_eq!(labels(&mut f)[0].id, label.id);
        assert_in_gaps(&labels(&mut f), &workspaces(&mut f));
    }

    // Nor does a new zoom. The text is cut where the workspace ends until it has its new width.
    let mut f = set_up_labels(LABELS, &[&long, "two"], (1920, 1080));
    open_overview_to(&mut f, 1.);
    let small = workspaces(&mut f)[0].size.w;
    let config = format!("{LABELS}\nworkspace {long:?}");
    let config = Config::parse_mem(&config).unwrap();
    f.niri_state().reload_config(Ok(config));
    f.niri().advance_animations();
    let growing = labels(&mut f).remove(0);
    assert!(growing.geo.size.w < small * 1.1, "{growing:?}");
    assert_in_gaps(&labels(&mut f), &workspaces(&mut f));
    f.niri_complete_animations();
    let grown = labels(&mut f).remove(0);
    assert!(grown.geo.size.w > small * 1.4, "{grown:?}");
    assert_eq!(grown.id, growing.id);
}

#[test]
fn egl_overview_labels_have_the_colors_from_the_config() {
    let config = |active, inactive| {
        format!(
            r##"overview {{
                workspace-label {{
                    active-color "{active}"
                    inactive-color "{inactive}"
                }}
            }}"##
        )
    };
    let names = ["one", "two"];
    let red_active = config("#ff0000", "#00ff00");
    let mut f = set_up_labels(&red_active, &names, (1920, 1080));
    open_overview_to(&mut f, 1.);

    /// Sums of red and green in what is drawn of the labels, one by one.
    fn colors(f: &mut Fixture) -> Vec<[u64; 2]> {
        let output = f.niri_output(1);
        let State { backend, niri, .. } = f.niri_state();
        let mon = niri.layout.monitor_for_output(&output).unwrap();
        let render = |renderer: &mut GlesRenderer| {
            let mut elems = Vec::new();
            mon.render_workspace_labels(renderer, &mut |elem| elems.push(elem));
            let sums = elems.iter().map(|elem| {
                let pixels = render_to_vec(
                    renderer,
                    Size::from((1920, 1080)),
                    Scale::from(1.),
                    Transform::Normal,
                    Fourcc::Abgr8888,
                    std::iter::once(elem),
                );
                let mut sums = [0, 0];
                for pixel in pixels.unwrap().chunks_exact(4) {
                    sums[0] += u64::from(pixel[0]);
                    sums[1] += u64::from(pixel[1]);
                }
                sums
            });
            sums.collect()
        };
        backend.headless().with_primary_renderer(render).unwrap()
    }
    let is_red = |[red, green]: [u64; 2]| {
        assert!(red + green > 0);
        green == 0
    };

    let drawn = colors(&mut f);
    assert!(is_red(drawn[0]) && !is_red(drawn[1]), "{drawn:?}");

    f.niri().layout.switch_workspace(1);
    f.niri_complete_animations();
    let drawn = colors(&mut f);
    assert!(!is_red(drawn[0]) && is_red(drawn[1]), "{drawn:?}");

    // A new config applies to the open overview.
    let names = "workspace \"one\"\nworkspace \"two\"";
    let red_inactive = format!("{}\n{names}", config("#00ff00", "#ff0000"));
    let reload = |f: &mut Fixture, config: &str| {
        let config = Config::parse_mem(config).unwrap();
        f.niri_state().reload_config(Ok(config));
        f.niri().advance_animations();
    };
    reload(&mut f, &red_inactive);
    let drawn = colors(&mut f);
    assert!(is_red(drawn[0]) && !is_red(drawn[1]), "{drawn:?}");

    reload(&mut f, names);
    assert_eq!(labels(&mut f), []);
    reload(&mut f, &format!("{LABELS}\n{names}"));
    assert!(!labels(&mut f).is_empty());
}

#[test]
fn egl_overview_label_is_hidden_at_the_gap_under_a_dragged_window() {
    let mut f = set_up_labels(LABELS, &["one", "two"], (1920, 1080));
    let id = f.add_client();
    map_window(&mut f, id, (400, 400));
    f.niri().layout.open_overview();
    f.niri_complete_animations();
    assert_eq!(labels(&mut f).len(), 3);

    let output = f.niri_output(1);
    let ws = workspaces(&mut f)[1];
    let gap = Point::from((960., ws.loc.y - 10.));
    let layout = &mut f.niri().layout;
    let window = layout.focus().unwrap().window.clone();
    assert!(layout.interactive_move_begin(window.clone(), &output, gap));
    layout.interactive_move_update(&window, (5000., 0.).into(), output.clone(), gap);
    f.niri().advance_animations();
    f.niri_complete_animations();
    f.double_roundtrip(id);

    // Only the third one is left, and it moved down with its workspace. The first one went up, off
    // the screen.
    let drawn = labels(&mut f);
    let geos = workspaces(&mut f);
    assert_eq!(drawn.len(), 1, "{drawn:?}");
    assert!(drawn[0].geo.loc.y < geos[2].loc.y);
    assert!(geos[2].loc.y - drawn[0].geo.loc.y < 40.);

    // From front to back: the dragged window, the workspaces, the label, the backdrop.
    f.niri().update_render_elements(None);
    let State { backend, niri, .. } = f.niri_state();
    let render = |renderer: &mut GlesRenderer| {
        let mut front = Vec::new();
        niri.layout.render_interactive_move_for_output(
            RenderCtx {
                renderer,
                target: RenderTarget::Output,
                xray: None,
            },
            &output,
            &mut |elem| front.push(elem.id().clone()),
        );
        assert!(!front.is_empty());
        let mon = niri.layout.monitor_for_output(&output).unwrap();
        for (ws, _) in mon.workspaces_with_render_geo() {
            front.push(ws.render_background().id().clone());
        }

        let ctx = RenderCtx {
            renderer,
            target: RenderTarget::Screencast,
            xray: None,
        };
        let elements = niri.render_to_vec(ctx, &output, false);
        let position = |id: &Id| elements.iter().position(|elem| elem.id() == id).unwrap();
        let label = position(&drawn[0].id);
        for id in &front {
            assert!(position(id) < label);
        }
        assert!(label < elements.len() - 1);
    };
    backend.headless().with_primary_renderer(render).unwrap();

    // Back when the window is dropped somewhere else.
    let layout = &mut f.niri().layout;
    let there = Point::from((960., 540.));
    layout.interactive_move_update(&window, (0., 0.).into(), output, there);
    layout.interactive_move_end(&window);
    f.niri().advance_animations();
    f.niri_complete_animations();
    assert_eq!(labels(&mut f).len(), 3);
}

#[test]
fn egl_overview_labels_take_no_input() {
    let mut f = set_up_labels(LABELS, &["one", "two"], (1920, 1080));
    open_overview_to(&mut f, 1.);
    let geo = labels(&mut f)[1].geo;
    let center = geo.loc + geo.size.downscale(2.).to_point();
    let output = f.niri_output(1);
    let mon = f.niri().layout.monitor_for_output(&output).unwrap();
    assert!(mon.workspace_under(center.to_logical(1.)).is_none());
}

#[test]
fn overview_label_redraws_when_a_workspace_gets_a_name() {
    // Nothing else redraws the output for this.
    let mut f = Fixture::with_config(Config::parse_mem(LABELS).unwrap());
    f.add_output(1, (1920, 1080));
    let id = f.add_client();
    f.niri().layout.open_overview();
    f.niri_complete_animations();
    f.double_roundtrip(id);

    let output = f.niri_output(1);
    let frames_before = frames(&mut f, &output);
    let name = Action::SetWorkspaceName(String::from("code"));
    f.niri_state().do_action(name, false, InputTime::now());
    f.double_roundtrip(id);
    assert!(frames(&mut f, &output) > frames_before);
}

/// Runs the action that the shell sends over IPC.
fn set_highlight(f: &mut Fixture, ids: Option<Vec<u64>>) {
    let action = niri_ipc::Action::SetOverviewHighlight { ids, query: None };
    f.niri_state()
        .do_action(Action::from(action), false, InputTime::now());
}

/// Ids of the windows, and how visible the highlight leaves them, from the first output on.
fn dimming(f: &mut Fixture) -> Vec<(u64, f32)> {
    let workspaces = f.niri().layout.workspaces();
    let tiles = workspaces.flat_map(|(_, _, ws)| ws.tiles());
    tiles
        .map(|tile| (tile.window().id().get(), tile.dimming_alpha()))
        .collect()
}

/// Two outputs with a window each and the overview open. Returns the ids of the windows.
fn set_up_two_windows(config: &str) -> (Fixture, ClientId, [u64; 2]) {
    let mut f = Fixture::with_config(Config::parse_mem(config).unwrap());
    f.add_output(1, (1920, 1080));
    f.add_output(2, (1920, 1080));
    let id = f.add_client();
    for n in [1, 2] {
        f.niri_focus_output(n);
        map_window(&mut f, id, (400, 400));
    }
    f.niri().layout.open_overview();
    f.niri_complete_animations();
    f.double_roundtrip(id);
    let ids: Vec<u64> = dimming(&mut f).iter().map(|(id, _)| *id).collect();
    (f, id, ids.try_into().unwrap())
}

#[test]
fn highlight_action_dims_and_redraws_every_output() {
    for config in ["", "animations { off; }"] {
        let (mut f, id, [first, second]) = set_up_two_windows(config);
        let outputs = [f.niri_output(1), f.niri_output(2)];
        let mut set_and_check = |ids: Option<Vec<u64>>, alphas: [f32; 2], redrawn: [bool; 2]| {
            let before = outputs.each_ref().map(|output| frames(&mut f, output));
            set_highlight(&mut f, ids);
            f.double_roundtrip(id);
            for ((output, before), redrawn) in outputs.iter().zip(before).zip(redrawn) {
                let was_redrawn = frames(&mut f, output) > before;
                assert_eq!(was_redrawn, redrawn, "config {config:?}");
            }
            f.niri_complete_animations();
            f.double_roundtrip(id);
            let expected = [(first, alphas[0]), (second, alphas[1])];
            assert_eq!(dimming(&mut f), expected, "config {config:?}");
        };

        set_and_check(Some(vec![]), [0.25, 0.25], [true, true]);
        // There is no window with the id 9999.
        set_and_check(Some(vec![second, 9999]), [0.25, 1.], [false, true]);
        set_and_check(None, [1., 1.], [true, false]);
    }
}

#[test]
fn highlight_ends_when_a_click_on_a_window_closes_the_overview() {
    let (mut f, id, [first, _]) = set_up_two_windows("");
    set_highlight(&mut f, Some(vec![first]));
    f.niri_complete_animations();
    f.double_roundtrip(id);
    assert_eq!(dimming(&mut f)[1].1, 0.25);

    // The dimmed window takes the click as before.
    let output = f.niri_output(2);
    let on_window = (0..192)
        .flat_map(|x| (0..108).map(move |y| (1920 + x * 10 + 5, y * 10 + 5)))
        .find(|(x, y)| {
            let pos = (f64::from(*x), f64::from(*y)).into();
            f.niri().window_under(pos).is_some()
        })
        .expect("the window shows in the overview");
    let pointer = f.client(id).state.virtual_pointer();
    pointer.motion_absolute(0, on_window.0, on_window.1, 3840, 1080);
    pointer.frame();
    for state in [
        wl_pointer::ButtonState::Pressed,
        wl_pointer::ButtonState::Released,
    ] {
        pointer.button(0, 0x110, state);
        pointer.frame();
    }
    f.double_roundtrip(id);
    assert!(!f.niri().layout.is_overview_open());
    assert_eq!(f.niri().layout.active_output(), Some(&output));
    f.niri_complete_animations();
    assert!(dimming(&mut f).iter().all(|(_, alpha)| *alpha == 1.));
}

/// Pixels of the only window with everything around it, and whether it was drawn as one picture.
fn draw_tile(f: &mut Fixture) -> (Vec<u8>, bool) {
    f.niri().update_render_elements(None);
    let State { backend, niri, .. } = f.niri_state();
    let ws = niri.layout.active_workspace().unwrap();
    let tile = ws.tiles().next().unwrap();
    let render = |renderer: &mut GlesRenderer| {
        let mut elems = Vec::new();
        let ctx = RenderCtx {
            renderer,
            target: RenderTarget::Output,
            xray: None,
        };
        let loc = Point::from((50., 50.));
        tile.render(ctx, loc, XrayPos::default(), true, &mut |elem| {
            elems.push(elem)
        });
        let is_picture = matches!(elems[..], [TileRenderElement::Offscreen(_)]);
        let pixels = render_to_vec(
            renderer,
            Size::from((500, 500)),
            Scale::from(1.),
            Transform::Normal,
            Fourcc::Abgr8888,
            elems.iter().rev(),
        );
        (pixels.unwrap(), is_picture)
    };
    backend.headless().with_primary_renderer(render).unwrap()
}

#[test]
fn egl_highlight_dims_everything_of_a_tile() {
    let config = r##"
        layout {
            focus-ring { width 4; active-color "#ffffff"; }
            border { on; width 8; active-color "#ff0000"; }
            shadow { on; color "#00ff00"; }
            title-bar { on; }
        }
        window-rule { opacity 0.8; }
    "##;
    let mut f = Fixture::with_config(Config::parse_mem(config).unwrap());
    f.niri_state().backend.headless().add_renderer().unwrap();
    f.add_output(1, (1920, 1080));
    let id = f.add_client();
    map_window(&mut f, id, (300, 300));
    f.niri().layout.open_overview();
    f.niri_complete_animations();
    let (full, is_picture) = draw_tile(&mut f);
    assert!(!is_picture);

    set_highlight(&mut f, Some(vec![]));
    f.niri_complete_animations();
    let (dimmed, is_picture) = draw_tile(&mut f);
    assert!(is_picture);
    assert!(full.iter().any(|x| *x > 200));
    for (full, dimmed) in std::iter::zip(&full, &dimmed) {
        // The opacity of the window rule stays, under the dimming.
        let expected = f32::from(*full) * 0.25;
        let diff = (f32::from(*dimmed) - expected).abs();
        assert!(diff <= 1.5, "{full} became {dimmed}");
    }

    set_highlight(&mut f, None);
    f.niri_complete_animations();
    let (after, is_picture) = draw_tile(&mut f);
    assert!(!is_picture);
    assert_eq!(after, full);
}

/// Maps a surface at the top of the active output that takes the keyboard, like the search field of
/// the shell.
fn map_search_field(f: &mut Fixture, id: ClientId) -> WlSurface {
    let layer = f.client(id).create_layer(None, Layer::Overlay, "search");
    let surface = layer.surface.clone();
    layer.set_configure_props(LayerConfigureProps {
        anchor: Some(Anchor::Top),
        size: Some((300, 50)),
        kb_interactivity: Some(KeyboardInteractivity::Exclusive),
        ..Default::default()
    });
    layer.commit();
    f.roundtrip(id);

    let layer = f.client(id).layer(&surface);
    layer.attach_new_buffer();
    layer.set_size(300, 50);
    layer.ack_last_and_commit();
    f.double_roundtrip(id);
    assert!(matches!(
        f.niri().keyboard_focus,
        KeyboardFocus::LayerShell { .. }
    ));
    surface
}

/// Whether the focus ring of each window has the colour of the active one, by workspace. Out of
/// date for workspaces that are off screen.
fn active_rings(f: &mut Fixture) -> Vec<bool> {
    f.niri().update_render_elements(None);
    let workspaces = f.niri().layout.workspaces();
    let tiles = workspaces.flat_map(|(_, _, ws)| ws.tiles());
    let rings = tiles.map(|tile| {
        let ring = tile.focus_ring();
        let active = ring.config().active_color.into();
        let inactive = ring.config().inactive_color.into();
        assert!([active, inactive].contains(&ring.drawn_color()));
        ring.drawn_color() == active
    });
    rings.collect()
}

#[test]
fn ring_stays_active_in_the_overview_while_a_surface_has_the_keyboard() {
    let config = "animations { overview-open-close { duration-ms 1000; curve \"linear\"; }; }";
    let mut f = Fixture::with_config(Config::parse_mem(config).unwrap());
    f.add_output(1, (1920, 1080));
    let id = f.add_client();
    for idx in 0..2 {
        f.niri().layout.switch_workspace(idx);
        f.niri_complete_animations();
        map_window(&mut f, id, (400, 400));
    }
    f.niri_complete_animations();
    f.double_roundtrip(id);
    assert!(active_rings(&mut f)[1]);

    // The surface takes the keyboard, and the ring with it, until the overview is there.
    let surface = map_search_field(&mut f, id);
    assert!(!active_rings(&mut f)[1]);
    let check = |f: &mut Fixture, expected: [bool; 2], what: &str| {
        // What the event loop does before it draws.
        f.niri_state().refresh_and_flush_clients();
        assert_eq!(active_rings(f), expected, "{what}");
    };

    // In the overview it shows where the keys go: to one window.
    f.niri().layout.open_overview();
    f.niri_state().refresh_and_flush_clients();
    assert!(active_rings(&mut f)[1]);
    f.niri_complete_animations();
    check(&mut f, [false, true], "open");
    f.niri().layout.switch_workspace(0);
    check(&mut f, [true, false], "on its way to the first workspace");
    f.niri_complete_animations();
    check(&mut f, [true, false], "on the first workspace");

    f.niri().layout.close_overview();
    check(&mut f, [true, false], "closing");
    f.niri_complete_animations();
    let output = f.niri_output(1);
    is_redraw_queued(f.niri(), &output);
    let frames_before = frames(&mut f, &output);
    f.niri_state().refresh_and_flush_clients();
    assert!(!active_rings(&mut f)[0]);
    // The last frame had the ring, and nothing else changes on the screen.
    assert!(frames(&mut f, &output) > frames_before);

    // And back when the surface goes away.
    let layer = f.client(id).layer(&surface);
    layer.attach_null();
    layer.commit();
    f.double_roundtrip(id);
    assert!(active_rings(&mut f)[0]);
}

/// The colour behind the workspaces, and the one that windows with a blurred background get, once
/// the first output has been made ready to be drawn.
fn backdrop_colors(f: &mut Fixture) -> [Color32F; 2] {
    let output = f.niri_output(1);
    f.niri().update_render_elements(Some(&output));
    let state = &f.niri().output_state[&output];
    [state.backdrop_buffer.color(), state.xray.backdrop_color]
}

#[track_caller]
fn assert_backdrop(f: &mut Fixture, expected: [f32; 3]) {
    for color in backdrop_colors(f) {
        let color = color.components();
        for (color, expected) in color.iter().zip(expected.iter().chain(&[1.])) {
            assert!((color - expected).abs() < 0.002, "{color:?}, {expected:?}");
        }
    }
}

#[test]
fn backdrop_goes_from_the_background_to_its_color() {
    let config = r##"
        layout { background-color "#204060"; }
        overview { backdrop-color "#a08040"; }
        output "headless-2" {
            layout { background-color "#000000"; }
            backdrop-color "#ffffff"
        }
    "##;
    let rgb = |r: u8, g: u8, b: u8| [r, g, b].map(|x| f32::from(x) / 255.);
    let (background, half, backdrop) = (
        rgb(0x20, 0x40, 0x60),
        rgb(0x60, 0x60, 0x50),
        rgb(0xa0, 0x80, 0x40),
    );
    let mut f = Fixture::with_config(Config::parse_mem(config).unwrap());
    f.add_output(1, (1920, 1080));
    assert_backdrop(&mut f, background);

    // Between two workspaces, without the overview.
    let id = f.add_client();
    map_window(&mut f, id, (400, 400));
    f.niri_complete_animations();
    f.niri().layout.switch_workspace(1);
    let output = f.niri_output(1);
    let mon = f.niri().layout.monitor_for_output(&output).unwrap();
    assert!(mon.are_transitions_ongoing());
    assert_backdrop(&mut f, background);
    f.niri_complete_animations();

    open_overview_to(&mut f, 0.5);
    assert_backdrop(&mut f, half);
    open_overview_to(&mut f, 1.);
    assert_backdrop(&mut f, backdrop);
    f.niri().layout.overview_gesture_end();
    f.niri_complete_animations();
    assert_backdrop(&mut f, backdrop);
    // The same between two workspaces.
    f.niri().layout.switch_workspace(0);
    assert_backdrop(&mut f, backdrop);

    // New colours apply at once, and the ones of the other output are its own.
    let config = config.replace("#a08040", "#00ff00");
    let config = Config::parse_mem(&config).unwrap();
    is_redraw_queued(f.niri(), &output);
    f.niri_state().reload_config(Ok(config));
    assert!(is_redraw_queued(f.niri(), &output));
    assert_backdrop(&mut f, rgb(0, 255, 0));
    f.add_output(2, (1920, 1080));
    let second = f.niri_output(2);
    f.niri().update_render_elements(None);
    let color = f.niri().output_state[&second].backdrop_buffer.color();
    assert_eq!(color, Color32F::from([1., 1., 1., 1.]));

    f.niri().layout.close_overview();
    f.niri_complete_animations();
    assert_backdrop(&mut f, background);
    f.niri().update_render_elements(None);
    let color = f.niri().output_state[&second].backdrop_buffer.color();
    assert_eq!(color, Color32F::from([0., 0., 0., 1.]));
}

#[test]
fn backdrop_behind_a_transparent_background_keeps_its_color() {
    let config = r##"
        layout { background-color "transparent"; }
        overview { backdrop-color "#0000ff"; }
    "##;
    let mut f = Fixture::with_config(Config::parse_mem(config).unwrap());
    f.add_output(1, (1920, 1080));
    assert_backdrop(&mut f, [0., 0., 1.]);
    open_overview_to(&mut f, 0.5);
    assert_backdrop(&mut f, [0., 0., 1.]);
}

#[test]
fn egl_backdrop_makes_no_stripe_in_a_workspace_switch() {
    let config = r##"
        layout { background-color "#204060"; }
        overview { backdrop-color "#ffffff"; }
        workspace "one"
        hotkey-overlay { skip-at-startup; }
    "##;
    let mut f = Fixture::with_config(Config::parse_mem(config).unwrap());
    f.niri_state().backend.headless().add_renderer().unwrap();
    f.add_output(1, (1920, 1080));
    let output = f.niri_output(1);
    let colors = |f: &mut Fixture| {
        f.niri().update_render_elements(None);
        let State { backend, niri, .. } = f.niri_state();
        let render = |renderer: &mut GlesRenderer| {
            let ctx = RenderCtx {
                renderer,
                target: RenderTarget::Output,
                xray: None,
            };
            let elements = niri.render_to_vec(ctx, &output, false);
            let pixels = render_to_vec(
                renderer,
                Size::from((1920, 1080)),
                Scale::from(1.),
                Transform::Normal,
                Fourcc::Abgr8888,
                elements.iter().rev(),
            );
            let mut colors: Vec<_> = pixels
                .unwrap()
                .chunks_exact(4)
                .map(|x| [x[0], x[1], x[2]])
                .collect();
            colors.sort();
            colors.dedup();
            colors
        };
        backend.headless().with_primary_renderer(render).unwrap()
    };
    let background = [0x20, 0x40, 0x60];
    assert_eq!(colors(&mut f), [background]);

    // Half way, with the gap in the middle of the screen.
    let layout = &mut f.niri().layout;
    layout.workspace_switch_gesture_begin(&output, true);
    layout.workspace_switch_gesture_update(150., Duration::ZERO, true);
    let mon = layout.monitor_for_output(&output).unwrap();
    assert_eq!(mon.workspaces_with_render_geo().count(), 2);
    assert_eq!(colors(&mut f), [background]);
}
