//! ashd: the beam of light that comes in at the left edge of the screen and runs through the gaps
//! to the focused window of a strip (`layout { focus-beam {} }`).
//!
//! It is drawn on the monitor, under the windows of all workspaces and over their backgrounds. So
//! it is never over a window, also while it moves from one to another.
//!
//! Its path follows the window as it is drawn in the same frame. Only when another window gets the
//! focus, it takes the time of its animation to get there.

use smithay::utils::{Logical, Point, Rectangle, Size};

use super::monitor::{Monitor, WorkspaceSwitch};
use super::LayoutElement;
use crate::animation::{Animation, Clock};
use crate::render_helpers::light::{BeamParams, LightRenderElement};
use crate::render_helpers::renderer::NiriRenderer;

/// How far the beam ends above the top left corner of the window: in the middle of a thin frame.
const END_ABOVE: f64 = 0.5;

/// A beam is this long at least for its ramp.
const MIN_RAMP: f64 = 60.;

/// The focused window of a strip, in workspace coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct BeamAnchor<Id> {
    pub window: Id,
    /// The window with its border.
    pub tile: Rectangle<f64, Logical>,
    /// Top of the columns.
    pub row_top: f64,
    /// Right edge of the column on the left.
    pub prev_right: Option<f64>,
    /// Left edge of the working area.
    pub area_left: f64,
    pub gaps: f64,
}

/// How a workspace is drawn on the screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeamView {
    pub loc: Point<f64, Logical>,
    pub zoom: f64,
    /// How far the overview is open.
    pub overview: f64,
}

/// The way of the beam on the screen: along `lane` to `run_x`, there up or down, and to the right
/// to its end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Route {
    pub start_x: f64,
    pub lane: f64,
    pub run_x: f64,
    pub end: Point<f64, Logical>,
}

impl Route {
    /// The way to a window through the gaps.
    pub fn to<Id>(
        anchor: &BeamAnchor<Id>,
        view: BeamView,
        config: &niri_config::FocusBeam,
    ) -> Self {
        let BeamView {
            loc,
            zoom,
            overview,
        } = view;
        let x = |x: f64| loc.x + x * zoom;
        let y = |y: f64| loc.y + y * zoom;
        let gap = anchor.gaps * zoom;

        // The rail of the shell and the like are over what is to the left of the working area; not
        // in the overview.
        let left = x(anchor.area_left) * (1. - overview);
        let start_x = match config.from {
            niri_config::BeamFrom::Screen => 0.,
            niri_config::BeamFrom::WorkingArea => left,
        };

        let end = Point::from((x(anchor.tile.loc.x), y(anchor.tile.loc.y) - END_ABOVE));
        let run_x = end.x - f64::min(config.bend + 1., gap / 2.);

        // Above the windows. The line goes straight to a window that has nothing to the left of it,
        // so it comes down as the window gets there.
        let lane = config.lane.unwrap_or(anchor.gaps / 2.).min(anchor.gaps);
        let lane = y(anchor.row_top) - lane;
        let from_start = end.x - x(anchor.area_left + anchor.gaps);
        let from_prev = anchor.prev_right.map_or(0., |right| x(right) - left);
        let share = (f64::max(from_start, from_prev) / gap).clamp(0., 1.);

        Self {
            start_x,
            lane: end.y + (lane - end.y) * share,
            run_x,
            end,
        }
    }

    /// A route between this one and `other`.
    fn mix(self, other: Self, share: f64) -> Self {
        if share == 1. {
            return other;
        }
        let mix = |a: f64, b: f64| a + (b - a) * share;
        Self {
            start_x: mix(self.start_x, other.start_x),
            lane: mix(self.lane, other.lane),
            run_x: mix(self.run_x, other.run_x),
            end: Point::from((mix(self.end.x, other.end.x), mix(self.end.y, other.end.y))),
        }
    }

    /// Radius of its turns if there is room for `bend`.
    fn bend(&self, bend: f64) -> f64 {
        let max = f64::min((self.end.y - self.lane).abs() / 2., self.end.x - self.run_x);
        bend.min(max).max(0.)
    }

