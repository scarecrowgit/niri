//! The row of workspaces stops at its ends in the overview.

use super::*;

/// `count` workspaces on output 1, the last one empty and a window (1, 2, ...) on each of the other
/// ones, with the workspace at `active` active and the overview open.
fn row(options: Options, scale: f64, count: usize, active: usize) -> Layout<TestWindow> {
    let mut ops = vec![Op::AddScaledOutput {
        id: 1,
        scale,
        layout_config: None,
    }];
    for id in 1..count {
        ops.extend([window(id), Op::FocusWorkspaceDown]);
    }
    ops.extend([
        Op::FocusWorkspace(active),
        Op::CompleteAnimations,
        Op::ToggleOverview,
        Op::CompleteAnimations,
    ]);
    let layout = check_ops_with_options(options, ops);
    assert_eq!(monitor(&layout, 1).workspaces.len(), count);
    assert_eq!(active_idx(&layout), active);
    layout
}

fn active_idx(layout: &Layout<TestWindow>) -> usize {
    monitor(layout, 1).active_workspace_idx()
}

/// How far below the top of the screen the row starts with the gap above its first workspace, and
/// how far above the bottom it ends with its last workspace.
fn margins(layout: &Layout<TestWindow>) -> (f64, f64) {
    let mon = monitor(layout, 1);
    let gap = mon.workspace_gap(mon.overview_zoom());
    let mut geo = mon.workspaces_with_render_geo_cull(false);
    let first = geo.next().unwrap().1;
    let last = geo.last().map_or(first, |(_, geo)| geo);
    let height = mon.view_size().h;
    (first.loc.y - gap, height - last.loc.y - last.size.h)
}

/// The distance of the middle of the active workspace from the middle of the screen.
fn active_off_center(layout: &Layout<TestWindow>) -> f64 {
    let mon = monitor(layout, 1);
    let geo = mon.workspaces_render_geo().nth(active_idx(layout)).unwrap();
    geo.loc.y + geo.size.h / 2. - mon.view_size().h / 2.
}

/// Tops of the workspaces of these windows on output 1.
fn tops_of(layout: &Layout<TestWindow>, ids: &[usize]) -> Vec<f64> {
    let mon = monitor(layout, 1);
    let top = |id: &usize| {
        let mut geo = mon.workspaces_with_render_geo_cull(false);
        geo.find(|(ws, _)| ws.has_window(id)).unwrap().1.loc.y
    };
    ids.iter().map(top).collect()
}

/// Lets a second and more go by. Checks that the workspaces of these windows get from `before` to
/// their places without a jump.
#[track_caller]
fn assert_moves_smoothly(
    layout: &mut Layout<TestWindow>,
    before: Vec<f64>,
    ids: &[usize],
    max_step: f64,
) {
    let mut last = before;
    for frame in 0..230 {
        // The event loop advances once before it draws or reads the clock again.
        advance(layout, if frame == 0 { 0 } else { 10 });
        let now = tops_of(layout, ids);
        for (now, last) in now.iter().zip(&last) {
            let step = (now - last).abs();
            assert!(step <= max_step, "{last} to {now} at frame {frame}");
        }
        last = now;
    }
    assert!(!layout.are_animations_ongoing(None));
}

#[test]
fn row_stops_at_its_ends() {
    for scale in [1., 1.5] {
        for count in 1..=5 {
            // The height of a workspace is rounded up, the one of a gap to the nearest pixel.
            let px = 1.5 * count.min(3) as f64 / scale + 0.01;
            for active in 0..count {
                let layout = row(options(), scale, count, active);
                let (above, below) = margins(&layout);
                let case = format!("{count} workspaces, {active} active, scale {scale}");
                if count <= 3 {
                    // All of them are in sight, in the middle of the screen.
                    assert!(above > -px && below > -px, "{case}: {above}, {below}");
                    assert!((above - below).abs() <= px, "{case}: {above}, {below}");
                    continue;
                }

                // Nothing is empty at the ends.
                assert!(above < px && below < px, "{case}: {above}, {below}");
                if active == 0 {
                    assert!(above > -px, "{case}: {above}");
                } else if active == count - 1 {
                    assert!(below > -px, "{case}: {below}");
                } else {
                    // A workspace in the middle is so on the screen, too, or almost: with three in
                    // sight the row stops a twentieth before the second one is there.
                    let off = active_off_center(&layout);
                    let almost = ws_height(&layout) * 0.05;
                    assert!(off.abs() <= almost + px, "{case}: {off}");
                }
            }
        }
    }
}

#[test]
fn row_shorter_than_the_screen_is_in_its_middle() {
    // The strip makes the workspaces small.
    let columns = (10..16).map(wide_window);
    for count in 2..=3 {
        for active in 0..count {
            let mut layout = row(options(), 1., count, 0);
            check_ops_on_layout(&mut layout, columns.clone());
            check_ops_on_layout(
                &mut layout,
                [Op::FocusWorkspace(active), Op::CompleteAnimations],
            );
            finish_animations(&mut layout);
            assert_zoom(&layout, 1, 0.3);
            let (above, below) = margins(&layout);
            assert!((above - below).abs() <= 2., "{above}, {below}");
            if count == 2 {
                assert!(above > 100., "{above}");
            }
        }
    }
}

