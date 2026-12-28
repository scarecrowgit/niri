//! ashd: tests for `share-width-up-to`.

use niri_config::PresetSize;

use super::*;

const W: f64 = 1280.;
/// With this one halves, thirds and quarters are whole pixels.
const GAP: f64 = 8.;

fn options_with(up_to: u8, center: CenterFocusedColumn) -> Options {
    Options {
        layout: niri_config::Layout {
            share_width_up_to: up_to,
            center_focused_column: center,
            gaps: GAP,
            struts: niri_config::Struts {
                top: FloatOrInt(39.),
                ..Default::default()
            },
            ..Default::default()
        },
        ..Default::default()
    }
}

fn options(up_to: u8) -> Options {
    options_with(up_to, CenterFocusedColumn::Never)
}

/// Width of a tile that is this share of the screen.
fn share(share: f64) -> f64 {
    (W - GAP) * share - GAP
}

/// A window as it opens: with the size that it is asked for before it is there.
fn open(layout: &mut Layout<TestWindow>, id: usize) {
    open_with(layout, TestWindowParams::new(id));
}

fn open_with(layout: &mut Layout<TestWindow>, params: TestWindowParams) {
    open_and(layout, params, ActivateWindow::Yes);
}

fn open_and(
    layout: &mut Layout<TestWindow>,
    mut params: TestWindowParams,
    activate: ActivateWindow,
) {
    let rules = params.rules.clone().unwrap_or_default();
    let ws = layout.active_workspace().unwrap();
    let width = ws.resolve_default_width(rules.default_width, false);
    let is_full_width = rules.open_maximized == Some(true);
    let asked = match is_full_width {
        true => Some(PresetSize::Proportion(1.)),
        false => width,
    };
    let size = ws.new_window_size(asked, None, false, &rules, params.min_max_size);
    params.bbox = Rectangle::from_size(size);
    layout.add_window(
        TestWindow::new(params),
        AddWindowTarget::Auto,
        width,
        None,
        is_full_width,
        false,
        activate,
    );
    layout.verify_invariants();
}

/// Everything answers and comes to rest.
fn settle(layout: &mut Layout<TestWindow>) {
    let ids: Vec<usize> = layout.windows().map(|(_, win)| win.0.id).collect();
    for _ in 0..2 {
        let answers = ids.iter().map(|id| Op::Communicate(*id));
        check_ops_on_layout(layout, answers);
    }
    check_ops_on_layout(layout, [Op::CompleteAnimations]);
}

fn run(layout: &mut Layout<TestWindow>, op: Op) {
    check_ops_on_layout(layout, [op]);
    settle(layout);
}

/// The columns of the active workspace: the first window, its left edge on the screen and its
/// width, as they are drawn.
fn columns(layout: &Layout<TestWindow>) -> Vec<(usize, f64, f64)> {
    let ws = layout.active_workspace().unwrap();
    let positions: Vec<_> = ws.scrolling().tiles_with_render_positions().collect();
    let columns = ws.scrolling().columns();
    let columns = columns.map(|column| {
        let (tile, _) = column.tiles().next().unwrap();
        let id = tile.window().0.id;
        let (_, pos, _) = positions
            .iter()
            .find(|(tile, _, _)| tile.window().0.id == id)
            .unwrap();
        (id, pos.x, tile.animated_tile_size().w)
    });
    columns.collect()
}

#[track_caller]
fn assert_columns(layout: &Layout<TestWindow>, expected: &[(usize, f64, f64)]) {
    let columns = columns(layout);
    let is_close = columns.len() == expected.len()
        && columns.iter().zip(expected).all(|(a, b)| {
            a.0 == b.0 && (a.1 - b.1).abs() <= 1.01 && (a.2 - b.2).abs() <= 1.01
            //
        });
    assert!(is_close, "{columns:?}\nexpected {expected:?}");
}

fn with(up_to: u8, windows: usize) -> Layout<TestWindow> {
    with_options(options(up_to), windows)
}

fn with_options(options: Options, windows: usize) -> Layout<TestWindow> {
    let mut layout = check_ops_with_options(options, [Op::AddOutput(1)]);
    for id in 1..=windows {
        open(&mut layout, id);
        settle(&mut layout);
    }
    layout
}

