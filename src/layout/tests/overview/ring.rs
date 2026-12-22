//! The focus ring is wide enough to be seen in the overview.

use super::*;

/// An output with this scale and a window, and the width of its focus ring.
fn with_ring(options: Options, scale: f64, width: f64) -> Layout<TestWindow> {
    let mut options = options;
    options.layout.gaps = 12.;
    options.layout.focus_ring.off = false;
    options.layout.focus_ring.width = width;
    options.layout.focus_ring.gap = 4.;
    let output = Op::AddScaledOutput {
        id: 1,
        scale,
        layout_config: None,
    };
    check_ops_with_options(options, [output, window(1), Op::CompleteAnimations])
}

/// Width of the focus ring of window 1 in pixels of the screen.
fn width_on_screen(layout: &mut Layout<TestWindow>) -> f64 {
    check_ops_on_layout(layout, [Op::UpdateRenderElements]);
    let mon = monitor(layout, 1);
    let zoom = mon.overview_zoom() * mon.workspaces[0].canvas_zoom();
    tile(layout, 1).focus_ring().width() * zoom * mon.scale().fractional_scale()
}

fn sizes(layout: &Layout<TestWindow>) -> [Size<f64, Logical>; 2] {
    let tile = tile(layout, 1);
    [tile.tile_size(), tile.window_size()]
}

#[test]
fn ring_is_wide_enough_in_the_overview() {
    for scale in [1., 1.5, 2.] {
        for canvas_zoom in [None, Some(1.), Some(0.5)] {
            for width in [1., 4., 10.] {
                let mut layout = with_ring(options(), scale, width);
                if let Some(zoom) = canvas_zoom {
                    check_ops_on_layout(
                        &mut layout,
                        [
                            Op::ToggleWorkspaceMode,
                            Op::CompleteAnimations,
                            Op::CanvasSetZoom(zoom),
                            Op::CompleteAnimations,
                        ],
                    );
                }
                let sizes_before = sizes(&layout);
                let normal = width_on_screen(&mut layout);
                let configured = tile(&layout, 1).focus_ring().config().width;
                assert_eq!(tile(&layout, 1).focus_ring().width(), configured);

                // It gets there evenly.
                check_ops_on_layout(&mut layout, [Op::ToggleOverview]);
                let mut last = normal;
                for _ in 0..=100 {
                    advance(&mut layout, 10);
                    let now = width_on_screen(&mut layout);
                    let max_step = 0.01 * normal.max(2.) + 0.05;
                    assert!((now - last).abs() <= max_step, "{last} to {now}");
                    // Never thinner than without the overview.
                    let thin = configured * layout_zoom(&layout) * scale;
                    assert!(now >= thin - 1e-9, "{now}, {thin}");
                    last = now;
                }
                let thin = configured * layout_zoom(&layout) * scale;
                assert_abs_diff_eq!(last, thin.max(2.), epsilon = 1e-9);
                assert_eq!(sizes(&layout), sizes_before);

                check_ops_on_layout(&mut layout, [Op::ToggleOverview, Op::CompleteAnimations]);
                assert_eq!(width_on_screen(&mut layout), normal);
                assert_eq!(tile(&layout, 1).focus_ring().width(), configured);
            }
        }
    }
}

fn layout_zoom(layout: &Layout<TestWindow>) -> f64 {
    let mon = monitor(layout, 1);
    mon.overview_zoom() * mon.workspaces[0].canvas_zoom()
}

#[test]
fn ring_does_not_change_the_border() {
    let mut options = options();
    options.layout.border.off = false;
    options.layout.border.width = 1.;
    let mut layout = with_ring(options, 1., 1.);
    let sizes_before = sizes(&layout);
    check_ops_on_layout(
        &mut layout,
        [
            Op::ToggleOverview,
            Op::CompleteAnimations,
            Op::UpdateRenderElements,
        ],
    );
    assert_eq!(tile(&layout, 1).border().width(), 1.);
    assert_eq!(sizes(&layout), sizes_before);
}

#[test]
fn ring_stays_in_the_gap_between_windows() {
    // As in the floating themes.
    let mut options = options();
    options.layout.gaps = 8.;
    let mut layout = with_ring(options.clone(), 1., 1.);
    options.layout.focus_ring = layout.options.layout.focus_ring;
    layout.update_options(options);
    check_ops_on_layout(
        &mut layout,
        [
            Op::FocusWorkspaceDown,
            window(2),
            Op::FocusWorkspaceDown,
            window(3),
            Op::FocusWorkspace(0),
            Op::ToggleOverview,
            Op::CompleteAnimations,
        ],
    );
    assert_abs_diff_eq!(width_on_screen(&mut layout), 2., epsilon = 1e-9);
    let reach = tile(&layout, 1).focus_ring().reach();
    assert!(reach <= 8., "{reach}");
}

#[test]
fn ring_of_a_dragged_window_is_as_wide() {
    let mut layout = with_ring(options(), 1., 1.);
    check_ops_on_layout(&mut layout, [Op::ToggleOverview, Op::CompleteAnimations]);
    let to = window_center(&layout, 1, 1);
    drag(&mut layout, 1, to);
    check_ops_on_layout(&mut layout, [Op::UpdateRenderElements]);
    let move_ = layout.interactive_move.as_ref().unwrap().moving().unwrap();
    let width = move_.tile.focus_ring().width() * monitor(&layout, 1).overview_zoom();
    assert_abs_diff_eq!(width, 2., epsilon = 1e-9);

    // Dropped, and the overview closed.
    check_ops_on_layout(
        &mut layout,
        [
            Op::InteractiveMoveEnd { window: 1 },
            Op::ToggleOverview,
            Op::CompleteAnimations,
            Op::UpdateRenderElements,
        ],
    );
    assert_eq!(tile(&layout, 1).focus_ring().width(), 1.);
}
