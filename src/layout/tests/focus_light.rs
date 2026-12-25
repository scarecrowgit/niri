//! ashd: the frame around the focused window, its glow, and the beam to it.

use smithay::backend::renderer::utils::CommitCounter;

use super::beam::Route;
use super::*;

/// The output is 1280 × 720: columns of a half are 622 wide, at 12 and at 646.
fn options() -> Options {
    let mut options = Options::default();
    let layout = &mut options.layout;
    layout.gaps = 12.;
    layout.focus_ring.off = true;
    layout.border.off = false;
    layout.border.width = 1.;
    layout.focus_frame.off = false;
    layout.focus_frame.glow.off = false;
    layout.focus_beam.off = false;
    layout.focus_beam.lane = Some(5.5);
    options
}

/// A window as large as its column of a half, with server-side decorations.
fn window(id: usize) -> Op {
    let rules = ResolvedWindowRules {
        draw_border_with_background: Some(false),
        ..Default::default()
    };
    Op::AddWindow {
        params: TestWindowParams {
            bbox: Rectangle::from_size(Size::from((620, 694))),
            rules: Some(rules),
            ..TestWindowParams::new(id)
        },
    }
}

/// Everything is where it belongs, and drawn once.
fn settle(layout: &mut Layout<TestWindow>) {
    for id in 1..=5 {
        check_ops_on_layout(layout, [Op::Communicate(id)]);
    }
    // What starts with a frame ends with the next ones.
    for _ in 0..3 {
        let ops = [Op::UpdateRenderElements, Op::CompleteAnimations];
        check_ops_on_layout(layout, ops);
    }
    check_ops_on_layout(layout, [Op::UpdateRenderElements]);
    assert!(!layout.are_animations_ongoing(None));
}

fn set_up(options: Options, ops: impl IntoIterator<Item = Op>) -> Layout<TestWindow> {
    let mut layout = check_ops_with_options(options, [Op::AddOutput(1)]);
    check_ops_on_layout(&mut layout, ops);
    settle(&mut layout);
    layout
}

fn frame(layout: &mut Layout<TestWindow>, msec_delta: i32) {
    let ops = [
        Op::AdvanceAnimations { msec_delta },
        Op::UpdateRenderElements,
    ];
    check_ops_on_layout(layout, ops);
}

fn tile(layout: &Layout<TestWindow>, id: usize) -> &Tile<TestWindow> {
    let mut tiles = layout.workspaces().flat_map(|(_, _, ws)| ws.tiles());
    tiles.find(|tile| *tile.window().id() == id).unwrap()
}

fn lit(layout: &Layout<TestWindow>) -> Vec<usize> {
    let tiles = layout.workspaces().flat_map(|(_, _, ws)| ws.tiles());
    let tiles = tiles.filter(|tile| tile.focus_frame().is_lit());
    tiles.map(|tile| *tile.window().id()).collect()
}

/// The way of the beam of each output, if there is one.
fn routes(layout: &Layout<TestWindow>) -> Vec<Option<Route>> {
    layout.monitors().map(|mon| mon.beam.route()).collect()
}

#[track_caller]
fn route(layout: &Layout<TestWindow>) -> Route {
    routes(layout)[0].expect("there is no beam")
}

fn commits(layout: &Layout<TestWindow>) -> Vec<CommitCounter> {
    let tiles = layout.workspaces().flat_map(|(_, _, ws)| ws.tiles());
    let pieces = tiles.flat_map(|tile| tile.focus_frame().pieces().concat());
    let beams = layout.monitors().flat_map(|mon| mon.beam.pieces());
    pieces.chain(beams).map(|(_, commit)| commit).collect()
}

fn way(lane: f64, x: f64, y: f64) -> Route {
    Route {
        start_x: 0.,
        lane,
        run_x: x - 4.,
        end: Point::from((x, y)),
    }
}

#[test]
fn nothing_without_the_config() {
    let mut layout = set_up(Options::default(), [window(1), window(2)]);
    assert!(lit(&layout).is_empty());
    assert_eq!(routes(&layout), [None]);
    assert!(commits(&layout).is_empty());

    // Not on a change of focus either.
    check_ops_on_layout(&mut layout, [Op::FocusColumnLeft]);
    settle(&mut layout);
    assert!(commits(&layout).is_empty());
}

