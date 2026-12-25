//! ashd: the overview that shows the strips of all workspaces in rows on one screen
//! (`overview { rows {} }`).
//!
//! [`place`] says where every strip goes and at what zoom. A workspace is drawn as in niri's own
//! overview, only at another position: the one that puts its strip into its place
//! ([`Monitor::rows_render_locs`]). So everything that goes by the positions of the workspaces and
//! the overview zoom works as before. But here their rectangles overlap: what is under a point is
//! found by the cells ([`Monitor::rows_cells`]), which are as large as the strips.
//!
//! The window that Enter goes to is the *aim*. It is the focused one until the keys, the pointer or
//! a search move it ([`Layout::overview_aim`]). The frame and the beam are there.

use std::collections::HashSet;

use niri_ipc::OverviewDirection;
use smithay::output::Output;
use smithay::utils::{Logical, Physical, Point, Rectangle, Size};

use self::draw::RowsPicture;
use self::place::{
    next_window, place, scroll_to, Placement, Room, Strip, CAPTION_GAP, CAPTION_LINE, MAX_CAPTIONS,
};
use super::beam::{BeamAnchor, Route};
use super::canvas::AnimatedZoom;
use super::monitor::{InsertWorkspace, Monitor, OverviewProgress, WorkspaceSwitch};
use super::scrolling::StripState;
use super::tile::Tile;
use super::workspace::{Workspace, WorkspaceId};
use super::{HitType, InteractiveMoveState, Layout, LayoutElement, SizingMode};
use crate::animation::Animation;
use crate::render_helpers::minify::MinifyMode;

mod draw;
pub mod place;

/// There are no icons if a window is narrower than this on the screen.
const MIN_ICON_WINDOW: f64 = 124.;

/// Distance of the beam from the windows below it.
const BEAM_LANE: f64 = 9.;

/// The rows of a monitor.
#[derive(Debug)]
pub struct Rows<Id> {
    /// Where the strips are, or where they are going.
    settled: Settled,
    /// Where they come from after a change, and how far they are.
    from: Option<(Settled, Animation)>,
    /// How far the rows are scrolled up.
    scroll: f64,
    /// Whether captions have icons.
    icons: bool,
    /// The strips as they were drawn last.
    strips: Vec<StripMemory>,
    /// The aimed window, if it is on this monitor.
    pub(super) aim: Option<Id>,
    /// The empty workspace under the pointer.
    hovered: Option<WorkspaceId>,
    /// The empty workspace that the user is on, and whether it is lit because no window is aimed.
    stand: Option<(WorkspaceId, bool)>,
    picture: RowsPicture,
}

/// What a strip was like, to see it change.
#[derive(Debug)]
struct StripMemory {
    id: WorkspaceId,
    state: StripState,
    /// How far to the right of its place it is drawn after its start has jumped, in workspace
    /// pixels. Goes to 0.
    shift: Option<Animation>,
}

