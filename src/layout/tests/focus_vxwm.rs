//! ashd: tests for vxwm-style directional keyboard focus on the canvas.
//!
//! Score of a candidate strictly in the requested direction: `axial + lateral² / (axial + 1)`,
//! lowest wins, measured between window centres on the plane. Strip floating windows keep the
//! stock rule (smallest positive distance along the axis, perpendicular offset ignored).

use super::*;
use crate::layout::canvas::rect_center;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dir {
    Left,
    Right,
    Up,
    Down,
}

const DIRS: [Dir; 4] = [Dir::Left, Dir::Right, Dir::Up, Dir::Down];

impl Dir {
    fn op(self) -> Op {
        match self {
            Dir::Left => Op::FocusColumnLeft,
            Dir::Right => Op::FocusColumnRight,
            Dir::Up => Op::FocusWindowUp,
            Dir::Down => Op::FocusWindowDown,
        }
    }

    /// Unit step along the direction and along the perpendicular axis.
    fn axes(self) -> ((f64, f64), (f64, f64)) {
        match self {
            Dir::Left => ((-1., 0.), (0., 1.)),
            Dir::Right => ((1., 0.), (0., 1.)),
            Dir::Up => ((0., -1.), (1., 0.)),
            Dir::Down => ((0., 1.), (1., 0.)),
        }
    }
}

fn ws(layout: &Layout<TestWindow>) -> &Workspace<TestWindow> {
    layout.active_workspace().unwrap()
}

fn active(layout: &Layout<TestWindow>) -> usize {
    ws(layout).active_window().unwrap().0.id
}

fn window(id: usize) -> Op {
    Op::AddWindow {
        params: TestWindowParams::new(id),
    }
}

fn set_pos(id: usize, x: f64, y: f64) -> Op {
    Op::MoveFloatingWindow {
        id: Some(id),
        x: PositionChange::SetFixed(x),
        y: PositionChange::SetFixed(y),
        animate: false,
    }
}

/// Canvas workspace with the given windows (id, x, y) placed on the plane. All windows have the
/// same size, so centre differences equal position differences. The windows are added in the
/// given order.
fn canvas(windows: &[(usize, f64, f64)]) -> Layout<TestWindow> {
    let mut ops = vec![Op::AddOutput(1)];
    ops.extend(windows.iter().map(|&(id, _, _)| window(id)));
    ops.extend([Op::ToggleWorkspaceMode, Op::CompleteAnimations]);
    ops.extend(windows.iter().map(|&(id, x, y)| set_pos(id, x, y)));
    check_ops(ops)
}

/// Focuses `from`, runs `dir`'s focus action and returns the then active window.
fn focus_from(layout: &mut Layout<TestWindow>, from: usize, dir: Dir) -> usize {
    check_ops_on_layout(
        layout,
        [Op::FocusWindow(from), dir.op(), Op::CompleteAnimations],
    );
    active(layout)
}

fn plane_center(layout: &Layout<TestWindow>, id: usize) -> Point<f64, Logical> {
    rect_center(ws(layout).canvas_window_plane_rect(&id).unwrap())
}

/// The stock rule: nearest strictly in direction by distance along the axis alone.
fn stock_choice(layout: &Layout<TestWindow>, from: usize, dir: Dir) -> Option<usize> {
    let c = plane_center(layout, from);
    ws(layout)
        .floating()
        .tiles()
        .map(|tile| tile.window().0.id)
        .filter(|&id| id != from)
        .filter_map(|id| {
            let o = plane_center(layout, id);
            let d = match dir {
                Dir::Left => c.x - o.x,
                Dir::Right => o.x - c.x,
                Dir::Up => c.y - o.y,
                Dir::Down => o.y - c.y,
            };
            (d > 0.).then_some((id, d))
        })
        .min_by(|a, b| f64::total_cmp(&a.1, &b.1))
        .map(|(id, _)| id)
}

/// Window 1 at the origin, 2 slightly nearer along the axis but far off it, 3 farther but in
/// line, 4 behind.
fn disagreement(dir: Dir) -> Layout<TestWindow> {
    let ((ax, ay), (lx, ly)) = dir.axes();
    let at = |along: f64, across: f64| {
        (
            3000. + ax * along + lx * across,
            3000. + ay * along + ly * across,
        )
    };
    let p2 = at(200., 2000.);
    let p3 = at(400., 30.);
    let p4 = at(-100., 0.);
    canvas(&[
        (1, 3000., 3000.),
        (2, p2.0, p2.1),
        (3, p3.0, p3.1),
        (4, p4.0, p4.1),
    ])
}

#[test]
fn in_line_window_beats_nearer_off_axis_one_in_all_directions() {
    for dir in DIRS {
        let mut layout = disagreement(dir);
        assert_eq!(
            stock_choice(&layout, 1, dir),
            Some(2),
            "{dir:?}: the stock rule would pick the off-axis window"
        );
        assert_eq!(focus_from(&mut layout, 1, dir), 3, "{dir:?}");
    }
}