/// Left edge of the second of two halves.
fn second() -> f64 {
    2. * GAP + share(0.5)
}

const CENTERINGS: [CenterFocusedColumn; 3] = [
    CenterFocusedColumn::Never,
    CenterFocusedColumn::Always,
    CenterFocusedColumn::OnOverflow,
];

#[test]
fn few_columns_fill_the_screen() {
    for center in CENTERINGS {
        let mut layout = with_options(options_with(2, center), 1);
        assert_columns(&layout, &[(1, GAP, share(1.))]);
        // Not maximized to the edges.
        let (_, window) = layout.windows().next().unwrap();
        assert!(window.pending_sizing_mode().is_normal());

        open(&mut layout, 2);
        settle(&mut layout);
        let halves = [(1, GAP, share(0.5)), (2, second(), share(0.5))];
        assert_columns(&layout, &halves);
        // The view does not follow the focus.
        run(&mut layout, Op::FocusColumnLeft);
        assert_columns(&layout, &halves);
    }
}

#[test]
fn second_window_opens_in_its_width() {
    let mut layout = with(2, 1);
    open(&mut layout, 2);
    let window = |layout: &Layout<TestWindow>, id| {
        let (_, window) = layout.windows().find(|(_, win)| win.0.id == id).unwrap();
        (window.0.bbox.get().size, window.0.requested_size.get())
    };
    // It had the right size before it was there, and is asked for no other one.
    let (size, requested) = window(&layout, 2);
    assert_eq!(f64::from(size.w), share(0.5));
    assert_eq!(requested, Some(size));
    // The first one is asked for its half right away.
    let (_, requested) = window(&layout, 1);
    assert_eq!(requested.map(|size| size.w), Some(size.w));
    let ws = layout.active_workspace().unwrap();
    let width = ws.resolve_default_width(None, false);
    assert_eq!(width, Some(PresetSize::Proportion(0.5)));
}

/// The window that the pointer hits at this place of the screen.
fn under(layout: &Layout<TestWindow>, x: f64) -> Option<usize> {
    let ws = layout.active_workspace().unwrap();
    let hit = ws.window_under(Point::from((x, 300.)));
    hit.map(|(window, _)| window.0.id)
}

fn wait(layout: &mut Layout<TestWindow>, msec_delta: i32) {
    check_ops_on_layout(layout, [Op::AdvanceAnimations { msec_delta }]);
}

#[test]
fn a_new_window_is_at_its_place_at_once() {
    // Whatever the window that was there does, and with the focus or without it.
    for center in CENTERINGS {
        for activate in [ActivateWindow::Yes, ActivateWindow::No] {
            let mut layout = with_options(options_with(2, center), 1);
            open_and(&mut layout, TestWindowParams::new(2), activate);
            let waiting = [(1, GAP, share(1.)), (2, second(), share(0.5))];
            for ms in [0, 0, 16, 100, 280, 400, 5000] {
                wait(&mut layout, ms);
                assert_columns(&layout, &waiting);
                // The new one is over the other one.
                assert_eq!(under(&layout, second() + 100.), Some(2));
                assert_eq!(under(&layout, W - GAP - 5.), Some(2));
                assert_eq!(under(&layout, second() - 20.), Some(1));
                // In the middle of the first one, but at the left edge of the second one.
                let ws = layout.active_workspace().unwrap();
                let edges = ws.resize_edges_under(Point::from((second() + 20., 360.)));
                assert_eq!(edges, Some(ResizeEdge::LEFT));
            }
            // Nothing keeps drawing for a window that does not answer.
            assert!(!layout.are_animations_ongoing(None));
            let focus = layout.focus().map(|win| win.0.id);
            assert_eq!(focus == Some(2), matches!(activate, ActivateWindow::Yes));

            // The focus does not change it.
            for id in [1, 2] {
                check_ops_on_layout(&mut layout, [Op::FocusWindow(id)]);
                wait(&mut layout, 0);
                assert_columns(&layout, &waiting);
                assert_eq!(under(&layout, second() + 100.), Some(2));
            }

            // It shrinks under the new one, which stays.
            check_ops_on_layout(&mut layout, [Op::Communicate(1)]);
            for _ in 0..200 {
                wait(&mut layout, 4);
                let now = columns(&layout);
                assert!((now[0].1 - GAP).abs() <= 1.01, "{now:?}");
                assert!((now[1].1 - second()).abs() <= 1.01, "{now:?}");
            }
            settle(&mut layout);
            assert_columns(&layout, &[(1, GAP, share(0.5)), (2, second(), share(0.5))]);
        }
    }
}

