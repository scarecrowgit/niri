//! The overview that shows the strips of all workspaces in rows.
//!
//! The output is 1280x720 with a panel of 64 at the left and one of 52 at the bottom, as struts.

use niri_ipc::OverviewDirection::{self, *};

use super::rows::place::{place, Room, Strip};
use super::*;

const GAPS: f64 = 12.;
/// Height of the columns.
const HEIGHT: f64 = 720. - 52. - 2. * GAPS;

fn rows_options() -> Options {
    let mut options = options();
    options.overview.rows.off = false;
    options.overview.rows.margins.top = 60.;
    options.overview.rows.margins.bottom = 40.;
    let layout = &mut options.layout;
    layout.gaps = GAPS;
    layout.struts.left = FloatOrInt(64.);
    layout.struts.bottom = FloatOrInt(52.);
    layout.border.off = true;
    layout.focus_ring.off = true;
    layout.focus_frame.off = false;
    layout.focus_frame.light_up.0.off = true;
    layout.focus_beam.off = false;
    layout.focus_beam.travel.0.off = true;
    layout.focus_beam.fade.0.off = true;
    options
}

fn room() -> Room {
    Room {
        area: Rectangle::new(
            Point::from((64. + 32., 60.)),
            Size::from((1280. - 64. - 64., 720. - 52. - 100.)),
        ),
        gap: 48.,
        row_gap: 24.,
        max_zoom: 0.46,
    }
}

/// A window as wide as this, and as high as a column.
fn column(id: usize, width: i32) -> Op {
    let rules = ResolvedWindowRules {
        draw_border_with_background: Some(false),
        ..Default::default()
    };
    Op::AddWindow {
        params: TestWindowParams {
            bbox: Rectangle::from_size(Size::from((width, HEIGHT as i32))),
            rules: Some(rules),
            ..TestWindowParams::new(id)
        },
    }
}

/// Everything is in its place and drawn.
fn settle(layout: &mut Layout<TestWindow>) {
    for id in 1..=9 {
        check_ops_on_layout(layout, [Op::Communicate(id)]);
    }
    for _ in 0..3 {
        let ops = [Op::CompleteAnimations, Op::UpdateRenderElements];
        check_ops_on_layout(layout, ops);
    }
}

fn frame(layout: &mut Layout<TestWindow>, msec_delta: i32) {
    let ops = [
        Op::AdvanceAnimations { msec_delta },
        Op::UpdateRenderElements,
    ];
    check_ops_on_layout(layout, ops);
}

/// Workspaces with windows 1 and 2 over 3, window 4, and windows 5, 6 and 7. The focus is on 2.
fn set_up(options: Options) -> Layout<TestWindow> {
    let mut layout = check_ops_with_options(options, [Op::AddOutput(1)]);
    let ops = [
        column(1, 500),
        column(2, 400),
        column(3, 400),
        Op::ConsumeOrExpelWindowLeft { id: None },
        Op::FocusWorkspaceDown,
        column(4, 700),
        Op::FocusWorkspaceDown,
        column(5, 600),
        column(6, 300),
        column(7, 1000),
        Op::FocusWorkspace(0),
        Op::FocusWindowUp,
    ];
    check_ops_on_layout(&mut layout, ops);
    settle(&mut layout);
    layout
}

fn set_up_open() -> Layout<TestWindow> {
    let mut layout = set_up(rows_options());
    check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
    settle(&mut layout);
    layout
}

/// Where a window is on the screen of output 1.
fn drawn(layout: &Layout<TestWindow>, id: usize) -> Rectangle<f64, Logical> {
    let mon = monitor(layout, 1);
    let zoom = mon.overview_zoom();
    let mut workspaces = mon.workspaces_with_render_geo_cull(false);
    let rect = workspaces.find_map(|(ws, geo)| {
        let mut tiles = ws.tiles_with_render_positions();
        let (tile, pos, _) = tiles.find(|(tile, _, _)| *tile.window().id() == id)?;
        let size = tile.animated_tile_size().upscale(zoom);
        Some(Rectangle::new(geo.loc + pos.upscale(zoom), size))
    });
    rect.unwrap()
}

#[track_caller]
fn assert_close(actual: Point<f64, Logical>, expected: Point<f64, Logical>, epsilon: f64) {
    let diff = actual - expected;
    let is_close = diff.x.abs() <= epsilon && diff.y.abs() <= epsilon;
    assert!(is_close, "{actual:?}, expected {expected:?}");
}

fn aim(layout: &Layout<TestWindow>) -> Option<usize> {
    layout.overview_aim().map(|window| *window.id())
}

fn focus(layout: &Layout<TestWindow>) -> Option<usize> {
    layout.focus().map(|window| *window.id())
}

fn lit(layout: &Layout<TestWindow>) -> Vec<usize> {
    let tiles = layout.workspaces().flat_map(|(_, _, ws)| ws.tiles());
    let tiles = tiles.filter(|tile| tile.focus_frame().is_lit());
    tiles.map(|tile| *tile.window().id()).collect()
}

fn hover(layout: &mut Layout<TestWindow>, pos: Point<f64, Logical>) {
    let output = output(layout, 1);
    layout.hover_overview(Some((&output, pos)));
}

fn center(rect: Rectangle<f64, Logical>) -> Point<f64, Logical> {
    rect.loc + rect.size.downscale(2.).to_point()
}

fn places(strips: &[Strip], lines: usize) -> (f64, Vec<Rectangle<f64, Logical>>) {
    let placement = place(strips, HEIGHT, lines, &room());
    let places = placement.places.into_iter().map(|place| place.rect);
    (placement.zoom, places.collect())
}

fn strips() -> [Strip; 4] {
    [
        Strip::Windows(500. + 12. + 400.),
        Strip::Windows(700.),
        Strip::Windows(600. + 300. + 1000. + 24.),
        // Half of the area.
        Strip::Spare((1216. - GAPS) / 2. - GAPS),
    ]
}