#[test]
fn picks_the_nearest_in_each_direction() {
    // 1 in the middle; each of the others is clearly in one direction with a small lateral
    // offset.
    let mut layout = canvas(&[
        (1, 3000., 3000.),
        (2, 3300., 3050.),
        (3, 2700., 2980.),
        (4, 3010., 2700.),
        (5, 2990., 3400.),
    ]);
    assert_eq!(focus_from(&mut layout, 1, Dir::Right), 2);
    assert_eq!(focus_from(&mut layout, 1, Dir::Left), 3);
    assert_eq!(focus_from(&mut layout, 1, Dir::Up), 4);
    assert_eq!(focus_from(&mut layout, 1, Dir::Down), 5);
    // And back again from the neighbours.
    assert_eq!(focus_from(&mut layout, 2, Dir::Left), 1);
    assert_eq!(focus_from(&mut layout, 5, Dir::Up), 1);
}

#[test]
fn score_trades_distance_against_offset() {
    // Right of 1: window 2 at (500, 0): score 500. Window 3 at (300, 100): 300 + 100²/301 = 333.2,
    // which wins although it is off the line; window 4 at (200, 400): 200 + 400²/201 = 996.
    let mut layout = canvas(&[
        (1, 3000., 3000.),
        (2, 3500., 3000.),
        (3, 3300., 3100.),
        (4, 3200., 3400.),
    ]);
    assert_eq!(focus_from(&mut layout, 1, Dir::Right), 3);
    // Take 3 away: 2 (500) beats 4 (996).
    check_ops_on_layout(&mut layout, [Op::CloseWindow(3)]);
    assert_eq!(focus_from(&mut layout, 1, Dir::Right), 2);
}

#[test]
fn nothing_in_direction_keeps_focus() {
    let mut layout = canvas(&[(1, 3000., 3000.), (2, 3300., 3000.)]);
    for dir in [Dir::Left, Dir::Up, Dir::Down] {
        assert_eq!(focus_from(&mut layout, 1, dir), 1, "{dir:?}");
    }
    for dir in [Dir::Right, Dir::Up, Dir::Down] {
        assert_eq!(focus_from(&mut layout, 2, dir), 2, "{dir:?}");
    }

    // A lone window has nowhere to go either.
    let mut layout = canvas(&[(1, 3000., 3000.)]);
    for dir in DIRS {
        assert_eq!(focus_from(&mut layout, 1, dir), 1, "{dir:?}");
    }
}

#[test]
fn window_on_the_perpendicular_line_is_not_a_candidate() {
    // A window exactly above is neither to the left nor to the right, and one exactly to the
    // right is neither above nor below.
    let mut layout = canvas(&[(1, 3000., 3000.), (2, 3000., 2500.)]);
    for dir in [Dir::Left, Dir::Right, Dir::Down] {
        assert_eq!(focus_from(&mut layout, 1, dir), 1, "{dir:?}");
    }
    let mut layout = canvas(&[(1, 3000., 3000.), (2, 3500., 3000.)]);
    for dir in [Dir::Up, Dir::Down, Dir::Left] {
        assert_eq!(focus_from(&mut layout, 1, dir), 1, "{dir:?}");
    }

    // Together with a third window, the candidates are chosen among the strict ones only.
    let mut layout = canvas(&[(1, 3000., 3000.), (2, 3000., 2500.), (3, 3500., 3000.)]);
    assert_eq!(focus_from(&mut layout, 1, Dir::Up), 2);
    assert_eq!(focus_from(&mut layout, 1, Dir::Right), 3);
    assert_eq!(focus_from(&mut layout, 1, Dir::Left), 1);
    assert_eq!(focus_from(&mut layout, 1, Dir::Down), 1);
    // From 2, window 1 is exactly below: not to the left (nothing is) or the right (3 is, up to
    // its own offset).
    assert_eq!(focus_from(&mut layout, 2, Dir::Left), 2);
    assert_eq!(focus_from(&mut layout, 2, Dir::Right), 3);
    // From 3, window 1 is exactly to the left: not above or below it. Window 2 is up-left.
    assert_eq!(focus_from(&mut layout, 3, Dir::Up), 2);
    assert_eq!(focus_from(&mut layout, 3, Dir::Down), 3);
}

#[test]
fn ties_prefer_the_smaller_lateral_offset() {
    // Right of 1: window A at (19, 0) scores 19; window B at (1, 6) scores 1 + 36/2 = 19 too.
    // The smaller lateral offset (A) wins whichever comes first.
    for order in [[2, 3], [3, 2]] {
        let place = |id: usize| match id {
            2 => (3019., 3000.),
            _ => (3001., 3006.),
        };
        let windows: Vec<_> = std::iter::once((1, 3000., 3000.))
            .chain(order.iter().map(|&id| (id, place(id).0, place(id).1)))
            .collect();
        let mut layout = canvas(&windows);
        assert_eq!(focus_from(&mut layout, 1, Dir::Right), 2, "order {order:?}");
    }
}

