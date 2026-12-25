//! ashd: the overview zoom that fits the workspaces and strips of its monitor, and the neighbours
//! that part around the place where a dragged window would be dropped, the workspace labels and the
//! highlight.

use approx::assert_abs_diff_eq;
use niri_config::animations::{Curve, EasingParams, Kind};

use super::monitor::{InsertPosition, InsertWorkspace};
use super::overview_ext::{COLUMN_PART, DIMMED_ALPHA, WS_PART};
use super::*;

mod in_rows;
mod ring;
mod row;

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
    options.animations.window_movement.0.kind = linear;
    options.animations.horizontal_view_movement.0.kind = linear;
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

fn advance(layout: &mut Layout<TestWindow>, msec_delta: i32) {
    check_ops_on_layout(layout, [Op::AdvanceAnimations { msec_delta }]);
}

fn finish_animations(layout: &mut Layout<TestWindow>) {
    check_ops_on_layout(layout, [Op::CompleteAnimations]);
}

/// Three workspaces with a window each (1, 2, 3) and the empty one on output 1, with the overview
/// open.
fn three_workspaces(options: Options) -> Layout<TestWindow> {
    let mut layout = check_ops_with_options(options, output_with_windows(1, [1, 2, 3]));
    check_ops_on_layout(&mut layout, [Op::ToggleOverview, Op::CompleteAnimations]);
    layout
}

/// A strip of three windows (1, 2, 3) on the first workspace, two others (4, 5) on the second one,
/// with the overview open.
fn strip_of_three(options: Options) -> Layout<TestWindow> {
    let mut ops = vec![Op::AddOutput(1), window(1), window(2), window(3)];
    ops.extend([
        Op::FocusWorkspaceDown,
        window(4),
        window(5),
        Op::FocusWorkspace(0),
        Op::CompleteAnimations,
        Op::ToggleOverview,
        Op::CompleteAnimations,
    ]);
    check_ops_with_options(options, ops)
}

/// Starts to drag a window of output 1 and takes it to `to` there.
fn drag(layout: &mut Layout<TestWindow>, id: usize, to: Point<f64, Logical>) {
    let from = window_center(layout, 1, id);
    check_ops_on_layout(layout, [drag_begin(1, id, from), drag_to(1, id, to)]);
    assert!(layout.interactive_move.as_ref().unwrap().moving().is_some());
}

/// Tops of the workspaces of output 1, and where the one after the last would be.
fn ws_tops(layout: &Layout<TestWindow>) -> Vec<f64> {
    let geo = monitor(layout, 1).workspaces_render_geo();
    geo.map(|geo| geo.loc.y).collect()
}

fn ws_height(layout: &Layout<TestWindow>) -> f64 {
    let mut geo = monitor(layout, 1).workspaces_render_geo();
    geo.next().unwrap().size.h
}

/// The middle of the gap above a workspace of output 1 that has one above it.
fn ws_gap(layout: &Layout<TestWindow>, idx: usize) -> Point<f64, Logical> {
    let tops = ws_tops(layout);
    let top = tops[idx - 1] + ws_height(layout);
    Point::from((640., (top + tops[idx]) / 2.))
}

fn insert_workspace(layout: &Layout<TestWindow>, pos: Point<f64, Logical>) -> InsertWorkspace {
    monitor(layout, 1).insert_position(pos).0
}

/// X of the tiles 1, 2 and 3 of the first workspace in its own pixels, as drawn.
fn column_xs(layout: &Layout<TestWindow>) -> [f64; 3] {
    let ws = &monitor(layout, 1).workspaces[0];
    [1, 2, 3].map(|id| {
        let mut tiles = ws.tiles_with_render_positions();
        let (_, pos, _) = tiles.find(|(t, _, _)| *t.window().id() == id).unwrap();
        pos.x
    })
}

/// A point over the left (or right, for 3) edge of the column `idx` of the first workspace: in
/// workspace pixels and on the output.
fn column_gap(
    layout: &Layout<TestWindow>,
    idx: usize,
) -> (Point<f64, Logical>, Point<f64, Logical>) {
    let mon = monitor(layout, 1);
    let xs = column_xs(layout);
    let width = xs[1] - xs[0];
    let gaps = layout.options.layout.gaps;
    let pos = Point::from((xs[0] + width * idx as f64 - gaps / 2., 100.));
    let geo = mon.workspaces_render_geo().next().unwrap();
    (pos, geo.loc + pos.upscale(mon.overview_zoom()))
}

fn insert_column(layout: &Layout<TestWindow>, pos: Point<f64, Logical>) -> InsertPosition {
    monitor(layout, 1).workspaces[0].scrolling_insert_position(pos)
}

#[track_caller]
fn assert_moved(now: &[f64], before: &[f64], by: &[f64]) {
    for ((now, before), by) in now.iter().zip(before).zip(by) {
        // They are rounded to pixels.
        assert_abs_diff_eq!(now - before, by, epsilon = 1.);
    }
}

#[test]
fn workspaces_part_at_the_gap() {
    let mut layout = three_workspaces(options());
    let before = ws_tops(&layout);
    let half = ws_height(&layout) * WS_PART / 2.;

    let gap = ws_gap(&layout, 1);
    drag(&mut layout, 2, gap);
    assert_eq!(insert_workspace(&layout, gap), InsertWorkspace::NewAt(1));
    advance(&mut layout, 0);
    assert_eq!(ws_tops(&layout), before);

    advance(&mut layout, 500);
    let (q, h) = (half / 2., half);
    assert_moved(&ws_tops(&layout), &before, &[-q, q, q, q, q]);
    assert!(monitor(&layout, 1).are_animations_ongoing());
    finish_animations(&mut layout);
    assert_moved(&ws_tops(&layout), &before, &[-h, h, h, h, h]);
    assert!(!monitor(&layout, 1).are_animations_ongoing());
    assert_eq!(insert_workspace(&layout, gap), InsertWorkspace::NewAt(1));

    // The highlight fills the opened gap.
    let hint = monitor(&layout, 1).insert_hint_between(1);
    let tops = ws_tops(&layout);
    let (top, bottom) = (tops[0] + ws_height(&layout), tops[1]);
    let margin = hint.loc.y - top;
    assert!(margin > 0. && margin < 5., "{margin}");
    assert_abs_diff_eq!(bottom - (hint.loc.y + hint.size.h), margin, epsilon = 1.);
}