#[test]
fn every_part_can_be_alone() {
    let parts = |frame: bool, glow: bool, beam: bool| {
        let mut options = options();
        options.layout.focus_frame.off = !frame;
        options.layout.focus_frame.glow.off = !glow;
        options.layout.focus_beam.off = !beam;
        let layout = set_up(options, [window(1), window(2)]);
        let [frame, glow] = tile(&layout, 2).focus_frame().pieces();
        [
            !frame.is_empty(),
            !glow.is_empty(),
            routes(&layout)[0].is_some(),
        ]
    };
    assert_eq!(parts(true, false, false), [true, false, false]);
    assert_eq!(parts(true, true, false), [true, true, false]);
    assert_eq!(parts(false, false, true), [false, false, true]);
    // The glow is a part of the frame.
    assert_eq!(parts(false, true, false), [false, false, false]);
}

#[test]
fn beam_goes_to_the_focused_window() {
    let mut layout = set_up(options(), [window(1), window(2), window(3)]);
    // The first column is at the edge of the screen: straight to its corner.
    check_ops_on_layout(&mut layout, [Op::FocusColumnFirst]);
    settle(&mut layout);
    assert_eq!(lit(&layout), [1]);
    assert_eq!(route(&layout), way(11.5, 12., 11.5));

    // The second one is on the right: over the first one and down.
    check_ops_on_layout(&mut layout, [Op::FocusColumnRight]);
    settle(&mut layout);
    assert_eq!(lit(&layout), [2]);
    assert_eq!(route(&layout), way(6.5, 646., 11.5));

    // The lower one of two in a column: down between the columns.
    let ops = [
        Op::FocusColumnLast,
        Op::ConsumeOrExpelWindowLeft { id: None },
        // Scrolls back to the first column.
        Op::FocusColumnFirst,
        Op::FocusColumnRight,
    ];
    check_ops_on_layout(&mut layout, ops);
    settle(&mut layout);
    assert_eq!(lit(&layout), [3]);
    // Two tiles of 342 with the gaps.
    assert_eq!(route(&layout), way(6.5, 646., 12. + 342. + 12. - 0.5));
}

#[test]
fn beam_stays_at_the_window_while_the_strip_scrolls() {
    let mut layout = set_up(options(), [window(1), window(2), window(3)]);
    check_ops_on_layout(&mut layout, [Op::FocusColumnLeft]);
    settle(&mut layout);
    let output = layout.outputs().next().unwrap().clone();
    let before = route(&layout).end.x;

    check_ops_on_layout(
        &mut layout,
        [Op::ViewOffsetGestureBegin {
            output_idx: 1,
            workspace_idx: None,
            is_touchpad: true,
        }],
    );
    let mut moved = before;
    for step in 1..10 {
        layout.view_offset_gesture_update(20., Duration::from_millis(step * 8), true);
        frame(&mut layout, 8);
        let ws = layout.monitor_for_output(&output).unwrap();
        let ws = ws.active_workspace_ref();
        let (_, pos, _) = ws.scrolling().tiles_with_render_positions().next().unwrap();
        // In the same frame, to the pixel.
        assert_eq!(route(&layout).end.x, pos.x);
        assert_ne!(pos.x, moved);
        moved = pos.x;
    }
}

#[test]
fn focus_moves_with_the_times_of_the_config() {
    let mut layout = set_up(options(), [window(1), window(2)]);
    let from = route(&layout);
    assert_eq!(from, way(6.5, 646., 11.5));

    check_ops_on_layout(&mut layout, [Op::FocusColumnLeft]);
    frame(&mut layout, 0);
    // The beam starts where it was, the frame at nothing. The old one is out.
    assert_eq!(route(&layout), from);
    assert_eq!(lit(&layout), [1]);
    assert_eq!(tile(&layout, 1).focus_frame().progress(), 0.);

    let mut last = from.end.x;
    for ms in (0..720).step_by(10) {
        let ongoing = layout.are_animations_ongoing(None);
        assert_eq!(ongoing, ms < 700, "{ms}");
        let route = route(&layout);
        assert_eq!(route == way(11.5, 12., 11.5), ms >= 420, "{ms}");
        assert!(route.end.x <= last);
        last = route.end.x;
        let progress = tile(&layout, 1).focus_frame().progress();
        assert_eq!(progress == 1., ms >= 520, "{ms}: {progress}");
        frame(&mut layout, 10);
    }
}

#[test]
fn nothing_changes_at_rest() {
    let mut layout = set_up(options(), [window(1), window(2)]);
    let before = commits(&layout);
    assert!(!before.is_empty());
    for _ in 0..10 {
        frame(&mut layout, 100);
        assert_eq!(commits(&layout), before);
        assert!(!layout.are_animations_ongoing(None));
    }
}

