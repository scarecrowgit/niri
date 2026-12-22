//! ashd: the overview zoom that fits the workspaces and strips of its monitor.

use approx::assert_abs_diff_eq;
use niri_config::animations::{Curve, EasingParams, Kind};

use super::*;

/// The zoom at which two and three workspaces fill the height (each with its gap, 0.1 of it).
const TWO_ROWS: f64 = 1. / 2.2;
const THREE_ROWS: f64 = 1. / 3.3;
/// The zoom at which a strip of three [`wide_window`]s fits: the gaps between them are 16.
const THREE_COLUMNS: f64 = 1280. / (3. * 1280. + 2. * 16.);

/// Everything the tests here look at moves linearly for a second.
fn options() -> Options {
    let linear = Kind::Easing(EasingParams {
        duration_ms: 1000,
        curve: Curve::Linear,
    });
    let mut options = Options::default();
    options.animations.overview_open_close.0.kind = linear;
    options.animations.workspace_switch.0.kind = linear;
    options
}

fn window(id: usize) -> Op {
    Op::AddWindow {
        params: TestWindowParams::new(id),
    }
}

/// A window as wide as the output.
fn wide_window(id: usize) -> Op {
    Op::AddWindow {
        params: TestWindowParams {
            bbox: Rectangle::from_size(Size::from((1280, 200))),
            ..TestWindowParams::new(id)
        },
    }
}

/// Windows with these ids on output `n`, each on a workspace of its own. The first one is the
/// active one afterwards.
fn output_with_windows(n: usize, ids: impl IntoIterator<Item = usize>) -> Vec<Op> {
    let mut ops = vec![Op::AddOutput(n), Op::FocusOutput(n)];
    for id in ids {
        ops.extend([window(id), Op::FocusWorkspaceDown]);
    }
    ops.extend([Op::FocusWorkspace(0), Op::CompleteAnimations]);
    ops
}

fn output(layout: &Layout<TestWindow>, n: usize) -> Output {
    let name = format!("output{n}");
    let output = layout.outputs().find(|o| o.name() == name);
    output.unwrap().clone()
}

fn monitor(layout: &Layout<TestWindow>, n: usize) -> &Monitor<TestWindow> {
    layout.monitor_for_output(&output(layout, n)).unwrap()
}

#[track_caller]
fn assert_zoom(layout: &Layout<TestWindow>, n: usize, zoom: f64) {
    assert_abs_diff_eq!(monitor(layout, n).overview_zoom(), zoom, epsilon = 1e-9);
}

/// The middle of a window on output `n`, where it is drawn now.
fn window_center(layout: &Layout<TestWindow>, n: usize, id: usize) -> Point<f64, Logical> {
    let mon = monitor(layout, n);
    let zoom = mon.overview_zoom();
    mon.workspaces_with_render_geo()
        .find_map(|(ws, geo)| {
            let mut tiles = ws.tiles_with_render_positions();
            let (tile, pos, _) = tiles.find(|(tile, _, _)| *tile.window().id() == id)?;
            let center = pos + tile.window_loc() + tile.window_size().to_point().downscale(2.);
            Some(geo.loc + center.upscale(zoom))
        })
        .unwrap()
}

fn drag_begin(n: usize, id: usize, pos: Point<f64, Logical>) -> Op {
    Op::InteractiveMoveBegin {
        window: id,
        output_idx: n,
        px: pos.x,
        py: pos.y,
    }
}

fn drag_to(n: usize, id: usize, pos: Point<f64, Logical>) -> Op {
    Op::InteractiveMoveUpdate {
        window: id,
        dx: 1000.,
        dy: 0.,
        output_idx: n,
        px: pos.x,
        py: pos.y,
    }
}