#[test]
fn workspaces_part_above_the_first_and_below_the_last() {
    let mut layout = three_workspaces(options());
    let before = ws_tops(&layout);
    let h = ws_height(&layout) * WS_PART / 2.;

    let above = Point::from((640., before[0] - 10.));
    drag(&mut layout, 2, above);
    advance(&mut layout, 0);
    finish_animations(&mut layout);
    assert_moved(&ws_tops(&layout), &before, &[h; 5]);
    assert_eq!(insert_workspace(&layout, above), InsertWorkspace::NewAt(0));
    let hint = monitor(&layout, 1).insert_hint_between(0);
    assert!(hint.loc.y < above.y && above.y < hint.loc.y + hint.size.h);

    // Scroll to the last workspace, with the window over nothing that parts.
    let layout = &mut three_workspaces(options());
    check_ops_on_layout(layout, [Op::FocusWorkspace(3), Op::CompleteAnimations]);
    let before = ws_tops(layout);
    let below = Point::from((640., before[3] + ws_height(layout) + 10.));
    drag(layout, 3, below);
    advance(layout, 0);
    finish_animations(layout);
    assert_moved(&ws_tops(layout), &before, &[-h, -h, -h, -h, h]);
    assert_eq!(insert_workspace(layout, below), InsertWorkspace::NewAt(4));
    let hint = monitor(layout, 1).insert_hint_between(4);
    assert!(hint.loc.y < below.y && below.y < hint.loc.y + hint.size.h);
}

#[test]
fn columns_part_at_the_insert_position() {
    let mut layout = strip_of_three(options());
    let before = column_xs(&layout);
    let (pos, on_output) = column_gap(&layout, 1);
    assert_eq!(insert_column(&layout, pos), InsertPosition::NewColumn(1));
    let ws = |layout: &Layout<TestWindow>| {
        let tops = ws_tops(layout);
        (tops[1] - tops[0], tops[0])
    };
    let ws_before = ws(&layout);

    drag(&mut layout, 4, on_output);
    advance(&mut layout, 0);
    assert_eq!(column_xs(&layout), before);
    advance(&mut layout, 500);
    let (q, p) = (COLUMN_PART / 2., COLUMN_PART);
    assert_moved(&column_xs(&layout), &before, &[-q, q, q]);
    assert!(monitor(&layout, 1).are_animations_ongoing());
    finish_animations(&mut layout);
    assert_moved(&column_xs(&layout), &before, &[-p, p, p]);
    assert!(!monitor(&layout, 1).are_animations_ongoing());
    assert_eq!(insert_column(&layout, pos), InsertPosition::NewColumn(1));
    assert_eq!(ws(&layout), ws_before);

    // The highlight is in the gap.
    let scrolling = monitor(&layout, 1).workspaces[0].scrolling();
    let hint = |idx| {
        let area = scrolling.insert_hint_area(InsertPosition::NewColumn(idx));
        area.unwrap()
    };
    assert_abs_diff_eq!(hint(1).loc.x + hint(1).size.w / 2., pos.x, epsilon = 1.);
}

#[test]
fn columns_part_at_the_ends_of_the_strip() {
    for (idx, by, side) in [(0, COLUMN_PART, 1.), (3, -COLUMN_PART, -1.)] {
        let mut layout = strip_of_three(options());
        let before = column_xs(&layout);
        let (pos, on_output) = column_gap(&layout, idx);
        let ws = &monitor(&layout, 1).workspaces[0];
        let position = InsertPosition::NewColumn(idx);
        let hint_before = ws.insert_hint_area(position).unwrap().loc.x;

        drag(&mut layout, 4, on_output);
        advance(&mut layout, 0);
        finish_animations(&mut layout);
        assert_moved(&column_xs(&layout), &before, &[by; 3]);
        assert_eq!(insert_column(&layout, pos), position);

        // The highlight keeps its distance to the column next to it.
        let ws = &monitor(&layout, 1).workspaces[0];
        let hint = ws.insert_hint_area(position).unwrap().loc.x;
        assert_abs_diff_eq!(hint - hint_before, side * COLUMN_PART, epsilon = 1.);
    }
}

#[test]
fn only_a_new_column_parts_columns() {
    // Into a column.
    let mut layout = strip_of_three(options());
    let before = column_xs(&layout);
    let to = window_center(&layout, 1, 2) - Point::from((0., 100. * THREE_ROWS));
    drag(&mut layout, 4, to);
    advance(&mut layout, 0);
    finish_animations(&mut layout);
    let hint = monitor(&layout, 1).insert_hint.as_ref().unwrap();
    assert_eq!(hint.position, InsertPosition::InColumn(1, 0));
    assert_eq!(column_xs(&layout), before);

    // A floating window.
    let mut layout = strip_of_three(options());
    check_ops_on_layout(
        &mut layout,
        [
            Op::ToggleWindowFloating { id: Some(4) },
            Op::CompleteAnimations,
        ],
    );
    let (_, on_output) = column_gap(&layout, 1);
    drag(&mut layout, 4, on_output);
    advance(&mut layout, 0);
    finish_animations(&mut layout);
    assert_eq!(column_xs(&layout), before);

    // Onto a canvas.
    let mut layout = strip_of_three(options());
    check_ops_on_layout(
        &mut layout,
        [Op::ToggleWorkspaceMode, Op::CompleteAnimations],
    );
    let before = column_xs(&layout);
    drag(&mut layout, 4, on_output);
    advance(&mut layout, 0);
    finish_animations(&mut layout);
    assert_eq!(column_xs(&layout), before);
}

#[test]
fn nothing_parts_outside_the_overview() {
    let mut layout = strip_of_three(options());
    check_ops_on_layout(&mut layout, [Op::ToggleOverview, Op::CompleteAnimations]);
    let before = column_xs(&layout);
    let from = window_center(&layout, 1, 3);
    check_ops_on_layout(
        &mut layout,
        [
            drag_begin(1, 3, from),
            drag_to(1, 3, (before[1] - 8., 100.).into()),
            Op::AdvanceAnimations { msec_delta: 0 },
            Op::CompleteAnimations,
            Op::UpdateRenderElements,
        ],
    );
    let hint = monitor(&layout, 1).insert_hint.as_ref().unwrap();
    assert_eq!(hint.position, InsertPosition::NewColumn(1));
    let ws = &monitor(&layout, 1).workspaces[0];
    let xs = ws.tiles_with_render_positions().map(|(_, pos, _)| pos.x);
    for x in xs {
        assert!(before[..2].contains(&x), "{x}, {before:?}");
    }
}