impl StripMemory {
    fn shift(&self) -> f64 {
        let shift = self.shift.as_ref().filter(|anim| !anim.is_done());
        shift.map_or(0., Animation::value)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Settled {
    zoom: f64,
    /// Of the workspaces that have a cell, see [`Monitor::rows_shown`].
    places: Vec<(WorkspaceId, Rectangle<f64, Logical>)>,
    /// All workspaces that were there, but for the hidden ones.
    all: Vec<WorkspaceId>,
}

impl<Id> Default for Rows<Id> {
    fn default() -> Self {
        Self {
            settled: Settled::default(),
            from: None,
            scroll: 0.,
            icons: false,
            strips: Vec::new(),
            aim: None,
            hovered: None,
            stand: None,
            picture: RowsPicture::default(),
        }
    }
}

impl Settled {
    fn place(&self, id: WorkspaceId) -> Option<Rectangle<f64, Logical>> {
        let place = self.places.iter().find(|(other, _)| *other == id);
        place.map(|(_, rect)| *rect)
    }

    /// Whether everything is in the same places, except for errors of rounding.
    fn is_close_to(&self, other: &Self) -> bool {
        let is_close = |a: f64, b: f64| (a - b).abs() < 0.01;
        self.places.len() == other.places.len()
            && is_close(self.zoom * 1000., other.zoom * 1000.)
            && std::iter::zip(&self.places, &other.places).all(|((id, a), (other_id, b))| {
                id == other_id
                    && is_close(a.loc.x, b.loc.x)
                    && is_close(a.loc.y, b.loc.y)
                    && is_close(a.size.w, b.size.w)
                    && is_close(a.size.h, b.size.h)
            })
    }
}

fn mix(from: f64, to: f64, share: f64) -> f64 {
    from + (to - from) * share
}

fn mix_rect(
    from: Rectangle<f64, Logical>,
    to: Rectangle<f64, Logical>,
    share: f64,
) -> Rectangle<f64, Logical> {
    Rectangle::new(
        Point::from((
            mix(from.loc.x, to.loc.x, share),
            mix(from.loc.y, to.loc.y, share),
        )),
        Size::from((
            f64::max(mix(from.size.w, to.size.w, share), 0.),
            f64::max(mix(from.size.h, to.size.h, share), 0.),
        )),
    )
}

impl<Id> Rows<Id> {
    /// Where everything is now.
    fn now(&self) -> Settled {
        let Some((from, anim)) = self.from.as_ref().filter(|(_, anim)| !anim.is_done()) else {
            return self.settled.clone();
        };
        let share = anim.value();
        let places = self.settled.places.iter().map(|(id, to)| {
            // What is new is in its place at once.
            let from = from.place(*id).unwrap_or(*to);
            (*id, mix_rect(from, *to, share))
        });
        Settled {
            zoom: self.zoom(),
            places: places.collect(),
            all: self.settled.all.clone(),
        }
    }

    fn zoom(&self) -> f64 {
        match &self.from {
            Some((from, anim)) if !anim.is_done() => {
                mix(from.zoom, self.settled.zoom, anim.value()).max(0.001)
            }
            _ => self.settled.zoom,
        }
    }

    fn is_moving(&self) -> bool {
        let is_moving = |anim: &Animation| !anim.is_done();
        self.from.as_ref().is_some_and(|(_, anim)| is_moving(anim))
            || self
                .strips
                .iter()
                .filter_map(|strip| strip.shift.as_ref())
                .any(is_moving)
    }

    /// Drops the animations that are done.
    pub(super) fn advance_animations(&mut self) {
        self.from.take_if(|(_, anim)| anim.is_done());
        for strip in &mut self.strips {
            strip.shift.take_if(|anim| anim.is_done());
        }
    }

    fn strip_shift(&self, id: WorkspaceId) -> f64 {
        let strip = self.strips.iter().find(|strip| strip.id == id);
        strip.map_or(0., StripMemory::shift)
    }
}

/// The part of a workspace that is in its cell, in workspace coordinates.
#[derive(Debug, Clone, Copy)]
struct Extent {
    /// Where it starts as it is drawn now.
    origin: Point<f64, Logical>,
    /// How large it is once everything has settled.
    size: Size<f64, Logical>,
}

/// The cell of a workspace on the screen.
#[derive(Debug, Clone, Copy)]
pub struct Cell {
    pub ws_idx: usize,
    /// Position of the workspace, as in [`Monitor::workspaces_render_geo`].
    pub loc: Point<f64, Logical>,
    pub rect: Rectangle<f64, Logical>,
}

/// A window in the rows.
#[derive(Debug, Clone)]
pub struct RowsWindow<Id> {
    pub id: Id,
    pub ws_idx: usize,
    /// Where it is on the screen now.
    pub rect: Rectangle<f64, Logical>,
    /// Whether the arrow keys stop at it.
    pub is_stop: bool,
    /// The column that its caption is under, and the line there.
    pub column: usize,
    pub line: usize,
}

/// The lit tile of a strip, for the beam.
struct Lit<Id> {
    anchor: BeamAnchor<Id>,
    /// Position of its workspace, and the top of its row on the screen.
    loc: Point<f64, Logical>,
    row_top: f64,
    is_first: bool,
}

impl<W: LayoutElement> Workspace<W> {
    /// The area of the columns: the working area without the gaps around it.
    fn rows_inner_area(&self) -> Rectangle<f64, Logical> {
        let area = self.scrolling().working_area();
        let gaps = self.options.layout.gaps;
        let less = |x: f64| f64::max(x - 2. * gaps, 1.);
        Rectangle::new(
            area.loc + Point::from((gaps, gaps)),
            Size::from((less(area.size.w), less(area.size.h))),
        )
    }

    /// Whether the cell shows what the canvas shows.
    pub(super) fn is_rows_canvas(&self) -> bool {
        self.is_canvas() && self.has_windows()
    }

    fn rows_extent(&self) -> Extent {
        let inner = self.rows_inner_area();
        if !self.has_windows() {
            // A column of half the width.
            let gaps = self.options.layout.gaps;
            let half = f64::max((inner.size.w + gaps) / 2. - gaps, 1.);
            return Extent {
                origin: inner.loc,
                size: Size::from((half, inner.size.h)),
            };
        }
        if self.is_canvas() {
            return Extent {
                origin: inner.loc,
                size: inner.size,
            };
        }

        let strip = self.scrolling();
        let ends = |view_pos: f64| {
            let strip = (!strip.is_empty()).then(|| (-view_pos, strip.strip_width() - view_pos));
            let floating = self.floating().tiles_with_offsets();
            let floating = floating.filter(|_| self.is_floating_visible());
            let floating = floating.map(|(tile, pos)| (pos.x, pos.x + tile.tile_size().w));
            let ends = strip.into_iter().chain(floating);
            let ends = ends.reduce(|(left, right), (l, r)| (left.min(l), right.max(r)));
            ends.unwrap_or((inner.loc.x, inner.loc.x + inner.size.w))
        };
        let (left, _) = ends(strip.view_pos());
        let (target_left, target_right) = ends(strip.target_view_pos());

        // One that covers the screen, or all of the working area, does not stay between the gaps.
        let has = |mode: SizingMode| strip.tiles().any(|tile| tile.sizing_mode() == mode);
        let (top, height) = if has(SizingMode::Fullscreen) {
            (0., self.view_size().h)
        } else if has(SizingMode::Maximized) {
            let area = self.working_area();
            (area.loc.y, area.size.h)
        } else {
            (inner.loc.y, inner.size.h)
        };
        Extent {
            origin: Point::from((left, top)),
            size: Size::from((f64::max(target_right - target_left, 1.), height)),
        }
    }

    /// How many lines of captions there are under each column: its windows and the floating ones
    /// over it. With the index of the column of each floating window.
    fn rows_caption_lines(&self) -> (Vec<usize>, Vec<usize>) {
        if self.is_rows_canvas() {
            return (vec![1], Vec::new());
        }
        let columns = self.scrolling().rows_columns();
        let view_pos = self.scrolling().target_view_pos();
        let mut lines: Vec<usize> = columns.iter().map(|column| column.windows.len()).collect();

        let floating = self.floating().tiles_with_offsets();
        let floating = floating.filter(|_| self.is_floating_visible());
        let mut owners = Vec::new();
        for (tile, pos) in floating {
            let middle = pos.x + tile.tile_size().w / 2. + view_pos;
            let distance = |idx: &usize| {
                let column = &columns[*idx];
                f64::max(column.x - middle, middle - column.x - column.width)
            };
            let nearest = (0..columns.len()).min_by(|a, b| distance(a).total_cmp(&distance(b)));
            let owner = nearest.unwrap_or(0);
            if lines.is_empty() {
                lines.push(0);
            }
            lines[owner] += 1;
            owners.push(owner);
        }
        (lines, owners)
    }

    /// Whether some of the tiles are lit because the overview says so.
    pub(super) fn has_aim(&self) -> bool {
        self.tiles().next().is_some_and(|tile| tile.aimed.is_some())
    }
}

impl<W: LayoutElement> Tile<W> {
    /// Whether the focus ring, the frame and the glow are on this tile, if they are without an aim.
    pub fn takes_light(&self, is_active: bool) -> bool {
        self.aimed.unwrap_or(is_active)
    }
}

impl<W: LayoutElement> Monitor<W> {
    pub fn has_rows(&self) -> bool {
        !self.options.overview.rows.off
    }

    /// Whether the workspaces are drawn in rows, or on the way there or back.
    pub fn is_in_rows(&self) -> bool {
        self.has_rows() && self.overview_progress.is_some()
    }

    pub(super) fn are_rows_moving(&self) -> bool {
        self.is_in_rows() && self.rows.is_moving()
    }

    /// The filter that windows in rows are drawn with, as on a zoomed-out canvas: the cheaper one
    /// while anything moves.
    pub fn rows_filter(&self) -> MinifyMode {
        if !self.is_in_rows() || !self.options.layout.canvas.smooth_zoom_out {
            return MinifyMode::Off;
        }
        let is_opening = matches!(self.overview_progress, Some(OverviewProgress::Animation(_)));
        match is_opening || self.are_rows_moving() {
            true => MinifyMode::Box,
            false => MinifyMode::Sharp,
        }
    }

    /// Zoom of the open overview in rows, at this moment.
    pub(super) fn rows_zoom(&self) -> Option<f64> {
        let has_places = !self.rows.settled.places.is_empty();
        (self.has_rows() && has_places).then(|| self.rows.zoom())
    }

    /// The workspaces that get a cell. One stands for all empty ones that follow each other: the
    /// one that the user is on, or the first. The design has a single empty box.
    fn rows_shown(&self) -> Vec<&Workspace<W>> {
        let active = self.active_workspace_ref().id();
        let mut shown: Vec<&Workspace<W>> = Vec::new();
        for ws in self.workspaces.iter().filter(|ws| !ws.is_hidden()) {
            match shown.last_mut() {
                Some(last) if !last.has_windows() && !ws.has_windows() => {
                    if ws.id() == active {
                        *last = ws;
                    }
                }
                _ => shown.push(ws),
            }
        }
        shown
    }

    /// Whether the box of the empty workspace that the user is on has the light.
    #[cfg(test)]
    pub fn is_box_lit(&self) -> bool {
        self.rows.stand.is_some_and(|(_, is_lit)| is_lit)
    }

    /// Whether a workspace has no cell: another empty one stands for it.
    fn is_left_out_of_rows(&self, ws: &Workspace<W>) -> bool {
        ws.is_hidden() || (!ws.has_windows() && self.rows.settled.place(ws.id()).is_none())
    }

    fn rows_strips(&self) -> Vec<(WorkspaceId, Strip, Size<f64, Logical>)> {
        let shown = self.rows_shown();
        let last = shown.len().saturating_sub(1);
        let strips = shown.into_iter().enumerate().map(|(idx, ws)| {
            let size = ws.rows_extent().size;
            let strip = match ws.has_windows() {
                true => Strip::Windows(size.w),
                false if idx == last => Strip::Spare(size.w),
                false => Strip::Empty,
            };
            (ws.id(), strip, size)
        });
        strips.collect()
    }

    /// Puts the strips into their places: smoothly if they are on the screen.
    pub(super) fn refresh_rows(&mut self) {
        let config = &self.options.overview.rows;
        let margins = config.margins;
        // With the struts, which stand in for a panel in some themes.
        let ws = self.active_workspace_ref();
        let area = ws.scrolling().working_area();
        let less = |x: f64, by: f64| f64::max(x - by, 1.);
        let room = Room {
            area: Rectangle::new(
                area.loc + Point::from((margins.left, margins.top)),
                Size::from((
                    less(area.size.w, margins.left + margins.right),
                    less(area.size.h, margins.top + margins.bottom),
                )),
            ),
            gap: config.gap,
            row_gap: config.row_gap,
            max_zoom: config.max_zoom,
        };

        let strips = self.rows_strips();
        let height = strips.iter().map(|(_, _, size)| size.h);
        let height = height.fold(1., f64::max);
        let shown = || self.rows_shown().into_iter();
        let lines = shown().flat_map(|ws| ws.rows_caption_lines().0);
        let lines = lines.max().unwrap_or(0).clamp(1, MAX_CAPTIONS);
        let kinds: Vec<Strip> = strips.iter().map(|(_, strip, _)| *strip).collect();
        let Placement {
            zoom,
            height: total,
            places,
        } = place(&kinds, height, lines, &room);

        // The row of the aimed window is in sight, or the one of the active workspace.
        let captions = CAPTION_GAP + lines as f64 * CAPTION_LINE;
        let aimed_ws = self.rows.aim.as_ref().and_then(|id| {
            let ws = shown().find(|ws| ws.has_window(id));
            ws.map(|ws| ws.id())
        });
        let aimed_ws = aimed_ws.unwrap_or_else(|| self.active_workspace_ref().id());
        let aimed = strips.iter().position(|(id, _, _)| *id == aimed_ws);
        let scroll = aimed.map_or(0., |idx| {
            let top = places[idx].rect.loc.y;
            let bottom = top + height * zoom + captions;
            scroll_to(&room, total, (top, bottom), self.rows.scroll)
        });

        let mut widths = shown().flat_map(|ws| {
            if ws.is_rows_canvas() {
                return vec![ws.rows_inner_area().size.w];
            }
            ws.tiles().map(|tile| tile.tile_size().w).collect()
        });
        let icons = !widths.any(|width| width * zoom < MIN_ICON_WINDOW);

        let places = std::iter::zip(&strips, places).map(|((id, _, size), place)| {
            // Not all of them have to be as high as the row.
            let mut rect = place.rect;
            rect.loc.y -= scroll;
            rect.size.h = size.h * zoom;
            (*id, rect)
        });
        let settled = Settled {
            zoom,
            places: places.collect(),
            all: self.rows_all().collect(),
        };

        self.rows.icons = icons;
        self.rows.scroll = scroll;
        self.overview_target_zoom = AnimatedZoom::settled(zoom);
        if self.overview_progress.is_none() {
            self.rows.picture.set_query(None);
        }

        if self.overview_progress.is_none() || self.rows.settled.places.is_empty() {
            self.rows.settled = settled;
            self.rows.from = None;
        } else if !self.rows.settled.is_close_to(&settled) {
            let config = self.options.animations.overview_open_close.0;
            let anim = Animation::new(self.clock.clone(), 0., 1., 0., config);
            self.rows.from = Some((self.rows.now(), anim));
            self.rows.settled = settled;
            self.overview_needs_redraw = true;
        } else {
            self.rows.settled.all = settled.all;
        }
    }

    fn rows_all(&self) -> impl Iterator<Item = WorkspaceId> + '_ {
        let all = self.workspaces.iter().filter(|ws| !ws.is_hidden());
        all.map(|ws| ws.id())
    }

    /// Sees whether the start of a strip has jumped, and lets it go there smoothly. To be called
    /// after every change before anything is drawn.
    pub(super) fn watch_strips(&mut self) {
        if !self.is_in_rows() {
            self.rows.strips.clear();
            return;
        }

        let config = self.options.animations.window_movement.0;
        let mut before = std::mem::take(&mut self.rows.strips);
        for ws in self.workspaces.iter().filter(|ws| !ws.is_hidden()) {
            let state = ws.scrolling().rows_strip_state();
            let old = before.iter().position(|strip| strip.id == ws.id());
            let mut strip = match old {
                Some(idx) => before.swap_remove(idx),
                None => StripMemory {
                    id: ws.id(),
                    state: state.clone(),
                    shift: None,
                },
            };
            let jump = match ws.is_canvas() {
                true => 0.,
                false => state.jump_since(&strip.state),
            };
            if jump.abs() > 0.5 {
                let from = strip.shift() + jump;
                strip.shift = Some(Animation::new(self.clock.clone(), from, 0., 0., config));
                self.overview_needs_redraw = true;
            }
            strip.state = state;
            self.rows.strips.push(strip);
        }
    }

    /// The start of the part of a workspace that is in its cell, as it is drawn now.
    fn rows_origin(&self, ws: &Workspace<W>) -> Point<f64, Logical> {
        let shift = self.rows.strip_shift(ws.id());
        ws.rows_extent().origin - Point::from((shift, 0.))
    }

    /// Whether a workspace has come or gone since the last [`Self::refresh_rows`], or needs a cell
    /// now. One that has just lost its windows keeps its own until then.
    pub(super) fn are_rows_stale(&self) -> bool {
        let settled = &self.rows.settled;
        let needs_cell = |(idx, ws): (usize, &Workspace<W>)| {
            let is_needed = ws.has_windows() || idx == self.active_workspace_idx;
            is_needed && !ws.is_hidden() && settled.place(ws.id()).is_none()
        };
        self.has_rows()
            && (!self.rows_all().eq(settled.all.iter().copied())
                || self.workspaces.iter().enumerate().any(needs_cell))
    }

    /// Ends what the rows do not show, or show better in another way: the switch to another
    /// workspace and the scrolling of the strips. While the overview closes, the windows go
    /// straight to where they are going to be.
    pub(super) fn settle_rows(&mut self) {
        if !self.is_in_rows() {
            return;
        }
        let started_by = match &self.overview_progress {
            Some(OverviewProgress::Value(value)) if *value >= 1. => None,
            // It closes, and was all open.
            Some(OverviewProgress::Animation(anim)) if anim.from() >= 1. && anim.to() < 1. => {
                Some(anim.start_time())
            }
            _ => return,
        };

        if let Some(WorkspaceSwitch::Animation(anim)) = &self.workspace_switch {
            if started_by.is_none_or(|time| anim.start_time() <= time) {
                self.workspace_switch = None;
                self.clean_up_workspaces();
            }
        }
        for ws in &mut self.workspaces {
            // Floating windows stay where they are on the desktop, and the strip moves under them.
            let is_seen = started_by.is_none() && !ws.floating().is_empty();
            if !is_seen {
                ws.scrolling_mut().finish_view_animation(started_by);
            }
        }
    }

    /// Positions of all workspaces, and one after the last. Empty if they are not in rows.
    pub(super) fn rows_render_locs(&self) -> Vec<Point<f64, Logical>> {
        if !self.is_in_rows() || self.rows.settled.places.is_empty() {
            return Vec::new();
        }

        let progress = self.overview_progress.as_ref().map_or(0., |p| p.value());
        let now = self.rows.now();
        let scale = self.scale().fractional_scale();
        let desktop_height = self.workspace_size_with_gap(1.).h;
        let first = -self.workspace_render_idx() * desktop_height;

        let mut visual_idx = 0;
        let mut last = Point::default();
        let mut locs = Vec::with_capacity(self.workspaces.len() + 1);
        for ws in &self.workspaces {
            if !ws.is_hidden() {
                // On the desktop, and in its row.
                let desktop = Point::from((0., first + f64::from(visual_idx) * desktop_height));
                // Windows are rounded to pixels before and after scaling. This is where the first
                // one is exactly in its place then.
                let origin = self.rows_origin(ws);
                let origin = origin.to_physical_precise_round::<f64, f64>(scale);
                let origin = Point::<f64, Physical>::from((
                    (origin.x * now.zoom).round(),
                    (origin.y * now.zoom).round(),
                ));
                let place = now.place(ws.id()).map_or(desktop, |rect| rect.loc);
                let place = place.to_physical_precise_round::<f64, f64>(scale);
                let row = (place - origin).to_logical(scale);
                let loc = desktop + (row - desktop).upscale(progress);
                last = loc.to_physical_precise_round(scale).to_logical(scale);
                visual_idx += 1;
            }
            locs.push(last);
        }
        locs.push(last);
        locs
    }

    /// The cells of the shown workspaces, the active one first: while the overview opens it is
    /// over the other ones.
    pub fn rows_cells(&self) -> Vec<Cell> {
        let share = self.overview_share();
        let zoom = self.overview_zoom();
        let now = self.rows.now();
        let locs = self.rows_render_locs();
        let mut cells = Vec::new();
        for (ws_idx, (ws, loc)) in std::iter::zip(&self.workspaces, locs).enumerate() {
            if self.is_left_out_of_rows(ws) {
                continue;
            }
            let extent = ws.rows_extent();
            let place = now.place(ws.id()).map_or(extent.size, |rect| rect.size);
            let size = Size::from((
                mix(extent.size.w, place.w, share),
                mix(extent.size.h, place.h, share),
            ));
            let rect = Rectangle::new(loc + self.rows_origin(ws).upscale(zoom), size);
            let cell = Cell { ws_idx, loc, rect };
            if ws_idx == self.active_workspace_idx {
                cells.insert(0, cell);
            } else {
                cells.push(cell);
            }
        }
        cells
    }

    /// Where a position in the workspace at `ws_idx` is on the screen, in rows.
    pub(super) fn rows_screen_pos(
        &self,
        ws_idx: usize,
        pos: Point<f64, Logical>,
    ) -> Option<Point<f64, Logical>> {
        let loc = *self.rows_render_locs().get(ws_idx)?;
        Some(loc + pos.upscale(self.overview_zoom()))
    }

    /// The other way round: a position in the workspace for one on the screen.
    pub(super) fn rows_pos_within(
        &mut self,
        ws_idx: usize,
        pos: Point<f64, Logical>,
    ) -> Point<f64, Logical> {
        // The window has just come there: this starts the way of everything to its new place.
        self.watch_strips();
        self.refresh_rows();
        let loc = self.rows_render_locs().get(ws_idx).copied();
        (pos - loc.unwrap_or_default()).downscale(self.overview_zoom())
    }

    pub(super) fn is_empty_in_rows(&self, id: WorkspaceId) -> bool {
        let ws = self.workspaces.iter().find(|ws| ws.id() == id);
        self.is_in_rows() && ws.is_some_and(|ws| !ws.has_windows())
    }

    /// The part of the workspace that a canvas is cut to in the rows, in workspace coordinates.
    pub(super) fn rows_canvas_clip(&self, ws: &Workspace<W>) -> Option<Rectangle<f64, Logical>> {
        let clips = self.is_in_rows() && ws.is_rows_canvas();
        clips.then(|| ws.rows_inner_area())
    }

    /// The cell under a point.
    pub(super) fn rows_cell_under(&self, pos: Point<f64, Logical>) -> Option<Cell> {
        let mut cells = self.rows_cells().into_iter();
        cells.find(|cell| cell.rect.contains(pos))
    }

    pub(super) fn rows_window_under(&self, pos: Point<f64, Logical>) -> Option<(&W, HitType)> {
        let zoom = self.overview_zoom();
        self.rows_cells().into_iter().find_map(|cell| {
            let ws = &self.workspaces[cell.ws_idx];
            if ws.is_rows_canvas() && !cell.rect.contains(pos) {
                return None;
            }
            let (win, hit) = ws.window_under((pos - cell.loc).downscale(zoom))?;
            Some((win, hit.to_activate()))
        })
    }

    /// The workspace that takes a window dropped at this point: the nearest one. With the position
    /// of the workspace.
    pub(super) fn rows_insert_position(
        &self,
        pos: Point<f64, Logical>,
    ) -> Option<(InsertWorkspace, Rectangle<f64, Logical>)> {
        let cells = self.rows_cells();
        let distance = |cell: &Cell| {
            let Rectangle { loc, size } = cell.rect;
            let beside = |x: f64, from: f64, size: f64| f64::max(from - x, x - from - size).max(0.);
            let dx = beside(pos.x, loc.x, size.w);
            let dy = beside(pos.y, loc.y, size.h);
            // The row counts first.
            (dy, dx)
        };
        let nearest = cells.into_iter().min_by(|a, b| {
            let (a, b) = (distance(a), distance(b));
            a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
        })?;
        let ws = &self.workspaces[nearest.ws_idx];
        let size = self.workspace_size(self.overview_zoom());
        let geo = Rectangle::new(nearest.loc, size);
        Some((InsertWorkspace::Existing(ws.id()), geo))
    }

    /// All windows in reading order: by workspaces, columns, from the top to the bottom. Floating
    /// ones come after the columns.
    pub fn rows_windows(&self) -> Vec<RowsWindow<W::Id>> {
        let zoom = self.overview_zoom();
        let mut cells = self.rows_cells();
        cells.sort_by_key(|cell| cell.ws_idx);

        let mut windows = Vec::new();
        for Cell { ws_idx, loc, rect } in cells {
            let ws = &self.workspaces[ws_idx];
            let canvas_zoom = ws.canvas_zoom();
            let tiles = ws.tiles_with_render_positions();
            let drawn: Vec<_> = tiles
                .map(|(tile, pos, _)| {
                    let id = tile.window().id();
                    let zoom = match ws.is_canvas() && ws.is_floating(id) {
                        true => zoom * canvas_zoom,
                        false => zoom,
                    };
                    let size = tile.animated_tile_size();
                    let rect = Rectangle::new(loc + pos.upscale(zoom), size.upscale(zoom));
                    (id, rect)
                })
                .collect();
            let drawn_at = |id: &W::Id| {
                let mut drawn = drawn.iter();
                drawn.find(|(other, _)| *other == id).map(|(_, rect)| *rect)
            };

            if ws.is_rows_canvas() {
                // One stop, which is all of it.
                let active = ws.active_window().map(|window| window.id());
                let mut ids: Vec<_> = ws.windows().map(|window| window.id()).collect();
                ids.sort_by_key(|id| Some(*id) != active);
                windows.extend(ids.into_iter().enumerate().map(|(idx, id)| RowsWindow {
                    id: id.clone(),
                    ws_idx,
                    rect: match idx {
                        0 => rect,
                        _ => drawn_at(id).unwrap_or(rect),
                    },
                    is_stop: idx == 0,
                    column: 0,
                    line: 0,
                }));
                continue;
            }

            let columns = ws.scrolling().rows_columns();
            for (column_idx, column) in columns.iter().enumerate() {
                let ids = column.windows.iter().enumerate();
                windows.extend(ids.map(|(line, id)| RowsWindow {
                    id: id.clone(),
                    ws_idx,
                    rect: drawn_at(id).unwrap_or(rect),
                    is_stop: column.shown_tab.is_none_or(|tab| tab == line),
                    column: column_idx,
                    line,
                }));
            }

            let (_, owners) = ws.rows_caption_lines();
            let mut lines: Vec<usize> = columns.iter().map(|c| c.windows.len()).collect();
            lines.resize(lines.len().max(1), 0);
            let floating = ws.floating().tiles_with_offsets();
            for ((tile, _), owner) in std::iter::zip(floating, owners) {
                let id = tile.window().id();
                windows.push(RowsWindow {
                    id: id.clone(),
                    ws_idx,
                    rect: drawn_at(id).unwrap_or(rect),
                    is_stop: true,
                    column: owner,
                    line: lines[owner],
                });
                lines[owner] += 1;
            }
        }
        windows
    }

    /// The window that stands for this one: a hidden tab has the light on the one in sight.
    fn rows_shown_window(&self, id: &W::Id) -> W::Id {
        for ws in &self.workspaces {
            for column in ws.scrolling().rows_columns() {
                if let Some(tab) = column.shown_tab {
                    if column.windows.contains(id) {
                        return column.windows[tab].clone();
                    }
                }
            }
        }
        id.clone()
    }

    /// Says which tiles are lit. To be called before their render elements are updated.
    pub(super) fn light_the_aim(&mut self, is_active: bool) {
        let has_aim = self.is_in_rows() && self.overview_open;
        let aim = self.rows.aim.as_ref().filter(|_| has_aim && is_active);
        let aim = aim.map(|id| self.rows_shown_window(id));
        for ws in &mut self.workspaces {
            for tile in ws.tiles_mut() {
                let is_aimed = Some(tile.window().id()) == aim.as_ref();
                tile.aimed = has_aim.then_some(is_aimed);
            }
        }
    }

    /// The aimed tile of a strip, or the active one while the overview closes.
    fn rows_lit(&self) -> Option<Lit<W::Id>> {
        let active = || self.active_window().map(|window| window.id().clone());
        let id = match self.overview_open {
            true => self.rows_shown_window(self.rows.aim.as_ref()?),
            false => active()?,
        };
        let cells = self.rows_cells();
        let cell = cells
            .into_iter()
            .find(|cell| self.workspaces[cell.ws_idx].has_window(&id))?;
        let ws = &self.workspaces[cell.ws_idx];
        if ws.is_canvas() || ws.is_floating(&id) {
            return None;
        }
        let anchor = ws.scrolling().beam_anchor_of(&id, self.overview_open)?;
        let first = ws.scrolling().rows_columns().into_iter().next()?;
        let place = self.rows.now().place(ws.id())?;
        let left = self.workspace_left_of_rows();
        // The windows are on whole pixels. The beam is thinner than two, so the part of a pixel
        // that they were moved by can be seen in it.
        let share = self.overview_share();
        let exact = (place.loc - cell.rect.loc).upscale(share);
        Some(Lit {
            anchor,
            loc: cell.loc + exact,
            row_top: cell.rect.loc.y + exact.y,
            // At the start of a row, and at the top of its column.
            is_first: first.windows.first() == Some(&id) && place.loc.x - left < 1.,
        })
    }

    fn workspace_left_of_rows(&self) -> f64 {
        let area = self.active_workspace_ref().scrolling().working_area();
        area.loc.x + self.options.overview.rows.margins.left
    }

    /// The window that the beam goes to in the rows, and the way there.
    pub(super) fn rows_beam(
        &self,
        config: &niri_config::FocusBeam,
    ) -> Option<((W::Id, bool), Route)> {
        let lit = self.rows_lit()?;
        let share = self.overview_share();
        let view = super::beam::BeamView {
            loc: lit.loc,
            zoom: self.overview_zoom(),
            overview: share,
        };
        let mut route = Route::to(&lit.anchor, view, config);
        // From the lane of the desktop to the one of the row.
        let lane = match lit.is_first {
            true => route.end.y,
            false => lit.row_top - BEAM_LANE,
        };
        route.lane = mix(route.lane, lane, share);
        route.run_x = mix(route.run_x, route.end.x - config.bend - 1., share);
        Some(((lit.anchor.window, false), route))
    }
}

/// The aim after something moved it.
#[derive(Debug)]
pub struct Aim<Id> {
    window: Id,
    /// The window with the focus at that time. Another one takes the aim along.
    focus: Option<Id>,
}

impl<W: LayoutElement> Layout<W> {
    /// Whether the overview is open and shows the workspaces in rows.
    pub fn is_overview_in_rows(&self) -> bool {
        self.overview_open && !self.options.overview.rows.off
    }