#[test]
fn rows_show_every_strip_in_its_place() {
    let mut layout = set_up_open();
    assert!(!layout.are_animations_ongoing(None));

    let (zoom, places) = places(&strips(), 2);
    assert_zoom(&layout, 1, zoom);
    assert!(places[2].loc.y > places[0].loc.y, "there are two rows");

    let check = |layout: &Layout<TestWindow>| {
        for (id, ws, x) in [
            (1, 0, 0.),
            (2, 0, 512.),
            (4, 1, 0.),
            (5, 2, 0.),
            (6, 2, 612.),
            (7, 2, 924.),
        ] {
            let expected = places[ws].loc + Point::from((x * zoom, 0.));
            assert_close(drawn(layout, id).loc, expected, 1.);
        }
        assert!(drawn(layout, 3).loc.y > drawn(layout, 2).loc.y + 50.);
    };
    check(&layout);

    // A strip stands still whichever column is active, also in the first frame.
    for ops in [
        vec![Op::FocusColumnLeft],
        vec![Op::FocusWorkspace(2), Op::FocusColumnLast],
        vec![Op::FocusColumnFirst],
    ] {
        check_ops_on_layout(&mut layout, ops);
        frame(&mut layout, 0);
        check(&layout);
        assert!(!layout.are_transitions_ongoing_on(1));
        settle(&mut layout);
        check(&layout);
    }
}

impl Layout<TestWindow> {
    fn are_transitions_ongoing_on(&self, n: usize) -> bool {
        monitor(self, n).are_transitions_ongoing()
    }
}

#[test]
fn rows_are_at_rest_when_nothing_happens() {
    let mut layout = set_up_open();
    layout.take_overview_redraws();
    let lines = |layout: &Layout<TestWindow>| monitor(layout, 1).rows.line_commits();
    let before = lines(&layout);
    assert!(!before.is_empty());
    for _ in 0..3 {
        frame(&mut layout, 1000);
        assert!(!layout.are_animations_ongoing(None));
        assert!(layout.take_overview_redraws().is_empty());
        assert_eq!(lines(&layout), before);
    }
    // And nothing is left of them on the desktop.
    check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
    settle(&mut layout);
    assert!(lines(&layout).is_empty());
    assert!(monitor(&layout, 1).rows.captions().is_empty());
}

#[test]
fn windows_go_straight_to_the_rows_and_back() {
    let ids = [1, 2, 3, 4, 5, 6, 7];
    let mut layout = set_up(rows_options());
    let desktop = ids.map(|id| drawn(&layout, id));
    check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
    frame(&mut layout, 0);
    for (id, desktop) in std::iter::zip(ids, desktop) {
        assert_close(drawn(&layout, id).loc, desktop.loc, 0.);
    }

    // The animation is linear here.
    let mut on_the_way = vec![];
    for _ in 0..9 {
        frame(&mut layout, 100);
        on_the_way.push(ids.map(|id| drawn(&layout, id)));
    }
    settle(&mut layout);
    let rows = ids.map(|id| drawn(&layout, id));

    let check = |rects: &[Rectangle<f64, Logical>; 7],
                 from: &[Rectangle<f64, Logical>; 7],
                 to: &[Rectangle<f64, Logical>; 7],
                 share: f64| {
        for idx in 0..ids.len() {
            let mix = |a: f64, b: f64| a + (b - a) * share;
            let expected = Point::from((
                mix(from[idx].loc.x, to[idx].loc.x),
                mix(from[idx].loc.y, to[idx].loc.y),
            ));
            assert_close(rects[idx].loc, expected, 2.);
            let width = mix(from[idx].size.w, to[idx].size.w);
            assert_abs_diff_eq!(rects[idx].size.w, width, epsilon = 1.);
        }
    };
    for (idx, rects) in on_the_way.iter().enumerate() {
        check(rects, &desktop, &rows, (idx + 1) as f64 / 10.);
    }

    // To another workspace and another column: without a detour, however it is closed.
    let window_7 = drawn(&layout, 7);
    let output = output(&layout, 1);
    type Way<'a> = &'a dyn Fn(&mut Layout<TestWindow>);
    let ways: [Way; 3] = [
        &|layout| {
            layout.set_overview_aim(Some(7));
            layout.confirm_overview();
        },
        // A click.
        &|layout| {
            layout.focus_output(&output);
            layout.toggle_overview_to_workspace(2);
            layout.activate_window(&7);
        },
        // The shell, with two requests.
        &|layout| {
            layout.activate_window(&7);
            frame(layout, 10);
            layout.close_overview();
        },
    ];
    for close in ways {
        close(&mut layout);
        let mut on_the_way = vec![];
        for idx in 0..=9 {
            frame(&mut layout, if idx == 0 { 0 } else { 100 });
            on_the_way.push(ids.map(|id| drawn(&layout, id)));
        }
        assert_close(on_the_way[0][6].loc, window_7.loc, 1.);
        settle(&mut layout);
        assert_eq!(focus(&layout), Some(7));
        let desktop = ids.map(|id| drawn(&layout, id));
        for (idx, rects) in on_the_way.iter().enumerate() {
            check(rects, &rows, &desktop, idx as f64 / 10.);
        }

        let back = [
            Op::FocusWorkspace(0),
            Op::FocusColumn(2),
            Op::ToggleOverview,
        ];
        check_ops_on_layout(&mut layout, back);
        settle(&mut layout);
    }
}

#[test]
fn rows_follow_the_fingers() {
    let mut layout = set_up(rows_options());
    let desktop = drawn(&layout, 4);
    let swipe = |layout: &mut Layout<TestWindow>, delta: f64, ms: u64| {
        let timestamp = Duration::from_millis(ms);
        check_ops_on_layout(layout, [Op::OverviewGestureUpdate { delta, timestamp }]);
        frame(layout, 0);
    };
    check_ops_on_layout(&mut layout, [Op::OverviewGestureBegin]);
    swipe(&mut layout, 150., 10);
    let half = drawn(&layout, 4);
    swipe(&mut layout, 150., 20);
    let open = drawn(&layout, 4);
    assert_close(half.loc, (desktop.loc + open.loc).downscale(2.), 1.);
    swipe(&mut layout, -300., 30);
    assert_close(drawn(&layout, 4).loc, desktop.loc, 1.);
    check_ops_on_layout(&mut layout, [Op::OverviewGestureEnd]);
    settle(&mut layout);
    assert_eq!(drawn(&layout, 4).loc, desktop.loc);
}