#[test]
fn closing_the_overview_closes_the_parting() {
    let mut layout = three_workspaces(options());
    let gap = ws_gap(&layout, 1);
    drag(&mut layout, 2, gap);
    advance(&mut layout, 0);
    finish_animations(&mut layout);

    let mut last = ws_tops(&layout);
    check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
    for _ in 0..110 {
        advance(&mut layout, 10);
        let now = ws_tops(&layout);
        assert!((now[0] - last[0]).abs() < 20., "{now:?} after {last:?}");
        last = now;
    }
    assert_eq!(last[0], 0.);
    assert_eq!(last[1], 792.);
}

#[test]
fn parting_closes_when_the_drag_ends() {
    let mut layout = three_workspaces(options());
    let before = ws_tops(&layout);
    let h = ws_height(&layout) * WS_PART / 2.;
    let gap = ws_gap(&layout, 1);
    for end in [
        // The dragged window closes, or has moved over a workspace.
        Op::CloseWindow(1),
        drag_to(1, 1, window_center(&layout, 1, 2)),
    ] {
        let mut layout = three_workspaces(options());
        drag(&mut layout, 1, gap);
        advance(&mut layout, 0);
        finish_animations(&mut layout);
        assert_moved(&ws_tops(&layout), &before, &[-h, h, h, h, h]);

        check_ops_on_layout(&mut layout, [end]);
        advance(&mut layout, 0);
        assert_moved(&ws_tops(&layout), &before, &[-h, h, h, h, h]);
        advance(&mut layout, 500);
        assert_moved(&ws_tops(&layout)[..1], &before, &[-h / 2.]);
        advance(&mut layout, 500);
        assert_eq!(ws_tops(&layout), before);
    }

    // A drop: the new workspace is in the row with the others.
    drag(&mut layout, 2, gap);
    advance(&mut layout, 0);
    finish_animations(&mut layout);
    check_ops_on_layout(&mut layout, [Op::InteractiveMoveEnd { window: 2 }]);
    for _ in 0..21 {
        advance(&mut layout, 100);
    }
    let row = before[1] - before[0];
    for tops in ws_tops(&layout).windows(2) {
        assert_abs_diff_eq!(tops[1] - tops[0], row, epsilon = 1.);
    }
    assert!(!layout.are_animations_ongoing(None));

    // Columns.
    for end in [Op::CloseWindow(4), Op::InteractiveMoveEnd { window: 4 }] {
        let mut layout = strip_of_three(options());
        let before = column_xs(&layout);
        let (_, on_output) = column_gap(&layout, 1);
        drag(&mut layout, 4, on_output);
        advance(&mut layout, 0);
        finish_animations(&mut layout);
        assert_abs_diff_eq!(column_xs(&layout)[2] - before[2], COLUMN_PART, epsilon = 1.);
        check_ops_on_layout(&mut layout, [end.clone()]);
        for _ in 0..21 {
            advance(&mut layout, 100);
        }
        let xs = column_xs(&layout);
        let width = before[1] - before[0];
        if matches!(end, Op::CloseWindow(_)) {
            assert_eq!(xs, before);
        } else {
            // The dropped one is between the first two.
            assert_abs_diff_eq!(xs[1] - xs[0], 2. * width, epsilon = 1.);
            assert_abs_diff_eq!(xs[2] - xs[1], width, epsilon = 1.);
        }
        assert!(!layout.are_animations_ongoing(None));
    }
}

#[test]
fn parting_applies_at_once_without_animations() {
    let mut options = options();
    options.animations.window_movement.0.off = true;

    let mut layout = three_workspaces(options.clone());
    let before = ws_tops(&layout);
    let h = ws_height(&layout) * WS_PART / 2.;
    let gap = ws_gap(&layout, 1);
    drag(&mut layout, 2, gap);
    advance(&mut layout, 0);
    assert_moved(&ws_tops(&layout), &before, &[-h, h, h, h, h]);
    check_ops_on_layout(&mut layout, [Op::CloseWindow(2)]);
    advance(&mut layout, 0);
    assert_eq!(ws_tops(&layout), before);

    let mut layout = strip_of_three(options);
    let before = column_xs(&layout);
    let (_, on_output) = column_gap(&layout, 1);
    drag(&mut layout, 4, on_output);
    advance(&mut layout, 0);
    let p = COLUMN_PART;
    assert_moved(&column_xs(&layout), &before, &[-p, p, p]);
}

/// The options with springs, as they are by default.
fn springs() -> Options {
    Options::default()
}

#[test]
fn parting_does_not_flip_the_drop_place_of_a_pointer_at_rest() {
    for options in [options(), springs()] {
        // With the first and the last one active, away from the edges that scroll.
        let places = [0, 3].map(|active| (60..=660).map(move |y| (active, y)));
        for (active, y) in places.into_iter().flatten() {
            let mut layout = three_workspaces(options.clone());
            check_ops_on_layout(
                &mut layout,
                [Op::FocusWorkspace(active), Op::CompleteAnimations],
            );
            let pos = Point::from((640., f64::from(y)));
            drag(&mut layout, 2, pos);
            let place = insert_workspace(&layout, pos);
            for frame in 0..130 {
                advance(&mut layout, 10);
                assert_eq!(
                    insert_workspace(&layout, pos),
                    place,
                    "workspace {active}, y {y}, frame {frame}"
                );
            }
        }
    }
}

