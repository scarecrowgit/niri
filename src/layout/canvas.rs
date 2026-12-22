//! ashd: infinite canvas view for canvas-mode workspaces.
//!
//! A canvas-mode workspace keeps all of its normal windows in its `FloatingSpace`, switched into
//! *unbounded* mode where tile positions are logical coordinates on an infinite 2D plane. The
//! output shows a viewport onto that plane, defined by a [`CanvasTransform`]:
//!
//! ```text
//! view = (plane - offset) * zoom          plane = view / zoom + offset
//! ```
//!
//! Three coordinate spaces are involved, all in logical pixels:
//!
//! - **plane**: unbounded canvas coordinates. Window positions live here and do not change when the
//!   view pans or zooms.
//! - **unscaled view** (`u`): `plane - offset`. This is what the floating space reports to the rest
//!   of the layout (`tiles_with_offsets()`, `tiles_with_render_positions()`, hit-testing positions,
//!   popup target rects). At zoom 1 it equals the view, so all stock code paths work unchanged at
//!   100%.
//! - **view**: workspace view coordinates as seen on the output, `u * zoom`. Rendering applies the
//!   zoom with a `RescaleRenderElement` around the workspace origin.
//!
//! [`CanvasView`] holds the current and target transforms and animates between them with
//! springs. Pan and zoom animate separately (pan spring, zoom spring) around a *focus* point in
//! view coordinates: the plane point under the focus moves linearly from its start to its target
//! value with the pan progress, while the zoom follows its own spring, and the offset is derived
//! from both. With a fixed plane point under the focus this reduces to zooming around an anchor.

use std::time::Duration;

use niri_config::{Canvas as CanvasConfig, WorkspaceMode};
use smithay::output::Output;
use smithay::utils::{Logical, Point, Rectangle, Size};

use super::monitor::InsertWorkspace;
use super::scrolling::StripArrangement;
use super::workspace::{Workspace, WorkspaceId};
use super::{InteractiveMoveData, Layout, LayoutElement, MonitorSet};
use crate::animation::{Animation, Clock};
use crate::input::swipe_tracker::SwipeTracker;

/// Padding around the windows for "fit", in logical view pixels.
pub const CANVAS_FIT_PADDING: f64 = 48.;

/// Margin kept between a keyboard-moved window and the viewport edge for edge-push, in logical
/// view pixels.
pub const CANVAS_EDGE_PUSH_MARGIN: f64 = 16.;

/// Offset between consecutively opened windows that would otherwise land on the same spot, in
/// logical plane pixels.
pub const CANVAS_CASCADE_STEP: f64 = 32.;

/// Zoom values closer than this are considered equal.
const ZOOM_EPSILON: f64 = 1e-6;

/// Pan/zoom state of a canvas view: `view = (plane - offset) * zoom`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanvasTransform {
    /// Plane point shown at the top-left corner of the workspace view.
    pub offset: Point<f64, Logical>,
    /// Scale from plane to view; 1.0 shows windows at their real size.
    pub zoom: f64,
}

impl Default for CanvasTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl CanvasTransform {
    /// No pan, no zoom: plane coordinates equal view coordinates.
    pub const IDENTITY: Self = Self {
        offset: Point::new(0., 0.),
        zoom: 1.,
    };

    pub fn new(offset: Point<f64, Logical>, zoom: f64) -> Self {
        Self { offset, zoom }
    }

    /// Transform that shows `plane` at `view_point`, at the given zoom.
    pub fn centered_on(
        plane: Point<f64, Logical>,
        view_point: Point<f64, Logical>,
        zoom: f64,
    ) -> Self {
        Self {
            offset: plane - view_point.downscale(zoom),
            zoom,
        }
    }

    /// Converts workspace view coordinates to plane coordinates.
    pub fn view_to_plane(&self, view: Point<f64, Logical>) -> Point<f64, Logical> {
        view.downscale(self.zoom) + self.offset
    }

    /// Converts plane coordinates to workspace view coordinates.
    pub fn plane_to_view(&self, plane: Point<f64, Logical>) -> Point<f64, Logical> {
        (plane - self.offset).upscale(self.zoom)
    }

    /// Converts plane coordinates to unscaled view coordinates (`plane - offset`), the
    /// coordinates that the floating space reports in canvas mode.
    pub fn plane_to_unscaled(&self, plane: Point<f64, Logical>) -> Point<f64, Logical> {
        plane - self.offset
    }

    /// Converts unscaled view coordinates back to plane coordinates.
    pub fn unscaled_to_plane(&self, unscaled: Point<f64, Logical>) -> Point<f64, Logical> {
        unscaled + self.offset
    }

    /// Converts a view rectangle to the plane rectangle it shows.
    pub fn view_rect_to_plane(&self, rect: Rectangle<f64, Logical>) -> Rectangle<f64, Logical> {
        Rectangle::new(self.view_to_plane(rect.loc), rect.size.downscale(self.zoom))
    }

    /// Converts a plane rectangle to where it appears in the view.
    pub fn plane_rect_to_view(&self, rect: Rectangle<f64, Logical>) -> Rectangle<f64, Logical> {
        Rectangle::new(self.plane_to_view(rect.loc), rect.size.upscale(self.zoom))
    }

    /// Plane rectangle visible in a view of the given size.
    pub fn visible_plane_rect(&self, view_size: Size<f64, Logical>) -> Rectangle<f64, Logical> {
        self.view_rect_to_plane(Rectangle::from_size(view_size))
    }

    /// Same transform zoomed to `zoom` such that the plane point under `anchor` (view
    /// coordinates) stays under `anchor`.
    pub fn zoomed_around(&self, anchor: Point<f64, Logical>, zoom: f64) -> Self {
        Self::centered_on(self.view_to_plane(anchor), anchor, zoom)
    }

    /// Same transform panned by `delta` in view pixels.
    pub fn panned_by_view(&self, delta: Point<f64, Logical>) -> Self {
        Self {
            offset: self.offset + delta.downscale(self.zoom),
            zoom: self.zoom,
        }
    }

    pub fn is_finite(&self) -> bool {
        self.offset.x.is_finite() && self.offset.y.is_finite() && self.zoom.is_finite()
    }

    pub fn approx_eq(&self, other: &Self) -> bool {
        (self.zoom - other.zoom).abs() < ZOOM_EPSILON
            && (self.offset.x - other.offset.x).abs() < 1e-6
            && (self.offset.y - other.offset.y).abs() < 1e-6
    }
}

/// Animated canvas view: current transform, target transform and the animation between them.
#[derive(Debug, Clone)]
pub struct CanvasView {
    /// Transform as of the last `advance()`; this is what is rendered and hit-tested.
    current: CanvasTransform,
    /// Transform that the view is animating towards (equal to `current` when static).
    target: CanvasTransform,
    /// Ongoing animation.
    anim: Option<ViewAnimation>,
}

#[derive(Debug, Clone)]
struct ViewAnimation {
    /// View point around which the animation is computed.
    focus: Point<f64, Logical>,
    /// Plane point under `focus` at the start.
    from_plane: Point<f64, Logical>,
    /// Plane point under `focus` at the target.
    to_plane: Point<f64, Logical>,
    /// Pan progress 0 → 1, or `None` when the plane point under the focus does not move.
    pan: Option<Animation>,
    /// Zoom value animation, or `None` when the zoom does not change.
    zoom: Option<Animation>,
}

impl CanvasView {
    pub fn new(transform: CanvasTransform) -> Self {
        Self {
            current: transform,
            target: transform,
            anim: None,
        }
    }

    /// Transform as currently displayed.
    pub fn current(&self) -> CanvasTransform {
        self.current
    }

    /// Transform that the view will settle at.
    pub fn target(&self) -> CanvasTransform {
        self.target
    }

    pub fn is_animating(&self) -> bool {
        self.anim.is_some()
    }

    /// Whether the zoom (as opposed to only the offset) is still animating.
    pub fn is_zoom_animating(&self) -> bool {
        self.anim.as_ref().is_some_and(|anim| anim.zoom.is_some())
    }

    /// Sets the view instantly, cancelling any animation.
    pub fn jump_to(&mut self, transform: CanvasTransform) {
        self.current = transform;
        self.target = transform;
        self.anim = None;
    }