#[test]
fn keys_move_the_aim_and_enter_goes_there() {
    let mut layout = set_up_open();
    let press = |layout: &mut Layout<TestWindow>, direction: OverviewDirection| {
        layout.move_overview_aim(direction);
        frame(layout, 0);
        aim(layout).unwrap()
    };
    assert_eq!(aim(&layout), Some(2));

    assert_eq!(press(&mut layout, Down), 3);
    assert_eq!(press(&mut layout, Right), 4);
    assert_eq!(press(&mut layout, Right), 5);
    assert_eq!(press(&mut layout, Up), 1);
    assert_eq!(press(&mut layout, Left), 7, "around the end");
    assert_eq!(press(&mut layout, Right), 1);
    assert_eq!(press(&mut layout, Up), 2, "it is higher");
    assert_eq!(press(&mut layout, Up), 2, "nothing is there");

    // Neither the focus nor anything else has changed, and Escape leaves it so.
    assert_eq!(focus(&layout), Some(2));
    check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
    settle(&mut layout);
    assert_eq!((focus(&layout), aim(&layout)), (Some(2), None));

    // It starts at the focus again.
    check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
    settle(&mut layout);
    assert_eq!(aim(&layout), Some(2));
    layout.set_overview_aim(Some(6));
    assert!(layout.confirm_overview());
    settle(&mut layout);
    assert_eq!(focus(&layout), Some(6));
    assert!(!layout.is_overview_open());
    assert!(!layout.confirm_overview());

    // Outside the overview there is none.
    layout.move_overview_aim(Right);
    layout.set_overview_aim(Some(1));
    assert_eq!((focus(&layout), aim(&layout)), (Some(6), None));
}

#[test]
fn another_focus_takes_the_aim_along() {
    let mut layout = set_up_open();
    layout.set_overview_aim(Some(7));
    check_ops_on_layout(&mut layout, [Op::FocusColumnLeft]);
    assert_eq!(aim(&layout), Some(1));
    // The old one does not come back.
    frame(&mut layout, 0);
    check_ops_on_layout(&mut layout, [Op::FocusColumnRight]);
    assert_eq!(aim(&layout), Some(2));

    // The aimed window closes.
    layout.set_overview_aim(Some(7));
    check_ops_on_layout(&mut layout, [Op::CloseWindow(7)]);
    assert_eq!(aim(&layout), Some(2));

    // An action on the focused window takes the aimed one.
    layout.set_overview_aim(Some(5));
    layout.focus_overview_aim();
    assert_eq!((focus(&layout), aim(&layout)), (Some(5), Some(5)));
    assert!(layout.is_overview_open());
    // On an empty workspace there is none, until a key finds one.
    check_ops_on_layout(&mut layout, [Op::FocusWorkspace(3)]);
    assert_eq!(aim(&layout), None);
    layout.move_overview_aim(Down);
    assert_eq!(aim(&layout), Some(1));
}

#[test]
fn a_search_aims_at_its_first_match() {
    let mut layout = set_up_open();
    let search = |layout: &mut Layout<TestWindow>, ids: Option<&[usize]>| {
        let ids = ids.map(|ids| ids.iter().copied().collect());
        layout.set_overview_highlight(ids);
        frame(layout, 0);
        aim(layout)
    };
    assert_eq!(search(&mut layout, Some(&[6, 4, 2])), Some(2));
    assert_eq!(search(&mut layout, Some(&[6, 4])), Some(4));
    assert_eq!(lit(&layout), [4]);
    layout.move_overview_aim(Right);
    assert_eq!(aim(&layout), Some(6));
    layout.move_overview_aim(Right);
    assert_eq!(aim(&layout), Some(4));
    // The same matches again are no new search.
    layout.move_overview_aim(Right);
    assert_eq!(search(&mut layout, Some(&[6, 4])), Some(6));

    // The pointer does not aim at the others.
    let there = center(drawn(&layout, 1));
    hover(&mut layout, there);
    assert_eq!(aim(&layout), Some(6));

    // Nothing matches.
    assert_eq!(search(&mut layout, Some(&[])), None);
    assert!(lit(&layout).is_empty());
    layout.move_overview_aim(Right);
    assert_eq!(aim(&layout), None);
    settle(&mut layout);
    assert_eq!(tile(&layout, 1).dimming_alpha(), 0.22);

    assert_eq!(search(&mut layout, None), Some(2));

    // Another query is another search, also if it finds the same.
    let found = || Some([6, 4].into_iter().collect());
    layout.set_overview_search(found(), Some("w"));
    assert_eq!(aim(&layout), Some(4));
    layout.set_overview_aim(Some(6));
    layout.set_overview_search(found(), Some("w"));
    assert_eq!(aim(&layout), Some(6));
    layout.set_overview_search(found(), Some("wi"));
    assert_eq!(aim(&layout), Some(4));
    layout.set_overview_search(None, None);
    assert_eq!(aim(&layout), Some(2));
}