    /// What a line along it covers that reaches `reach` to each side: the long way along the lane,
    /// and the rest. On whole pixels.
    pub fn areas(&self, reach: f64, scale: f64) -> Vec<Rectangle<f64, Logical>> {
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| {
            let (x0, y0) = ((x0 * scale).floor(), (y0 * scale).floor());
            let (x1, y1) = ((x1 * scale).ceil(), (y1 * scale).ceil());
            Rectangle::new(
                Point::from((x0 / scale, y0 / scale)),
                Size::from(((x1 - x0) / scale, (y1 - y0) / scale)),
            )
        };
        if self.end.x <= self.start_x {
            return Vec::new();
        }

        let x0 = self.start_x;
        let x1 = f64::max(x0, ((self.run_x - reach) * scale).floor() / scale);
        let top = f64::min(self.lane, self.end.y) - reach;
        let bottom = f64::max(self.lane, self.end.y) + reach;
        let mut areas = vec![rect(x1, top, self.end.x + reach, bottom)];
        if x1 > x0 {
            areas.push(rect(x0, self.lane - reach, x1, self.lane + reach));
        }
        areas
    }
}

/// Where the focus is, for the beam of a monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeamFocus {
    /// On this monitor.
    Here,
    /// On a surface of the shell over this monitor.
    Covered,
    /// Elsewhere.
    Away,
}

#[derive(Debug)]
pub struct Beam<Id> {
    /// The window it goes to, and whether it follows a workspace that slides under the fingers.
    target: Option<(Id, bool)>,
    /// Its way as it was drawn last.
    route: Option<Route>,
    /// Where it comes from after the focus has moved, and how far it is.
    travel: Option<(Route, Animation)>,
    /// Opacity from 0 to 1, or to where it is going.
    level: f64,
    fade: Option<Animation>,
    pieces: Vec<(Rectangle<f64, Logical>, LightRenderElement)>,
}

impl<Id> Default for Beam<Id> {
    fn default() -> Self {
        Self {
            target: None,
            route: None,
            travel: None,
            level: 0.,
            fade: None,
            pieces: Vec::new(),
        }
    }
}

impl<Id: PartialEq> Beam<Id> {
    pub fn opacity(&self) -> f64 {
        let fade = self.fade.as_ref();
        fade.map_or(self.level, Animation::clamped_value)
    }

    /// The way it was drawn on last, if there is something to see of it.
    pub fn route(&self) -> Option<Route> {
        self.route.filter(|_| self.opacity() > 0.)
    }

    pub fn are_animations_ongoing(&self) -> bool {
        let travel = self.travel.as_ref().map(|(_, anim)| anim);
        let mut anims = travel.into_iter().chain(&self.fade);
        anims.any(|anim| !anim.is_done())
    }

    pub fn advance_animations(&mut self) {
        self.fade.take_if(|anim| anim.is_done());
        self.travel.take_if(|(_, anim)| anim.is_done());
    }

    pub fn damage_all(&mut self) {
        for (_, elem) in &mut self.pieces {
            elem.damage_all();
        }
    }

    /// Goes on to the window of `target`, by the way to where that is now, with the opacity
    /// `level`. Without a window it fades out where it is.
    pub fn update(
        &mut self,
        target: Option<((Id, bool), Route)>,
        level: f64,
        config: &niri_config::FocusBeam,
        clock: &Clock,
        scale: f64,
    ) {
        if config.off {
            *self = Self::default();
            return;
        }

        let opacity = self.opacity();
        let level = if target.is_some() { level } else { 0. };
        if self.level != level {
            self.level = level;
            let anim = Animation::new(clock.clone(), opacity, level, 0., config.fade.0);
            self.fade = Some(anim);
        }

        match target {
            Some((target, route)) => {
                if self.target.as_ref() != Some(&target) {
                    self.target = Some(target);
                    // One that cannot be seen appears where it has to be.
                    let from = self.route.filter(|_| opacity > 0.);
                    let anim = || Animation::new(clock.clone(), 0., 1., 0., config.travel.0);
                    self.travel = from.map(|from| (from, anim()));
                }
                self.route = Some(match &self.travel {
                    Some((from, anim)) => from.mix(route, anim.value()),
                    None => route,
                });
            }
            None => self.target = None,
        }

        self.update_pieces(config, scale);
    }

