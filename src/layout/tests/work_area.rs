//! ashd: tests for the working area outline and clip.

use approx::assert_abs_diff_eq;
use niri_config::{CanvasRegion, WorkArea};

use super::*;

fn options(work_area: WorkArea) -> Options {
    let mut options = Options::default();
    options.layout.work_area = work_area;
    options.layout.struts.top = FloatOrInt(40.);
    options.layout.struts.left = FloatOrInt(80.);
    options
}

fn clip_on() -> WorkArea {
    WorkArea {
        outline_width: 1.,
        corner_radius: 12.,
        clip: true,
        ..Default::default()
    }
}

fn window(id: usize) -> Op {
    Op::AddWindow {
        params: TestWindowParams::new(id),
    }
}

fn settle(layout: &mut Layout<TestWindow>) {
    check_ops_on_layout(layout, [Op::CompleteAnimations, Op::UpdateRenderElements]);
}

#[test]
fn off_by_default() {
    let mut layout = check_ops([Op::AddOutput(1), window(1)]);
    settle(&mut layout);
    let ws = layout.active_workspace().unwrap();
    assert_eq!(ws.work_area_clip(), None);
    assert!(!ws.has_work_area_decor());
}

#[test]
fn clip_is_the_working_area() {
    let mut layout = check_ops_with_options(
        options(clip_on()),
        [Op::AddOutput(1), window(1), Op::Communicate(1)],
    );
    settle(&mut layout);
    let ws = layout.active_workspace().unwrap();
    // The working area with the struts.
    let mut area = ws.working_area();
    area.loc += Point::from((80., 40.));
    area.size -= Size::from((80., 40.));
    assert_eq!(ws.work_area_clip(), Some(area));
    assert!(ws.has_work_area_decor());
}

#[test]
fn outline_without_clip() {
    let work_area = WorkArea {
        outline_width: 1.,
        ..Default::default()
    };
    let mut layout = check_ops_with_options(options(work_area), [Op::AddOutput(1)]);
    settle(&mut layout);
    let ws = layout.active_workspace().unwrap();
    assert_eq!(ws.work_area_clip(), None);
    assert!(ws.has_work_area_decor());
}

#[test]
fn fullscreen_turns_the_clip_off() {
    let mut layout = check_ops_with_options(
        options(clip_on()),
        [Op::AddOutput(1), window(1), Op::Communicate(1)],
    );
    settle(&mut layout);
    assert!(layout
        .active_workspace()
        .unwrap()
        .work_area_clip()
        .is_some());

    check_ops_on_layout(&mut layout, [Op::FullscreenWindow(1), Op::Communicate(1)]);
    settle(&mut layout);
    let ws = layout.active_workspace().unwrap();
    assert_eq!(ws.work_area_clip(), None);
    assert!(!ws.has_work_area_decor());

    check_ops_on_layout(&mut layout, [Op::FullscreenWindow(1), Op::Communicate(1)]);
    settle(&mut layout);
    assert!(layout
        .active_workspace()
        .unwrap()
        .work_area_clip()
        .is_some());
}

#[test]
fn canvas_workspaces_are_clipped_too() {
    let mut options = options(clip_on());
    options.layout.canvas.decor.regions = vec![CanvasRegion {
        name: String::from("left"),
        x: -2000.,
        y: 0.,
        w: 4000.,
        h: 300.,
    }];
    let mut layout = check_ops_with_options(
        options,
        [
            Op::AddOutput(1),
            window(1),
            Op::Communicate(1),
            Op::ToggleWorkspaceMode,
        ],
    );
    settle(&mut layout);
    let ws = layout.active_workspace().unwrap();
    assert!(ws.is_canvas());
    let clip = ws.work_area_clip().unwrap();
    assert_eq!(clip.loc, ws.working_area().loc + Point::from((80., 40.)));
    // The region sticks out of the view on both sides and is still visible.
    assert_eq!(ws.canvas_visible_region_names(), ["left"]);
}

#[test]
fn radius_larger_than_the_area_is_clamped() {
    let work_area = WorkArea {
        outline_width: 600.,
        corner_radius: 10000.,
        clip: true,
        ..Default::default()
    };
    let mut layout = check_ops_with_options(options(work_area), [Op::AddOutput(1)]);
    settle(&mut layout);
    assert!(layout.active_workspace().unwrap().has_work_area_decor());
}

/// Opens the overview up to `progress` by a gesture.
fn open_overview_to(layout: &mut Layout<TestWindow>, progress: f64) {
    let now = layout.monitors().next().unwrap().overview_progress_value();
    if now.is_none() {
        layout.overview_gesture_begin();
    }
    let delta = (progress - now.unwrap_or(0.)) * 300.;
    layout.overview_gesture_update(delta, Duration::ZERO);
    check_ops_on_layout(
        layout,
        [
            Op::AdvanceAnimations { msec_delta: 0 },
            Op::UpdateRenderElements,
        ],
    );
}

/// The work area decor of the active workspace.
fn decor(layout: &Layout<TestWindow>) -> &crate::layout::work_area::WorkAreaDecor {
    layout.active_workspace().unwrap().work_area_decor()
}