    /// Starts animating from the current transform to `target` around the view point `focus`.
    ///
    /// Animations that are `off` in the config complete instantly.
    pub fn animate_to(
        &mut self,
        clock: &Clock,
        target: CanvasTransform,
        focus: Point<f64, Logical>,
        pan_config: niri_config::Animation,
        zoom_config: niri_config::Animation,
    ) {
        self.animate_to_with_velocity(clock, target, focus, 0., pan_config, zoom_config);
    }

    /// Like [`Self::animate_to`], with an initial pan velocity in pan progress per second (the
    /// pan progress goes from 0 to 1).
    fn animate_to_with_velocity(
        &mut self,
        clock: &Clock,
        target: CanvasTransform,
        focus: Point<f64, Logical>,
        pan_velocity: f64,
        pan_config: niri_config::Animation,
        zoom_config: niri_config::Animation,
    ) {
        let current = self.current;
        if current.approx_eq(&target) {
            self.jump_to(target);
            return;
        }

        let from_plane = current.view_to_plane(focus);
        let to_plane = target.view_to_plane(focus);

        let pan_moves =
            (from_plane.x - to_plane.x).abs() > 1e-6 || (from_plane.y - to_plane.y).abs() > 1e-6;
        let zoom_changes = (current.zoom - target.zoom).abs() > ZOOM_EPSILON;

        // A zoom animation that is retargeted (wheel notches, key repeat) keeps its velocity, so
        // that consecutive steps accumulate into one motion instead of restarting from rest.
        let zoom_velocity = carried_zoom_velocity(
            self.zoom_velocity(clock),
            current.zoom,
            target.zoom,
            &zoom_config,
        );
        let pan = (pan_moves && !pan_config.off)
            .then(|| Animation::new(clock.clone(), 0., 1., pan_velocity, pan_config));
        let zoom = (zoom_changes && !zoom_config.off).then(|| {
            // Animation::new() expects real-time velocity; ours is in (slowed-down) clock time.
            let velocity = zoom_velocity * clock.rate();
            Animation::new(
                clock.clone(),
                current.zoom,
                target.zoom,
                velocity,
                zoom_config,
            )
        });

        if pan.is_none() && zoom.is_none() {
            self.jump_to(target);
            return;
        }

        self.target = target;
        self.anim = Some(ViewAnimation {
            focus,
            from_plane,
            to_plane,
            pan,
            zoom,
        });
        // Keep current consistent with a possibly partial animation (e.g. pan off, zoom on).
        self.advance();
    }

    /// Current speed of the zoom animation in zoom units per second of clock time (0 when the
    /// zoom is not animating).
    pub fn zoom_velocity(&self, clock: &Clock) -> f64 {
        let Some(anim) = self.anim.as_ref().and_then(|anim| anim.zoom.as_ref()) else {
            return 0.;
        };
        if anim.is_done() {
            return 0.;
        }
        const DT: Duration = Duration::from_millis(1);
        let now = clock.now();
        let v = (anim.value_at(now + DT) - anim.value_at(now)) / DT.as_secs_f64();
        if v.is_finite() {
            v
        } else {
            0.
        }
    }

    /// Continues a released pan gesture moving at `plane_velocity` (plane pixels per second):
    /// the view decelerates exponentially from that speed to a halt, like niri's touchpad
    /// swipes. Not a spring: a spring started at the release speed first speeds up towards its
    /// target, which shows as a lurch right after letting go. Does nothing while animating or
    /// with pan animations off.
    pub fn glide(
        &mut self,
        clock: &Clock,
        plane_velocity: Point<f64, Logical>,
        focus: Point<f64, Logical>,
        pan_config: niri_config::Animation,
    ) {
        let speed = plane_velocity.x.hypot(plane_velocity.y);
        if self.anim.is_some() || pan_config.off || !speed.is_finite() {
            return;
        }
        // value(t) = v (rate^(1000 t) - 1) / coeff, which ends at -v / coeff.
        let coeff = 1000. * GLIDE_DECELERATION.ln();
        let dist = -speed / coeff;
        if dist < GLIDE_MIN_DISTANCE {
            return;
        }
        let current = self.current;
        let target = CanvasTransform::new(
            current.offset + plane_velocity.upscale(-1. / coeff),
            current.zoom,
        );
        // Progress 0 → 1 at -coeff per second ends exactly at 1.
        let pan = Animation::decelerate(
            clock.clone(),
            0.,
            -coeff,
            GLIDE_DECELERATION,
            GLIDE_THRESHOLD / dist,
        );
        self.target = target;
        self.anim = Some(ViewAnimation {
            focus,
            from_plane: current.view_to_plane(focus),
            to_plane: target.view_to_plane(focus),
            pan: Some(pan),
            zoom: None,
        });
        self.advance();
    }

    /// Moves the view by `delta` plane pixels right away, keeping any ongoing animation (the
    /// plane points it moves between shift along with it).
    pub fn pan_by_plane(&mut self, delta: Point<f64, Logical>) {
        if !(delta.x.is_finite() && delta.y.is_finite()) {
            return;
        }
        self.current.offset += delta;
        self.target.offset += delta;
        if let Some(anim) = &mut self.anim {
            anim.from_plane += delta;
            anim.to_plane += delta;
        }
    }

    /// Advances the animation to the clock's current time. Returns whether anything changed.
    pub fn advance(&mut self) -> bool {
        let Some(anim) = &self.anim else {
            return false;
        };

        let pan_done = anim.pan.as_ref().is_none_or(Animation::is_done);
        let zoom_done = anim.zoom.as_ref().is_none_or(Animation::is_done);
        if pan_done && zoom_done {
            self.current = self.target;
            self.anim = None;
            return true;
        }

        let progress = anim.pan.as_ref().map_or(1., Animation::value);
        let zoom = anim
            .zoom
            .as_ref()
            .map_or(self.target.zoom, Animation::value)
            // Protect against degenerate springs.
            .max(0.01);
        let plane = anim.from_plane + (anim.to_plane - anim.from_plane).upscale(progress);
        let current = CanvasTransform::centered_on(plane, anim.focus, zoom);

        let changed = current != self.current;
        self.current = current;
        changed
    }
}

/// Initial velocity for a zoom animation from `from` to `to` that replaces one moving at
/// `velocity` (zoom units per second).
///
/// The velocity is kept only when it points towards the new target, and capped so that a spring
/// with a damping ratio of at least 1 does not overshoot the target (which is clamped to the zoom
/// limits, so the zoom never leaves them). Reversing the direction starts from rest.
pub fn carried_zoom_velocity(
    velocity: f64,
    from: f64,
    to: f64,
    config: &niri_config::Animation,
) -> f64 {
    let delta = to - from;
    if !velocity.is_finite() || delta.abs() < ZOOM_EPSILON || velocity * delta <= 0. {
        return 0.;
    }
    let niri_config::animations::Kind::Spring(params) = config.kind else {
        // Easing curves ignore the initial velocity.
        return 0.;
    };
    // A critically damped spring x(t) = (x0 + (v0 + w x0) t) e^(-w t) does not cross the target
    // as long as |v0| <= w |x0|; overdamped springs have an even larger bound.
    let omega = f64::from(params.stiffness).sqrt();
    let max = omega * delta.abs();
    velocity.clamp(-max, max)
}

/// Zoom steps closer than this ratio to the current zoom are skipped when stepping, so that a
/// zoom just next to a step (e.g. after zooming with the wheel) does not produce a tiny step.
const MIN_ZOOM_STEP_RATIO: f64 = 1.04;

/// Zoom step to go to from `current` when zooming in or out through `steps` (sorted ascending).
///
/// Values not exactly on a step go to the next step in the requested direction that is at least
/// 4% away; at the end of the range the boundary step is returned.
pub fn next_zoom_step(steps: &[f64], current: f64, zoom_in: bool) -> f64 {
    let (Some(&min), Some(&max)) = (steps.first(), steps.last()) else {
        return current;
    };
    if zoom_in {
        steps
            .iter()
            .copied()
            .find(|step| *step > current * MIN_ZOOM_STEP_RATIO)
            .unwrap_or(max)
    } else {
        steps
            .iter()
            .rev()
            .copied()
            .find(|step| *step * MIN_ZOOM_STEP_RATIO < current)
            .unwrap_or(min)
    }
}