    fn overview_focus(&self) -> Option<W::Id> {
        let mon = self.active_monitor_ref()?;
        mon.active_window().map(|window| window.id().clone())
    }

    /// The window that Enter goes to in the open overview in rows.
    pub fn overview_aim(&self) -> Option<&W> {
        let id = self.overview_aim_id()?;
        let window = self.windows().map(|(_, window)| window);
        window.into_iter().find(|window| *window.id() == id)
    }

    fn overview_aim_id(&self) -> Option<W::Id> {
        if !self.is_overview_in_rows() {
            return None;
        }
        if let Some(InteractiveMoveState::Moving(_)) = &self.interactive_move {
            return None;
        }

        let is_shown = |id: &W::Id| {
            let mut workspaces = self.monitors().flat_map(|mon| &mon.workspaces);
            workspaces.any(|ws| !ws.is_hidden() && ws.has_window(id))
        };
        let matches = |id: &W::Id| {
            let highlight = self.overview_highlight.as_ref();
            highlight.is_none_or(|ids| ids.contains(id)) && is_shown(id)
        };

        let focus = self.overview_focus();
        let moved = self.overview_aim.as_ref();
        let moved = moved.filter(|aim| aim.focus == focus && matches(&aim.window));
        if let Some(aim) = moved {
            return Some(aim.window.clone());
        }
        if self.overview_highlight.is_none() {
            return focus.filter(is_shown);
        }

        // The first one that matches, on the active output if there is one.
        let active = self.active_monitor_ref().map(|mon| mon.output().clone());
        let mut monitors: Vec<_> = self.monitors().collect();
        monitors.sort_by_key(|mon| Some(mon.output()) != active.as_ref());
        monitors.into_iter().find_map(|mon| {
            let windows = mon.rows_windows().into_iter().map(|window| window.id);
            windows.into_iter().find(|id| matches(id))
        })
    }