#[test]
fn the_pointer_aims_on_its_way_into_a_window() {
    let mut layout = set_up_open();
    let at = |layout: &Layout<TestWindow>, id| center(drawn(layout, id));

    let pos = at(&layout, 6);
    hover(&mut layout, pos);
    assert_eq!(aim(&layout), Some(6));
    // The keys win over a pointer that stays there.
    layout.move_overview_aim(Left);
    hover(&mut layout, pos + Point::from((2., 2.)));
    assert_eq!(aim(&layout), Some(5));
    // Beside the windows it changes nothing.
    hover(&mut layout, Point::from((5., 5.)));
    assert_eq!(aim(&layout), Some(5));
    hover(&mut layout, pos);
    assert_eq!(aim(&layout), Some(6));

    // The box of the empty workspace lights up.
    layout.take_overview_redraws();
    let text = |layout: &Layout<TestWindow>| {
        let captions = monitor(layout, 1).rows.captions();
        let caption = captions.iter().find(|c| c.text.starts_with("Drop"));
        caption.unwrap().color
    };
    let rows = &layout.options.overview.rows;
    let (dark, bright) = (rows.number_color, rows.active_color);
    assert_eq!(text(&layout), dark);
    let (_, places) = places(&strips(), 2);
    hover(&mut layout, center(places[3]));
    assert_eq!(layout.take_overview_redraws().len(), 1);
    frame(&mut layout, 0);
    assert_eq!(text(&layout), bright);
    layout.hover_overview(None);
    frame(&mut layout, 0);
    assert_eq!(text(&layout), dark);
}

#[test]
fn what_is_under_a_point_goes_by_the_strips() {
    let layout = set_up_open();
    let mon = monitor(&layout, 1);
    for id in 1..=7 {
        let rect = drawn(&layout, id);
        for pos in [
            center(rect),
            rect.loc + Point::from((2., 2.)),
            rect.loc + rect.size.to_point() - Point::from((2., 2.)),
        ] {
            let (window, hit) = mon.window_under(pos).unwrap();
            assert_eq!(*window.id(), id);
            assert!(matches!(hit, HitType::Activate { .. }));
            let (ws, _) = mon.workspace_under(pos).unwrap();
            assert!(ws.has_window(&id));
        }
    }
    let (_, places) = places(&strips(), 2);
    let ws = mon.workspace_under_narrow(center(places[3])).unwrap();
    assert!(!ws.has_windows());
    // Between strips, and beside them.
    let between = places[0].loc + Point::from((places[0].size.w + 24., 50.));
    for pos in [between, Point::from((10., 10.))] {
        assert!(mon.window_under(pos).is_none() && mon.workspace_under(pos).is_none());
    }
}

#[test]
fn the_light_is_on_the_aimed_window() {
    let mut layout = set_up_open();
    let route = |layout: &Layout<TestWindow>| monitor(layout, 1).beam.route().unwrap();
    let (_, places) = places(&strips(), 2);

    // In the middle of a row the beam runs above it and comes down before the window. Its place is
    // the exact one, also between two pixels.
    assert_eq!(lit(&layout), [2]);
    let window = drawn(&layout, 2);
    let way = route(&layout);
    assert_eq!(way.start_x, 0.);
    assert_close(way.end, window.loc - Point::from((0., 0.5)), 1.);
    assert_abs_diff_eq!(way.lane, places[0].loc.y - 9., epsilon = 1e-6);
    assert_abs_diff_eq!(way.run_x, way.end.x - 4., epsilon = 1e-9);

    // To the first window of a row it is straight.
    layout.set_overview_aim(Some(5));
    settle(&mut layout);
    assert_eq!(lit(&layout), [5]);
    let way = route(&layout);
    assert_eq!(way.lane, way.end.y);
    assert_abs_diff_eq!(way.lane, places[2].loc.y - 0.5, epsilon = 1e-6);

    // The first one of another strip in the row is not.
    layout.set_overview_aim(Some(4));
    settle(&mut layout);
    assert!(route(&layout).lane < route(&layout).end.y - 8.);

    // A lower window of a column.
    layout.set_overview_aim(Some(3));
    settle(&mut layout);
    let way = route(&layout);
    assert_abs_diff_eq!(way.lane, places[0].loc.y - 9., epsilon = 1e-6);
    assert!(way.end.y > places[0].loc.y + 50.);

    // On the way out it is the focused window again, and on the desktop too.
    check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
    frame(&mut layout, 100);
    assert_eq!(lit(&layout), [2]);
    settle(&mut layout);
    assert_eq!(lit(&layout), [2]);
}

#[test]
fn a_dragged_window_goes_to_the_nearest_strip() {
    let mut layout = set_up_open();
    let (_, places) = places(&strips(), 2);
    let target = |layout: &Layout<TestWindow>, pos| {
        let mon = monitor(layout, 1);
        match mon.insert_position(pos).0 {
            InsertWorkspace::Existing(id) => mon.idx_of_ws(id).unwrap(),
            InsertWorkspace::NewAt(_) => panic!("there are no places between strips"),
        }
    };
    for (idx, place) in places.iter().enumerate() {
        assert_eq!(target(&layout, center(*place)), idx);
        // Its captions are nearer to it than to anything else.
        let below = Point::from((center(*place).x, place.loc.y + place.size.h + 15.));
        assert_eq!(target(&layout, below), idx);
    }
    assert_eq!(target(&layout, Point::from((0., 0.))), 0);
    assert_eq!(target(&layout, Point::from((1279., 0.))), 1);
    let gap_end = Point::from((places[1].loc.x - 5., places[1].loc.y + 5.));
    assert_eq!(target(&layout, gap_end), 1);

    // Nothing moves under a dragged window, except for the columns that part.
    let zoom = monitor(&layout, 1).overview_zoom();
    let before = drawn(&layout, 5);
    drag(&mut layout, 4, center(places[3]));
    settle(&mut layout);
    assert_zoom(&layout, 1, zoom);
    assert_eq!(drawn(&layout, 5), before);
    assert_eq!((aim(&layout), lit(&layout)), (None, vec![]));
    let caption = monitor(&layout, 1).rows.captions();
    let bright = layout.options.overview.rows.active_color;
    let boxes = caption.iter().filter(|c| c.text.starts_with("Drop"));
    let boxes: Vec<bool> = boxes.map(|caption| caption.color == bright).collect();
    assert_eq!(boxes, [false, true], "the one it came from, and the target");

    // The drop makes the last workspace a new one, and the empty one goes.
    let dragged = center(places[3]);
    check_ops_on_layout(&mut layout, [Op::InteractiveMoveEnd { window: 4 }]);
    frame(&mut layout, 0);
    let dropped = drawn(&layout, 4);
    assert!(dropped.contains(dragged), "{dropped:?}");
    settle(&mut layout);
    let mon = monitor(&layout, 1);
    let counts = mon.workspaces.iter().map(|ws| ws.windows().count());
    assert_eq!(counts.collect::<Vec<_>>(), [3, 3, 1, 0]);
    assert!(layout.is_overview_open());

    // Between two columns.
    let (left, right) = (drawn(&layout, 5), drawn(&layout, 6));
    let between = Point::from((right.loc.x - 1., center(left).y));
    drag(&mut layout, 4, between);
    settle(&mut layout);
    let hint = &monitor(&layout, 1).insert_hint;
    let now = drawn(&layout, 6);
    assert!(now.loc.x > right.loc.x, "{now:?} {right:?} {hint:?}");
    check_ops_on_layout(&mut layout, [Op::InteractiveMoveEnd { window: 4 }]);
    settle(&mut layout);
    let ws = &monitor(&layout, 1).workspaces[1];
    let columns = ws.scrolling().rows_columns();
    let order: Vec<usize> = columns.into_iter().flat_map(|c| c.windows).collect();
    assert_eq!(order, [5, 4, 6, 7]);
}