/// Mouse wheel scroll distance (libinput "pixels", or `v120 / 120 * 15`) of one notch.
pub const CANVAS_SCROLL_PER_NOTCH: f64 = 15.;
/// Touchpad (finger) scroll distance that counts as one wheel notch for Mod+scroll zoom.
pub const CANVAS_TOUCHPAD_SCROLL_PER_NOTCH: f64 = 50.;
/// Most notches that a single scroll event may zoom by (protects against bogus deltas).
const MAX_NOTCHES_PER_EVENT: f64 = 10.;

/// Zoom factor for scrolling by `notches` wheel notches (positive = scroll down = zoom out) with
/// `factor_per_notch`. Fractional notches (high-resolution wheels, touchpads) zoom
/// proportionally: two half notches zoom as much as one full notch.
pub fn scroll_zoom_factor(factor_per_notch: f64, notches: f64) -> f64 {
    if !notches.is_finite() || !factor_per_notch.is_finite() || factor_per_notch <= 0. {
        return 1.;
    }
    let notches = notches.clamp(-MAX_NOTCHES_PER_EVENT, MAX_NOTCHES_PER_EVENT);
    factor_per_notch.powf(-notches)
}

/// Target of zooming by `factor` around `anchor` (view coordinates).
///
/// The factor multiplies the *target* zoom, so that consecutive steps accumulate while the view
/// is still animating; the result is clamped to `[min_zoom, max_zoom]`. The plane point that is
/// *currently* drawn under `anchor` stays under it for the whole animation (what the pointer
/// points at is what the view zooms into).
pub fn zoom_by_target(
    current: CanvasTransform,
    target: CanvasTransform,
    anchor: Point<f64, Logical>,
    factor: f64,
    min_zoom: f64,
    max_zoom: f64,
) -> CanvasTransform {
    if !factor.is_finite() || factor <= 0. {
        return target;
    }
    let zoom = (target.zoom * factor).clamp(min_zoom, f64::max(min_zoom, max_zoom));
    if (zoom - target.zoom).abs() < ZOOM_EPSILON && current.approx_eq(&target) {
        return target;
    }
    CanvasTransform::centered_on(current.view_to_plane(anchor), anchor, zoom)
}

/// Transform that shows `bbox` (plane) centred in `area` (view) with `padding`, zoom clamped to
/// `[min_zoom, min(max_zoom, 1.0)]`.
pub fn fit_transform(
    bbox: Rectangle<f64, Logical>,
    area: Rectangle<f64, Logical>,
    padding: f64,
    min_zoom: f64,
    max_zoom: f64,
) -> CanvasTransform {
    let avail_w = f64::max(area.size.w - 2. * padding, 1.);
    let avail_h = f64::max(area.size.h - 2. * padding, 1.);
    let zoom = f64::min(
        avail_w / f64::max(bbox.size.w, 1.),
        avail_h / f64::max(bbox.size.h, 1.),
    );
    let hi = f64::max(f64::min(max_zoom, 1.), min_zoom);
    let zoom = zoom.clamp(min_zoom, hi);
    CanvasTransform::centered_on(rect_center(bbox), rect_center(area), zoom)
}

/// Minimal pan of `transform` so that `rect` (plane) is inside `area` (view) shrunk by `margin`.
///
/// If `rect` is larger than the area along an axis, its left/top edge is aligned instead.
pub fn push_to_contain(
    transform: CanvasTransform,
    rect: Rectangle<f64, Logical>,
    area: Rectangle<f64, Logical>,
    margin: f64,
) -> CanvasTransform {
    let mut area = area;
    let margin_x = f64::min(margin, area.size.w / 4.);
    let margin_y = f64::min(margin, area.size.h / 4.);
    area.loc += Point::from((margin_x, margin_y));
    area.size -= Size::from((margin_x * 2., margin_y * 2.));

    let visible = transform.view_rect_to_plane(area);

    let axis = |start: f64, len: f64, vis_start: f64, vis_len: f64| {
        if len > vis_len || start < vis_start {
            start - vis_start
        } else if start + len > vis_start + vis_len {
            start + len - (vis_start + vis_len)
        } else {
            0.
        }
    };

    let dx = axis(rect.loc.x, rect.size.w, visible.loc.x, visible.size.w);
    let dy = axis(rect.loc.y, rect.size.h, visible.loc.y, visible.size.h);
    CanvasTransform::new(transform.offset + Point::from((dx, dy)), transform.zoom)
}

pub fn rect_center(rect: Rectangle<f64, Logical>) -> Point<f64, Logical> {
    rect.loc + rect.size.downscale(2.).to_point()
}

/// Smallest rectangle containing all `rects`.
pub fn bounding_box(
    rects: impl IntoIterator<Item = Rectangle<f64, Logical>>,
) -> Option<Rectangle<f64, Logical>> {
    rects.into_iter().reduce(|a, b| a.merge(b))
}

/// Border/focus ring width that stays at least one physical pixel wide when scaled by `zoom` on
/// an output with the given scale.
pub fn compensated_frame_width(width: f64, zoom: f64, output_scale: f64) -> f64 {
    if zoom >= 1. || width <= 0. {
        return width;
    }
    let min = (1. / (zoom * output_scale)).ceil();
    f64::max(width, min)
}

/// What a workspace remembers from its last canvas session while it is in strip mode.
#[derive(Debug, Clone)]
pub struct CanvasMemory<Id> {
    /// Target transform at the time canvas mode was left.
    pub transform: CanvasTransform,
    /// Plane positions (top-left of the tile) of the windows at the time canvas mode was left.
    pub plane_positions: Vec<(Id, Point<f64, Logical>)>,
}

/// Per-workspace canvas state, owned by `Workspace`.
#[derive(Debug)]
pub struct WorkspaceCanvas<Id> {
    pub(super) mode: WorkspaceMode,
    /// View of the plane. Meaningful only in canvas mode.
    pub(super) view: CanvasView,
    /// Strip arrangement saved when entering canvas mode; `Some` exactly in canvas mode.
    pub(super) strip: Option<StripArrangement<Id>>,
    /// Remembered from the last canvas session, while in strip mode.
    pub(super) memory: Option<CanvasMemory<Id>>,
    /// Zoom that the floating options' frame widths are currently compensated for.
    pub(super) frame_zoom: f64,
    /// Plane position of the last window placed by the new-window cascade.
    pub(super) cascade: Option<Point<f64, Logical>>,
    /// Ongoing direct-manipulation pan (mouse drag or touchpad swipe).
    pub(super) pan_gesture: Option<CanvasPanGesture>,
    /// Zoom at the start of an ongoing pinch zoom gesture.
    pub(super) zoom_gesture: Option<f64>,
    /// ashd: plane grid and named regions (runtime regions and render state).
    pub(super) decor: super::canvas_grid::CanvasDecorations,
    /// ashd: working area outline and clip (not canvas-specific; per-workspace ashd state).
    pub(super) work_area: super::work_area::WorkAreaDecor,
    /// Ongoing strip ↔ canvas mode switch.
    pub(super) mode_switch: Option<ModeSwitch>,
    /// ashd: zoom at rest and since when (monotonic time), for the client scale
    /// (`crate::layout::client_scale`).
    pub(super) zoom_rest: Option<(f64, Duration)>,
}

/// An ongoing strip ↔ canvas mode switch (`animations { canvas-mode-switch }`).
///
/// Strip → canvas: the windows start at their strip positions on a plane shown at zoom 1, the
/// view (offset and zoom) and the windows going to remembered plane positions follow this one
/// animation, the grid fades in.
///
/// Canvas → strip: the strip is drawn scaled by `zoom(t)` = `from_zoom` → 1 around `anchor`
/// (view coordinates), with the windows moving from where the canvas drew them (divided by the
/// zoom around the anchor) to their columns along the same curve; the grid and the title
/// labels fade out.
#[derive(Debug)]
pub struct ModeSwitch {
    pub(super) anim: Animation,
    pub(super) to_canvas: bool,
    pub(super) from_zoom: f64,
    pub(super) anchor: Point<f64, Logical>,
    /// Canvas transform the grid is drawn with while it fades out.
    pub(super) decor_transform: CanvasTransform,
}