#[test]
fn a_third_of_three_is_at_its_place_at_once() {
    let third = share(1. / 3.);
    let half = share(0.5);
    let step = third + GAP;
    for answers in [[1, 2], [2, 1]] {
        let mut layout = with(3, 2);
        open(&mut layout, 3);
        // The second one goes to its place from where it is.
        let expected = [
            (1, GAP, half),
            (2, second(), half),
            (3, GAP + 2. * step, third),
        ];
        assert_columns(&layout, &expected);
        wait(&mut layout, 5000);
        wait(&mut layout, 0);
        let expected = [
            (1, GAP, half),
            (2, GAP + step, half),
            (3, GAP + 2. * step, third),
        ];
        assert_columns(&layout, &expected);
        assert_eq!(under(&layout, GAP + 2. * step + 20.), Some(3));

        for id in answers {
            check_ops_on_layout(&mut layout, [Op::Communicate(id)]);
            for _ in 0..100 {
                wait(&mut layout, 8);
                let x = columns(&layout)[2].1;
                assert!((x - GAP - 2. * step).abs() <= 1.01, "{x}");
            }
        }
        let thirds = [
            (1, GAP, third),
            (2, GAP + step, third),
            (3, GAP + 2. * step, third),
        ];
        assert_columns(&layout, &thirds);
    }
}

#[test]
fn a_window_that_does_not_take_its_width_gets_its_room() {
    // It answers with another width, or with the one that it has.
    for width in [900, share(1.) as i32] {
        let mut layout = with(2, 1);
        let size = Some(Size::from((width, 500)));
        check_ops_on_layout(&mut layout, [Op::SetForcedSize { id: 1, size }]);
        open(&mut layout, 2);
        settle(&mut layout);
        wait(&mut layout, 0);
        settle(&mut layout);
        // They do not fit together, so the focused one is shown whole.
        let right = W - GAP - share(0.5);
        let width = f64::from(width);
        let expected = [(1, right - GAP - width, width), (2, right, share(0.5))];
        assert_columns(&layout, &expected);
    }
}

#[test]
fn other_changes_before_the_answer() {
    let quarter = share(0.25);
    let half = share(0.5);
    let narrow = SizeChange::SetProportion(25.);
    let open_two = || {
        let mut layout = with(2, 1);
        open(&mut layout, 2);
        layout
    };
    let mut layout = open_two();
    let change = Op::SetWindowWidth {
        id: Some(1),
        change: narrow,
    };
    run(&mut layout, change);
    assert_columns(&layout, &[(1, GAP, quarter), (2, 2. * GAP + quarter, half)]);

    let mut layout = open_two();
    check_ops_on_layout(&mut layout, [Op::FocusWindow(1), Op::MaximizeColumn]);
    settle(&mut layout);
    wait(&mut layout, 0);
    settle(&mut layout);
    let full = share(1.);
    assert_columns(&layout, &[(1, GAP, full), (2, 2. * GAP + full, half)]);

    let mut layout = open_two();
    run(&mut layout, Op::CloseWindow(2));
    assert_columns(&layout, &[(1, GAP, full)]);

    let mut layout = open_two();
    run(&mut layout, Op::CloseWindow(1));
    assert_columns(&layout, &[(2, GAP, full)]);

    let mut layout = open_two();
    let away = Op::MoveWindowToWorkspace {
        window_id: Some(1),
        workspace_idx: 1,
    };
    run(&mut layout, away);
    assert_columns(&layout, &[(2, GAP, full)]);
    run(&mut layout, Op::FocusWorkspaceDown);
    assert_columns(&layout, &[(1, GAP, full)]);
}