#[test]
fn changes_do_not_make_the_rows_jump() {
    let mut layout = set_up_open();
    let changes = [
        vec![column(8, 900)],
        vec![Op::MoveWindowToWorkspaceDown(true)],
        vec![Op::MoveColumnToWorkspaceDown(true)],
        vec![Op::MoveColumnLeft],
        vec![Op::CloseWindow(5)],
        vec![Op::MoveWorkspaceUp],
        vec![Op::ConsumeOrExpelWindowLeft { id: None }],
        vec![Op::ToggleColumnTabbedDisplay],
        vec![Op::ToggleColumnTabbedDisplay],
        vec![Op::FocusWorkspace(0), Op::MoveWindowToWorkspaceDown(false)],
        vec![Op::CloseWindow(4)],
    ];
    for ops in changes {
        let ids = [1, 2, 3, 4, 5, 6, 7, 8];
        let ids = ids.into_iter().filter(|id| layout.has_window(id));
        let before: Vec<_> = ids.map(|id| (id, center(drawn(&layout, id)))).collect();
        let name = format!("{ops:?}");
        check_ops_on_layout(&mut layout, ops);
        let mut last = before;
        for step in 0..=100 {
            frame(&mut layout, if step == 0 { 0 } else { 10 });
            for (id, last) in &mut last {
                if !layout.has_window(id) {
                    continue;
                }
                let now = center(drawn(&layout, *id));
                let moved = now - *last;
                let far = f64::max(moved.x.abs(), moved.y.abs());
                // The first frame draws what was there. A tab comes to the front at once.
                let max = if name.contains("Tabbed") { 400. } else { 14. };
                assert!(far <= max, "{name}: {id} moved by {moved:?} in step {step}");
                *last = now;
            }
        }
        settle(&mut layout);
    }
}

#[test]
fn a_canvas_is_one_cell() {
    let mut options = rows_options();
    options.layout.focus_beam.off = false;
    let mut layout = set_up(options);
    let ops = [
        Op::FocusWorkspace(2),
        Op::ToggleWorkspaceMode,
        Op::CompleteAnimations,
        Op::ToggleOverview,
    ];
    check_ops_on_layout(&mut layout, ops);
    settle(&mut layout);
    let mon = monitor(&layout, 1);
    let ws = mon.workspaces[2].id();
    let cells = mon.rows_cells();
    let cell = cells.iter().find(|cell| cell.ws_idx == 2).unwrap();
    let zoom = mon.overview_zoom();
    assert_abs_diff_eq!(cell.rect.size.w, (1216. - 24.) * zoom, epsilon = 1.);
    assert_abs_diff_eq!(cell.rect.size.h, HEIGHT * zoom, epsilon = 1.);

    // What sticks out of it is neither drawn nor hit.
    let clip = mon.rows_canvas_clip(&mon.workspaces[2]).unwrap();
    assert_eq!(clip.size, Size::from((1216. - 24., HEIGHT)));
    assert!(mon.rows_canvas_clip(&mon.workspaces[0]).is_none());
    for x in [-10., cell.rect.size.w + 10.] {
        let beside = cell.rect.loc + Point::from((x, cell.rect.size.h / 2.));
        let window = mon.window_under(beside).map(|(window, _)| *window.id());
        assert!(!window.is_some_and(|id| mon.workspaces[2].has_window(&id)));
    }
    assert_eq!(mon.workspace_under(center(cell.rect)).unwrap().0.id(), ws);

    // The keys stop there once. There is a frame, but no beam.
    let active = focus(&layout).unwrap();
    assert_eq!((aim(&layout), lit(&layout)), (Some(active), vec![active]));
    assert!(monitor(&layout, 1).beam.route().is_none());
    layout.move_overview_aim(Right);
    assert_eq!(aim(&layout), Some(1));
    layout.move_overview_aim(Left);
    assert_eq!(aim(&layout), Some(active));
    // One caption, with the number of the other windows.
    let captions = monitor(&layout, 1).rows.captions();
    assert!(captions.iter().any(|caption| caption.text.ends_with("+2")));
}