impl ModeSwitch {
    /// Eased progress, 0 → 1.
    pub fn progress(&self) -> f64 {
        self.anim.value().clamp(0., 1.)
    }

    /// Canvas → strip: the zoom the strip is drawn at and the anchor of the zoom.
    pub fn strip_zoom(&self) -> Option<(f64, Point<f64, Logical>)> {
        if self.to_canvas {
            return None;
        }
        let p = self.progress();
        Some((self.from_zoom + (1. - self.from_zoom) * p, self.anchor))
    }

    /// Opacity of the grid, regions and canvas title labels.
    pub fn decor_alpha(&self) -> f64 {
        if self.to_canvas {
            self.progress()
        } else {
            1. - self.progress()
        }
    }
}

/// State of a direct-manipulation pan of a canvas view.
#[derive(Debug)]
pub struct CanvasPanGesture {
    pub(super) tracker_x: SwipeTracker,
    pub(super) tracker_y: SwipeTracker,
    pub(super) is_touchpad: bool,
    /// Factor from gesture units to view pixels.
    pub(super) norm_factor: f64,
    /// Time of the last update that moved the view.
    pub(super) last_motion: Option<Duration>,
}

/// Deceleration per millisecond of the glide after a released pan gesture (niri's touchpad
/// swipe value): the glide covers about a third of a second's worth of the release speed.
const GLIDE_DECELERATION: f64 = 0.997;
/// The glide ends this close to its target (plane pixels).
const GLIDE_THRESHOLD: f64 = 0.1;
/// Shorter glides are skipped (plane pixels).
const GLIDE_MIN_DISTANCE: f64 = 1.;
/// A gesture released after resting this long does not glide.
pub const GLIDE_REST: Duration = Duration::from_millis(50);
/// The release velocity is the motion of this long before the release
/// ([`SwipeTracker::velocity_before`]) ...
pub const GLIDE_WINDOW: Duration = Duration::from_millis(80);
/// ... over at least this long, so that a nudge of a few events does not read as a fling.
pub const GLIDE_MIN_SPAN: Duration = Duration::from_millis(40);
/// Releases up to this speed (view pixels per second) stop in place; above it the glide ramps
/// up to the full release speed at twice this ([`glide_velocity`]).
pub const GLIDE_MIN_SPEED: f64 = 500.;

/// Velocity a released pan glides on with, from the release velocity (view pixels per second):
/// none up to [`GLIDE_MIN_SPEED`], the full velocity from twice that, linear in between. Precise
/// slow drags stop where they are let go; flings keep their speed.
pub fn glide_velocity(release: Point<f64, Logical>) -> Point<f64, Logical> {
    let speed = release.x.hypot(release.y);
    if !speed.is_finite() {
        return Point::from((0., 0.));
    }
    let k = ((speed - GLIDE_MIN_SPEED) / GLIDE_MIN_SPEED).clamp(0., 1.);
    release.upscale(k)
}

/// Touchpad swipe distance that pans the canvas by one working area width, like the scrolling
/// view-offset gesture.
pub const CANVAS_TOUCHPAD_GESTURE_MOVEMENT: f64 = 1200.;

impl<Id> Default for WorkspaceCanvas<Id> {
    fn default() -> Self {
        Self {
            mode: WorkspaceMode::Strip,
            view: CanvasView::new(CanvasTransform::IDENTITY),
            strip: None,
            memory: None,
            frame_zoom: 1.,
            cascade: None,
            pan_gesture: None,
            zoom_gesture: None,
            decor: Default::default(),     // ashd
            work_area: Default::default(), // ashd
            mode_switch: None,
            zoom_rest: None,
        }
    }
}

impl<Id> WorkspaceCanvas<Id> {
    pub fn mode(&self) -> WorkspaceMode {
        self.mode
    }

    pub fn is_canvas(&self) -> bool {
        self.mode == WorkspaceMode::Canvas
    }
}

/// Direction of a canvas pan step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasPanDirection {
    Left,
    Right,
    Up,
    Down,
}

impl CanvasPanDirection {
    /// Unit vector of the view movement (the view moves, windows appear to move the other way).
    pub fn unit(self) -> Point<f64, Logical> {
        match self {
            CanvasPanDirection::Left => Point::from((-1., 0.)),
            CanvasPanDirection::Right => Point::from((1., 0.)),
            CanvasPanDirection::Up => Point::from((0., -1.)),
            CanvasPanDirection::Down => Point::from((0., 1.)),
        }
    }
}

/// Clamp helper shared by the workspace code.
pub fn clamp_zoom(config: &CanvasConfig, zoom: f64) -> f64 {
    config.clamp_zoom(zoom)
}

/// Layout-level canvas API, operating on the focused workspace unless a window is given.
///
/// Canvas-only operations are no-ops on strip workspaces.
impl<W: LayoutElement> Layout<W> {
    /// ashd: whether a canvas pan gesture (pointer or touchpad) is in progress anywhere.
    pub fn has_canvas_pan_gesture(&self) -> bool {
        self.workspaces()
            .any(|(_, _, ws)| ws.has_canvas_pan_gesture(None))
    }

    /// ashd: sign of the ongoing zoom change of a canvas workspace (target − current zoom), if
    /// its zoom is animating.
    pub fn canvas_zoom_direction(&self, ws_id: WorkspaceId) -> Option<f64> {
        let (_, _, ws) = self.workspaces().find(|(_, _, ws)| ws.id() == ws_id)?;
        let view = ws.canvas_view()?;
        if !view.is_zoom_animating() {
            return None;
        }
        Some(view.target().zoom - view.current().zoom)
    }

    /// Toggles the focused workspace between strip and canvas mode.
    pub fn toggle_workspace_mode(&mut self) {
        if let Some(ws) = self.active_workspace_mut() {
            ws.toggle_mode();
        }
    }

    /// Sets the mode of the focused workspace.
    pub fn set_workspace_mode(&mut self, mode: WorkspaceMode) {
        if let Some(ws) = self.active_workspace_mut() {
            ws.set_mode(mode);
        }
    }

    /// Pans the focused canvas workspace by one pan step.
    pub fn canvas_pan(&mut self, direction: CanvasPanDirection) {
        if let Some(ws) = self.active_workspace_mut() {
            ws.canvas_pan(direction);
        }
    }

    /// Pans the focused canvas workspace so that its view offset becomes `plane`.
    pub fn canvas_pan_to(&mut self, plane: Point<f64, Logical>) {
        if let Some(ws) = self.active_workspace_mut() {
            ws.canvas_pan_to(plane);
        }
    }

    /// Zooms the focused canvas workspace in by one step, keeping `anchor` (view coordinates
    /// relative to the workspace) fixed; `None` anchors at the working area centre.
    pub fn canvas_zoom_in(&mut self, anchor: Option<Point<f64, Logical>>) {
        if let Some(ws) = self.active_workspace_mut() {
            ws.canvas_zoom_step(true, anchor);
        }
    }

    /// Zooms the focused canvas workspace out by one step, see [`Self::canvas_zoom_in`].
    pub fn canvas_zoom_out(&mut self, anchor: Option<Point<f64, Logical>>) {
        if let Some(ws) = self.active_workspace_mut() {
            ws.canvas_zoom_step(false, anchor);
        }
    }

    /// Sets the zoom of the focused canvas workspace (clamped to the configured range).
    pub fn canvas_set_zoom(&mut self, zoom: f64, anchor: Option<Point<f64, Logical>>) {
        if let Some(ws) = self.active_workspace_mut() {
            ws.canvas_set_zoom(zoom, anchor);
        }
    }

    /// Fits all windows of the focused canvas workspace into the view.
    pub fn canvas_fit(&mut self) {
        if let Some(ws) = self.active_workspace_mut() {
            ws.canvas_fit();
        }
    }

    /// Pans the focused canvas workspace back to offset (0, 0), keeping the zoom.
    pub fn canvas_home(&mut self) {
        if let Some(ws) = self.active_workspace_mut() {
            ws.canvas_home();
        }
    }

    /// Centres the view of the window's canvas workspace on the window (focused window if
    /// `None`).
    pub fn canvas_fly_to_window(&mut self, window: Option<&W::Id>) {
        let id = match window {
            Some(id) => id.clone(),
            None => match self.focus() {
                Some(win) => win.id().clone(),
                None => return,
            },
        };
        if let Some(ws) = self.workspaces_mut().find(|ws| ws.has_window(&id)) {
            ws.canvas_fly_to_window(&id);
        }
    }