#[test]
fn more_columns_scroll() {
    let mut layout = with(2, 3);
    let half = share(0.5);
    let step = half + GAP;
    let at_the_end = [(1, GAP - step, half), (2, GAP, half), (3, second(), half)];
    assert_columns(&layout, &at_the_end);
    // Nobody is asked for another size by a fourth.
    let sizes = |layout: &Layout<TestWindow>| -> Vec<_> {
        let windows = layout.windows();
        windows.map(|(_, win)| win.0.requested_size.get()).collect()
    };
    let before = sizes(&layout);
    open(&mut layout, 4);
    assert_eq!(sizes(&layout)[..3], before);
    run(&mut layout, Op::CloseWindow(4));
    assert_columns(&layout, &at_the_end);
    run(&mut layout, Op::FocusColumnFirst);
    assert_columns(
        &layout,
        &[
            (1, GAP, half),
            (2, second(), half),
            (3, second() + step, half),
        ],
    );
}

#[test]
fn thirds() {
    let mut layout = with(3, 3);
    let third = share(1. / 3.);
    let step = third + GAP;
    let thirds = [
        (1, GAP, third),
        (2, GAP + step, third),
        (3, GAP + 2. * step, third),
    ];
    assert_columns(&layout, &thirds);
    run(&mut layout, Op::CloseWindow(1));
    assert_columns(&layout, &[(2, GAP, share(0.5)), (3, second(), share(0.5))]);
}

#[test]
fn columns_share_again_when_there_are_fewer() {
    let half = share(0.5);
    for center in CENTERINGS {
        // Whichever goes, and wherever the focus was.
        for (closed, focused) in [(1, 1), (1, 2), (1, 3), (2, 2), (2, 3), (3, 3), (3, 1)] {
            let mut layout = with_options(options_with(2, center), 3);
            run(&mut layout, Op::FocusWindow(focused));
            run(&mut layout, Op::CloseWindow(closed));
            let left: Vec<_> = (1..=3).filter(|id| *id != closed).collect();
            let halves = [(left[0], GAP, half), (left[1], second(), half)];
            assert_columns(&layout, &halves);

            for closed in 0..2 {
                let mut layout = with_options(options_with(2, center), 2);
                run(&mut layout, Op::CloseWindow(closed + 1));
                assert_columns(&layout, &[(2 - closed, GAP, share(1.))]);
            }
        }
    }

    // A move to another workspace, and into a column.
    let mut layout = with(2, 2);
    run(&mut layout, Op::MoveWindowToWorkspaceDown(true));
    assert_columns(&layout, &[(2, GAP, share(1.))]);
    run(&mut layout, Op::FocusWorkspaceUp);
    assert_columns(&layout, &[(1, GAP, share(1.))]);
    run(&mut layout, Op::FocusWorkspaceDown);
    run(&mut layout, Op::MoveColumnToWorkspaceUp(true));
    assert_columns(&layout, &[(1, GAP, half), (2, second(), half)]);

    run(&mut layout, Op::ConsumeOrExpelWindowLeft { id: None });
    assert_columns(&layout, &[(1, GAP, share(1.))]);
    run(&mut layout, Op::ConsumeOrExpelWindowRight { id: None });
    assert_columns(&layout, &[(1, GAP, half), (2, second(), half)]);
}

#[test]
fn a_closed_neighbour_leaves_no_hole() {
    // The last of two grows to the left, with its right edge at the edge of the screen.
    let mut layout = with(2, 2);
    check_ops_on_layout(&mut layout, [Op::CloseWindow(1)]);
    check_ops_on_layout(&mut layout, [Op::AdvanceAnimations { msec_delta: 30 }]);
    assert_columns(&layout, &[(2, second(), share(0.5))]);
    check_ops_on_layout(&mut layout, [Op::Communicate(2)]);
    for _ in 0..200 {
        check_ops_on_layout(&mut layout, [Op::AdvanceAnimations { msec_delta: 4 }]);
        let (_, x, width) = columns(&layout)[0];
        assert!((x + width - (W - GAP)).abs() <= 2.01, "{x} {width}");
    }
    settle(&mut layout);
    assert_columns(&layout, &[(2, GAP, share(1.))]);
}

