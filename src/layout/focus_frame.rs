//! ashd: the frame of several colours around the focused window and its glow
//! (`layout { focus-frame {} }`).
//!
//! The frame starts at the window and grows outwards, over the border, which is not drawn under it.
//! It is a part of the picture of the tile. The glow is not: it is drawn under all windows of the
//! space, so that it shows only in the gaps.

use std::iter::zip;

use niri_config::focus_light::MAX_STOPS;
use niri_config::{Color, CornerRadius, GradientStop};
use smithay::utils::{Logical, Point, Rectangle, Size};

use crate::animation::{Animation, Clock};
use crate::render_helpers::light::{FrameParams, LightRenderElement};
use crate::render_helpers::renderer::NiriRenderer;

/// What of a tile the frame goes around.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FramedTile {
    pub size: Size<f64, Logical>,
    pub radius: CornerRadius,
    /// Width of the border, which the frame covers.
    pub border: f64,
    pub scale: f64,
    /// Opacity of the frame and the glow, and of the glow alone.
    pub alpha: f64,
    pub glow_alpha: f64,
}

#[derive(Debug)]
pub struct FocusFrame {
    config: niri_config::FocusFrame,
    clock: Clock,
    lit: bool,
    /// The light is elsewhere: in the switcher.
    covered: bool,
    /// From nothing to all of the frame, and to the full glow, since the tile was lit.
    light_up: Option<Animation>,
    glow_up: Option<Animation>,
    /// The zoom that the tile is drawn at.
    zoom: f64,
    /// How far the tile is in the rows of the overview. There a window that covers the screen has
    /// edges like the others.
    in_rows: f64,
    frame: Vec<LightPiece>,
    glow: Vec<LightPiece>,
}

type LightPiece = (Point<f64, Logical>, LightRenderElement);

/// How far a step to the right and a step down go along a CSS gradient with this angle, as shares
/// of its length.
pub fn gradient_vector(size: Size<f64, Logical>, angle: f64) -> (f64, f64) {
    let (sin, cos) = angle.to_radians().sin_cos();
    let length = (size.w * sin).abs() + (size.h * cos).abs();
    let length = length.max(1e-6);
    (sin / length, -cos / length)
}

/// The rectangle of a tile of this size with `by` more on every side, or less, down to nothing.
fn grown(size: Size<f64, Logical>, by: f64) -> Rectangle<f64, Logical> {
    let grow = |x: f64| f64::max(x + by * 2., 0.);
    Rectangle::new(
        Point::from((-by, -by)),
        Size::from((grow(size.w), grow(size.h))),
    )
}

/// All stops of the shader: the last one is repeated.
fn pad_stops(stops: &[GradientStop]) -> [(Color, f64); MAX_STOPS] {
    let last = stops.last().map_or((Color::default(), 0.), |stop| {
        (stop.color, stop.at) //
    });
    let mut rv = [last; MAX_STOPS];
    for (to, stop) in zip(&mut rv, stops) {
        *to = (stop.color, stop.at);
    }
    rv
}

/// `outer` without `inner`, whose corners stay if they are round, in rectangles that do not
/// overlap.
fn around(
    outer: Rectangle<f64, Logical>,
    inner: Rectangle<f64, Logical>,
    radius: CornerRadius,
    scale: f64,
) -> Vec<Rectangle<f64, Logical>> {
    let max = [radius.top_left, radius.top_right]
        .into_iter()
        .chain([radius.bottom_left, radius.bottom_right])
        .fold(0., f32::max);
    let corner = (f64::from(max) * scale).ceil() / scale;
    if corner * 2. >= f64::min(inner.size.w, inner.size.h) {
        return vec![outer];
    }
    if corner == 0. {
        return outer.subtract_rect(inner);
    }

    let corner_size = Size::from((corner, corner));
    let far = inner.loc + inner.size.to_point() - corner_size.to_point();
    let corners = [
        inner.loc,
        Point::from((far.x, inner.loc.y)),
        Point::from((inner.loc.x, far.y)),
        far,
    ];
    let inside = inner.subtract_rects(corners.map(|loc| Rectangle::new(loc, corner_size)));
    outer.subtract_rects(inside)
}

fn update_pieces(
    pieces: &mut Vec<LightPiece>,
    areas: Vec<Rectangle<f64, Logical>>,
    params: FrameParams,
    offset: Point<f64, Logical>,
) {
    pieces.resize_with(areas.len(), || {
        (Point::default(), LightRenderElement::frame()) //
    });
    for ((loc, elem), area) in zip(pieces, areas) {
        elem.update_frame(FrameParams { area, ..params });
        *loc = offset + area.loc;
    }
}

impl FocusFrame {
    pub fn new(config: niri_config::FocusFrame, clock: Clock) -> Self {
        Self {
            config,
            clock,
            lit: false,
            covered: false,
            light_up: None,
            glow_up: None,
            zoom: 1.,
            in_rows: 0.,
            frame: Vec::new(),
            glow: Vec::new(),
        }
    }