    /// Tells the monitors where the aim is, and forgets one that is out of date.
    pub(super) fn sync_overview_aim(&mut self) {
        if self.options.overview.rows.off {
            return;
        }

        let focus = self.overview_focus();
        let is_open = self.overview_open;
        self.overview_aim
            .take_if(|aim| !is_open || aim.focus != focus);
        if !is_open {
            self.overview_hovered = None;
        }

        let aim = self.overview_aim_id();
        // Where the user is if that is not at a window. It has the light if nothing else has it.
        let is_elsewhere = self.interactive_move.is_some() || self.is_light_covered;
        let is_lit = aim.is_none() && !is_elsewhere;
        let stand = self.active_monitor_ref().and_then(|mon| {
            let ws = mon.active_workspace_ref();
            (!ws.has_windows()).then_some((ws.id(), is_lit))
        });
        for mon in self.monitors_mut() {
            let here = aim.clone().filter(|id| mon.has_window(id));
            let stand = stand.filter(|(id, _)| mon.has_ws(*id));
            let hovered = mon.rows.hovered.take_if(|_| !is_open);
            if mon.rows.aim != here || mon.rows.stand != stand || hovered.is_some() {
                mon.rows.aim = here;
                mon.rows.stand = stand;
                mon.overview_needs_redraw = true;
            }
        }
    }