#[test]
fn parting_does_not_flip_the_drop_place_of_a_slow_pointer() {
    for options in [options(), springs()] {
        // How long the pointer stays at every pixel: from the parting following it at once to the
        // parting being far behind.
        for msec_delta in [3, 20, 300] {
            let mut layout = three_workspaces(options.clone());
            let from = window_center(&layout, 1, 1);
            drag(&mut layout, 1, from);

            // From the first workspace across the gap to the second one, and back.
            let bottom = window_center(&layout, 1, 2).y as i32;
            let down = from.y as i32..=bottom;
            let mut places = vec![insert_workspace(&layout, from)];
            for y in down.clone().chain(down.rev()) {
                let pos = Point::from((640., f64::from(y)));
                check_ops_on_layout(&mut layout, [drag_to(1, 1, pos)]);
                for _ in 0..3 {
                    let place = insert_workspace(&layout, pos);
                    if places.last() != Some(&place) {
                        places.push(place);
                    }
                    advance(&mut layout, msec_delta);
                }
            }

            let mon = monitor(&layout, 1);
            let ws = |idx: usize| InsertWorkspace::Existing(mon.workspaces[idx].id());
            let gap = InsertWorkspace::NewAt(1);
            assert_eq!(places, [ws(0), gap, ws(1), gap, ws(0)]);
        }
    }
}

#[test]
fn parting_moves_from_gap_to_gap_without_a_jump() {
    // Between workspaces, with the second one in the middle.
    let mut layout = three_workspaces(options());
    check_ops_on_layout(&mut layout, [Op::FocusWorkspace(1), Op::CompleteAnimations]);
    let before = ws_tops(&layout);
    let h = ws_height(&layout) * WS_PART / 2.;
    let (first, second) = (ws_gap(&layout, 1), ws_gap(&layout, 2));
    drag(&mut layout, 2, first);
    advance(&mut layout, 0);
    finish_animations(&mut layout);
    // The second gap is where the first one has pushed it.
    let second = second + Point::from((0., h));
    check_ops_on_layout(&mut layout, [drag_to(1, 2, second)]);
    advance(&mut layout, 0);
    assert_moved(&ws_tops(&layout), &before, &[-h, h, h, h, h]);
    advance(&mut layout, 500);
    assert_moved(&ws_tops(&layout), &before, &[-h, 0., h, h, h]);
    // Back half way.
    check_ops_on_layout(&mut layout, [drag_to(1, 2, first)]);
    advance(&mut layout, 0);
    assert_moved(&ws_tops(&layout), &before, &[-h, 0., h, h, h]);
    advance(&mut layout, 500);
    assert_moved(&ws_tops(&layout), &before, &[-h, h / 2., h, h, h]);
    advance(&mut layout, 500);
    assert_moved(&ws_tops(&layout), &before, &[-h, h, h, h, h]);

    // Between columns.
    let mut layout = strip_of_three(options());
    let before = column_xs(&layout);
    let (_, first) = column_gap(&layout, 1);
    let (_, second) = column_gap(&layout, 2);
    let p = COLUMN_PART;
    drag(&mut layout, 4, first);
    advance(&mut layout, 0);
    finish_animations(&mut layout);
    check_ops_on_layout(&mut layout, [drag_to(1, 4, second)]);
    advance(&mut layout, 0);
    assert_moved(&column_xs(&layout), &before, &[-p, p, p]);
    advance(&mut layout, 500);
    assert_moved(&column_xs(&layout), &before, &[-p, 0., p]);
    advance(&mut layout, 500);
    assert_moved(&column_xs(&layout), &before, &[-p, -p, p]);
}

/// Checks that values get from the first to the last ones without turning back and in small steps.
#[track_caller]
fn assert_smooth(frames: &[Vec<f64>], max_step: f64) {
    for idx in 0..frames[0].len() {
        let values: Vec<f64> = frames.iter().map(|frame| frame[idx]).collect();
        let direction = (values[values.len() - 1] - values[0]).signum();
        for (frame, pair) in values.windows(2).enumerate() {
            let step = pair[1] - pair[0];
            assert!(
                step.abs() <= max_step && step * direction >= -1.,
                "value {idx}: {} to {} at frame {frame}; from {} to {}",
                pair[0],
                pair[1],
                values[0],
                values[values.len() - 1],
            );
        }
    }
}

/// The centers of windows on output 1 where they are drawn, x and y.
fn centers(layout: &Layout<TestWindow>, ids: &[usize]) -> Vec<f64> {
    let centers = ids.iter().map(|id| window_center(layout, 1, *id));
    centers.flat_map(|pos| [pos.x, pos.y]).collect()
}

/// Linear animations and springs, with the longest way in pixels that something may go in 10 ms.
fn smooth_options() -> [(Options, f64); 2] {
    // A row of 241 px goes at most this far with the default spring.
    [(options(), 5.), (springs(), 30.)]
}

#[test]
fn neighbours_do_not_jump_on_a_drop_between_workspaces() {
    for (options, max_step) in smooth_options() {
        // Where the active workspace is decides which side makes room for the new one.
        for (active, gap_idx) in [(0, 0), (0, 1), (1, 1), (1, 2)] {
            let mut ops = vec![Op::AddOutput(1)];
            for id in 1..=4 {
                ops.extend([window(id), Op::FocusWorkspaceDown]);
            }
            // Window 5 is dragged and leaves window 1 behind.
            ops.extend([
                Op::FocusWorkspace(0),
                window(5),
                Op::FocusWorkspace(active),
                Op::ToggleOverview,
                Op::CompleteAnimations,
            ]);
            let mut layout = check_ops_with_options(options.clone(), ops);

            let gap = if gap_idx == 0 {
                Point::from((640., ws_tops(&layout)[0] - 10.))
            } else {
                ws_gap(&layout, gap_idx)
            };
            drag(&mut layout, 5, gap);
            advance(&mut layout, 0);
            finish_animations(&mut layout);

            // The last ones may be off screen, but they have a position.
            let position = |layout: &Layout<TestWindow>| {
                let mon = monitor(layout, 1);
                let geo = mon.workspaces_with_render_geo_cull(false);
                let tops =
                    geo.map(|(ws, geo)| (ws.windows().next().map(|win| *win.id()), geo.loc.y));
                let tops: Vec<_> = tops.collect();
                let top = |id| tops.iter().find(|(win, _)| *win == Some(id)).unwrap().1;
                [1, 2, 3, 4].map(top).to_vec()
            };
            let mut frames = vec![position(&layout)];
            let mut dropped = vec![vec![gap.x, gap.y]];

            check_ops_on_layout(&mut layout, [Op::InteractiveMoveEnd { window: 5 }]);
            // The event loop does this before it draws or reads the clock again.
            advance(&mut layout, 0);
            assert_eq!(monitor(&layout, 1).workspaces.len(), 6);
            for _ in 0..210 {
                frames.push(position(&layout));
                dropped.push(centers(&layout, &[5]));
                advance(&mut layout, 10);
            }
            assert_smooth(&frames, max_step);
            assert_smooth(&dropped, max_step);
            assert!(!layout.are_animations_ongoing(None));
        }
    }
}