#[test]
fn overview_zoom_changes_without_a_jump() {
    let mut layout = check_ops_with_options(options(), output_with_windows(1, [1]));
    check_ops_on_layout(&mut layout, [Op::ToggleOverview, Op::CompleteAnimations]);
    assert_zoom(&layout, 1, TWO_ROWS);
    assert!(!layout.are_animations_ongoing(None));

    // A window on the empty workspace makes it the second one, with a new empty third.
    check_ops_on_layout(
        &mut layout,
        [Op::FocusWorkspaceDown, Op::CompleteAnimations, window(2)],
    );
    assert_zoom(&layout, 1, TWO_ROWS);
    check_ops_on_layout(&mut layout, [Op::AdvanceAnimations { msec_delta: 0 }]);
    assert_zoom(&layout, 1, TWO_ROWS);

    check_ops_on_layout(&mut layout, [Op::AdvanceAnimations { msec_delta: 500 }]);
    assert_zoom(&layout, 1, (TWO_ROWS + THREE_ROWS) / 2.);
    // Nothing else moves by now, so it is the zoom that keeps the frames coming.
    check_ops_on_layout(&mut layout, [Op::AdvanceAnimations { msec_delta: 490 }]);
    assert!(monitor(&layout, 1).are_animations_ongoing());

    check_ops_on_layout(&mut layout, [Op::CompleteAnimations]);
    assert_zoom(&layout, 1, THREE_ROWS);
    assert!(!layout.are_animations_ongoing(None));

    // And back when the window closes.
    check_ops_on_layout(&mut layout, [Op::CloseWindow(2), Op::FocusWorkspaceUp]);
    assert_zoom(&layout, 1, THREE_ROWS);
    check_ops_on_layout(&mut layout, [Op::CompleteAnimations]);
    assert_zoom(&layout, 1, TWO_ROWS);
}

#[test]
fn overview_zoom_changes_at_once_without_animations() {
    let mut options = options();
    options.animations.overview_open_close.0.off = true;
    let mut layout = check_ops_with_options(options, output_with_windows(1, [1]));
    let now = Op::AdvanceAnimations { msec_delta: 0 };
    check_ops_on_layout(&mut layout, [Op::ToggleOverview, now.clone()]);
    assert_zoom(&layout, 1, TWO_ROWS);

    check_ops_on_layout(&mut layout, [Op::FocusWorkspaceDown, window(2), now]);
    assert_zoom(&layout, 1, THREE_ROWS);
}

#[test]
fn overview_zoom_is_per_monitor() {
    let mut ops = output_with_windows(1, []);
    ops.extend(output_with_windows(2, [1, 2, 3, 4]));
    ops.extend([Op::ToggleOverview, Op::CompleteAnimations]);

    let mut layout = check_ops_with_options(options(), ops.clone());
    assert_zoom(&layout, 1, TWO_ROWS);
    assert_zoom(&layout, 2, THREE_ROWS);

    // The other output keeps its zoom.
    check_ops_on_layout(&mut layout, [Op::RemoveOutput(1)]);
    assert_zoom(&layout, 2, THREE_ROWS);
    check_ops_on_layout(&mut layout, [Op::AdvanceAnimations { msec_delta: 100 }]);
    assert_zoom(&layout, 2, THREE_ROWS);

    // A new one has the right zoom from the start.
    check_ops_on_layout(&mut layout, [Op::AddOutput(3)]);
    assert_zoom(&layout, 3, TWO_ROWS);
    assert_zoom(&layout, 2, THREE_ROWS);

    // The one that takes over the workspaces of a removed output gets there smoothly.
    let mut layout = check_ops_with_options(options(), ops);
    check_ops_on_layout(
        &mut layout,
        [Op::RemoveOutput(2), Op::AdvanceAnimations { msec_delta: 0 }],
    );
    assert_zoom(&layout, 1, TWO_ROWS);
    check_ops_on_layout(&mut layout, [Op::CompleteAnimations]);
    assert_zoom(&layout, 1, THREE_ROWS);
}

#[test]
fn overview_zoom_survives_all_outputs_going_away() {
    let mut layout = check_ops_with_options(options(), output_with_windows(1, [1, 2]));
    check_ops_on_layout(
        &mut layout,
        [
            Op::ToggleOverview,
            Op::CompleteAnimations,
            Op::RemoveOutput(1),
            Op::AdvanceAnimations { msec_delta: 100 },
            Op::AddOutput(2),
        ],
    );
    assert_zoom(&layout, 2, THREE_ROWS);
}