    /// Aims at this window of the open overview, or where the aim is by itself.
    pub fn set_overview_aim(&mut self, id: Option<W::Id>) {
        if !self.is_overview_in_rows() {
            return;
        }
        let focus = self.overview_focus();
        self.overview_aim = id.map(|window| Aim { window, focus });
        self.sync_overview_aim();
    }

    /// Moves the aim of the open overview with the keys.
    pub fn move_overview_aim(&mut self, direction: OverviewDirection) {
        let aim = self.overview_aim_id();
        let highlight = self.overview_highlight.as_ref();
        let has_aim = |mon: &&Monitor<W>| aim.as_ref().is_some_and(|id| mon.has_window(id));
        let mon = self.monitors().find(has_aim);
        let Some(mon) = mon.or(self.active_monitor_ref()) else {
            return;
        };

        // It may be on something where the keys do not stop.
        let windows = mon.rows_windows().into_iter().filter(|window| {
            let is_lit = highlight.is_none_or(|ids| ids.contains(&window.id));
            is_lit && window.is_stop || Some(&window.id) == aim.as_ref()
        });
        let windows: Vec<_> = windows.collect();
        let at = windows.iter().position(|w| Some(&w.id) == aim.as_ref());
        let rects: Vec<_> = windows.iter().map(|window| window.rect).collect();
        if let Some(next) = next_window(&rects, at, direction) {
            let next = windows[next].id.clone();
            self.set_overview_aim(Some(next));
        }
    }