#[test]
fn row_does_not_change_the_rubber_band_outside_the_overview() {
    let ops = output_with_windows(1, [1]);
    let mut layout = check_ops_with_options(options(), ops);
    check_ops_on_layout(
        &mut layout,
        [
            Op::FocusWorkspace(1),
            Op::CompleteAnimations,
            Op::WorkspaceSwitchGestureBegin {
                output_idx: 1,
                is_touchpad: true,
            },
            Op::WorkspaceSwitchGestureUpdate {
                delta: 300.,
                timestamp: Duration::from_millis(10),
                is_touchpad: true,
            },
        ],
    );
    // The last workspace is a bit further up than its place.
    let tops = ws_tops(&layout);
    assert!(tops[1] < -10. && tops[1] > -100., "{tops:?}");
}

#[test]
fn row_does_not_jump_when_its_length_changes() {
    for (options, max_step) in smooth_options() {
        for by_index in [false, true] {
            let mut options = options.clone();
            options.layout.create_workspaces_by_index = by_index;
            for count in 2..=5 {
                // The last workspace gets a window, and with it a new empty one below it.
                let mut layout = row(options.clone(), 1., count, count - 1);
                let ids: Vec<usize> = (1..count).collect();
                let before = tops_of(&layout, &ids);
                check_ops_on_layout(&mut layout, [window(9)]);
                assert_eq!(monitor(&layout, 1).workspaces.len(), count + 1);
                // The zoom changes too with the third one.
                let max_step = if count == 2 { max_step * 1.5 } else { max_step };
                assert_moves_smoothly(&mut layout, before, &ids, max_step);

                // The window closes again, and with the last one active the row gets shorter.
                check_ops_on_layout(
                    &mut layout,
                    [Op::FocusWorkspace(count), Op::CompleteAnimations],
                );
                let before = tops_of(&layout, &ids);
                check_ops_on_layout(&mut layout, [Op::CloseWindow(9)]);
                if !by_index {
                    assert_eq!(monitor(&layout, 1).workspaces.len(), count);
                }
                assert_moves_smoothly(&mut layout, before, &ids, max_step);
            }
        }
    }
}

#[test]
fn row_does_not_jump_when_a_window_leaves_its_workspace() {
    for (options, max_step) in smooth_options() {
        for (active, delta) in [(3, -1), (0, 1)] {
            let mut layout = row(options.clone(), 1., 5, active);
            let ids = [1, 2, 3, 4];
            let ids: Vec<usize> = ids.into_iter().filter(|id| id - 1 != active).collect();
            let before = tops_of(&layout, &ids);
            let op = if delta < 0 {
                Op::MoveWindowToWorkspaceUp(true)
            } else {
                Op::MoveWindowToWorkspaceDown(true)
            };
            check_ops_on_layout(&mut layout, [op]);
            // The emptied workspace goes away once the switch is over.
            assert_moves_smoothly(&mut layout, before, &ids, max_step);
            assert_eq!(monitor(&layout, 1).workspaces.len(), 4);
        }
    }
}

#[test]
fn row_does_not_jump_when_its_length_changes_on_the_way() {
    // In the first moments of opening, and while the overview closes.
    for closes in [false, true] {
        for msec in [10, 50, 300, 900, 990] {
            let mut layout = row(options(), 1., 4, 3);
            check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
            if !closes {
                check_ops_on_layout(&mut layout, [Op::CompleteAnimations, Op::ToggleOverview]);
            }
            advance(&mut layout, 0);
            advance(&mut layout, msec);

            let ids = [1, 2, 3];
            let before = tops_of(&layout, &ids);
            check_ops_on_layout(&mut layout, [window(9)]);
            // With the zoom the row grows and shrinks a lot around the active workspace.
            assert_moves_smoothly(&mut layout, before, &ids, 40.);
            if closes {
                assert_eq!(tops_of(&layout, &[9]), [0.]);
            }
        }
    }
}

#[test]
fn row_lands_on_the_active_workspace_when_the_overview_closes() {
    for (options, _) in smooth_options() {
        for count in 2..=5 {
            for (from, to) in [
                (0, 0),
                (count - 1, count - 1),
                (0, count - 1),
                (count - 1, 0),
            ] {
                let mut layout = row(options.clone(), 1., count, from);
                if from == to {
                    check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
                } else {
                    layout.toggle_overview_to_workspace(to);
                }

                let mut last = ws_tops(&layout)[to];
                for frame in 0..230 {
                    advance(&mut layout, 10);
                    let now = ws_tops(&layout)[to];
                    // The way there is up to a screen and a half.
                    assert!((now - last).abs() < 160., "{last} to {now}, frame {frame}");
                    last = now;
                }
                assert_eq!(last, 0., "{count} workspaces, {from} to {to}");
                assert_eq!(monitor(&layout, 1).overview_zoom(), 1.);
            }
        }
    }
}