    /// Recentres the canvas view on a window that just got keyboard focus.
    ///
    /// Called for keyboard-driven focus changes only (directional focus, focus by id, alt-tab);
    /// pointer focus must not call this.
    pub fn canvas_reveal_window(&mut self, window: &W::Id) {
        if let Some(ws) = self.workspaces_mut().find(|ws| ws.has_window(window)) {
            ws.canvas_reveal_window(window);
        }
    }

    /// Pans the canvas view along with a keyboard-moved window that left the viewport.
    pub fn canvas_edge_push(&mut self, window: &W::Id) {
        if let Some(ws) = self.workspaces_mut().find(|ws| ws.has_window(window)) {
            ws.canvas_edge_push(window);
        }
    }

    /// Toggles pinning of a canvas window (focused window if `None`).
    pub fn toggle_window_pinned(&mut self, window: Option<&W::Id>) {
        let id = match window {
            Some(id) => id.clone(),
            None => match self.focus() {
                Some(win) => win.id().clone(),
                None => return,
            },
        };
        if let Some(ws) = self.workspaces_mut().find(|ws| ws.has_window(&id)) {
            ws.toggle_window_pinned(&id);
        }
    }

    /// Whether the window is on a canvas workspace and pinned.
    pub fn is_window_pinned(&self, window: &W::Id) -> bool {
        self.workspaces()
            .find(|(_, _, ws)| ws.has_window(window))
            .is_some_and(|(_, _, ws)| ws.is_window_pinned(window))
    }

    // -------------------------------------------------------------------------------------------
    // Pointer and gesture input.
    // -------------------------------------------------------------------------------------------

    /// Canvas workspace under a point of an output, with the point in its view coordinates
    /// (the anchor for zoom-at-cursor).
    pub fn canvas_workspace_under(
        &self,
        output: &Output,
        pos_within_output: Point<f64, Logical>,
    ) -> Option<(WorkspaceId, Point<f64, Logical>)> {
        let mon = self.monitor_for_output(output)?;
        let (ws, geo) = mon.workspace_under(pos_within_output)?;
        if !ws.is_canvas() {
            return None;
        }
        let anchor = (pos_within_output - geo.loc).downscale(mon.overview_zoom());
        Some((ws.id(), anchor))
    }

    /// Zooms a canvas workspace in or out by one step around `anchor` (its view coordinates).
    pub fn canvas_zoom_step_at(
        &mut self,
        ws_id: WorkspaceId,
        zoom_in: bool,
        anchor: Option<Point<f64, Logical>>,
    ) {
        if let Some(ws) = self.workspaces_mut().find(|ws| ws.id() == ws_id) {
            ws.canvas_zoom_step(zoom_in, anchor);
        }
    }

    /// Zooms a canvas workspace by `factor` (relative to its target zoom, clamped) around
    /// `anchor` (its view coordinates), with the wheel zoom animation. Used by Mod+scroll.
    pub fn canvas_zoom_by_at(
        &mut self,
        ws_id: WorkspaceId,
        factor: f64,
        anchor: Option<Point<f64, Logical>>,
    ) {
        if let Some(ws) = self.workspaces_mut().find(|ws| ws.id() == ws_id) {
            ws.canvas_zoom_by(factor, anchor);
        }
    }

    /// Starts panning a canvas workspace by direct manipulation. Cancels other canvas pan
    /// gestures.
    pub fn canvas_pan_gesture_begin(&mut self, ws_id: WorkspaceId, is_touchpad: bool) -> bool {
        let mut started = false;
        for ws in self.workspaces_mut() {
            if ws.id() == ws_id {
                started = ws.canvas_pan_gesture_begin(is_touchpad);
            } else {
                ws.canvas_pan_gesture_end(None);
            }
        }
        started
    }

    /// Pans the canvas with the ongoing pan gesture by `delta` (view pixels for the pointer,
    /// touchpad units for the touchpad; positive moves the view towards positive plane
    /// coordinates).
    ///
    /// Returns `None` if there is no such gesture, and the output to redraw otherwise.
    pub fn canvas_pan_gesture_update(
        &mut self,
        delta: Point<f64, Logical>,
        timestamp: Duration,
        is_touchpad: bool,
    ) -> Option<Option<Output>> {
        let (ws, output) =
            self.canvas_gesture_ws_mut(|ws| ws.has_canvas_pan_gesture(Some(is_touchpad)))?;
        ws.canvas_pan_gesture_update(delta, timestamp, is_touchpad)
            .then_some(output)
    }

    /// Ends the ongoing pan gesture; with a `timestamp` (release time) the view glides on with
    /// the release velocity, without one the gesture is cancelled in place.
    pub fn canvas_pan_gesture_end(
        &mut self,
        timestamp: Option<Duration>,
        is_touchpad: Option<bool>,
    ) -> Option<Option<Output>> {
        let (ws, output) =
            self.canvas_gesture_ws_mut(|ws| ws.has_canvas_pan_gesture(is_touchpad))?;
        ws.canvas_pan_gesture_end(timestamp).then_some(output)
    }

    /// Starts a pinch zoom of a canvas workspace.
    pub fn canvas_zoom_gesture_begin(&mut self, ws_id: WorkspaceId) -> bool {
        let mut started = false;
        for ws in self.workspaces_mut() {
            if ws.id() == ws_id {
                started = ws.canvas_zoom_gesture_begin();
            } else {
                ws.canvas_zoom_gesture_end();
            }
        }
        started
    }

    /// Updates the ongoing pinch zoom: `scale` is relative to the start of the gesture, `anchor`
    /// is the view point to zoom around (pointer position; working area centre if `None`).
    pub fn canvas_zoom_gesture_update(
        &mut self,
        scale: f64,
        anchor: Option<Point<f64, Logical>>,
    ) -> Option<Option<Output>> {
        let (ws, output) = self.canvas_gesture_ws_mut(|ws| ws.has_canvas_zoom_gesture())?;
        ws.canvas_zoom_gesture_update(scale, anchor)
            .then_some(output)
    }

    /// Ends the ongoing pinch zoom.
    pub fn canvas_zoom_gesture_end(&mut self) -> Option<Option<Output>> {
        let (ws, output) = self.canvas_gesture_ws_mut(|ws| ws.has_canvas_zoom_gesture())?;
        ws.canvas_zoom_gesture_end().then_some(output)
    }

    /// Workspace (and its output) matching `pred`.
    fn canvas_gesture_ws_mut(
        &mut self,
        pred: impl Fn(&Workspace<W>) -> bool,
    ) -> Option<(&mut Workspace<W>, Option<Output>)> {
        match &mut self.monitor_set {
            MonitorSet::Normal { monitors, .. } => monitors.iter_mut().find_map(|mon| {
                let output = mon.output.clone();
                mon.workspaces
                    .iter_mut()
                    .find(|ws| pred(ws))
                    .map(|ws| (ws, Some(output)))
            }),
            MonitorSet::NoOutputs { workspaces, .. } => workspaces
                .iter_mut()
                .find(|ws| pred(ws))
                .map(|ws| (ws, None)),
        }
    }

    /// Canvas zoom of the workspace that an interactively moved tile is over (1 elsewhere): the
    /// tile is drawn at that zoom so that it lands exactly where it is dropped.
    /// Zoom the interactively moved tile is drawn and hit-tested at right now (animated between
    /// the zooms of the workspaces it moves over).
    pub(super) fn interactive_move_canvas_zoom(&self, move_: &InteractiveMoveData<W>) -> f64 {
        move_.canvas_zoom.value()
    }

    /// Starts animating the moved tile's zoom when the workspace under the pointer changed to
    /// one with a different zoom (canvas ↔ strip, or two canvases at different zooms).
    pub(super) fn interactive_move_retarget_zoom(&self, move_: &mut InteractiveMoveData<W>) {
        let target = self.interactive_move_canvas_zoom_target(move_);
        if target == move_.canvas_zoom.target {
            return;
        }
        let config = self.options.animations.canvas_zoom.0;
        move_
            .canvas_zoom
            .animate_to(target, self.clock.clone(), config);
    }