#[test]
fn chosen_widths_stay() {
    let third = share(1. / 3.);
    let half = share(0.5);
    let choices = [
        Op::SetColumnWidth(SizeChange::SetProportion(100. / 3.)),
        Op::SetWindowWidth {
            id: Some(1),
            change: SizeChange::SetProportion(100. / 3.),
        },
        // From full to the first of the presets.
        Op::SwitchPresetColumnWidth,
        Op::SwitchPresetWindowWidth { id: Some(1) },
    ];
    for center in CENTERINGS {
        for choice in choices.clone() {
            let mut layout = with_options(options_with(2, center), 1);
            run(&mut layout, choice);
            assert_columns(&layout, &[(1, GAP, third)]);
            // It counts: the next one is a half, and not full.
            open(&mut layout, 2);
            settle(&mut layout);
            let both = [(1, GAP, third), (2, 2. * GAP + third, half)];
            assert_columns(&layout, &both);
            run(&mut layout, Op::CloseWindow(2));
            assert_columns(&layout, &[(1, GAP, third)]);
            // Elsewhere too.
            run(&mut layout, Op::MoveWindowToWorkspaceDown(true));
            assert_columns(&layout, &[(1, GAP, third)]);
            run(&mut layout, Op::MoveColumnToWorkspaceUp(true));
            assert_columns(&layout, &[(1, GAP, third)]);
        }
    }

    // By dragging an edge.
    let mut layout = with(2, 2);
    let edges = ResizeEdge::RIGHT;
    check_ops_on_layout(
        &mut layout,
        [
            Op::FocusColumnLeft,
            Op::InteractiveResizeBegin { window: 1, edges },
            Op::InteractiveResizeUpdate {
                window: 1,
                dx: -100.,
                dy: 0.,
            },
            Op::Communicate(1),
            Op::InteractiveResizeEnd { window: 1 },
        ],
    );
    settle(&mut layout);
    let narrow = half - 100.;
    assert_columns(&layout, &[(1, GAP, narrow), (2, 2. * GAP + narrow, half)]);
    run(&mut layout, Op::CloseWindow(2));
    assert_columns(&layout, &[(1, GAP, narrow)]);

    // By letting it take what is left.
    let mut layout = with(2, 2);
    run(
        &mut layout,
        Op::SetColumnWidth(SizeChange::SetProportion(25.)),
    );
    run(&mut layout, Op::FocusColumnLeft);
    run(&mut layout, Op::ExpandColumnToAvailableWidth);
    let rest = share(0.75);
    let both = [(1, GAP, rest), (2, 2. * GAP + rest, share(0.25))];
    assert_columns(&layout, &both);
    run(&mut layout, Op::CloseWindow(2));
    assert_columns(&layout, &[(1, GAP, rest)]);
}

#[test]
fn widths_of_rules_stay() {
    let mut layout = with(2, 0);
    let mut params = TestWindowParams::new(1);
    params.rules = Some(ResolvedWindowRules {
        default_width: Some(Some(PresetSize::Proportion(0.25))),
        ..Default::default()
    });
    open_with(&mut layout, params);
    settle(&mut layout);
    assert_columns(&layout, &[(1, GAP, share(0.25))]);
    open(&mut layout, 2);
    settle(&mut layout);
    let second = 2. * GAP + share(0.25);
    assert_columns(&layout, &[(1, GAP, share(0.25)), (2, second, share(0.5))]);

    let mut layout = with(2, 1);
    let mut params = TestWindowParams::new(2);
    params.rules = Some(ResolvedWindowRules {
        open_maximized: Some(true),
        ..Default::default()
    });
    open_with(&mut layout, params);
    settle(&mut layout);
    let widths: Vec<_> = columns(&layout).iter().map(|c| c.2).collect();
    assert_eq!(widths, [share(0.5), share(1.)]);
}