    fn update_pieces(&mut self, config: &niri_config::FocusBeam, scale: f64) {
        let opacity = self.opacity();
        let Some(route) = self.route() else {
            self.pieces.clear();
            return;
        };

        let glow = config.glow;
        let reach = f64::max(config.width / 2., glow.width / 2. + glow.blur * 3.) + 1. / scale;
        let areas = route.areas(reach, scale);
        let params = BeamParams {
            area: Rectangle::default(),
            start: Point::from((route.start_x, route.lane)),
            end: route.end,
            run_x: route.run_x,
            bend: route.bend(config.bend),
            pixel: 1. / scale,
            color: config.color,
            width: config.width,
            opacity: config.opacity * opacity,
            glow: (glow.width, glow.blur, glow.opacity * opacity),
            ramp: f64::max(route.end.x - route.start_x, MIN_RAMP) * config.ramp,
        };
        self.pieces.resize_with(areas.len(), || {
            (Rectangle::default(), LightRenderElement::beam()) //
        });
        for ((rect, elem), area) in std::iter::zip(&mut self.pieces, areas) {
            elem.update_beam(BeamParams { area, ..params });
            *rect = area;
        }
    }

    pub fn render(
        &self,
        renderer: &mut impl NiriRenderer,
        push: &mut dyn FnMut(LightRenderElement),
    ) {
        for (rect, elem) in &self.pieces {
            if elem.has_shader(renderer) {
                push(elem.clone().with_location(rect.loc));
            }
        }
    }

    /// What it covers, with the damage counters.
    #[cfg(test)]
    pub fn pieces(&self) -> Vec<(Rectangle<f64, Logical>, CommitCounter)> {
        use smithay::backend::renderer::element::Element as _;
        let pieces = self.pieces.iter();
        pieces
            .map(|(rect, elem)| (*rect, elem.current_commit()))
            .collect()
    }
}

#[cfg(test)]
use smithay::backend::renderer::utils::CommitCounter;

impl<W: LayoutElement> Monitor<W> {
    /// Opacity of the beam, for tests outside of the layout.
    #[cfg(test)]
    pub fn beam_opacity(&self) -> f64 {
        self.beam.opacity()
    }