    /// Shift (unzoomed units) that makes an interactively moved tile's edges meet the edges of
    /// the other windows on the canvas under the pointer: flush with a window's edge, or a
    /// layout gap beside it, within [`SNAP_DISTANCE`] on screen. Windows are the only snap
    /// targets (not the grid, regions or the output). Zero off canvases and in the overview.
    pub(super) fn interactive_move_canvas_snap(
        &self,
        move_: &InteractiveMoveData<W>,
    ) -> Point<f64, Logical> {
        let none = Point::from((0., 0.));
        if self.overview_progress.is_some() {
            return none;
        }
        let Some(mon) = self.monitor_for_output(&move_.output) else {
            return none;
        };
        let (insert_ws, _) = mon.insert_position(move_.pointer_pos_within_output);
        let InsertWorkspace::Existing(id) = insert_ws else {
            return none;
        };
        let Some((ws, geo)) = mon.workspaces_with_render_geo().find(|(ws, _)| ws.id() == id) else {
            return none;
        };
        if !ws.is_canvas() {
            return none;
        }
        let zoom = ws.canvas_zoom();
        if zoom <= 0. {
            return none;
        }
        // Where the tile would be drawn without snapping, at the canvas zoom.
        let mut raw = InteractiveMoveData::tile_render_location_unsnapped(move_, zoom);
        raw -= geo.loc;
        let moving = Rectangle::new(raw, move_.tile.tile_size().upscale(zoom));
        let others: Vec<Rectangle<f64, Logical>> = ws
            .tiles_with_render_positions()
            .filter(|(_, _, visible)| *visible)
            .map(|(tile, pos, _)| Rectangle::new(pos.upscale(zoom), tile.tile_size().upscale(zoom)))
            .collect();
        let gap = self.options.layout.gaps * zoom;
        snap_delta(moving, &others, gap, SNAP_DISTANCE).downscale(zoom)
    }

    /// Zoom of the workspace under the pointer of an interactive move (1 off canvases).
    pub(super) fn interactive_move_canvas_zoom_target(
        &self,
        move_: &InteractiveMoveData<W>,
    ) -> f64 {
        let Some(mon) = self.monitor_for_output(&move_.output) else {
            return 1.;
        };
        let (insert_ws, _) = mon.insert_position(move_.pointer_pos_within_output);
        let InsertWorkspace::Existing(id) = insert_ws else {
            return 1.;
        };
        mon.workspaces
            .iter()
            .find(|ws| ws.id() == id)
            .map_or(1., |ws| ws.canvas_zoom())
    }
}

/// On-screen distance (logical px) within which a moved canvas window snaps to another window.
pub const SNAP_DISTANCE: f64 = 8.;

/// Shift that snaps `moving` to the nearest edge of `others` on each axis (independently):
/// left/right edges align with another rect's left/right edge, or sit `gap` beside it; the
/// same for top/bottom. An axis snaps only to rects that overlap `moving` (within `gap` plus
/// `dist`) on the other axis, so a window far above does not pull the x position. Rects that
/// `moving` overlaps (it is being dragged across them) do not pull at all. Zero on an axis
/// with nothing within `dist`.
pub fn snap_delta(
    moving: Rectangle<f64, Logical>,
    others: &[Rectangle<f64, Logical>],
    gap: f64,
    dist: f64,
) -> Point<f64, Logical> {
    let (l, t) = (moving.loc.x, moving.loc.y);
    let (r, b) = (l + moving.size.w, t + moving.size.h);
    let reach = gap + dist;
    // Dragging a window over others must not catch on their edges.
    let others: Vec<&Rectangle<f64, Logical>> = others
        .iter()
        .filter(|o| !(o.loc.x < r && l < o.loc.x + o.size.w && o.loc.y < b && t < o.loc.y + o.size.h))
        .collect();
    let best = |cands: &mut dyn Iterator<Item = f64>| {
        cands
            .filter(|d| d.abs() <= dist)
            .min_by(|a, b| a.abs().total_cmp(&b.abs()))
            .unwrap_or(0.)
    };
    let dx = best(&mut others.iter().filter(|o| o.loc.y - reach < b && t < o.loc.y + o.size.h + reach).flat_map(|o| {
        let (ol, or) = (o.loc.x, o.loc.x + o.size.w);
        [ol - l, or - r, or + gap - l, ol - gap - r]
    }));
    let dy = best(&mut others.iter().filter(|o| o.loc.x - reach < r && l < o.loc.x + o.size.w + reach).flat_map(|o| {
        let (ot, ob) = (o.loc.y, o.loc.y + o.size.h);
        [ot - t, ob - b, ob + gap - t, ot - gap - b]
    }));
    Point::from((dx, dy))
}

/// ashd: a zoom that changes with an animation: of an interactively moved tile, when it moves
/// between workspaces with different zooms, and of a monitor's open overview.
#[derive(Debug)]
pub struct AnimatedZoom {
    pub(super) target: f64,
    pub(super) anim: Option<Animation>,
}

impl Default for AnimatedZoom {
    fn default() -> Self {
        Self::settled(1.)
    }
}

impl AnimatedZoom {
    pub fn settled(zoom: f64) -> Self {
        Self {
            target: zoom,
            anim: None,
        }
    }

    pub fn value(&self) -> f64 {
        match &self.anim {
            Some(anim) if !anim.is_done() => anim.value().max(0.01),
            _ => self.target,
        }
    }

    /// Changes the zoom to `target`, starting from the current value.
    pub fn animate_to(&mut self, target: f64, clock: Clock, config: niri_config::Animation) {
        let from = self.value();
        self.target = target;
        self.anim = Some(Animation::new(clock, from, target, 0., config));
    }

    pub fn is_animating(&self) -> bool {
        self.anim.as_ref().is_some_and(|anim| !anim.is_done())
    }