#[test]
fn tabs_floating_windows_and_fullscreen_have_their_places() {
    let mut layout = set_up(rows_options());
    let ops = [
        // Window 3 is behind 2.
        Op::ToggleColumnTabbedDisplay,
        Op::FocusWorkspace(1),
        Op::AddWindow {
            params: TestWindowParams {
                is_floating: true,
                ..TestWindowParams::new(8)
            },
        },
        Op::ToggleOverview,
    ];
    check_ops_on_layout(&mut layout, ops);
    settle(&mut layout);
    // A dialog in the middle of the screen, over window 4 or next to it.
    let mon = monitor(&layout, 1);
    let (dialog, below) = (drawn(&layout, 8), drawn(&layout, 4));
    let cell = mon.rows_cells().into_iter().find(|cell| cell.ws_idx == 1);
    let cell = cell.unwrap().rect;
    for rect in [dialog, below] {
        let (left, right) = (rect.loc.x, rect.loc.x + rect.size.w);
        assert!(cell.loc.x <= left + 1. && right <= cell.loc.x + cell.size.w + 1.);
    }
    let windows = mon.rows_windows();
    let caption = |id| {
        let window = windows.iter().find(|w| w.id == id).unwrap();
        (window.ws_idx, window.column, window.line, window.is_stop)
    };
    assert_eq!(caption(4), (1, 0, 0, true));
    assert_eq!(caption(8), (1, 0, 1, true));
    assert_eq!(caption(2), (0, 1, 0, true));
    assert_eq!(caption(3), (0, 1, 1, false));
    // There is no way for a beam to a dialog.
    assert_eq!((aim(&layout), lit(&layout)), (Some(8), vec![8]));
    assert!(mon.beam.route().is_none());

    // The keys go past a hidden tab; a search that finds it lights the one in front of it.
    layout.set_overview_aim(Some(2));
    layout.move_overview_aim(Right);
    assert_eq!(aim(&layout), Some(4));
    layout.set_overview_highlight(Some([3].into_iter().collect()));
    frame(&mut layout, 0);
    assert_eq!((aim(&layout), lit(&layout)), (Some(3), vec![2]));
    layout.set_overview_highlight(None);

    // A fullscreen window is as high as the screen.
    check_ops_on_layout(&mut layout, [Op::ToggleOverview, Op::FocusWorkspace(2)]);
    settle(&mut layout);
    check_ops_on_layout(&mut layout, [Op::FullscreenWindow(7), Op::ToggleOverview]);
    settle(&mut layout);
    let zoom = monitor(&layout, 1).overview_zoom();
    let fullscreen = drawn(&layout, 7);
    assert_abs_diff_eq!(fullscreen.size.h, 720. * zoom, epsilon = 1.);
    assert!(drawn(&layout, 5).loc.y >= 60. - 1.);
    assert!(room().area.contains(center(fullscreen)));

    // There it has edges, and the light like any other. Not on the desktop.
    let light = |layout: &Layout<TestWindow>| {
        let alpha = tile(layout, 7).focus_frame().alpha(1.);
        (lit(layout), alpha, monitor(layout, 1).beam.route())
    };
    let (ids, alpha, route) = light(&layout);
    assert_eq!((ids, alpha), (vec![7], 1.));
    let end = fullscreen.loc - Point::from((0., 0.5));
    assert_close(route.unwrap().end, end, 1.);
    check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
    settle(&mut layout);
    let (_, alpha, route) = light(&layout);
    assert_eq!(alpha, 0.);
    assert!(route.is_none());
}

#[test]
fn more_than_fits_scrolls_with_the_aim() {
    let mut layout = check_ops_with_options(rows_options(), [Op::AddOutput(1)]);
    // Strips that take a row each, and the least zoom.
    for id in 1..=9 {
        let ops = [column(id, 12000), Op::FocusWorkspaceDown];
        check_ops_on_layout(&mut layout, ops);
    }
    check_ops_on_layout(&mut layout, [Op::FocusWorkspace(0), Op::ToggleOverview]);
    settle(&mut layout);
    assert_zoom(&layout, 1, 0.08);
    let area = room().area;
    let bottom = area.loc.y + area.size.h;
    let is_in_sight = |layout: &Layout<TestWindow>, id| {
        let rect = drawn(layout, id);
        area.loc.y - 1. <= rect.loc.y && rect.loc.y + rect.size.h <= bottom
    };
    assert!(is_in_sight(&layout, 1) && !is_in_sight(&layout, 9));
    layout.set_overview_aim(Some(9));
    settle(&mut layout);
    let rects = [1, 9].map(|id| drawn(&layout, id));
    assert!(
        !is_in_sight(&layout, 1) && is_in_sight(&layout, 9),
        "{rects:?}"
    );
    layout.move_overview_aim(Up);
    let before = drawn(&layout, 8);
    settle(&mut layout);
    assert_eq!(drawn(&layout, 8), before, "it was in sight");
}

#[test]
fn every_output_has_its_own_rows_and_there_is_one_aim() {
    let mut layout = set_up(rows_options());
    let ops = [
        Op::AddOutput(2),
        Op::FocusOutput(2),
        column(8, 500),
        Op::FocusOutput(1),
        Op::ToggleOverview,
    ];
    check_ops_on_layout(&mut layout, ops);
    settle(&mut layout);
    assert_zoom(&layout, 2, 0.46);
    assert!(monitor(&layout, 1).overview_zoom() < 0.46);
    assert_eq!(lit(&layout), [2]);

    let second = output(&layout, 2);
    let rect = monitor(&layout, 2).rows_windows()[0].rect;
    layout.hover_overview(Some((&second, center(rect))));
    frame(&mut layout, 0);
    assert_eq!((aim(&layout), lit(&layout)), (Some(8), vec![8]));
    let has_beam = |n| monitor(&layout, n).beam.route().is_some();
    assert!(has_beam(2) && !has_beam(1));
    // The keys stay there.
    layout.move_overview_aim(Right);
    assert_eq!(aim(&layout), Some(8));
    layout.confirm_overview();
    settle(&mut layout);
    assert_eq!(focus(&layout), Some(8));
    assert_eq!(layout.active_output(), Some(&second));

    // Without outputs, and back.
    let ops = [
        Op::ToggleOverview,
        Op::RemoveOutput(1),
        Op::RemoveOutput(2),
        Op::AdvanceAnimations { msec_delta: 10 },
        Op::AddOutput(1),
    ];
    check_ops_on_layout(&mut layout, ops);
    settle(&mut layout);
    let count = monitor(&layout, 1).rows_windows().len();
    assert_eq!(count, 8);
}