#[test]
fn frame_covers_the_border() {
    let layout = set_up(options(), [window(1)]);
    let tile = tile(&layout, 1);
    let size = tile.tile_size();
    assert!(tile.border().is_transparent());

    // 1.5 px from the inside of the border: half a pixel reaches out of the tile, so the outer
    // pixels are half covered.
    let [frame, glow] = tile.focus_frame().pieces();
    let bounds = |pieces: &[(Rectangle<f64, Logical>, CommitCounter)]| {
        let rects = pieces.iter().map(|(rect, _)| *rect);
        rects.reduce(|a, b| a.merge(b)).unwrap()
    };
    let grown = |by: f64| {
        let loc = Point::from((-by, -by));
        Rectangle::new(loc, size + Size::from((by, by)).upscale(2.))
    };
    assert_eq!(bounds(&frame), grown(1.));
    let window = Rectangle::new(tile.window_loc(), tile.window_size());
    assert!(frame.iter().all(|(rect, _)| !rect.overlaps(window)));
    // Three deviations of the blur and the spread; nothing under the tile.
    assert_eq!(bounds(&glow), grown(55.));
    let tile = Rectangle::from_size(size);
    assert!(glow.iter().all(|(rect, _)| !rect.overlaps(tile)));
}

#[test]
fn light_changes_with_the_canvas_zoom() {
    let mut options = options();
    options.layout.border.width = 3.;
    let mut layout = set_up(options, [window(1), window(2)]);
    check_ops_on_layout(&mut layout, [Op::ToggleWorkspaceMode]);
    settle(&mut layout);
    for zoom in [0.62, 0.1, 0.8, 1.5, 4., 1.] {
        check_ops_on_layout(&mut layout, [Op::CanvasSetZoom(zoom)]);
        // Every step on the way, too.
        for _ in 0..50 {
            frame(&mut layout, 16);
        }
        settle(&mut layout);
        let before = commits(&layout);
        assert_eq!(lit(&layout), [2]);
        frame(&mut layout, 16);
        assert_eq!(commits(&layout), before);
    }
}

#[test]
fn light_of_a_window_smaller_than_its_border() {
    let mut options = options();
    options.layout.border.width = 40.;
    options.layout.focus_frame.width = 1.;
    let tiny = Op::AddWindow {
        params: TestWindowParams {
            bbox: Rectangle::from_size(Size::from((1, 1))),
            ..TestWindowParams::new(1)
        },
    };
    let layout = set_up(options, [tiny]);
    assert_eq!(lit(&layout), [1]);
}

#[test]
fn border_comes_back() {
    let mut layout = set_up(options(), [window(1), window(2)]);
    assert!(tile(&layout, 2).border().is_transparent());
    assert!(!tile(&layout, 1).border().is_transparent());
    check_ops_on_layout(&mut layout, [Op::FocusColumnLeft]);
    frame(&mut layout, 0);
    assert!(!tile(&layout, 2).border().is_transparent());
    // This one goes as the frame comes.
    assert!(!tile(&layout, 1).border().is_transparent());
    settle(&mut layout);
    assert!(tile(&layout, 1).border().is_transparent());
}

#[test]
fn no_beam_without_gaps_to_run_in() {
    let mut layout = set_up(options(), [window(1), window(2)]);
    assert!(routes(&layout)[0].is_some());

    // A floating window has the frame only.
    check_ops_on_layout(&mut layout, [Op::ToggleWindowFloating { id: None }]);
    settle(&mut layout);
    assert_eq!((lit(&layout), routes(&layout)), (vec![2], vec![None]));
    check_ops_on_layout(&mut layout, [Op::ToggleWindowFloating { id: None }]);
    settle(&mut layout);
    assert!(routes(&layout)[0].is_some());

    // The same on a canvas.
    check_ops_on_layout(&mut layout, [Op::ToggleWorkspaceMode]);
    settle(&mut layout);
    assert_eq!((lit(&layout), routes(&layout)), (vec![2], vec![None]));
    check_ops_on_layout(&mut layout, [Op::ToggleWorkspaceMode]);
    settle(&mut layout);
    assert!(routes(&layout)[0].is_some());

    // Nothing on an empty workspace.
    check_ops_on_layout(&mut layout, [Op::FocusWorkspaceDown]);
    settle(&mut layout);
    assert_eq!(routes(&layout), [None]);
    check_ops_on_layout(&mut layout, [Op::FocusWorkspaceUp]);
    settle(&mut layout);

    // And a fullscreen window has no edges.
    check_ops_on_layout(&mut layout, [Op::FullscreenWindow(2)]);
    settle(&mut layout);
    assert_eq!(routes(&layout), [None]);

    let mut options = options();
    options.layout.gaps = 0.;
    let layout = set_up(options, [window(1), window(2)]);
    assert_eq!((lit(&layout), routes(&layout)), (vec![2], vec![None]));
}