#[test]
fn maximized_columns_share_again_afterwards() {
    let half = share(0.5);
    let mut layout = with(2, 2);
    run(&mut layout, Op::MaximizeColumn);
    let widths = |layout: &Layout<TestWindow>| -> Vec<_> {
        columns(layout).iter().map(|c| c.2).collect() //
    };
    assert_eq!(widths(&layout), [half, share(1.)]);
    open(&mut layout, 3);
    settle(&mut layout);
    assert_eq!(widths(&layout), [half, share(1.), half]);
    run(&mut layout, Op::FocusWindow(2));
    run(&mut layout, Op::MaximizeColumn);
    assert_eq!(widths(&layout), [half, half, half]);

    // There were two when it was maximized, and there is one after that.
    run(&mut layout, Op::CloseWindow(3));
    run(&mut layout, Op::MaximizeColumn);
    run(&mut layout, Op::CloseWindow(1));
    run(&mut layout, Op::MaximizeColumn);
    assert_columns(&layout, &[(2, GAP, share(1.))]);
    open(&mut layout, 4);
    settle(&mut layout);
    assert_eq!(widths(&layout), [half, half]);

    // A chosen width comes back.
    run(
        &mut layout,
        Op::SetColumnWidth(SizeChange::SetProportion(25.)),
    );
    run(&mut layout, Op::MaximizeColumn);
    run(&mut layout, Op::MaximizeColumn);
    assert_eq!(widths(&layout), [half, share(0.25)]);

    // The same for a window that covers the working area up to its edges.
    let mut layout = with(2, 2);
    run(&mut layout, Op::MaximizeWindowToEdges { id: None });
    run(&mut layout, Op::CloseWindow(1));
    run(&mut layout, Op::MaximizeWindowToEdges { id: None });
    assert_columns(&layout, &[(2, GAP, share(1.))]);
}

#[test]
fn a_strip_that_fits_is_shown_whole() {
    let third = share(1. / 3.);
    let narrow = Op::SetColumnWidth(SizeChange::SetProportion(100. / 3.));
    for center in CENTERINGS {
        let mut layout = with_options(options_with(2, center), 0);
        for id in 1..=4 {
            open(&mut layout, id);
            settle(&mut layout);
            run(&mut layout, narrow.clone());
        }
        // More than two now, but they fit.
        run(&mut layout, Op::CloseWindow(1));
        let centered = (W - third) / 2.;
        let start = match center {
            CenterFocusedColumn::Always => centered - 2. * (third + GAP),
            _ => GAP,
        };
        assert_eq!(columns(&layout).len(), 3);
        assert!((columns(&layout)[0].1 - start).abs() <= 1.01, "{center:?}");
        run(&mut layout, Op::CloseWindow(2));
        let both = [(3, GAP, third), (4, 2. * GAP + third, third)];
        assert_columns(&layout, &both);

        // A swipe does not leave it anywhere else.
        for delta in [-300., 300.] {
            let swipe = [
                Op::ViewOffsetGestureBegin {
                    output_idx: 1,
                    workspace_idx: None,
                    is_touchpad: true,
                },
                Op::ViewOffsetGestureUpdate {
                    delta,
                    timestamp: Duration::from_millis(20),
                    is_touchpad: true,
                },
                Op::ViewOffsetGestureEnd {
                    is_touchpad: Some(true),
                },
            ];
            check_ops_on_layout(&mut layout, swipe);
            settle(&mut layout);
            assert_columns(&layout, &both);
        }
    }

    // The option that is about a single column has its way.
    let mut options = options(2);
    options.layout.always_center_single_column = true;
    let mut layout = with_options(options, 1);
    assert_columns(&layout, &[(1, GAP, share(1.))]);
    run(&mut layout, narrow);
    assert_columns(&layout, &[(1, (W - third) / 2., third)]);
}

#[test]
fn columns_of_several_windows_count_once() {
    let half = share(0.5);
    let mut layout = with(2, 3);
    run(&mut layout, Op::ConsumeOrExpelWindowLeft { id: None });
    assert_columns(&layout, &[(1, GAP, half), (2, second(), half)]);
    run(&mut layout, Op::ToggleColumnTabbedDisplay);
    assert_eq!(columns(&layout).len(), 2);
    run(&mut layout, Op::ToggleColumnTabbedDisplay);
    // A window that leaves a column shares, whatever the width of the column was.
    run(&mut layout, Op::CloseWindow(1));
    run(
        &mut layout,
        Op::SetColumnWidth(SizeChange::SetProportion(25.)),
    );
    run(&mut layout, Op::ExpelWindowFromColumn);
    let narrow = share(0.25);
    assert_columns(&layout, &[(2, GAP, narrow), (3, 2. * GAP + narrow, half)]);
}