#[test]
fn captions_say_what_is_there() {
    let mut options = rows_options();
    options.overview.rows.margins.top = 0.;
    let mut layout = check_ops_with_options(options, [Op::AddOutput(1)]);
    // Seven windows in a column.
    for id in 1..=7 {
        check_ops_on_layout(&mut layout, [column(id, 400)]);
        if id > 1 {
            let ops = [Op::ConsumeOrExpelWindowLeft { id: None }];
            check_ops_on_layout(&mut layout, ops);
        }
    }
    check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
    settle(&mut layout);
    let texts = |layout: &Layout<TestWindow>| -> Vec<String> {
        let captions = monitor(layout, 1).rows.captions();
        captions
            .iter()
            .map(|caption| caption.text.clone())
            .collect()
    };
    let expected = [
        "Window 1",
        "Window 2",
        "Window 3",
        "Window 4",
        "+3 more",
        "1",
        "Drop a window here",
        "2",
    ];
    assert_eq!(texts(&layout), expected);
    let captions = monitor(&layout, 1).rows.captions();
    assert!(captions[0].icon.is_some() && captions[4].icon.is_none());

    // What was searched for is marked.
    layout.set_overview_search(Some([3].into_iter().collect()), Some("DOW 3"));
    frame(&mut layout, 0);
    let captions = monitor(&layout, 1).rows.captions();
    let marks: Vec<_> = captions.iter().map(|c| c.mark.clone()).collect();
    assert_eq!(marks[2], Some(3..8));
    assert!(marks.iter().flatten().count() == 1);
    // It is over with the overview.
    let ops = [Op::ToggleOverview, Op::CompleteAnimations];
    check_ops_on_layout(&mut layout, ops);
    check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
    settle(&mut layout);
    let captions = monitor(&layout, 1).rows.captions();
    assert!(captions.iter().all(|caption| caption.mark.is_none()));

    // Icons go when a window gets too narrow for them.
    check_ops_on_layout(&mut layout, [column(8, 100)]);
    settle(&mut layout);
    let captions = monitor(&layout, 1).rows.captions();
    assert!(captions.iter().all(|caption| caption.icon.is_none()));
}

#[test]
fn strokes_of_icons_follow_the_config_while_they_are_shown() {
    use niri_config::{IconCap, IconJoin, IconStroke};

    // One window, wide enough for an icon.
    let mut layout = check_ops_with_options(rows_options(), [Op::AddOutput(1)]);
    check_ops_on_layout(&mut layout, [column(1, 800), Op::ToggleOverview]);
    settle(&mut layout);
    let strokes = |layout: &Layout<TestWindow>| -> Vec<IconStroke> {
        let captions = monitor(layout, 1).rows.captions();
        let with_icon = captions.iter().filter(|caption| caption.icon.is_some());
        with_icon.map(|caption| caption.icon_stroke).collect()
    };
    let round = strokes(&layout);
    assert!(!round.is_empty());
    assert!(round.iter().all(|stroke| *stroke == IconStroke::default()));

    let mut options = rows_options();
    options.overview.rows.icon_cap = IconCap::Square;
    options.overview.rows.icon_join = IconJoin::Miter;
    layout.update_options(options);
    frame(&mut layout, 0);
    let square = IconStroke {
        cap: IconCap::Square,
        join: IconJoin::Miter,
    };
    assert_eq!(strokes(&layout), vec![square; round.len()]);
}

#[test]
fn rows_can_be_switched_on_and_off_while_they_are_shown() {
    let mut layout = set_up_open();
    let rows = drawn(&layout, 5);
    layout.set_overview_aim(Some(5));
    layout.update_options(options());
    settle(&mut layout);
    assert!(!monitor(&layout, 1).is_in_rows());
    assert_eq!(aim(&layout), None);
    layout.update_options(rows_options());
    settle(&mut layout);
    assert_close(drawn(&layout, 5).loc, rows.loc, 1.);
}

#[test]
fn windows_in_rows_are_filtered() {
    use crate::render_helpers::minify::MinifyMode;

    let mut layout = set_up_open();
    let filter = |layout: &Layout<TestWindow>| monitor(layout, 1).rows_filter();
    assert_eq!(filter(&layout), MinifyMode::Sharp);
    // The cheaper one on the way, and nothing on the desktop.
    check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
    advance(&mut layout, 100);
    assert_eq!(filter(&layout), MinifyMode::Box);
    settle(&mut layout);
    assert_eq!(filter(&layout), MinifyMode::Off);

    // Not in the vertical overview either, and not if the config says so.
    let mut vertical = options();
    vertical.overview.rows.off = true;
    let mut rough = options();
    rough.overview.rows.off = false;
    rough.layout.canvas.smooth_zoom_out = false;
    for options in [vertical, rough] {
        let ops = [Op::ToggleOverview, Op::CompleteAnimations];
        let mut layout = check_ops_with_options(options, output_with_windows(1, [1]));
        check_ops_on_layout(&mut layout, ops);
        assert_eq!(filter(&layout), MinifyMode::Off);
    }
}

/// `count` workspaces with a window each and, after them, empty ones up to number `last`, which the
/// user goes to. The overview is open.
fn set_up_with_empty(count: usize, last: usize) -> Layout<TestWindow> {
    let mut options = rows_options();
    options.layout.create_workspaces_by_index = true;
    let mut layout = check_ops_with_options(options, [Op::AddOutput(1)]);
    for id in 1..=count {
        layout.switch_workspace(layout.resolve_workspace_index(None, id as u8));
        check_ops_on_layout(&mut layout, [column(id, 500)]);
    }
    settle(&mut layout);
    layout.switch_workspace(layout.resolve_workspace_index(None, last as u8));
    settle(&mut layout);
    check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
    settle(&mut layout);
    layout
}

/// The numbers of the workspaces with a cell, in order.
fn shown_numbers(layout: &Layout<TestWindow>) -> Vec<usize> {
    let cells = monitor(layout, 1).rows_cells();
    let mut numbers: Vec<_> = cells.iter().map(|cell| cell.ws_idx + 1).collect();
    numbers.sort();
    numbers
}