#[test]
fn neighbours_do_not_jump_when_the_emptied_workspace_goes_away() {
    let mut layout = three_workspaces(options());
    let gap = ws_gap(&layout, 1);
    // The workspace of window 2 stays behind empty.
    drag(&mut layout, 2, gap);
    advance(&mut layout, 0);
    finish_animations(&mut layout);

    let position = |layout: &Layout<TestWindow>| {
        let mon = monitor(layout, 1);
        let geo = mon.workspaces_with_render_geo_cull(false);
        let has_3 = |ws: &Workspace<TestWindow>| ws.has_window(&3);
        let mut tops = geo.filter(|(ws, _)| has_3(ws)).map(|(_, geo)| geo.loc.y);
        tops.next().unwrap()
    };
    let mut last = position(&layout);
    check_ops_on_layout(&mut layout, [Op::InteractiveMoveEnd { window: 2 }]);
    for frame in 0..310 {
        let now = position(&layout);
        assert!((now - last).abs() <= 5., "{last} to {now}, frame {frame}");
        last = now;
        advance(&mut layout, 10);
    }
    // Window 1, 2, 3 and the empty workspace.
    assert_eq!(monitor(&layout, 1).workspaces.len(), 4);
    assert!(!layout.are_animations_ongoing(None));
}

#[test]
fn neighbours_do_not_jump_on_a_drop_between_columns() {
    for (options, max_step) in smooth_options() {
        for idx in 0..=3 {
            let mut layout = strip_of_three(options.clone());
            let (_, on_output) = column_gap(&layout, idx);
            drag(&mut layout, 4, on_output);
            advance(&mut layout, 0);
            finish_animations(&mut layout);

            let mut frames = vec![column_xs(&layout).to_vec()];
            let mut dropped = vec![vec![on_output.x, on_output.y]];
            check_ops_on_layout(&mut layout, [Op::InteractiveMoveEnd { window: 4 }]);
            // The event loop does this before it draws or reads the clock again.
            advance(&mut layout, 0);
            for _ in 0..110 {
                frames.push(column_xs(&layout).to_vec());
                dropped.push(centers(&layout, &[4]));
                advance(&mut layout, 10);
            }
            assert_smooth(&frames, max_step);
            assert_smooth(&dropped, max_step);
        }
    }
}

#[test]
fn nothing_parts_for_a_window_over_the_scratchpad_panel() {
    let mut layout = three_workspaces(options());
    let before = ws_tops(&layout);
    let gap = ws_gap(&layout, 1);
    drag(&mut layout, 2, gap);
    advance(&mut layout, 0);
    finish_animations(&mut layout);
    assert_ne!(ws_tops(&layout), before);

    layout.set_interactive_move_captured(true);
    advance(&mut layout, 0);
    finish_animations(&mut layout);
    assert_eq!(ws_tops(&layout), before);
}

#[test]
fn parting_survives_changes_during_a_drag() {
    // Over a gap of the first output, then it goes away, comes back, and the window is dropped.
    let mut ops = output_with_windows(1, [1, 2, 3]);
    ops.extend(output_with_windows(2, [4]));
    ops.extend([Op::ToggleOverview, Op::CompleteAnimations]);
    let mut layout = check_ops_with_options(options(), ops);
    let before = ws_tops(&layout);
    let gap = ws_gap(&layout, 1);
    drag(&mut layout, 2, gap);
    advance(&mut layout, 300);

    // To another output: the neighbours close up again.
    let there = Point::from((640., 360.));
    check_ops_on_layout(&mut layout, [drag_to(2, 2, there)]);
    advance(&mut layout, 0);
    finish_animations(&mut layout);
    assert_eq!(ws_tops(&layout), before);

    check_ops_on_layout(&mut layout, [drag_to(1, 2, gap)]);
    advance(&mut layout, 0);
    advance(&mut layout, 500);
    check_ops_on_layout(
        &mut layout,
        [
            Op::RemoveOutput(1),
            Op::AdvanceAnimations { msec_delta: 100 },
            Op::RemoveOutput(2),
            Op::AdvanceAnimations { msec_delta: 100 },
            Op::AddOutput(1),
            Op::AdvanceAnimations { msec_delta: 100 },
            drag_to(1, 2, gap),
            Op::AdvanceAnimations { msec_delta: 100 },
            Op::CloseWindow(2),
            Op::AdvanceAnimations { msec_delta: 0 },
            Op::CompleteAnimations,
            Op::AdvanceAnimations { msec_delta: 0 },
            Op::CompleteAnimations,
        ],
    );
    assert!(!layout.are_animations_ongoing(None));
}

#[test]
fn parting_counts_only_the_workspaces_in_the_row() {
    // The hidden workspace is above the other ones, and one more between them.
    let hidden = |ws_name| {
        Op::Scratch(ScratchOp::AddHiddenWorkspace {
            ws_name,
            output_names: vec![],
        })
    };
    let mut ops = output_with_windows(1, [1, 2, 3]);
    ops.push(hidden(1));
    let mut layout = check_ops_with_options(options(), ops);
    check_ops_on_layout(
        &mut layout,
        [
            Op::MoveWorkspaceUp,
            hidden(2),
            Op::ToggleOverview,
            Op::CompleteAnimations,
        ],
    );
    let real_idx = |layout: &Layout<TestWindow>, id| {
        let mut workspaces = monitor(layout, 1).workspaces.iter();
        workspaces.position(|ws| ws.has_window(&id)).unwrap()
    };
    let hidden_above = monitor(&layout, 1).is_hidden_idx(0);
    assert!(hidden_above && real_idx(&layout, 1) > 0);
    let tops = |layout: &Layout<TestWindow>| {
        let mon = monitor(layout, 1);
        let geo = mon.workspaces_with_render_geo_cull(false);
        let used = geo.filter(|(ws, _)| ws.has_window(&1) || ws.has_window(&2));
        used.map(|(_, geo)| geo.loc.y).collect::<Vec<_>>()
    };

    // It parts between the windows 1 and 2.
    let before = tops(&layout);
    let half = ws_height(&layout) * WS_PART / 2.;
    let gap = Point::from((640., before[1] - 10.));
    drag(&mut layout, 3, gap);
    advance(&mut layout, 0);
    finish_animations(&mut layout);
    assert_moved(&tops(&layout), &before, &[-half, half]);

    // A new workspace above them does not change who is on which side.
    let idx = real_idx(&layout, 1);
    let mon = layout.monitors_mut().next().unwrap();
    let count = mon.visible_workspace_count();
    let sides = mon.workspace_partings.offsets(count);
    mon.add_workspace_at(idx);
    let now = mon.workspace_partings.offsets(count + 1);
    assert_eq!(now[1..], sides);
    assert_eq!(now[0], -1.);
}