#[test]
fn drop_without_scrolling_keeps_the_active_workspace() {
    for count in 2..=6 {
        for active in [0, count - 1] {
            // Windows and middles of the workspaces that are in sight and not empty.
            let places = |layout: &Layout<TestWindow>| -> Vec<(usize, Point<f64, Logical>)> {
                let place = |(ws, geo): (&Workspace<TestWindow>, Rectangle<f64, Logical>)| {
                    let id = *ws.windows().next()?.id();
                    Some((id, geo.loc + geo.size.downscale(2.).to_point()))
                };
                let geo = monitor(layout, 1).workspaces_with_render_geo();
                geo.filter_map(place).collect()
            };
            for (_, to) in places(&row(options(), 1., count, active)) {
                let mut layout = row(options(), 1., count, active);
                let id = places(&layout)[0].0;
                let active_id = |layout: &Layout<TestWindow>| {
                    let mon = monitor(layout, 1);
                    mon.active_workspace_ref().id()
                };
                let before = active_id(&layout);

                drag(&mut layout, id, to);
                advance(&mut layout, 0);
                advance(&mut layout, 10);
                check_ops_on_layout(&mut layout, [Op::InteractiveMoveEnd { window: id }]);
                finish_animations(&mut layout);
                assert_eq!(active_id(&layout), before, "{count}, {active}, to {to:?}");
            }
        }
    }
}

/// A point where a drag scrolls the workspaces, over one of them: at the top or at the bottom of
/// the output.
fn scroll_edge(at_top: bool) -> Point<f64, Logical> {
    Point::from((640., if at_top { 40. } else { 680. }))
}

#[test]
fn drag_does_not_scroll_a_row_that_is_at_its_end() {
    for (count, active, at_top) in [
        // The whole row is in sight.
        (2, 0, false),
        (2, 1, true),
        (3, 0, true),
        (3, 0, false),
        (3, 2, true),
        (3, 1, false),
        // It ends there.
        (6, 0, true),
        (6, 5, false),
    ] {
        let mut layout = row(options(), 1., count, active);
        let before = ws_tops(&layout);
        let pos = scroll_edge(at_top);
        let output = output(&layout, 1);
        layout.dnd_update(output, pos);
        for _ in 0..10 {
            advance(&mut layout, 100);
        }
        // Nor does this count as scrolling: what is held over a workspace opens it.
        assert!(!layout.is_overview_open(), "{count}, {active}, {at_top}");

        // The same with a window, which opens nothing.
        let mut layout = row(options(), 1., count, active);
        let id = active.max(1);
        drag(&mut layout, id, pos);
        for _ in 0..20 {
            advance(&mut layout, 100);
        }
        // They may have parted for the window, but have not gone on.
        let half = ws_height(&layout) * WS_PART / 2. + 1.;
        for (now, before) in ws_tops(&layout).iter().zip(&before) {
            assert!((now - before).abs() <= half, "{count}, {active}, {at_top}");
        }
        let active_id = monitor(&layout, 1).active_workspace_ref().id();
        check_ops_on_layout(&mut layout, [Op::InteractiveMoveEnd { window: id }]);
        let now = monitor(&layout, 1).active_workspace_ref().id();
        assert_eq!(now, active_id, "{count}, {active}, {at_top}");
    }
}

#[test]
fn drag_scrolls_a_long_row_to_its_end_and_no_further() {
    for at_top in [true, false] {
        let count = 7;
        let active = if at_top { count - 1 } else { 0 };
        let mut layout = row(options(), 1., count, active);
        let id = active.max(1);
        drag(&mut layout, id, scroll_edge(at_top));
        advance(&mut layout, 0);
        // After the delay it moves at once, and the parting is over by then.
        finish_animations(&mut layout);
        advance(&mut layout, 0);
        advance(&mut layout, 110);
        let before = ws_tops(&layout);
        advance(&mut layout, 100);
        let moved = ws_tops(&layout)[3] - before[3];
        assert!(moved.abs() > 5., "{moved}");

        for _ in 0..750 {
            advance(&mut layout, 20);
        }
        let (above, below) = margins(&layout);
        let half = ws_height(&layout) * WS_PART / 2. + 1.;
        let margin = if at_top { above } else { below };
        assert!(margin.abs() <= half, "{margin}");

        // A drop brings the workspace that is closest to the middle there. With three in sight it
        // is all but there already.
        check_ops_on_layout(&mut layout, [Op::InteractiveMoveEnd { window: id }]);
        for _ in 0..25 {
            advance(&mut layout, 100);
        }
        assert_abs_diff_eq!(active_off_center(&layout), 0., epsilon = 15.);
    }
}

#[test]
fn drag_near_an_edge_survives_opening_and_closing() {
    for count in 1..=4 {
        for at_top in [true, false] {
            let mut layout = row(options(), 1., count, 0);
            let output = output(&layout, 1);
            layout.dnd_update(output, scroll_edge(at_top));
            // Closes and opens again with the pointer in the zone that scrolls.
            for _ in 0..3 {
                check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
                for _ in 0..60 {
                    advance(&mut layout, 10);
                }
            }
            check_ops_on_layout(&mut layout, [Op::DndEnd]);
            finish_animations(&mut layout);
        }
    }
}