/// Whether each box is lit, and the white numbers.
fn marks(layout: &Layout<TestWindow>) -> (Vec<bool>, Vec<String>) {
    let bright = layout.options.overview.rows.active_color;
    let captions = monitor(layout, 1).rows.captions();
    let boxes = captions.iter().filter(|c| c.text.starts_with("Drop"));
    let numbers = captions.iter().filter(|c| c.text.parse::<u8>().is_ok());
    let numbers = numbers.filter(|c| c.color == bright);
    (
        boxes.map(|c| c.color == bright).collect(),
        numbers.map(|c| c.text.clone()).collect(),
    )
}

/// The layout is the one of the design: the strips and one empty box.
#[track_caller]
fn check_one_box(layout: &Layout<TestWindow>, count: usize) -> Rectangle<f64, Logical> {
    let mut strips = vec![Strip::Windows(500.); count];
    strips.push(Strip::Spare((1216. - GAPS) / 2. - GAPS));
    let (zoom, places) = places(&strips, 1);
    assert_zoom(layout, 1, zoom);
    for id in 1..=count {
        assert_close(drawn(layout, id).loc, places[id - 1].loc, 1.);
    }
    let cells = monitor(layout, 1).rows_cells();
    let last = cells.iter().max_by_key(|cell| cell.ws_idx).unwrap().rect;
    assert_close(last.loc, places[count].loc, 1.);
    assert_abs_diff_eq!(last.size.w, places[count].size.w, epsilon = 1.);
    last
}

#[test]
fn one_empty_workspace_at_the_end_is_one_box() {
    // The user is at a window.
    let layout = set_up_with_empty(5, 5);
    assert_eq!(shown_numbers(&layout), [1, 2, 3, 4, 5, 6]);
    check_one_box(&layout, 5);
    assert_eq!(aim(&layout), Some(5));
    assert_eq!(marks(&layout), (vec![false], vec![]));

    // And on the empty one.
    let layout = set_up_with_empty(5, 6);
    assert_eq!(shown_numbers(&layout), [1, 2, 3, 4, 5, 6]);
    check_one_box(&layout, 5);
    assert_eq!(marks(&layout), (vec![true], vec!["6".to_owned()]));
}

#[test]
fn four_empty_workspaces_at_the_end_are_one_box() {
    let mut layout = set_up_with_empty(5, 9);
    assert_eq!(monitor(&layout, 1).workspaces.len(), 9);
    // It is the last one, where the user is.
    assert_eq!(shown_numbers(&layout), [1, 2, 3, 4, 5, 9]);
    let place = check_one_box(&layout, 5);
    assert_eq!(marks(&layout), (vec![true], vec!["9".to_owned()]));
    assert_eq!((aim(&layout), lit(&layout)), (None, vec![]));
    assert!(monitor(&layout, 1).beam.route().is_none());

    // Only one light: it goes to the window that a key aims at, and the number stays white.
    layout.move_overview_aim(Right);
    settle(&mut layout);
    assert_eq!(lit(&layout), [1]);
    assert_eq!(marks(&layout), (vec![false], vec!["9".to_owned()]));
    layout.set_overview_aim(None);
    settle(&mut layout);
    assert_eq!(marks(&layout).0, [true]);

    // Enter stays there.
    layout.confirm_overview();
    settle(&mut layout);
    assert_eq!(monitor(&layout, 1).active_workspace_idx, 8);

    // A window that is dropped on the box goes to the workspace with its number.
    check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
    settle(&mut layout);
    let zoom = monitor(&layout, 1).overview_zoom();
    drag(&mut layout, 5, center(place));
    settle(&mut layout);
    // The rows stay under it, also the place that it came from.
    assert_zoom(&layout, 1, zoom);
    assert_eq!(shown_numbers(&layout), [1, 2, 3, 4, 5, 9]);
    assert_eq!(marks(&layout).0.iter().filter(|lit| **lit).count(), 1);
    check_ops_on_layout(&mut layout, [Op::InteractiveMoveEnd { window: 5 }]);
    settle(&mut layout);
    let mon = monitor(&layout, 1);
    assert!(mon.workspaces[8].has_window(&5));
    // The empty ones before it have one box too now.
    assert_eq!(shown_numbers(&layout), [1, 2, 3, 4, 5, 9, 10]);
}

#[test]
fn the_box_is_the_empty_workspace_that_the_user_is_on() {
    let mut layout = set_up_with_empty(5, 9);
    let before = check_one_box(&layout, 5);
    // From the last one to one in the middle, which leaves one after it.
    layout.switch_workspace(6);
    frame(&mut layout, 0);
    assert_eq!(shown_numbers(&layout), [1, 2, 3, 4, 5, 7]);
    settle(&mut layout);
    assert_eq!(shown_numbers(&layout), [1, 2, 3, 4, 5, 7]);
    assert!(monitor(&layout, 1).workspaces.len() > 7);
    assert_eq!(check_one_box(&layout, 5), before);
    assert_eq!(marks(&layout), (vec![true], vec!["7".to_owned()]));

    // Away from them it is the first one.
    layout.switch_workspace(0);
    settle(&mut layout);
    assert_eq!(shown_numbers(&layout), [1, 2, 3, 4, 5, 6]);
    assert_eq!(marks(&layout), (vec![false], vec![]));

    // Between windows there is one narrow box.
    let mut layout = set_up_with_empty(2, 6);
    check_ops_on_layout(&mut layout, [column(3, 500)]);
    settle(&mut layout);
    assert_eq!(shown_numbers(&layout), [1, 2, 3, 6, 7]);
    layout.switch_workspace(4);
    settle(&mut layout);
    assert_eq!(shown_numbers(&layout), [1, 2, 5, 6, 7]);
    // The one of the active workspace comes first.
    assert_eq!(marks(&layout), (vec![true, false], vec!["5".to_owned()]));
}