    pub fn update_config(&mut self, config: &niri_config::FocusFrame) {
        if self.config != *config {
            self.config.clone_from(config);
        }
    }

    pub fn update_shaders(&mut self) {
        for (_, elem) in self.frame.iter_mut().chain(&mut self.glow) {
            elem.damage_all();
        }
    }

    /// The zoom that the tile is going to be drawn at. Widths are the same on the screen at any.
    pub fn set_zoom(&mut self, zoom: f64) {
        self.zoom = zoom.max(0.001);
    }

    /// While it is covered it cannot be lit.
    pub fn set_covered(&mut self, covered: bool) {
        self.covered = covered;
    }

    pub fn set_in_rows(&mut self, share: f64) {
        self.in_rows = share.clamp(0., 1.);
    }

    /// Opacity of the frame around a tile that covers the screen by `expanded`.
    pub fn alpha(&self, expanded: f64) -> f64 {
        1. - expanded * (1. - self.in_rows)
    }

    /// Lights the frame up, or puts it out, which is immediate.
    pub fn set_lit(&mut self, lit: bool) {
        let lit = lit && !self.config.off && !self.covered;
        if self.lit != lit {
            self.lit = lit;
            let start = |config| Animation::new(self.clock.clone(), 0., 1., 0., config);
            self.light_up = lit.then(|| start(self.config.light_up.0));
            self.glow_up = lit.then(|| start(self.config.glow.light_up.0));
        }
    }

    pub fn advance_animations(&mut self) {
        self.light_up.take_if(|anim| anim.is_done());
        self.glow_up.take_if(|anim| anim.is_done());
    }

    pub fn is_lit(&self) -> bool {
        self.lit
    }

    /// How much of the frame is there, from 0 to 1.
    pub fn progress(&self) -> f64 {
        if !self.lit {
            return 0.;
        }
        let progress = self.light_up.as_ref().map_or(1., Animation::clamped_value);
        progress.clamp(0., 1.)
    }

    fn glow_progress(&self) -> f64 {
        let progress = self.glow_up.as_ref().map_or(1., Animation::clamped_value);
        progress.clamp(0., 1.)
    }

    pub fn are_animations_ongoing(&self) -> bool {
        let mut anims = self.light_up.iter().chain(&self.glow_up);
        self.lit && anims.any(|anim| !anim.is_done())
    }

    pub fn update_render_elements(&mut self, tile: FramedTile) {
        if !self.lit {
            // The next light is a new picture anyway.
            self.frame.clear();
            self.glow.clear();
            return;
        }

        let FramedTile {
            size,
            radius,
            border,
            scale,
            ..
        } = tile;
        let config = &self.config;
        let zoom = self.zoom;
        let pixel = 1. / (scale * zoom);
        // What is drawn scaled is rounded to whole pixels before that, too.
        let ceil = |logical: f64| (logical * scale).ceil() / scale;

        let radius = radius.fit_to(size.w as f32, size.h as f32);
        // A rounded corner of the border starts at a rounded corner of the window.
        let inner_radius = radius.expanded_by(-border as f32);
        let stops = pad_stops(&config.stops);

        // The pieces, and the window, are rounded to pixels one by one when they are drawn scaled.
        // That would leave gaps between the pieces, or draw some pixels twice, so there is one. And
        // the frame goes on for a pixel under the window, the glow for half of one under the frame.
        let under = if zoom == 1. { 0. } else { pixel };
        let cut = |outer, inner, radius| match zoom {
            1. => around(outer, inner, radius, scale),
            _ => vec![outer],
        };

        // Everything of the frame is relative to its outer edge.
        let width = config.width / zoom;
        let outset = width - border;
        let frame_box = grown(size, outset);
        let (origin, box_size) = (frame_box.loc, frame_box.size);
        let progress = self.progress();
        let reveal = match progress {
            1. => f64::from(i32::MAX),
            _ => box_size.w * progress,
        };
        let params = FrameParams {
            area: Rectangle::default(),
            box_size,
            box_radius: inner_radius.expanded_by(width as f32),
            pixel,
            width: width + under,
            sigma: 0.,
            hole: Rectangle::default(),
            hole_radius: CornerRadius::default(),
            fade: (config.fade.0 * tile.alpha, config.fade.1 * tile.alpha),
            reveal,
            gradient: gradient_vector(box_size, config.angle),
            stops,
        };
        let reach = ceil(outset.max(0.));
        let relative = |rect: Rectangle<f64, Logical>, origin| {
            Rectangle::new(rect.loc - origin, rect.size) //
        };
        let areas = if width > 0. {
            cut(
                relative(grown(size, reach), origin),
                relative(grown(size, -border), origin),
                inner_radius,
            )
        } else {
            Vec::new()
        };
        update_pieces(&mut self.frame, areas, params, origin);

        // And everything of the glow is relative to the rectangle that is blurred.
        let glow = &config.glow;
        let opacity = glow.opacity * self.glow_progress() * tile.alpha * tile.glow_alpha;
        if glow.off || opacity <= 0. {
            self.glow.clear();
            return;
        }
        let spread = glow.spread / zoom;
        // Without a blur it still is a glow for the shader.
        let sigma = f64::max(glow.blur / zoom, pixel / 100.);
        let glow_box = grown(size, spread);
        let (origin, box_size) = (glow_box.loc, glow_box.size);
        let reach = ceil(spread + sigma * 3.);
        let hole = relative(grown(size, -under / 2.), origin);
        let params = FrameParams {
            area: Rectangle::default(),
            box_size,
            box_radius: CornerRadius::default(),
            pixel,
            width: 0.,
            sigma,
            hole,
            hole_radius: radius,
            fade: (opacity, opacity),
            reveal: f64::from(i32::MAX),
            gradient: gradient_vector(box_size, config.angle),
            stops,
        };
        let areas = cut(relative(grown(size, reach), origin), hole, radius);
        update_pieces(&mut self.glow, areas, params, origin);
    }