/// [`options`] with the labels of the workspaces on.
fn options_with_labels() -> Options {
    let mut options = options();
    options.overview.workspace_label.off = false;
    options
}

/// Labels of the workspaces that output `n` shows, from top to bottom.
fn labels(layout: &Layout<TestWindow>, n: usize) -> Vec<&str> {
    let workspaces = monitor(layout, n).workspaces_with_render_geo_cull(false);
    workspaces.map(|(ws, _)| ws.overview_label.text()).collect()
}

/// Lets the layout catch up and returns the names of the outputs that it wants to be redrawn.
fn redraws(layout: &mut Layout<TestWindow>) -> Vec<String> {
    advance(layout, 0);
    let outputs = layout.take_overview_redraws();
    outputs.iter().map(|output| output.name()).collect()
}

fn named_workspace(ws_name: usize) -> Op {
    Op::AddNamedWorkspace {
        ws_name,
        output_names: vec![],
        layout_config: None,
    }
}

#[test]
fn overview_labels_tell_number_name_and_windows() {
    let mut options = options_with_labels();
    options.layout.fullscreen_workspaces = true;
    // New named workspaces go to the top: 3 (hidden), 2, 1, and the empty one.
    let ops = [
        Op::AddOutput(1),
        named_workspace(1),
        named_workspace(2),
        Op::Scratch(ScratchOp::AddHiddenWorkspace {
            ws_name: 3,
            output_names: vec![],
        }),
        Op::FocusWorkspace(1),
        window(1),
        window(2),
        window(3),
        Op::SetWindowFloating {
            id: Some(3),
            floating: true,
        },
        Op::FullscreenWindow(1),
        Op::CompleteAnimations,
        Op::ToggleOverview,
        Op::CompleteAnimations,
    ];
    let mut layout = check_ops_with_options(options, ops);
    let mon = monitor(&layout, 1);
    assert!(mon.workspaces[0].is_hidden());
    // The hidden workspace has no label and no number. The one of the fullscreen window has a
    // label, and the numbers go on after it as if it was not there.
    assert_eq!(
        labels(&layout, 1),
        [
            "01  ws2  ·  2",
            "fullscreen",
            "02  ws1  ·  empty",
            "03  ·  empty"
        ]
    );
    assert_eq!(mon.workspaces[0].overview_label.text(), "");

    // The window comes back.
    check_ops_on_layout(&mut layout, [Op::FullscreenWindow(1)]);
    finish_animations(&mut layout);
    finish_animations(&mut layout);
    assert_eq!(
        labels(&layout, 1),
        ["01  ws2  ·  3", "02  ws1  ·  empty", "03  ·  empty"]
    );
}

#[test]
fn overview_label_does_not_count_a_dragged_window() {
    let ops = [
        Op::AddOutput(1),
        window(1),
        window(2),
        Op::FocusWorkspaceDown,
        window(3),
        Op::FocusWorkspace(0),
        Op::ToggleOverview,
        Op::CompleteAnimations,
    ];
    let mut layout = check_ops_with_options(options_with_labels(), ops);
    assert_eq!(labels(&layout, 1), ["01  ·  2", "02  ·  1", "03  ·  empty"]);

    let there = window_center(&layout, 1, 3);
    drag(&mut layout, 2, there);
    advance(&mut layout, 0);
    assert_eq!(labels(&layout, 1), ["01  ·  1", "02  ·  1", "03  ·  empty"]);

    check_ops_on_layout(&mut layout, [Op::InteractiveMoveEnd { window: 2 }]);
    advance(&mut layout, 0);
    assert_eq!(labels(&layout, 1), ["01  ·  1", "02  ·  2", "03  ·  empty"]);
}

#[test]
fn overview_label_change_redraws_its_output() {
    let mut ops = output_with_windows(2, [2]);
    ops.extend(output_with_windows(1, [1]));
    ops.extend([Op::ToggleOverview, Op::CompleteAnimations]);
    let mut layout = check_ops_with_options(options_with_labels(), ops);
    layout.take_overview_redraws();
    assert!(redraws(&mut layout).is_empty());

    let name = Op::SetWorkspaceName {
        new_ws_name: 1,
        ws_name: None,
    };
    check_ops_on_layout(&mut layout, [name]);
    assert_eq!(redraws(&mut layout), ["output1"]);
    assert_eq!(labels(&layout, 1)[0], "01  ws1  ·  1");

    check_ops_on_layout(&mut layout, [Op::UnnameWorkspace { ws_name: 1 }]);
    assert_eq!(redraws(&mut layout), ["output1"]);
    assert_eq!(labels(&layout, 1)[0], "01  ·  1");

    // A window goes away on the output without the focus.
    check_ops_on_layout(&mut layout, [Op::CloseWindow(2)]);
    assert_eq!(redraws(&mut layout), ["output2"]);
    assert_eq!(labels(&layout, 2)[0], "01  ·  empty");
    assert!(redraws(&mut layout).is_empty());
}

#[test]
fn overview_labels_need_the_option_and_the_overview() {
    let name = Op::SetWorkspaceName {
        new_ws_name: 1,
        ws_name: None,
    };

    let mut layout = three_workspaces(options());
    layout.take_overview_redraws();
    check_ops_on_layout(&mut layout, [name.clone()]);
    assert!(redraws(&mut layout).is_empty());

    let ops = output_with_windows(1, [1]);
    let mut layout = check_ops_with_options(options_with_labels(), ops);
    check_ops_on_layout(&mut layout, [name]);
    assert!(redraws(&mut layout).is_empty());

    // The option turned on in the open overview.
    let mut layout = three_workspaces(options());
    assert_eq!(labels(&layout, 1), [""; 4]);
    layout.update_options(options_with_labels());
    assert_eq!(redraws(&mut layout), ["output1"]);
    assert_eq!(labels(&layout, 1)[0], "01  ·  1");
}