#[test]
fn only_the_active_output_has_light() {
    let ops = [Op::AddOutput(2), window(1), Op::FocusOutput(2), window(2)];
    let mut layout = set_up(options(), ops);
    assert_eq!(lit(&layout), [2]);
    assert_eq!(routes(&layout), [None, Some(way(11.5, 12., 11.5))]);
    check_ops_on_layout(&mut layout, [Op::FocusOutput(1)]);
    settle(&mut layout);
    assert_eq!(lit(&layout), [1]);
    assert_eq!(routes(&layout), [Some(way(11.5, 12., 11.5)), None]);
}

#[test]
fn a_surface_of_the_shell_dims_the_beam_and_puts_the_frame_out() {
    let mut layout = set_up(options(), [window(1)]);
    let opacity = |layout: &Layout<TestWindow>| {
        let mut monitors = layout.monitors();
        monitors.next().unwrap().beam.opacity()
    };
    assert_eq!(opacity(&layout), 1.);
    layout.refresh(false);
    settle(&mut layout);
    assert_eq!(opacity(&layout), 0.25);
    assert!(lit(&layout).is_empty());
    assert!(!tile(&layout, 1).border().is_transparent());
    layout.refresh(true);
    settle(&mut layout);
    assert_eq!(opacity(&layout), 1.);
    assert_eq!(lit(&layout), [1]);
}

#[test]
fn beam_does_not_leave_the_screen_in_a_workspace_switch() {
    let ops = [window(1), Op::FocusWorkspaceDown, window(2), window(3)];
    let mut layout = set_up(options(), ops);
    let from = route(&layout);
    check_ops_on_layout(&mut layout, [Op::FocusWorkspaceUp]);
    let to = way(11.5, 12., 11.5);
    for _ in 0..100 {
        frame(&mut layout, 10);
        let now = route(&layout);
        assert!(to.end.x <= now.end.x && now.end.x <= from.end.x);
        assert!(from.lane <= now.lane && now.lane <= to.lane);
        assert_eq!(now.end.y, 11.5);
    }
    assert_eq!(route(&layout), to);
}

#[test]
fn light_keeps_its_sizes_in_the_overview() {
    let mut layout = set_up(options(), [window(1), window(2)]);
    check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
    settle(&mut layout);

    let mon = layout.monitors().next().unwrap();
    let zoom = mon.overview_zoom();
    let geo = mon.workspaces_render_geo().next().unwrap();
    let route = route(&layout);
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a}, {b}");
    near(route.start_x, 0.);
    near(route.end.x, geo.loc.x + 646. * zoom);
    near(route.end.y, geo.loc.y + 12. * zoom - 0.5);
    near(route.lane, geo.loc.y + 12. * zoom - 5.5);

    assert_eq!(lit(&layout), [2]);
    // 55 px of the screen on each side, up to a pixel. One piece, so that no pixel is left out.
    let tile = tile(&layout, 2);
    let [frame, glow] = tile.focus_frame().pieces();
    assert_eq!((frame.len(), glow.len()), (1, 1));
    let reach = (glow[0].0.size.w - tile.tile_size().w) / 2. * zoom;
    assert!((55. ..=56.).contains(&reach), "{reach}");
}

#[test]
fn config_is_reloaded() {
    let mut layout = set_up(options(), [window(1), window(2)]);
    let set = |layout: &mut Layout<TestWindow>, options: Options| {
        let config = Config {
            layout: options.layout,
            ..Default::default()
        };
        layout.update_config(&config);
        settle(layout);
    };
    let mut off = options();
    off.layout.focus_frame.off = true;
    off.layout.focus_beam.off = true;
    set(&mut layout, off);
    assert_eq!((lit(&layout), routes(&layout)), (vec![], vec![None]));
    assert!(commits(&layout).is_empty());

    let mut new = options();
    new.layout.focus_beam.lane = Some(4.);
    set(&mut layout, new);
    assert_eq!(lit(&layout), [2]);
    assert_eq!(route(&layout), way(8., 646., 11.5));
}