    /// Updates the beam for the frame that is about to be drawn.
    pub(super) fn update_beam(&mut self, focus: BeamFocus) {
        let ws = self.active_workspace_ref();
        let config = ws.options.layout.focus_beam;
        let scale = self.scale().fractional_scale();
        if config.off {
            self.beam = Beam::default();
            return;
        }

        let level = match focus {
            BeamFocus::Here => 1.,
            BeamFocus::Covered => config.dim,
            BeamFocus::Away => 0.,
        };
        if self.is_in_rows() {
            // To the aimed window, wherever it is.
            let target = self.rows_beam(&config);
            self.beam.update(target, level, &config, &self.clock, scale);
            return;
        }

        // Not to floating windows and on canvases: there are no gaps to run in.
        let has_gaps = !ws.is_hidden()
            && !ws.is_canvas()
            && !ws.floating_is_active()
            && ws.strip_transition_zoom().is_none();
        let anchor = has_gaps.then(|| ws.scrolling().beam_anchor()).flatten();

        // While a workspace comes in by itself, the beam goes to where the window is going to be.
        // The two would not be at the same pace. One that follows the fingers takes it along.
        let is_sliding = matches!(self.workspace_switch, Some(WorkspaceSwitch::Gesture(_)));
        let is_in_overview = self.overview_progress.is_some();
        let geo = self.workspaces_render_geo().nth(self.active_workspace_idx);
        let loc = geo.filter(|_| is_sliding || is_in_overview);
        let view = BeamView {
            loc: loc.map_or(Point::default(), |geo| geo.loc),
            zoom: self.overview_zoom(),
            overview: self.overview_share(),
        };

        let target = anchor.map(|anchor| {
            let route = Route::to(&anchor, view, &config);
            ((anchor.window, is_sliding), route)
        });
        self.beam.update(target, level, &config, &self.clock, scale);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: BeamView = BeamView {
        loc: Point::new(0., 0.),
        zoom: 1.,
        overview: 0.,
    };

    fn config() -> niri_config::FocusBeam {
        niri_config::FocusBeam {
            off: false,
            lane: Some(5.5),
            ..Default::default()
        }
    }

    /// A window in the desktop of the design: a rail of 64, gaps of 12.
    fn anchor(x: f64, y: f64, prev_right: Option<f64>) -> BeamAnchor<u32> {
        BeamAnchor {
            window: 1,
            tile: Rectangle::new(Point::from((x, y)), Size::from((910., 1004.))),
            row_top: 12.,
            prev_right,
            area_left: 64.,
            gaps: 12.,
        }
    }

    #[test]
    fn route_of_the_design() {
        // M0 6.5 H530 Q533 6.5 533 9.5 V8.5 Q533 11.5 536 11.5 H537
        let route = Route::to(&anchor(537., 12., Some(525.)), VIEW, &config());
        let expected = Route {
            start_x: 0.,
            lane: 6.5,
            run_x: 533.,
            end: Point::from((537., 11.5)),
        };
        assert_eq!(route, expected);
        // There is no room for the whole bend in 5 px.
        assert_eq!(route.bend(3.), 2.5);
    }

    #[test]
    fn route_to_a_lower_window_goes_down_between_the_columns() {
        let route = Route::to(&anchor(537., 520., Some(525.)), VIEW, &config());
        assert_eq!((route.lane, route.run_x), (6.5, 533.));
        assert_eq!(route.end, Point::from((537., 519.5)));
        assert_eq!(route.bend(3.), 3.);
        assert!(525. < route.run_x && route.run_x < 537.);
    }

    #[test]
    fn route_to_a_window_at_the_edge_is_straight() {
        // The previous column is just off the working area.
        for prev_right in [None, Some(64.)] {
            for y in [12., 520.] {
                let route = Route::to(&anchor(76., y, prev_right), VIEW, &config());
                assert_eq!(route.lane, route.end.y);
                assert_eq!(route.end, Point::from((76., y - 0.5)));
                assert_eq!(route.bend(3.), 0.);
            }
        }
        // It bends more the more the strip is scrolled.
        let lanes = [0., 3., 6., 12., 100.].map(|dx| {
            let anchor = anchor(76. + dx, 12., Some(64. + dx));
            Route::to(&anchor, VIEW, &config()).lane
        });
        assert_eq!(lanes, [11.5, 10.25, 9., 6.5, 6.5]);
        // The only window of a workspace in the middle of the screen is not at the edge.
        let route = Route::to(&anchor(500., 12., None), VIEW, &config());
        assert_eq!(route.lane, 6.5);
    }

    #[test]
    fn route_keeps_its_sizes_in_the_overview() {
        let view = BeamView {
            loc: Point::from((480., 270.)),
            zoom: 0.5,
            overview: 1.,
        };
        let route = Route::to(&anchor(537., 12., Some(525.)), view, &config());
        assert_eq!(route.start_x, 0.);
        assert_eq!(route.end, Point::from((480. + 268.5, 276. - 0.5)));
        // The gap is 6 px there, and the beam 5.5 above the windows.
        assert_eq!(route.lane, 276. - 5.5);
        assert_eq!(route.run_x, route.end.x - 3.);

        // The first one of the strip has only the backdrop to the left of it.
        let route = Route::to(&anchor(76., 12., None), view, &config());
        assert_eq!(route.lane, route.end.y);
        // Not if it is there because the strip is scrolled: here the other columns are in sight.
        let route = Route::to(&anchor(76., 12., Some(64.)), view, &config());
        assert_eq!(route.lane, 276. - 5.5);
    }

    #[test]
    fn route_follows_the_config() {
        let anchor = anchor(537., 12., Some(525.));
        let route = |config| Route::to(&anchor, VIEW, &config);
        // The middle of the gap if nothing is said, and no further up than the gap.
        let lane = |lane| niri_config::FocusBeam { lane, ..config() };
        assert_eq!(route(lane(None)).lane, 6.);
        assert_eq!(route(lane(Some(40.))).lane, 0.);
        // A bend does not leave the gap.
        let bend = |bend| niri_config::FocusBeam { bend, ..config() };
        assert_eq!(route(bend(0.)).run_x, 536.);
        assert_eq!(route(bend(50.)).run_x, 531.);

        let from = niri_config::BeamFrom::WorkingArea;
        let start = niri_config::FocusBeam { from, ..config() };
        assert_eq!(route(start).start_x, 64.);
    }

    #[test]
    fn areas_cover_the_way_on_whole_pixels() {
        let route = Route::to(&anchor(537., 520., Some(525.)), VIEW, &config());
        for scale in [1., 1.5, 2.] {
            let areas = route.areas(11.5, scale);
            assert_eq!(areas.len(), 2);
            assert!(!areas[0].overlaps(areas[1]));
            for area in &areas {
                for x in [area.loc.x, area.loc.y, area.size.w, area.size.h] {
                    assert!((x * scale - (x * scale).round()).abs() < 1e-9);
                }
            }
            let contains = |x, y| areas.iter().any(|area| area.contains(Point::from((x, y))));
            assert!(contains(0., 6.5) && contains(300., 6.5) && contains(533., 6.5));
            assert!(contains(533., 300.) && contains(536.9, 519.5));
            // Not all the screen in between.
            assert!(!contains(300., 300.));
        }
        // Nothing of a window off the screen.
        let off = Route::to(&anchor(-300., 12., None), VIEW, &config());
        assert_eq!(off.areas(11.5, 1.), []);
    }

    fn at(clock: &mut Clock, ms: u64) {
        clock.set_unadjusted(std::time::Duration::from_millis(ms));
    }

    #[test]
    fn beam_travels_fades_and_rests() {
        use niri_config::animations::{Curve, EasingParams, Kind};
        let linear = |duration_ms| niri_config::Animation {
            off: false,
            kind: Kind::Easing(EasingParams {
                duration_ms,
                curve: Curve::Linear,
            }),
        };
        let mut config = config();
        config.travel.0 = linear(400);
        config.fade.0 = linear(200);

        let mut clock = Clock::with_time(std::time::Duration::ZERO);
        let mut beam = Beam::<u32>::default();
        let route = |x, y| Route::to(&anchor(x, y, Some(x - 12.)), VIEW, &config);
        let update = |beam: &mut Beam<u32>, clock: &Clock, id: Option<u32>, route, level| {
            let target = id.map(|id| ((id, false), route));
            beam.update(target, level, &config, clock, 1.);
        };

        // It appears where it has to be.
        let first = route(500., 12.);
        update(&mut beam, &clock, Some(1), first, 1.);
        assert_eq!(beam.opacity(), 0.);
        at(&mut clock, 100);
        update(&mut beam, &clock, Some(1), first, 1.);
        assert_eq!(beam.opacity(), 0.5);
        assert_eq!(beam.route(), Some(first));
        at(&mut clock, 200);
        update(&mut beam, &clock, Some(1), first, 1.);
        assert!(!beam.are_animations_ongoing());

        // At rest nothing about it changes.
        let rest = beam.pieces();
        at(&mut clock, 1000);
        update(&mut beam, &clock, Some(1), first, 1.);
        assert_eq!(beam.pieces(), rest);

        // It goes where its window goes at once.
        let moved = route(620., 12.);
        update(&mut beam, &clock, Some(1), moved, 1.);
        assert_eq!(beam.route(), Some(moved));
        assert_ne!(beam.pieces(), rest);
        assert!(!beam.are_animations_ongoing());

        // And to another one it travels, also if that moves meanwhile.
        update(&mut beam, &clock, Some(2), route(1000., 512.), 1.);
        assert_eq!(beam.route(), Some(moved));
        at(&mut clock, 1200);
        update(&mut beam, &clock, Some(2), route(820., 512.), 1.);
        assert_eq!(beam.route().unwrap().end, Point::from((720., 261.5)));
        assert!(beam.are_animations_ongoing());
        at(&mut clock, 1400);
        update(&mut beam, &clock, Some(2), route(820., 512.), 1.);
        assert_eq!(beam.route(), Some(route(820., 512.)));
        assert!(!beam.are_animations_ongoing());

        // Under a popup it is dimmed; without a window it fades out in its place.
        update(&mut beam, &clock, Some(2), route(820., 512.), 0.25);
        at(&mut clock, 1600);
        update(&mut beam, &clock, Some(2), route(820., 512.), 0.25);
        assert_eq!(beam.opacity(), 0.25);
        update(&mut beam, &clock, None, first, 1.);
        at(&mut clock, 1700);
        update(&mut beam, &clock, None, first, 1.);
        assert_eq!(beam.opacity(), 0.125);
        assert_eq!(beam.route(), Some(route(820., 512.)));
        at(&mut clock, 1800);
        update(&mut beam, &clock, None, first, 1.);
        assert!(beam.route().is_none() && beam.pieces().is_empty());
        assert!(!beam.are_animations_ongoing());

        // The next one does not come from there.
        update(&mut beam, &clock, Some(3), first, 1.);
        at(&mut clock, 1900);
        update(&mut beam, &clock, Some(3), first, 1.);
        assert_eq!(beam.route(), Some(first));

        // Switched off it is gone.
        let off = niri_config::FocusBeam {
            off: true,
            ..config
        };
        beam.update(Some(((3, false), first)), 1., &off, &clock, 1.);
        assert!(beam.route().is_none() && !beam.are_animations_ongoing());
    }
}