/// Sends a highlight of these windows.
#[track_caller]
fn highlight(layout: &mut Layout<TestWindow>, ids: &[usize]) {
    layout.set_overview_highlight(Some(ids.iter().copied().collect()));
    layout.verify_invariants();
}

#[track_caller]
fn clear_highlight(layout: &mut Layout<TestWindow>) {
    layout.set_overview_highlight(None);
    layout.verify_invariants();
}

fn tile(layout: &Layout<TestWindow>, id: usize) -> &Tile<TestWindow> {
    let dragged = layout.interactive_move.as_ref().and_then(|m| m.moving());
    let tiles = layout.workspaces().flat_map(|(_, _, ws)| ws.tiles());
    dragged
        .map(|move_| &move_.tile)
        .into_iter()
        .chain(tiles)
        .find(|tile| *tile.window().id() == id)
        .unwrap()
}

/// How visible the highlight leaves the windows 1, 2, ...
#[track_caller]
fn assert_dimming(layout: &Layout<TestWindow>, alphas: &[f32]) {
    for (idx, alpha) in alphas.iter().enumerate() {
        assert_abs_diff_eq!(
            tile(layout, idx + 1).dimming_alpha(),
            *alpha,
            epsilon = 1e-6
        );
    }
}

/// Half way between dimmed and not.
const HALF_DIMMED: f32 = (1. + DIMMED_ALPHA) / 2.;

#[test]
fn highlight_dims_the_others() {
    let mut layout = strip_of_three(options());
    check_ops_on_layout(
        &mut layout,
        [Op::SetWindowFloating {
            id: Some(5),
            floating: true,
        }],
    );
    finish_animations(&mut layout);
    assert_dimming(&layout, &[1.; 5]);

    highlight(&mut layout, &[1]);
    assert_dimming(&layout, &[1.; 5]);
    advance(&mut layout, 500);
    let half = HALF_DIMMED;
    assert_dimming(&layout, &[1., half, half, half, half]);
    // Nothing else moves, so it is this that keeps the frames coming. It moves no window, so the
    // pointer goes on finding what is under it.
    assert!(layout.are_animations_ongoing(None));
    assert!(!monitor(&layout, 1).are_transitions_ongoing());
    advance(&mut layout, 500);
    assert_dimming(&layout, &[1., 0.25, 0.25, 0.25, 0.25]);
    assert!(!layout.are_animations_ongoing(None));
    advance(&mut layout, 5000);
    assert_dimming(&layout, &[1., 0.25, 0.25, 0.25, 0.25]);

    // No matches, then no search.
    highlight(&mut layout, &[]);
    finish_animations(&mut layout);
    assert_dimming(&layout, &[0.25; 5]);
    clear_highlight(&mut layout);
    finish_animations(&mut layout);
    assert_dimming(&layout, &[1.; 5]);
    assert!(!layout.are_animations_ongoing(None));
    // They are drawn as if there had been no highlight.
    assert!((1..=5).all(|id| tile(&layout, id).dimming.is_none()));
}

#[test]
fn highlight_dims_on_a_canvas_and_at_once_without_animations() {
    let mut options = options();
    options.animations.overview_open_close.0.off = true;
    let ops = [
        Op::AddOutput(1),
        Op::SetWorkspaceMode(WorkspaceMode::Canvas),
        window(1),
        window(2),
        Op::CompleteAnimations,
        Op::ToggleOverview,
        Op::AdvanceAnimations { msec_delta: 0 },
    ];
    let mut layout = check_ops_with_options(options, ops);
    assert!(layout.active_workspace().unwrap().is_canvas());
    highlight(&mut layout, &[2]);
    advance(&mut layout, 0);
    assert_dimming(&layout, &[0.25, 1.]);
    clear_highlight(&mut layout);
    advance(&mut layout, 0);
    assert_dimming(&layout, &[1., 1.]);
}

#[test]
fn highlight_changes_without_a_jump() {
    let mut layout = strip_of_three(options());
    highlight(&mut layout, &[1, 2]);
    advance(&mut layout, 500);
    assert_dimming(&layout, &[1., 1., HALF_DIMMED]);

    // 1 stays, 2 goes, 3 comes back from where it is.
    highlight(&mut layout, &[1, 3]);
    assert_dimming(&layout, &[1., 1., HALF_DIMMED]);
    assert!(tile(&layout, 1).dimming.is_none());
    advance(&mut layout, 500);
    assert_dimming(&layout, &[1., HALF_DIMMED, (1. + HALF_DIMMED) / 2.]);

    // The same matches again, as for the next letter: the animations go on, they do not restart.
    highlight(&mut layout, &[3, 1]);
    advance(&mut layout, 500);
    assert_dimming(&layout, &[1., 0.25, 1.]);
    assert!(!layout.are_animations_ongoing(None));
}

#[test]
fn closing_the_overview_clears_the_highlight() {
    let time = Duration::from_millis;
    let closings = [
        vec![Op::ToggleOverview],
        // Closed by a swipe.
        vec![
            Op::OverviewGestureBegin,
            Op::OverviewGestureUpdate {
                delta: -200.,
                timestamp: time(0),
            },
            Op::OverviewGestureEnd,
        ],
    ];
    for closing in closings {
        let mut layout = strip_of_three(options());
        highlight(&mut layout, &[1]);
        finish_animations(&mut layout);

        check_ops_on_layout(&mut layout, closing);
        assert!(!layout.is_overview_open());
        assert_dimming(&layout, &[1., 0.25, 0.25]);
        advance(&mut layout, 500);
        assert_dimming(&layout, &[1., HALF_DIMMED, HALF_DIMMED]);

        // Opened again before it has closed.
        check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
        advance(&mut layout, 500);
        assert_dimming(&layout, &[1.; 5]);
        finish_animations(&mut layout);
        assert_dimming(&layout, &[1.; 5]);
    }
}