#[test]
fn swapped_windows_leave_the_widths() {
    let narrow = share(0.25);
    let mut layout = with(2, 3);
    run(&mut layout, Op::ConsumeOrExpelWindowLeft { id: None });
    run(&mut layout, Op::FocusColumnLeft);
    run(
        &mut layout,
        Op::SetColumnWidth(SizeChange::SetProportion(25.)),
    );
    run(
        &mut layout,
        Op::SwapWindowInDirection(ScrollDirection::Right),
    );
    let widths: Vec<_> = columns(&layout).iter().map(|c| c.2).collect();
    assert_eq!(widths, [narrow, share(0.5)]);
    run(&mut layout, Op::CloseWindow(1));
    run(&mut layout, Op::CloseWindow(2));
    assert_eq!(columns(&layout).len(), 1);
}

#[test]
fn canvas_keeps_the_sizes_and_the_strip_comes_back() {
    let half = share(0.5);
    let mut layout = with(2, 2);
    let size = |layout: &Layout<TestWindow>, id| {
        let (_, window) = layout.windows().find(|(_, win)| win.0.id == id).unwrap();
        window.0.requested_size.get().unwrap().w
    };
    run(&mut layout, Op::ToggleWorkspaceMode);
    assert_eq!([size(&layout, 1), size(&layout, 2)], [half as i32; 2]);
    // A window opens on a canvas as it always did.
    let ws = layout.active_workspace().unwrap();
    assert_eq!(ws.resolve_default_width(None, false), None);

    // The strip is as it was, or shares the screen among those that are left.
    run(&mut layout, Op::ToggleWorkspaceMode);
    assert_columns(&layout, &[(1, GAP, half), (2, second(), half)]);
    run(&mut layout, Op::ToggleWorkspaceMode);
    run(&mut layout, Op::CloseWindow(1));
    run(&mut layout, Op::ToggleWorkspaceMode);
    assert_columns(&layout, &[(2, GAP, share(1.))]);

    // And a chosen width is still there.
    run(
        &mut layout,
        Op::SetColumnWidth(SizeChange::SetProportion(25.)),
    );
    run(&mut layout, Op::ToggleWorkspaceMode);
    run(&mut layout, Op::ToggleWorkspaceMode);
    assert_columns(&layout, &[(2, GAP, share(0.25))]);
    open(&mut layout, 3);
    settle(&mut layout);
    let second = 2. * GAP + share(0.25);
    assert_columns(&layout, &[(2, GAP, share(0.25)), (3, second, half)]);
}

#[test]
fn a_shared_window_floats_in_the_default_width() {
    let half = share(0.5);
    for windows in [1, 2] {
        let mut layout = with(2, windows);
        run(&mut layout, Op::ToggleWindowFloating { id: None });
        let ws = layout.active_workspace().unwrap();
        let tile = ws.floating().tiles().next().unwrap();
        assert_eq!(tile.tile_size().w, half);
        // Back in the strip it shares.
        run(&mut layout, Op::ToggleWindowFloating { id: None });
        let widths: Vec<_> = columns(&layout).iter().map(|c| c.2).collect();
        assert_eq!(widths, vec![share(1. / windows as f64); windows]);
    }

    // One that is fullscreen has no size to go by.
    let mut layout = with(2, 1);
    run(&mut layout, Op::FullscreenWindow(1));
    run(&mut layout, Op::ToggleWindowFloating { id: None });

    let mut layout = with(2, 1);
    run(
        &mut layout,
        Op::SetColumnWidth(SizeChange::SetProportion(75.)),
    );
    run(&mut layout, Op::ToggleWindowFloating { id: None });
    let ws = layout.active_workspace().unwrap();
    let tile = ws.floating().tiles().next().unwrap();
    assert_eq!(tile.tile_size().w, share(0.75));
}