#[test]
fn full_ties_follow_the_existing_tile_order() {
    // 2 and 3 mirror each other around 1: same score and same lateral offset.
    for first_active in [2, 3] {
        let mut layout = canvas(&[(1, 3000., 3000.), (2, 3300., 3100.), (3, 3300., 2900.)]);
        // Activation order changes the stacking order of floating windows.
        check_ops_on_layout(
            &mut layout,
            [Op::FocusWindow(first_active), Op::FocusWindow(1)],
        );
        let order: Vec<usize> = ws(&layout)
            .floating()
            .tiles()
            .map(|tile| tile.window().0.id)
            .filter(|&id| id != 1)
            .collect();
        assert_eq!(order.len(), 2);

        let got = focus_from(&mut layout, 1, Dir::Right);
        assert_eq!(got, order[0], "tiles {order:?}");
        // Repeating from the same state gives the same answer.
        assert_eq!(focus_from(&mut layout, 1, Dir::Right), got);
    }
}

#[test]
fn result_does_not_depend_on_the_zoom() {
    // A case where the zoom would matter if screen distances were used: 2 is nearer on the axis
    // but off it, 3 farther and in line, 4 is the best above.
    let windows = [
        (1, 3000., 3000.),
        (2, 3200., 4500.),
        (3, 3500., 3040.),
        (4, 3100., 2700.),
    ];
    let mut seen = Vec::new();
    let mut zooms = Vec::new();
    for zoom in [1.0, 0.62, 0.3, 1.8] {
        let mut layout = canvas(&windows);
        check_ops_on_layout(
            &mut layout,
            [Op::CanvasSetZoom(zoom), Op::CompleteAnimations],
        );
        zooms.push(ws(&layout).canvas_zoom());
        seen.push(DIRS.map(|dir| focus_from(&mut layout, 1, dir)));
    }
    assert!(
        zooms.windows(2).any(|w| (w[0] - w[1]).abs() > 1e-6),
        "the test must run at different zoom levels: {zooms:?}"
    );
    assert_eq!(seen[0], [1, 3, 4, 2], "zoom {}", zooms[0]);
    for (zoom, got) in zooms.iter().zip(&seen) {
        assert_eq!(got, &seen[0], "zoom {zoom}");
    }
}

#[test]
fn pinned_window_takes_part_at_its_screen_position() {
    // Window 2 is pinned on screen; window 1 sits on the plane far to the left of everything that
    // is visible, so from the pinned window it is to the left, and nothing is to its right.
    let mut layout = check_ops([
        Op::AddOutput(1),
        window(1),
        window(2),
        Op::ToggleWorkspaceMode,
        Op::CompleteAnimations,
        Op::ToggleWindowPinned { id: Some(2) },
        set_pos(1, -6000., 0.),
    ]);
    assert!(layout.is_window_pinned(&2));
    let visible = ws(&layout)
        .canvas_transform()
        .unwrap()
        .view_rect_to_plane(ws(&layout).working_area());
    assert!(plane_center(&layout, 1).x < visible.loc.x);

    assert_eq!(focus_from(&mut layout, 2, Dir::Right), 2);
    assert_eq!(focus_from(&mut layout, 2, Dir::Left), 1);
    // The other way round: from the plane window the pinned one is on the right.
    assert_eq!(focus_from(&mut layout, 1, Dir::Right), 2);
}

#[test]
fn strip_floating_windows_keep_the_stock_rule() {
    let floating = |id| Op::AddWindow {
        params: TestWindowParams {
            is_floating: true,
            ..TestWindowParams::new(id)
        },
    };
    let mut layout = check_ops([
        Op::AddOutput(1),
        floating(1),
        floating(2),
        floating(3),
        set_pos(1, 100., 300.),
        set_pos(2, 300., 20.),
        set_pos(3, 400., 300.),
        Op::CompleteAnimations,
    ]);
    assert_eq!(ws(&layout).mode(), WorkspaceMode::Strip);

    // Right of 1: 2 is nearer along x but 280 px up; the stock rule takes it (vxwm would take 3).
    check_ops_on_layout(&mut layout, [Op::FocusWindow(1), Op::FocusColumnRight]);
    assert_eq!(active(&layout), 2);
    // Left of 3: 2 is the nearest along x (vxwm would take 1).
    check_ops_on_layout(&mut layout, [Op::FocusWindow(3), Op::FocusColumnLeft]);
    assert_eq!(active(&layout), 2);
    // Down from 2: 1 and 3 are both 280 px lower; the first in tile order that is nearest wins,
    // and the one exactly in line is not preferred.
    check_ops_on_layout(&mut layout, [Op::FocusWindow(2), Op::FocusWindowDown]);
    assert_ne!(active(&layout), 2);
    // Nothing above 2.
    check_ops_on_layout(&mut layout, [Op::FocusWindow(2), Op::FocusWindowUp]);
    assert_eq!(active(&layout), 2);
}