#[test]
fn highlight_during_a_swipe_ends_when_it_is_taken_back() {
    let update = |delta, msec| Op::OverviewGestureUpdate {
        delta,
        timestamp: Duration::from_millis(msec),
    };
    let ops = [Op::AddOutput(1), window(1), window(2)];
    let mut layout = check_ops_with_options(options(), ops);
    finish_animations(&mut layout);
    check_ops_on_layout(&mut layout, [Op::OverviewGestureBegin, update(200., 0)]);
    highlight(&mut layout, &[1]);
    finish_animations(&mut layout);
    assert_dimming(&layout, &[1., 0.25]);

    check_ops_on_layout(&mut layout, [update(-190., 500), Op::OverviewGestureEnd]);
    assert!(!layout.is_overview_open());
    finish_animations(&mut layout);
    assert_dimming(&layout, &[1., 1.]);
    assert!(!layout.are_animations_ongoing(None));

    // A swipe that opens it keeps the highlight.
    check_ops_on_layout(&mut layout, [Op::OverviewGestureBegin, update(200., 1000)]);
    highlight(&mut layout, &[1]);
    check_ops_on_layout(&mut layout, [Op::OverviewGestureEnd]);
    assert!(layout.is_overview_open());
    finish_animations(&mut layout);
    assert_dimming(&layout, &[1., 0.25]);
}

#[test]
fn highlight_outside_the_overview_does_nothing() {
    let ops = [Op::AddOutput(1), window(1), window(2)];
    let mut layout = check_ops_with_options(options(), ops);
    finish_animations(&mut layout);
    highlight(&mut layout, &[1]);
    assert!(!layout.are_animations_ongoing(None));
    finish_animations(&mut layout);
    assert_dimming(&layout, &[1., 1.]);

    // It is not remembered for when the overview opens.
    check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
    finish_animations(&mut layout);
    assert_dimming(&layout, &[1., 1.]);

    // Nor does it do anything while the overview closes.
    check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
    advance(&mut layout, 500);
    highlight(&mut layout, &[1]);
    advance(&mut layout, 100);
    assert_dimming(&layout, &[1., 1.]);
    check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
    finish_animations(&mut layout);
    assert_dimming(&layout, &[1., 1.]);
}

#[test]
fn highlight_survives_a_closed_window() {
    let mut layout = strip_of_three(options());
    highlight(&mut layout, &[1, 3, 99]);
    advance(&mut layout, 500);
    check_ops_on_layout(&mut layout, [Op::CloseWindow(3), Op::CloseWindow(2)]);
    highlight(&mut layout, &[1, 3, 99]);
    finish_animations(&mut layout);
    assert_dimming(&layout, &[1.]);
    assert_abs_diff_eq!(tile(&layout, 4).dimming_alpha(), DIMMED_ALPHA);

    // Also the last one, in the middle of a drag, and with the outputs gone.
    let there = window_center(&layout, 1, 4);
    drag(&mut layout, 1, there);
    check_ops_on_layout(&mut layout, [Op::CloseWindow(1), Op::RemoveOutput(1)]);
    highlight(&mut layout, &[4]);
    finish_animations(&mut layout);
    assert_abs_diff_eq!(tile(&layout, 4).dimming_alpha(), 1.);
    assert_abs_diff_eq!(tile(&layout, 5).dimming_alpha(), DIMMED_ALPHA);
    check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
    finish_animations(&mut layout);
    assert_abs_diff_eq!(tile(&layout, 5).dimming_alpha(), 1.);
}

#[test]
fn highlight_applies_to_a_window_that_opens() {
    let mut layout = strip_of_three(options());
    highlight(&mut layout, &[1, 7]);
    finish_animations(&mut layout);
    layout.take_overview_redraws();

    check_ops_on_layout(&mut layout, [window(6), window(7)]);
    assert_eq!(redraws(&mut layout), ["output1"]);
    finish_animations(&mut layout);
    assert_dimming(&layout, &[1., 0.25, 0.25, 0.25, 0.25, 0.25, 1.]);

    clear_highlight(&mut layout);
    check_ops_on_layout(&mut layout, [window(8)]);
    finish_animations(&mut layout);
    assert_dimming(&layout, &[1.; 8]);
}

#[test]
fn highlight_does_not_dim_a_dragged_window() {
    let mut layout = strip_of_three(options());
    highlight(&mut layout, &[1]);
    finish_animations(&mut layout);

    // Its own transparency during a drag has nothing to do with it.
    let own_alpha = |layout: &Layout<TestWindow>| {
        let alpha = tile(layout, 2).alpha_animation.as_ref();
        alpha.map(|alpha| alpha.anim.to())
    };
    let there = window_center(&layout, 1, 4);
    drag(&mut layout, 2, there);
    advance(&mut layout, 0);
    assert_dimming(&layout, &[1., 0.25, 0.25]);
    advance(&mut layout, 500);
    assert_dimming(&layout, &[1., HALF_DIMMED, 0.25]);
    advance(&mut layout, 500);
    assert_dimming(&layout, &[1., 1., 0.25]);
    assert_eq!(own_alpha(&layout), Some(INTERACTIVE_MOVE_ALPHA));

    highlight(&mut layout, &[]);
    advance(&mut layout, 1000);
    assert_dimming(&layout, &[0.25, 1., 0.25]);
    assert_eq!(own_alpha(&layout), Some(INTERACTIVE_MOVE_ALPHA));

    check_ops_on_layout(&mut layout, [Op::InteractiveMoveEnd { window: 2 }]);
    assert_eq!(own_alpha(&layout), Some(1.));
    advance(&mut layout, 0);
    advance(&mut layout, 1000);
    assert_dimming(&layout, &[0.25; 3]);
    assert_eq!(own_alpha(&layout), None);
}

#[test]
fn highlight_redraws_the_outputs_where_something_changes() {
    let mut ops = output_with_windows(1, [1, 2]);
    ops.extend(output_with_windows(2, [3]));
    ops.extend([Op::ToggleOverview, Op::CompleteAnimations]);
    let mut layout = check_ops_with_options(options(), ops);
    layout.take_overview_redraws();
    assert!(redraws(&mut layout).is_empty());

    highlight(&mut layout, &[1, 3]);
    assert_eq!(redraws(&mut layout), ["output1"]);
    highlight(&mut layout, &[1]);
    assert_eq!(redraws(&mut layout), ["output2"]);
    highlight(&mut layout, &[1]);
    assert!(redraws(&mut layout).is_empty());
    check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
    assert_eq!(redraws(&mut layout), ["output1", "output2"]);
}