#[test]
fn fullscreen_windows_come_back_to_their_share() {
    let half = share(0.5);
    for fullscreen_workspaces in [false, true] {
        let mut options = options(2);
        options.layout.fullscreen_workspaces = fullscreen_workspaces;
        let mut layout = with_options(options, 2);
        run(&mut layout, Op::FullscreenWindow(2));
        if fullscreen_workspaces {
            // A window that opens over it opens next to the one that is left.
            let MonitorSet::Normal { monitors, .. } = &layout.monitor_set else {
                unreachable!()
            };
            let ws = monitors[0].new_window_workspace_ref();
            assert_eq!(ws.windows().map(|win| win.0.id).collect::<Vec<_>>(), [1]);
            let width = ws.resolve_default_width(None, false);
            assert_eq!(width, Some(PresetSize::Proportion(0.5)));
        }
        run(&mut layout, Op::FullscreenWindow(2));
        assert_columns(&layout, &[(1, GAP, half), (2, second(), half)]);
    }
}

#[test]
fn dragged_window_shares_where_it_is_dropped() {
    let mut layout = with(2, 2);
    let at = |dx: f64| Op::InteractiveMoveUpdate {
        window: 2,
        dx,
        dy: 0.,
        output_idx: 1,
        px: second() + 50. + dx,
        py: 300.,
    };
    let begin = Op::InteractiveMoveBegin {
        window: 2,
        output_idx: 1,
        px: second() + 50.,
        py: 300.,
    };
    check_ops_on_layout(&mut layout, [begin, at(-300.), at(-660.)]);
    settle(&mut layout);
    assert_columns(&layout, &[(1, GAP, share(1.))]);
    run(&mut layout, Op::InteractiveMoveEnd { window: 2 });
    let half = share(0.5);
    assert_columns(&layout, &[(2, GAP, half), (1, second(), half)]);
}

#[test]
fn limits_of_a_window_come_first() {
    let mut layout = with(2, 1);
    let mut params = TestWindowParams::new(2);
    params.min_max_size = (Size::from((900, 0)), Size::from((0, 0)));
    open_with(&mut layout, params);
    settle(&mut layout);
    // They do not fit together, so the view shows the new one.
    let x = W - GAP - 900.;
    let first = x - GAP - share(0.5);
    assert_columns(&layout, &[(1, first, share(0.5)), (2, x, 900.)]);
}

#[test]
fn follows_the_config() {
    let mut layout = with(0, 2);
    let half = share(0.5);
    let set = |layout: &mut Layout<TestWindow>, options: Options| {
        let config = Config {
            layout: options.layout,
            ..Default::default()
        };
        layout.update_config(&config);
        layout.verify_invariants();
        settle(layout);
    };
    run(&mut layout, Op::CloseWindow(2));
    assert_columns(&layout, &[(1, GAP, half)]);
    set(&mut layout, options(2));
    assert_columns(&layout, &[(1, GAP, share(1.))]);
    set(&mut layout, options(0));
    open(&mut layout, 3);
    settle(&mut layout);
    assert_eq!(columns(&layout)[1].2, half);

    // By output.
    let part = niri_config::LayoutPart {
        share_width_up_to: Some(1),
        ..Default::default()
    };
    let output = Op::UpdateOutputLayoutConfig {
        id: 1,
        layout_config: Some(Box::new(part)),
    };
    run(&mut layout, output);
    let widths: Vec<_> = columns(&layout).iter().map(|c| c.2).collect();
    assert_eq!(widths, [share(1.); 2]);
}

#[test]
fn off_changes_nothing() {
    for center in CENTERINGS {
        let mut layout = with_options(options_with(0, center), 1);
        let half = share(0.5);
        let x = match center {
            CenterFocusedColumn::Always => (W - half) / 2.,
            _ => GAP,
        };
        assert_columns(&layout, &[(1, x, half)]);
        let ws = layout.active_workspace().unwrap();
        let default = Some(PresetSize::Proportion(0.5));
        assert_eq!(ws.resolve_default_width(None, false), default);
        open(&mut layout, 2);
        open(&mut layout, 3);
        settle(&mut layout);
        run(&mut layout, Op::CloseWindow(1));
        run(&mut layout, Op::CloseWindow(2));
        // With a hole at the left, unless it is centered.
        let x = match center {
            CenterFocusedColumn::Always => x,
            _ => second(),
        };
        assert_columns(&layout, &[(3, x, half)]);
    }
}