    /// Drops the animation once it is done.
    pub fn advance(&mut self) {
        if self.anim.as_ref().is_some_and(Animation::is_done) {
            self.anim = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use approx::assert_abs_diff_eq;

    use super::*;

    fn pt(x: f64, y: f64) -> Point<f64, Logical> {
        Point::from((x, y))
    }

    fn assert_pt_eq(a: Point<f64, Logical>, b: Point<f64, Logical>) {
        assert_abs_diff_eq!(a.x, b.x, epsilon = 1e-9);
        assert_abs_diff_eq!(a.y, b.y, epsilon = 1e-9);
    }

    #[test]
    fn glide_velocity_ramps_from_the_minimum_speed() {
        assert_pt_eq(glide_velocity(pt(300., 400.)), pt(0., 0.));
        assert_pt_eq(glide_velocity(pt(GLIDE_MIN_SPEED, 0.)), pt(0., 0.));
        assert_pt_eq(glide_velocity(pt(0., -750.)), pt(0., -375.));
        assert_pt_eq(glide_velocity(pt(1000., 0.)), pt(1000., 0.));
        assert_pt_eq(glide_velocity(pt(3000., 4000.)), pt(3000., 4000.));
        assert_pt_eq(glide_velocity(pt(f64::NAN, 1.)), pt(0., 0.));
    }

    #[test]
    fn transform_round_trip() {
        let transforms = [
            CanvasTransform::IDENTITY,
            CanvasTransform::new(pt(-300., 1250.5), 0.62),
            CanvasTransform::new(pt(1e5, -1e5), 0.4),
            CanvasTransform::new(pt(7., 3.), 1.),
        ];
        let points = [
            pt(0., 0.),
            pt(1920., 1080.),
            pt(-55.5, 12.25),
            pt(1e4, -3e3),
        ];

        for t in transforms {
            for p in points {
                assert_pt_eq(t.plane_to_view(t.view_to_plane(p)), p);
                assert_pt_eq(t.view_to_plane(t.plane_to_view(p)), p);
                assert_pt_eq(t.unscaled_to_plane(t.plane_to_unscaled(p)), p);
                // view = unscaled * zoom.
                assert_pt_eq(t.plane_to_view(p), t.plane_to_unscaled(p).upscale(t.zoom));
            }

            let rect = Rectangle::new(pt(10., 20.), Size::from((300., 200.)));
            let back = t.view_rect_to_plane(t.plane_rect_to_view(rect));
            assert_pt_eq(back.loc, rect.loc);
            assert_abs_diff_eq!(back.size.w, rect.size.w, epsilon = 1e-9);
            assert_abs_diff_eq!(back.size.h, rect.size.h, epsilon = 1e-9);
        }
    }

    #[test]
    fn view_definition() {
        let t = CanvasTransform::new(pt(100., 50.), 0.5);
        // view = (plane - offset) * zoom
        assert_pt_eq(t.plane_to_view(pt(300., 250.)), pt(100., 100.));
        assert_pt_eq(t.view_to_plane(pt(0., 0.)), pt(100., 50.));
        let visible = t.visible_plane_rect(Size::from((1920., 1080.)));
        assert_pt_eq(visible.loc, pt(100., 50.));
        assert_abs_diff_eq!(visible.size.w, 3840., epsilon = 1e-9);
        assert_abs_diff_eq!(visible.size.h, 2160., epsilon = 1e-9);
    }

    #[test]
    fn zoom_anchor_invariance() {
        let t = CanvasTransform::new(pt(-420., 77.), 0.62);
        for anchor in [pt(0., 0.), pt(960., 540.), pt(1919., 3.), pt(-10., 2000.)] {
            for zoom in [0.4, 0.5, 0.75, 0.9, 1.0] {
                let before = t.view_to_plane(anchor);
                let z = t.zoomed_around(anchor, zoom);
                assert_abs_diff_eq!(z.zoom, zoom);
                assert_pt_eq(z.view_to_plane(anchor), before);
            }
        }
    }

    #[test]
    fn animated_zoom_keeps_anchor_fixed() {
        let clock = Clock::with_time(std::time::Duration::ZERO);
        let mut clock = clock;
        let start = CanvasTransform::new(pt(10., 20.), 1.);
        let mut view = CanvasView::new(start);
        let anchor = pt(300., 200.);
        let plane_under_anchor = start.view_to_plane(anchor);

        let target = start.zoomed_around(anchor, 0.5);
        let config = niri_config::Animation {
            off: false,
            kind: niri_config::animations::Kind::Spring(niri_config::animations::SpringParams {
                damping_ratio: 1.,
                stiffness: 600,
                epsilon: 0.0001,
            }),
        };
        view.animate_to(&clock, target, anchor, config, config);
        assert!(view.is_animating());

        for ms in [5, 16, 33, 50, 100, 200, 400, 1000, 5000] {
            clock.set_unadjusted(std::time::Duration::from_millis(ms));
            view.advance();
            let current = view.current();
            assert!(current.zoom <= 1. + 1e-9 && current.zoom >= 0.5 - 1e-9);
            assert_pt_eq(current.view_to_plane(anchor), plane_under_anchor);
        }
        assert!(!view.is_animating());
        assert_eq!(view.current(), target);
    }

    #[test]
    fn animation_off_jumps() {
        let clock = Clock::with_time(std::time::Duration::ZERO);
        let mut view = CanvasView::new(CanvasTransform::IDENTITY);
        let target = CanvasTransform::new(pt(500., 0.), 0.5);
        let off = niri_config::Animation::new_off();
        view.animate_to(&clock, target, pt(0., 0.), off, off);
        assert!(!view.is_animating());
        assert_eq!(view.current(), target);
    }

    #[test]
    fn zoom_steps() {
        let steps = [0.4, 0.5, 0.62, 0.75, 0.9, 1.0];
        assert_eq!(next_zoom_step(&steps, 0.62, true), 0.75);
        assert_eq!(next_zoom_step(&steps, 0.62, false), 0.5);
        assert_eq!(next_zoom_step(&steps, 1.0, true), 1.0);
        assert_eq!(next_zoom_step(&steps, 0.4, false), 0.4);
        // Off-step values go to the neighbouring step.
        assert_eq!(next_zoom_step(&steps, 0.55, true), 0.62);
        assert_eq!(next_zoom_step(&steps, 0.55, false), 0.5);
        assert_eq!(next_zoom_step(&steps, 0.1, true), 0.4);
        assert_eq!(next_zoom_step(&steps, 3.0, false), 1.0);
    }

    fn spring(stiffness: u32) -> niri_config::Animation {
        niri_config::Animation {
            off: false,
            kind: niri_config::animations::Kind::Spring(niri_config::animations::SpringParams {
                damping_ratio: 1.,
                stiffness,
                epsilon: 0.0001,
            }),
        }
    }

    /// Applies one wheel step the way `Workspace::canvas_zoom_by` does.
    fn wheel(view: &mut CanvasView, clock: &Clock, anchor: Point<f64, Logical>, notches: f64) {
        let factor = scroll_zoom_factor(1.2, notches);
        let target = zoom_by_target(view.current(), view.target(), anchor, factor, 0.25, 1.0);
        view.animate_to(clock, target, anchor, spring(500), spring(1200));
    }

    #[test]
    fn scroll_zoom_factor_is_proportional() {
        // Scrolling up (negative) zooms in.
        assert_abs_diff_eq!(scroll_zoom_factor(1.2, -1.), 1.2);
        assert_abs_diff_eq!(scroll_zoom_factor(1.2, 1.), 1. / 1.2);
        assert_abs_diff_eq!(scroll_zoom_factor(1.2, 0.), 1.);
        // High-resolution wheels: fractions of a notch compose to the full notch.
        let half = scroll_zoom_factor(1.2, 0.5);
        assert_abs_diff_eq!(half * half, scroll_zoom_factor(1.2, 1.), epsilon = 1e-12);
        let eighth = scroll_zoom_factor(1.25, -15. / 120.);
        assert_abs_diff_eq!(eighth.powi(8), 1.25, epsilon = 1e-12);
        // Bogus input does nothing; huge deltas are capped.
        assert_eq!(scroll_zoom_factor(1.2, f64::NAN), 1.);
        assert_eq!(scroll_zoom_factor(f64::NAN, 1.), 1.);
        assert_abs_diff_eq!(scroll_zoom_factor(1.2, 1e9), 1.2f64.powf(-10.));
    }

    #[test]
    fn zoom_by_accumulates_on_the_target() {
        let start = CanvasTransform::new(pt(-100., 50.), 0.5);
        let anchor = pt(700., 300.);
        // Mid-animation: current is still at the start, target already zoomed in once.
        let target = start.zoomed_around(anchor, 0.6);
        let next = zoom_by_target(start, target, anchor, 1.2, 0.25, 1.0);
        assert_abs_diff_eq!(next.zoom, 0.72, epsilon = 1e-12);
        // The plane point currently under the anchor stays under it.
        assert_pt_eq(next.view_to_plane(anchor), start.view_to_plane(anchor));
    }

    #[test]
    fn zoom_by_clamps() {
        let t = CanvasTransform::new(pt(0., 0.), 0.9);
        let anchor = pt(10., 20.);
        let z = zoom_by_target(t, t, anchor, 1.5, 0.25, 1.0);
        assert_abs_diff_eq!(z.zoom, 1.0);
        assert_pt_eq(z.view_to_plane(anchor), t.view_to_plane(anchor));
        let z = zoom_by_target(t, t, anchor, 0.01, 0.25, 1.0);
        assert_abs_diff_eq!(z.zoom, 0.25);
        // At the limit and settled: nothing to do.
        let max = CanvasTransform::new(pt(3., 4.), 1.0);
        assert_eq!(zoom_by_target(max, max, anchor, 1.2, 0.25, 1.0), max);
        // Invalid factors keep the target.
        assert_eq!(zoom_by_target(t, t, anchor, 0., 0.25, 1.0), t);
        assert_eq!(zoom_by_target(t, t, anchor, f64::NAN, 0.25, 1.0), t);
    }

    #[test]
    fn wheel_notches_accumulate_smoothly() {
        let mut clock = Clock::with_time(Duration::ZERO);
        let mut view = CanvasView::new(CanvasTransform::new(pt(-300., -200.), 0.4));
        let anchor = pt(1234., 567.);
        let plane = view.current().view_to_plane(anchor);

        // Five notches up, 30 ms apart (faster than the animation settles).
        let mut last_zoom = view.current().zoom;
        let mut last_speed = 0.;
        let mut ms = 0;
        for notch in 0..5 {
            wheel(&mut view, &clock, anchor, -1.);
            let expected = (0.4 * 1.2f64.powi(notch + 1)).min(1.0);
            assert_abs_diff_eq!(view.target().zoom, expected, epsilon = 1e-9);
            for _ in 0..6 {
                ms += 5;
                clock.set_unadjusted(Duration::from_millis(ms));
                view.advance();
                let current = view.current();
                // Monotonic, never past the target or the limits, anchor fixed.
                assert!(current.zoom >= last_zoom - 1e-12);
                assert!(current.zoom <= view.target().zoom + 1e-9);
                assert_pt_eq(current.view_to_plane(anchor), plane);
                last_zoom = current.zoom;
            }
            // The retargeted animation keeps moving: it does not restart from rest.
            let speed = view.zoom_velocity(&clock);
            if notch > 0 {
                assert!(
                    speed > 0.5 * last_speed,
                    "notch {notch}: {speed} vs {last_speed}"
                );
            }
            last_speed = speed;
        }

        // Settles exactly on the accumulated target.
        clock.set_unadjusted(Duration::from_secs(10));
        view.advance();
        assert!(!view.is_animating());
        assert_abs_diff_eq!(view.current().zoom, 0.4 * 1.2f64.powi(5), epsilon = 1e-9);
        assert_pt_eq(view.current().view_to_plane(anchor), plane);
    }

    #[test]
    fn wheel_zoom_stops_at_the_limit_without_overshoot() {
        let mut clock = Clock::with_time(Duration::ZERO);
        let mut view = CanvasView::new(CanvasTransform::new(pt(0., 0.), 0.8));
        let anchor = pt(400., 400.);
        let mut ms = 0;
        // Many fast notches towards the maximum.
        for _ in 0..10 {
            wheel(&mut view, &clock, anchor, -1.);
            for _ in 0..3 {
                ms += 4;
                clock.set_unadjusted(Duration::from_millis(ms));
                view.advance();
                assert!(view.current().zoom <= 1.0 + 1e-9, "{}", view.current().zoom);
            }
        }
        assert_abs_diff_eq!(view.target().zoom, 1.0);
        for step in 1..200 {
            clock.set_unadjusted(Duration::from_millis(ms + step * 5));
            view.advance();
            assert!(view.current().zoom <= 1.0 + 1e-9, "{}", view.current().zoom);
        }
        assert_abs_diff_eq!(view.current().zoom, 1.0);
    }

    #[test]
    fn reversing_the_wheel_starts_from_rest() {
        let mut clock = Clock::with_time(Duration::ZERO);
        let mut view = CanvasView::new(CanvasTransform::new(pt(0., 0.), 0.5));
        let anchor = pt(100., 100.);
        wheel(&mut view, &clock, anchor, -2.);
        clock.set_unadjusted(Duration::from_millis(20));
        view.advance();
        assert!(view.zoom_velocity(&clock) > 0.);
        let zoom_then = view.current().zoom;
        // Back out: the zoom must not keep growing past where it is.
        wheel(&mut view, &clock, anchor, 4.);
        for ms in [21, 25, 30, 40, 60] {
            clock.set_unadjusted(Duration::from_millis(ms));
            view.advance();
            assert!(view.current().zoom <= zoom_then + 1e-9);
        }
    }

    #[test]
    fn carried_velocity_rules() {
        let spring = spring(1200);
        // Towards the target: kept, but capped at omega * distance.
        assert_abs_diff_eq!(carried_zoom_velocity(0.5, 0.5, 0.7, &spring), 0.5);
        let omega = 1200f64.sqrt();
        let capped = carried_zoom_velocity(50., 0.5, 0.7, &spring);
        assert_abs_diff_eq!(capped, omega * 0.2, epsilon = 1e-9);
        let capped = carried_zoom_velocity(-50., 0.7, 0.5, &spring);
        assert_abs_diff_eq!(capped, -omega * 0.2, epsilon = 1e-9);
        // Away from the target, or no motion: from rest.
        assert_eq!(carried_zoom_velocity(-0.5, 0.5, 0.7, &spring), 0.);
        assert_eq!(carried_zoom_velocity(0.5, 0.5, 0.5, &spring), 0.);
        assert_eq!(carried_zoom_velocity(f64::NAN, 0.5, 0.7, &spring), 0.);
        // Easing curves ignore it.
        let easing = niri_config::Animation {
            off: false,
            kind: niri_config::animations::Kind::Easing(niri_config::animations::EasingParams {
                duration_ms: 200,
                curve: niri_config::animations::Curve::Linear,
            }),
        };
        assert_eq!(carried_zoom_velocity(0.5, 0.5, 0.7, &easing), 0.);
    }

    #[test]
    fn key_repeat_steps_accumulate() {
        // canvas-zoom-in steps from the target zoom, so a held key walks through the steps.
        let steps = [0.4, 0.55, 0.75, 1.0];
        let mut zoom = 0.4;
        let mut seen = vec![];
        for _ in 0..5 {
            zoom = next_zoom_step(&steps, zoom, true);
            seen.push(zoom);
        }
        assert_eq!(seen, vec![0.55, 0.75, 1.0, 1.0, 1.0]);
        // Just next to a step (after a wheel zoom), the tiny step is skipped.
        assert_eq!(next_zoom_step(&steps, 0.74, true), 1.0);
        assert_eq!(next_zoom_step(&steps, 0.76, false), 0.55);
    }

    #[test]
    fn fit_contains_bbox_and_clamps() {
        let area = Rectangle::new(pt(0., 30.), Size::from((1920., 1050.)));
        let bbox = Rectangle::new(pt(-1000., -500.), Size::from((4000., 1500.)));
        let t = fit_transform(bbox, area, CANVAS_FIT_PADDING, 0.4, 1.0);
        assert!(t.zoom >= 0.4 && t.zoom <= 1.0);
        let view = t.plane_rect_to_view(bbox);
        assert!(view.loc.x >= area.loc.x - 1e-6);
        assert!(view.loc.x + view.size.w <= area.loc.x + area.size.w + 1e-6);
        assert_pt_eq(rect_center(view), rect_center(area));

        // A tiny bbox never zooms above 100%.
        let small = Rectangle::new(pt(5., 5.), Size::from((100., 100.)));
        assert_eq!(fit_transform(small, area, 48., 0.4, 2.0).zoom, 1.0);
        // A huge bbox stops at the minimum step.
        let huge = Rectangle::new(pt(0., 0.), Size::from((1e6, 1e6)));
        assert_eq!(fit_transform(huge, area, 48., 0.4, 1.0).zoom, 0.4);
    }

    #[test]
    fn edge_push_is_minimal() {
        let area = Rectangle::from_size(Size::from((1000., 800.)));
        let t = CanvasTransform::new(pt(0., 0.), 0.5);
        // Visible plane: 0..2000 x 0..1600 (minus margins).
        let inside = Rectangle::new(pt(500., 500.), Size::from((200., 200.)));
        assert_eq!(push_to_contain(t, inside, area, 0.), t);

        let past_right = Rectangle::new(pt(1900., 500.), Size::from((200., 200.)));
        let pushed = push_to_contain(t, past_right, area, 0.);
        assert_abs_diff_eq!(pushed.offset.x, 100.);
        assert_abs_diff_eq!(pushed.offset.y, 0.);
        let visible = pushed.view_rect_to_plane(area);
        assert!(visible.contains_rect(past_right));

        let past_top = Rectangle::new(pt(500., -300.), Size::from((200., 200.)));
        let pushed = push_to_contain(t, past_top, area, 0.);
        assert_abs_diff_eq!(pushed.offset.y, -300.);
    }

    #[test]
    fn frame_width_compensation() {
        assert_eq!(compensated_frame_width(1., 1., 1.), 1.);
        assert_eq!(compensated_frame_width(1., 0.62, 1.), 2.);
        assert_eq!(compensated_frame_width(1., 0.4, 1.), 3.);
        assert_eq!(compensated_frame_width(4., 0.62, 1.), 4.);
        assert_eq!(compensated_frame_width(1., 0.62, 2.), 1.);
        // Physical width stays >= 1 px.
        for zoom in [0.4, 0.5, 0.62, 0.75, 0.9] {
            assert!(compensated_frame_width(1., zoom, 1.) * zoom >= 1.);
        }
    }
}