#[test]
fn overview_zoom_fits_the_widest_strip() {
    let ops = [Op::AddOutput(1), wide_window(1), wide_window(2)];
    let mut layout = check_ops_with_options(options(), ops);
    check_ops_on_layout(&mut layout, [Op::ToggleOverview, Op::CompleteAnimations]);
    assert_zoom(&layout, 1, TWO_ROWS);

    check_ops_on_layout(&mut layout, [wide_window(3), Op::CompleteAnimations]);
    assert_zoom(&layout, 1, THREE_COLUMNS);

    // The strip on another workspace still counts.
    check_ops_on_layout(
        &mut layout,
        [Op::FocusWorkspaceDown, Op::CompleteAnimations],
    );
    assert_zoom(&layout, 1, THREE_COLUMNS);

    // A canvas is one screen wide.
    check_ops_on_layout(
        &mut layout,
        [
            Op::FocusWorkspaceUp,
            Op::ToggleWorkspaceMode,
            Op::CompleteAnimations,
        ],
    );
    assert_zoom(&layout, 1, TWO_ROWS);
}

#[test]
fn overview_zoom_fits_from_the_first_frame_of_opening() {
    // Nothing advanced the animations since the windows opened.
    let ops = [
        Op::AddOutput(1),
        window(1),
        Op::FocusWorkspaceDown,
        window(2),
    ];
    let half_open = 1. - 0.5 * (1. - THREE_ROWS);

    // By the key.
    let mut layout = check_ops_with_options(options(), ops.clone());
    check_ops_on_layout(
        &mut layout,
        [
            Op::ToggleOverview,
            Op::AdvanceAnimations { msec_delta: 500 },
        ],
    );
    assert_zoom(&layout, 1, half_open);

    // By the gesture.
    let mut layout = check_ops_with_options(options(), ops);
    check_ops_on_layout(
        &mut layout,
        [
            Op::OverviewGestureBegin,
            Op::OverviewGestureUpdate {
                delta: 150.,
                timestamp: Duration::from_millis(10),
            },
        ],
    );
    assert_zoom(&layout, 1, half_open);
}

#[test]
fn overview_zoom_is_frozen_during_a_drag() {
    // Two outputs with a strip of three wide columns each.
    let mut layout = check_ops_with_options(
        options(),
        [
            Op::AddOutput(1),
            wide_window(1),
            wide_window(2),
            wide_window(3),
            Op::AddOutput(2),
            Op::FocusOutput(2),
            wide_window(4),
            wide_window(5),
            wide_window(6),
            Op::ToggleOverview,
            Op::CompleteAnimations,
        ],
    );
    assert_zoom(&layout, 1, THREE_COLUMNS);
    assert_zoom(&layout, 2, THREE_COLUMNS);

    // Both strips lose a column, one of them the dragged window, but the zoom stays.
    let from = window_center(&layout, 1, 3);
    let second_workspace = Point::from((640., 360. + 792. * THREE_COLUMNS));
    check_ops_on_layout(
        &mut layout,
        [
            drag_begin(1, 3, from),
            drag_to(1, 3, second_workspace),
            Op::CloseWindow(6),
            Op::CompleteAnimations,
        ],
    );
    assert!(layout.interactive_move.as_ref().unwrap().moving().is_some());
    assert_zoom(&layout, 1, THREE_COLUMNS);
    assert_zoom(&layout, 2, THREE_COLUMNS);

    // Dropped on the second workspace, so there are three now.
    check_ops_on_layout(
        &mut layout,
        [
            Op::InteractiveMoveEnd { window: 3 },
            Op::AdvanceAnimations { msec_delta: 0 },
        ],
    );
    assert_zoom(&layout, 1, THREE_COLUMNS);
    assert_zoom(&layout, 2, THREE_COLUMNS);
    check_ops_on_layout(&mut layout, [Op::CompleteAnimations]);
    assert_zoom(&layout, 1, THREE_ROWS);
    assert_zoom(&layout, 2, TWO_ROWS);
}