    fn render_pieces(
        pieces: &[LightPiece],
        renderer: &mut impl NiriRenderer,
        location: Point<f64, Logical>,
        push: &mut dyn FnMut(LightRenderElement),
    ) {
        for (loc, elem) in pieces {
            if elem.has_shader(renderer) {
                push(elem.clone().with_location(location + *loc));
            }
        }
    }

    /// Renders the frame around a tile at `location`.
    pub fn render(
        &self,
        renderer: &mut impl NiriRenderer,
        location: Point<f64, Logical>,
        push: &mut dyn FnMut(LightRenderElement),
    ) {
        Self::render_pieces(&self.frame, renderer, location, push);
    }

    /// Renders the glow around a tile at `location`.
    pub fn render_glow(
        &self,
        renderer: &mut impl NiriRenderer,
        location: Point<f64, Logical>,
        push: &mut dyn FnMut(LightRenderElement),
    ) {
        Self::render_pieces(&self.glow, renderer, location, push);
    }

    /// What the frame and the glow cover relative to the tile, with their damage counters.
    #[cfg(test)]
    pub fn pieces(&self) -> [Vec<(Rectangle<f64, Logical>, CommitCounter)>; 2] {
        use smithay::backend::renderer::element::Element as _;
        [&self.frame, &self.glow].map(|pieces| {
            let pieces = pieces.iter().map(|(loc, elem)| {
                let size = elem.geometry(1000.0.into()).size.to_f64();
                let size = Size::from((size.w / 1000., size.h / 1000.));
                (Rectangle::new(*loc, size), elem.current_commit())
            });
            pieces.collect()
        })
    }
}

#[cfg(test)]
use smithay::backend::renderer::utils::CommitCounter;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gradient_line_is_the_one_of_css() {
        let size = Size::from((200., 100.));
        // To the right and down: over the whole width or height.
        let (x, y) = gradient_vector(size, 90.);
        assert!((x - 1. / 200.).abs() < 1e-9 && y.abs() < 1e-9);
        let (x, y) = gradient_vector(size, 180.);
        assert!(x.abs() < 1e-9 && (y - 1. / 100.).abs() < 1e-9);
        // At any angle two opposite corners are the ends.
        for angle in [100., 45., 200.] {
            let (x, y) = gradient_vector(size, angle);
            let (x, y): (f64, f64) = (x * 100., y * 50.);
            assert!((x.abs() + y.abs() - 0.5).abs() < 1e-9, "{angle}");
        }
    }

    #[test]
    fn pieces_go_around_without_overlapping() {
        let outer = Rectangle::new(Point::from((-10., -10.)), Size::from((120., 70.)));
        let inner = Rectangle::from_size(Size::from((100., 50.)));
        let area = |rects: &[Rectangle<f64, Logical>]| -> f64 {
            rects.iter().map(|rect| rect.size.w * rect.size.h).sum()
        };

        let square = around(outer, inner, CornerRadius::default(), 1.);
        assert_eq!(area(&square), 120. * 70. - 100. * 50.);
        // Round corners are a part of it.
        let round = around(outer, inner, CornerRadius::from(8.), 1.);
        assert_eq!(area(&round), 120. * 70. - 100. * 50. + 4. * 8. * 8.);
        for rects in [&square, &round] {
            for (idx, rect) in rects.iter().enumerate() {
                assert!(rects[idx + 1..].iter().all(|other| !rect.overlaps(*other)));
            }
        }
        // Nothing is left of a small window.
        let tiny = Rectangle::from_size(Size::from((10., 10.)));
        assert_eq!(around(outer, tiny, CornerRadius::from(8.), 1.), [outer]);
    }
}