/// The part of the active workspace that is in sight, from left to right in its own pixels.
fn in_sight(layout: &Layout<TestWindow>) -> (f64, f64) {
    let zoom = layout.monitors().next().unwrap().overview_zoom();
    let width = 1280.;
    let beside = (width / zoom - width) / 2.;
    (-beside, width + beside)
}

/// Checks that the clip, the outline and the corner masks are where the area is that they are for.
#[track_caller]
fn assert_together(layout: &Layout<TestWindow>) -> Rectangle<f64, Logical> {
    let decor = decor(layout);
    let clip = decor.clip().unwrap();
    assert_eq!(decor.outline_rect(), clip);
    let end = clip.loc + clip.size.to_point();
    let inner = end - Point::from((12., 12.));
    let corners = [
        (clip.loc.x, clip.loc.y),
        (inner.x, clip.loc.y),
        (clip.loc.x, inner.y),
        (inner.x, inner.y),
    ];
    for (mask, corner) in std::iter::zip(decor.masks_drawn(), corners) {
        // Their colour is the one of the workspace, so there are none outside it.
        let is_inside = corner.0 >= 0. && corner.0 + 12. <= 1280.;
        assert_eq!(mask, is_inside.then_some(Point::from(corner)));
    }
    clip
}

/// Ten windows of half the width, the fifth one of them active in the middle of the screen.
fn long_strip() -> Layout<TestWindow> {
    let mut options = options(clip_on());
    options.layout.center_focused_column = CenterFocusedColumn::Always;
    let mut ops = vec![Op::AddOutput(1)];
    for id in 1..=10 {
        let bbox = Rectangle::from_size(Size::from((640, 200)));
        let params = TestWindowParams {
            bbox,
            ..TestWindowParams::new(id)
        };
        ops.extend([Op::AddWindow { params }, Op::Communicate(id)]);
    }
    ops.push(Op::FocusColumn(5));
    let mut layout = check_ops_with_options(options, ops);
    settle(&mut layout);
    layout
}

#[test]
fn overview_shows_strips_wider_than_the_working_area() {
    let mut layout = long_strip();
    let area = assert_together(&layout);
    let mut last = area;
    for progress in 1..=100 {
        open_overview_to(&mut layout, f64::from(progress) / 100.);
        let clip = assert_together(&layout);
        // Upright nothing changes, and sideways it only gets wider, step by step.
        assert_eq!((clip.loc.y, clip.size.h), (area.loc.y, area.size.h));
        let left = last.loc.x - clip.loc.x;
        let right = clip.size.w - last.size.w - left;
        assert!((0. ..120.).contains(&left), "{left}, {progress}");
        assert!((0. ..120.).contains(&right), "{right}, {progress}");
        last = clip;
    }
    // The strip is cut where the screen ends.
    let (left, right) = in_sight(&layout);
    assert!(last.loc.x <= left);
    assert!(last.loc.x + last.size.w >= right);
}

#[test]
fn overview_keeps_the_working_area_around_a_strip_that_fits() {
    let mut layout = check_ops_with_options(
        options(clip_on()),
        [Op::AddOutput(1), window(1), Op::Communicate(1)],
    );
    settle(&mut layout);
    let area = assert_together(&layout);
    for progress in [0.01, 0.5, 1.] {
        open_overview_to(&mut layout, progress);
        assert_eq!(assert_together(&layout), area);
    }
}

#[test]
fn overview_ends_the_working_area_where_the_strip_ends() {
    // The first column is active, so there is nothing on the left.
    let mut layout = long_strip();
    check_ops_on_layout(&mut layout, [Op::FocusColumn(1)]);
    settle(&mut layout);
    let area = assert_together(&layout);
    open_overview_to(&mut layout, 1.);
    let clip = assert_together(&layout);
    assert_eq!(clip.loc.x, area.loc.x);
    assert!(clip.size.w > area.size.w);

    // Two columns: the end of the last one is in sight, with the gap.
    check_ops_on_layout(&mut layout, (3..=10).map(Op::CloseWindow));
    settle(&mut layout);
    let clip = assert_together(&layout);
    let gaps = layout.options.layout.gaps;
    let tiles = layout
        .active_workspace()
        .unwrap()
        .tiles_with_render_positions();
    let ends = tiles.map(|(tile, pos, _)| pos.x + tile.tile_size().w);
    let end = ends.fold(0., f64::max) + gaps;
    assert!(end > 1280. && end < in_sight(&layout).1);
    assert_abs_diff_eq!(clip.loc.x + clip.size.w, end, epsilon = 1e-6);
}

#[test]
fn overview_keeps_canvases_clipped() {
    let mut layout = long_strip();
    check_ops_on_layout(&mut layout, [Op::ToggleWorkspaceMode]);
    settle(&mut layout);
    let area = assert_together(&layout);
    for progress in [0.01, 0.5, 1.] {
        open_overview_to(&mut layout, progress);
        assert_eq!(assert_together(&layout), area);
    }
}