#[test]
fn overview_zoom_of_a_dragged_window_is_that_of_its_output() {
    let mut ops = output_with_windows(2, []);
    ops.extend(output_with_windows(1, [1, 2]));
    ops.extend([Op::ToggleOverview, Op::CompleteAnimations]);
    let mut layout = check_ops_with_options(options(), ops);

    // Whether the window is drawn exactly around the pointer that holds it in the middle.
    let assert_around_pointer = |layout: &Layout<TestWindow>, n, pos, zoom: f64| {
        let half = 100. / 2. * zoom;
        let output = output(layout, n);
        for (dx, inside) in [
            (0., true),
            (half - 2., true),
            (2. - half, true),
            (half + 2., false),
            (-half - 2., false),
        ] {
            let pos = pos + Point::from((dx, 0.));
            let hit = layout.interactive_moved_window_under(&output, pos);
            assert_eq!(hit.is_some(), inside, "output {n}, {dx} from the pointer");
        }
    };

    let from = window_center(&layout, 1, 2);
    let there = Point::from((640., 360.));
    check_ops_on_layout(
        &mut layout,
        [
            drag_begin(1, 2, from),
            drag_to(1, 2, from),
            Op::CompleteAnimations,
        ],
    );
    assert_around_pointer(&layout, 1, from, THREE_ROWS);

    check_ops_on_layout(
        &mut layout,
        [drag_to(2, 2, there), Op::UpdateRenderElements],
    );
    assert_around_pointer(&layout, 2, there, TWO_ROWS);

    check_ops_on_layout(
        &mut layout,
        [Op::InteractiveMoveEnd { window: 2 }, Op::CompleteAnimations],
    );
    assert!(monitor(&layout, 2).has_window(&2));

    // The output it is over is unplugged in the middle of a drag.
    let from = window_center(&layout, 2, 2);
    check_ops_on_layout(
        &mut layout,
        [
            drag_begin(2, 2, from),
            drag_to(2, 2, from),
            Op::RemoveOutput(2),
            Op::UpdateRenderElements,
            Op::AdvanceAnimations { msec_delta: 100 },
            drag_to(1, 2, there),
            Op::InteractiveMoveEnd { window: 2 },
            Op::CompleteAnimations,
        ],
    );
    assert!(monitor(&layout, 1).has_window(&2));
}

#[test]
fn overview_zoom_scales_a_scroll_on_its_own_monitor() {
    let mut ops = output_with_windows(1, [1, 2]);
    ops.extend(output_with_windows(2, [3]));
    ops.extend([Op::ToggleOverview, Op::CompleteAnimations]);
    let mut layout = check_ops_with_options(options(), ops);

    for (n, zoom) in [(1, THREE_ROWS), (2, TWO_ROWS)] {
        let view_pos = |layout: &Layout<TestWindow>| {
            let mon = monitor(layout, n);
            mon.workspaces[0].scrolling().view_pos()
        };
        let before = view_pos(&layout);
        check_ops_on_layout(
            &mut layout,
            [
                Op::ViewOffsetGestureBegin {
                    output_idx: n,
                    workspace_idx: Some(0),
                    is_touchpad: false,
                },
                Op::ViewOffsetGestureUpdate {
                    delta: 10.,
                    timestamp: Duration::from_millis(10),
                    is_touchpad: false,
                },
            ],
        );
        // The strip moves on the screen exactly as far as the finger.
        assert_abs_diff_eq!((view_pos(&layout) - before) * zoom, 10., epsilon = 1e-6);
        check_ops_on_layout(
            &mut layout,
            [
                Op::ViewOffsetGestureEnd {
                    is_touchpad: Some(false),
                },
                Op::CompleteAnimations,
            ],
        );
    }
}

#[test]
fn overview_zoom_change_does_not_jump_while_closing_to_a_workspace() {
    let mut layout = check_ops_with_options(options(), output_with_windows(1, [1]));
    check_ops_on_layout(
        &mut layout,
        [
            Op::ToggleOverview,
            Op::FocusWorkspaceDown,
            Op::CompleteAnimations,
            window(2),
            // The zoom is half way to its new target.
            Op::AdvanceAnimations { msec_delta: 0 },
            Op::AdvanceAnimations { msec_delta: 500 },
        ],
    );

    let ws_y = |layout: &Layout<TestWindow>| {
        let mon = monitor(layout, 1);
        mon.workspaces_render_geo().next().unwrap().loc.y
    };
    let start = ws_y(&layout);
    layout.toggle_overview_to_workspace(0);
    assert_abs_diff_eq!(ws_y(&layout), start, epsilon = 1.);

    let mut last = start;
    for step in 0..100 {
        if step == 25 {
            // Another target in the middle of closing.
            check_ops_on_layout(&mut layout, [Op::CloseWindow(2)]);
        }
        check_ops_on_layout(&mut layout, [Op::AdvanceAnimations { msec_delta: 20 }]);
        let y = ws_y(&layout);
        assert!(
            (y - last).abs() < 15.,
            "jump from {last} to {y}, step {step}"
        );
        last = y;
    }
    assert_eq!(last, 0.);
}