    /// The pointer is at this place of the open overview, or not over the workspaces.
    pub fn hover_overview(&mut self, place: Option<(&Output, Point<f64, Logical>)>) {
        if !self.is_overview_in_rows() {
            return;
        }

        let under = place.and_then(|(output, pos)| {
            let mon = self.monitor_for_output(output)?;
            let window = mon.window_under(pos).map(|(window, _)| window.id().clone());
            let empty = mon.rows_cell_under(pos).and_then(|cell| {
                let ws = &mon.workspaces[cell.ws_idx];
                (!ws.has_windows()).then_some(ws.id())
            });
            Some((window, empty))
        });
        let (window, empty) = under.unwrap_or((None, None));

        for mon in self.monitors_mut() {
            let hovered = empty.filter(|id| mon.has_ws(*id));
            if mon.rows.hovered != hovered {
                mon.rows.hovered = hovered;
                mon.overview_needs_redraw = true;
            }
        }

        // Only on the way into a window, so that the keys can move the aim away from the pointer.
        if self.overview_hovered != window {
            self.overview_hovered.clone_from(&window);
            let highlight = self.overview_highlight.as_ref();
            let window = window.filter(|id| highlight.is_none_or(|ids| ids.contains(id)));
            if let Some(window) = window {
                self.set_overview_aim(Some(window));
            }
        }
    }

    /// Gives the focus to the aimed window. The overview stays open.
    pub fn focus_overview_aim(&mut self) {
        if let Some(id) = self.overview_aim_id() {
            if self.overview_focus().as_ref() != Some(&id) {
                self.activate_window(&id);
                self.sync_overview_aim();
            }
        }
    }

    /// Closes the overview and goes to the aimed window. Without one it only closes it.
    pub fn confirm_overview(&mut self) -> bool {
        if !self.overview_open {
            return false;
        }
        self.focus_overview_aim();
        self.close_overview()
    }

    /// A search in the open overview has found these windows, or is over. In rows the first one in
    /// reading order gets the aim, if this is another search than before, and `query` is marked in
    /// the captions.
    pub fn set_overview_search(&mut self, found: Option<HashSet<W::Id>>, query: Option<&str>) {
        let is_in_rows = self.is_overview_in_rows();
        let mut is_new = false;
        for mon in self.monitors_mut().filter(|_| is_in_rows) {
            if mon.rows.picture.set_query(query) {
                mon.overview_needs_redraw = true;
                is_new = true;
            }
        }

        is_new |= self.overview_highlight != found;
        self.set_overview_highlight(found);
        if is_new {
            self.set_overview_aim(None);
        }
    }
}
