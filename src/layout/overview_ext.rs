//! ashd: additions to niri's overview.
//!
//! Every monitor has a zoom of its own, chosen so that its workspaces and strips fit
//! ([`fitted_zoom`]). [`Monitor::overview_zoom`] is the zoom that is on screen: that one with the
//! progress of opening or closing applied.
//!
//! The active workspace is in the middle of the screen, except where the row of workspaces would
//! leave a part of the screen empty at one of its ends: it stops there ([`Monitor::row_shift`]).
//!
//! While a window is dragged in the overview, the neighbours of the place where it would be
//! dropped move apart ([`Partings`]): the workspaces around a gap where a new one would appear, or
//! the columns around the insert position.
//!
//! In the gap above every workspace there may be a label with its number, name and window count
//! (`overview { workspace-label {} }`, [`Monitor::render_workspace_labels`]).
//!
//! While the user searches in the shell, the windows that do not match are dimmed
//! ([`Layout::set_overview_highlight`], [`Dimming`]).

use std::collections::HashSet;

use smithay::backend::renderer::element::utils::{
    Relocate, RelocateRenderElement, RescaleRenderElement,
};
use smithay::backend::renderer::element::Kind;
use smithay::backend::renderer::Color32F;
use smithay::output::Output;
use smithay::utils::{Logical, Point, Rectangle, Size};

use super::canvas::AnimatedZoom;
use super::monitor::{
    InsertPosition, InsertWorkspace, Monitor, MonitorInnerRenderElement, MonitorRenderElement,
};
use super::scratch::visual_ws_idx;
use super::tile::Tile;
use super::title_bar::{LabelStyle, LabelTextures, LABEL_GAP};
use super::workspace::{Workspace, WorkspaceId};
use super::{InteractiveMoveState, Layout, LayoutElement, MonitorSet};
use crate::animation::{Animation, Clock, Curve};
use crate::render_helpers::offscreen::OffscreenBuffer;
use crate::render_helpers::primary_gpu_texture::PrimaryGpuTextureRenderElement;
use crate::render_helpers::renderer::NiriRenderer;
use crate::render_helpers::texture::TextureRenderElement;
use crate::utils::round_logical_in_physical;

/// The least width of the focus ring in the open overview, in physical pixels.
const RING_WIDTH: f64 = 2.;

/// The overview does not zoom out further than this, unless the config asks for it.
pub const ZOOM_FLOOR: f64 = 0.3;

/// Height of a workspace with the gap below it, in screen heights.
const ROW_HEIGHT: f64 = 1.1;

/// How much further apart the workspaces around the gap under a dragged window are, as a share of
/// their height.
pub const WS_PART: f64 = 0.2;

/// How far the columns on each side of the insert position of a dragged window move away from it,
/// in workspace pixels.
pub const COLUMN_PART: f64 = 150.;

/// Text size of the workspace labels on the screen, in logical pixels.
const LABEL_SIZE: f64 = 13.;

/// Opacity of the windows that are not in the highlight.
pub const DIMMED_ALPHA: f32 = 0.25;
/// The same in the overview in rows.
pub const ROWS_DIMMED_ALPHA: f32 = 0.22;

/// Zoom of the open overview at which `workspaces` rows and the `widest` strip (in screen widths)
/// fit on the screen, between [`ZOOM_FLOOR`] and `max`.
///
/// Two rows are always in sight. More than three scroll instead of shrinking further.
pub fn fitted_zoom(workspaces: usize, widest: f64, max: f64) -> f64 {
    let rows = workspaces.clamp(2, 3) as f64;
    let zoom = f64::min(1. / (ROW_HEIGHT * rows), 1. / widest);
    zoom.clamp(ZOOM_FLOOR.min(max), max)
}

/// Text of the label of a workspace with this number, name and count of windows. The only shown
/// workspaces without a number are those of fullscreen windows (`fullscreen-workspaces`).
pub fn label_text(number: Option<usize>, name: Option<&str>, windows: usize) -> String {
    let Some(number) = number else {
        return String::from("fullscreen");
    };
    let name = name.map_or(String::new(), |name| format!("  {name}"));
    let windows = match windows {
        0 => String::from("empty"),
        n => n.to_string(),
    };
    format!("{number:02}{name}  ·  {windows}")
}

/// The label of a workspace.
#[derive(Debug, Default)]
pub struct OverviewLabel {
    text: String,
    textures: LabelTextures,
}

impl OverviewLabel {
    #[cfg(test)]
    pub fn text(&self) -> &str {
        &self.text
    }
}

/// Neighbours in a row that move away from a gap between them.
#[derive(Debug)]
pub struct Parting {
    /// The gap is before the item with this index: that one and the ones after it move forward,
    /// the ones before it back.
    index: usize,
    /// How far they have moved, from 0 to 1.
    amount: Animation,
}

impl Parting {
    fn value(&self) -> f64 {
        if self.amount.is_done() {
            self.amount.to()
        } else {
            self.amount.value()
        }
    }
}

/// The partings of a row: at most one that opens or is open, and the ones that still close.
#[derive(Debug, Default)]
pub struct Partings(Vec<Parting>);

impl Partings {
    /// Opens the parting at `gap` and closes the other ones. Returns whether anything started to
    /// move. To be called on every frame, as it also cleans up what has finished.
    pub fn part_at(
        &mut self,
        gap: Option<usize>,
        clock: &Clock,
        config: niri_config::Animation,
    ) -> bool {
        let mut changed = false;

        let mut to_open = gap;
        for parting in &mut self.0 {
            let is_open = to_open.take_if(|gap| *gap == parting.index).is_some();
            let to = if is_open { 1. } else { 0. };
            if parting.amount.to() != to {
                parting.amount = Animation::new(clock.clone(), parting.value(), to, 0., config);
                changed = true;
            }
        }
        if let Some(index) = to_open {
            let amount = Animation::new(clock.clone(), 0., 1., 0., config);
            self.0.push(Parting { index, amount });
            changed = true;
        }

        self.0.retain_mut(|parting| {
            if parting.amount.is_done() {
                let to = parting.amount.to();
                parting.amount = Animation::ease(clock.clone(), to, to, 0., 0, Curve::Linear);
                return to != 0.;
            }
            true
        });

        changed
    }

    /// An item was inserted into the row at `idx`.
    pub fn item_inserted(&mut self, idx: usize) {
        for parting in &mut self.0 {
            if parting.index > idx {
                parting.index += 1;
            }
        }
    }

    /// The item at `idx` was removed from the row.
    pub fn item_removed(&mut self, idx: usize) {
        for parting in &mut self.0 {
            if parting.index > idx {
                parting.index -= 1;
            }
        }
    }

    pub fn are_animations_ongoing(&self) -> bool {
        self.0.iter().any(|parting| !parting.amount.is_done())
    }

    /// How far each of the `count` items of the row has moved: 1 is forward by a whole parting, -1
    /// back. Empty if nothing is parted.
    pub fn offsets(&self, count: usize) -> Vec<f64> {
        if self.0.is_empty() {
            return Vec::new();
        }

        let offset = |idx| {
            let offsets = self.0.iter().map(|parting| {
                if idx < parting.index {
                    -parting.value()
                } else {
                    parting.value()
                }
            });
            offsets.sum()
        };
        (0..count).map(offset).collect()
    }

    /// How far the gap at `index` is open.
    fn value_at(&self, index: usize) -> f64 {
        let at_index = self.0.iter().filter(|parting| parting.index == index);
        at_index.map(Parting::value).sum()
    }
}

/// A workspace on the way to its new place in the row.
#[derive(Debug)]
pub struct WorkspaceMove {
    id: WorkspaceId,
    /// How far down it is drawn from its place, in rows. Goes to 0.
    amount: Animation,
    /// [`Monitor::overview_share`] at the start of the move.
    share: f64,
}

/// The opacity that the highlight gives to a tile.
#[derive(Debug)]
pub struct Dimming {
    /// The opacity once the animation is done.
    alpha: f64,
    anim: Option<Animation>,
    offscreen: OffscreenBuffer,
}

impl Dimming {
    fn value(&self) -> f64 {
        self.anim
            .as_ref()
            .map_or(self.alpha, Animation::clamped_value)
    }

    pub fn is_animating(&self) -> bool {
        self.anim.as_ref().is_some_and(|anim| !anim.is_done())
    }
}

impl<W: LayoutElement> Tile<W> {
    /// Changes the opacity that the highlight gives to the tile, starting from the current one.
    /// Returns whether that is a change.
    fn dim_to(&mut self, alpha: f64, config: niri_config::Animation) -> bool {
        if self.dimming.as_ref().map_or(1., |dimming| dimming.alpha) == alpha {
            return false;
        }

        let dimming = self.dimming.get_or_insert_with(|| Dimming {
            alpha: 1.,
            anim: None,
            offscreen: OffscreenBuffer::default(),
        });
        let from = dimming.value();
        dimming.anim = Some(Animation::new(self.clock.clone(), from, alpha, 0., config));
        dimming.alpha = alpha;
        true
    }

    /// Drops the animation once it is done, and the dimming once nothing is left of it.
    pub(super) fn advance_dimming(&mut self) {
        let Some(dimming) = &mut self.dimming else {
            return;
        };
        if !dimming.is_animating() {
            dimming.anim = None;
            if dimming.alpha == 1. {
                self.dimming = None;
            }
        }
    }

    /// Makes the focus ring wide enough to be seen at the `zoom` that the tile is drawn at, in the
    /// overview that is open by `share`. To be called before the render elements are updated.
    ///
    /// Not the border: its width is a part of the size of the tile.
    pub(super) fn set_ring_zoom(&mut self, zoom: f64, share: f64) {
        let width = self.focus_ring().config().width;
        let wide_enough = f64::max(width, RING_WIDTH / (zoom * self.scale()));
        let extra = share * (wide_enough - width);
        // On a canvas there are no gaps between windows to stay in.
        let gaps = match self.options.canvas_tile_zoom {
            Some(_) => f64::INFINITY,
            None => self.options.layout.gaps,
        };
        let pixel = match share {
            0. => 0.,
            _ => 1. / (zoom * self.scale()),
        };
        self.focus_ring_mut().set_extra_width(extra, gaps, pixel);
        let in_rows = match self.options.overview.rows.off {
            true => 0.,
            false => share,
        };
        self.focus_frame_mut().set_zoom(zoom);
        self.focus_frame_mut().set_in_rows(in_rows);
    }

    /// The opacity that the highlight gives to the tile.
    pub fn dimming_alpha(&self) -> f32 {
        self.dimming.as_ref().map_or(1., Dimming::value) as f32
    }

    /// The buffer to draw the tile through if it has an opacity as a whole.
    pub(super) fn alpha_offscreen(&self) -> Option<&OffscreenBuffer> {
        let alpha = self.alpha_animation.as_ref().map(|alpha| &alpha.offscreen);
        alpha.or(self.dimming.as_ref().map(|dimming| &dimming.offscreen))
    }
}

impl<W: LayoutElement> Monitor<W> {
    /// Fits the overview zoom to the current workspaces and columns: with an animation if the
    /// overview is on screen, at once otherwise.
    pub fn refresh_overview_zoom(&mut self) {
        if self.has_rows() {
            self.refresh_rows();
            return;
        }

        // Clamp to some sane values.
        let max = self.options.overview.zoom.clamp(0.0001, 0.75);
        let view_width = self.view_size().w;
        let widest = self
            .workspaces
            .iter()
            // A canvas shows as one screen.
            .filter(|ws| !ws.is_hidden() && !ws.is_canvas())
            .map(|ws| ws.scrolling().strip_width() / view_width)
            .fold(1., f64::max);
        let target = fitted_zoom(self.visible_workspace_count(), widest, max);

        if self.overview_progress.is_none() {
            self.overview_target_zoom = AnimatedZoom::settled(target);
        } else if self.overview_target_zoom.target != target {
            let config = self.options.animations.overview_open_close.0;
            self.overview_target_zoom
                .animate_to(target, self.clock.clone(), config);
            self.overview_needs_redraw = true;
        }
    }

    /// Parts the workspaces or columns at the insert hint, if there is one and `is_dropping`, and
    /// closes the other partings.
    fn update_partings(&mut self, is_dropping: bool) {
        let hint = self.insert_hint.as_ref().filter(|_| is_dropping);
        let hint = hint.map(|hint| (hint.workspace, hint.position));

        let gap = match hint {
            // Hidden workspaces are not in the row.
            Some((InsertWorkspace::NewAt(idx), _)) => Some(self.visual_idx(idx)),
            _ => None,
        };
        let config = self.options.animations.window_movement.0;
        let mut changed = self.workspace_partings.part_at(gap, &self.clock, config);

        for ws in &mut self.workspaces {
            let gap = match hint {
                Some((InsertWorkspace::Existing(id), InsertPosition::NewColumn(idx)))
                    if id == ws.id() =>
                {
                    Some(idx)
                }
                _ => None,
            };
            changed |= ws.scrolling_mut().part_columns(gap);
        }

        self.workspace_moves.retain(|move_| !move_.amount.is_done());

        if changed {
            self.overview_needs_redraw = true;
        }
    }

    /// Fits everything else to the overview zoom: the focus rings of all windows
    /// ([`Tile::set_ring_zoom`]) and the working areas ([`Workspace::set_beside`]). To be called
    /// before the render elements are updated.
    pub(super) fn update_for_overview_zoom(&mut self) {
        let share = self.overview_share();
        let zoom = self.overview_zoom();
        let width = self.view_size().w;
        let beside = f64::max((width / zoom - width) / 2., 0.);
        let is_in_rows = self.is_in_rows();
        for ws in &mut self.workspaces {
            // In rows all of the strip is in sight.
            ws.set_beside(match is_in_rows {
                true => share * f64::max(ws.scrolling().strip_width(), width),
                false => beside,
            });
            let zoom = zoom * ws.canvas_zoom();
            for tile in ws.tiles_mut() {
                tile.set_ring_zoom(zoom, share);
            }
        }
    }

    /// Updates the texts of the workspace labels, if they are on the screen.
    fn update_labels(&mut self) {
        let is_off = self.options.overview.workspace_label.off || self.has_rows();
        if is_off || self.overview_progress.is_none() {
            return;
        }

        for idx in 0..self.workspaces.len() {
            let ws = &self.workspaces[idx];
            if ws.is_hidden() {
                continue;
            }
            let number = visual_ws_idx(&self.workspaces, idx).map(|idx| idx + 1);
            let text = label_text(number, ws.name().map(String::as_str), ws.windows().count());

            let label = &mut self.workspaces[idx].overview_label;
            if label.text != text {
                label.text = text;
                self.overview_needs_redraw = true;
            }
        }
    }

    /// Renders the labels of the workspaces, each in the gap above its workspace.
    ///
    /// A label fades out while the gap that it is in opens under a dragged window. If the gaps are
    /// lower than the text, there are no labels.
    pub fn render_workspace_labels<R: NiriRenderer>(
        &self,
        renderer: &mut R,
        push: &mut dyn FnMut(MonitorRenderElement<R>),
    ) {
        let config = &self.options.overview.workspace_label;
        let share = self.overview_share();
        if config.off || self.has_rows() || share == 0. {
            return;
        }

        let _span = tracy_client::span!("Monitor::render_workspace_labels");

        let scale = self.scale().fractional_scale();
        let view = Rectangle::from_size(self.view_size());
        let gap = self.workspace_gap(self.overview_zoom());
        // Where there is no room for the text in the open overview, it does not show up on the way
        // there either.
        let zoom = f64::min(self.overview_zoom(), self.overview_target_zoom.target);
        let least_gap = self.workspace_gap(zoom);
        // The text is cut for the width that the workspaces are going to have, so that it is not
        // rasterized again on every frame while the zoom changes.
        let max_width = self.workspace_size(self.overview_target_zoom.target).w;
        let max_width = (max_width * scale).round() as i32;
        let active_id = self.active_workspace_ref().id();

        let workspaces = self.workspaces_with_render_geo_cull(false);
        for (visual_idx, (ws, geo)) in workspaces.enumerate() {
            let parting = self.workspace_partings.value_at(visual_idx).clamp(0., 1.);
            let alpha = share * (1. - parting);
            let room = Rectangle::new(
                geo.loc - Point::from((0., gap)),
                Size::from((geo.size.w, gap)),
            );
            if alpha == 0. || !room.overlaps(view) {
                continue;
            }

            let text_color = if ws.id() == active_id {
                config.active_color
            } else {
                config.inactive_color
            };
            let style = LabelStyle {
                size: LABEL_SIZE,
                text_color,
                background_color: None,
            };
            let OverviewLabel { text, textures } = &ws.overview_label;
            let renderer = renderer.as_gles_renderer();
            let texture = textures.get(renderer, text, &config.font, style, max_width, scale);
            let Some(texture) = texture else { continue };

            let size = texture.logical_size();
            if size.h > least_gap {
                continue;
            }
            // Closer to the workspace in a low gap, to stay in it.
            let margin = f64::min(LABEL_GAP, (gap - size.h) / 2.);
            let margin = round_logical_in_physical(scale, margin);
            let loc = geo.loc - Point::from((0., size.h + margin));
            let loc = loc.to_physical_precise_round(scale).to_logical(scale);

            // The workspace may still be on the way to its width.
            let src = Rectangle::from_size(Size::from((size.w.min(geo.size.w), size.h)));
            let elem = TextureRenderElement::from_texture_buffer(
                texture,
                loc,
                alpha as f32,
                Some(src),
                None,
                Kind::Unspecified,
            );
            let elem = MonitorInnerRenderElement::Label(PrimaryGpuTextureRenderElement(elem));
            let elem = RescaleRenderElement::from_element(elem, Point::default(), 1.);
            let elem =
                RelocateRenderElement::from_element(elem, Point::default(), Relocate::Relative);
            push(elem);
        }
    }

    /// How much of the way to the open overview is shown, from 0 to 1. What only the overview does
    /// to the workspaces is scaled by this, so that nothing is left of it on the normal screen.
    pub(super) fn overview_share(&self) -> f64 {
        let progress = self.overview_progress.as_ref();
        progress.map_or(0., |p| p.clamped_value().clamp(0., 1.))
    }

    /// The colour behind the workspaces, with `backdrop` as the one in the open overview.
    ///
    /// Without the overview it is the background colour of the workspaces: the gap between them
    /// would be a stripe in a workspace switch otherwise. If that is no opaque colour, it is
    /// `backdrop` all the time, as upstream.
    pub fn backdrop_color(&self, backdrop: Color32F) -> Color32F {
        let background = Color32F::from(self.options.layout.background_color);
        if !background.is_opaque() {
            return backdrop;
        }
        let share = self.overview_share() as f32;
        let (from, to) = (background.components(), backdrop.components());
        Color32F::from(std::array::from_fn(|idx| {
            from[idx] + (to[idx] - from[idx]) * share
        }))
    }

    /// How far down the row of workspaces is drawn from where the workspace at
    /// [`Self::workspace_render_idx`] would be in the middle of the screen, on the output.
    ///
    /// The row stops when the gap above its first workspace is at the top of the screen, or its
    /// last workspace at the bottom. If it is shorter than the screen, it is in the middle as a
    /// whole.
    ///
    /// Only for drawing: gestures and workspace switches go by the index, which knows nothing of
    /// this. Neither do partings and moves count here, or the row would answer to them.
    pub(super) fn row_shift(&self) -> f64 {
        let share = self.overview_share();
        if share == 0. {
            return 0.;
        }

        let idx = self.workspace_render_idx();
        let (first, last) = self.row_stops();
        let stopped = if first < last {
            idx.clamp(first, last)
        } else {
            (first + last) / 2.
        };
        (idx - stopped) * self.workspace_size_with_gap(self.overview_zoom()).h * share
    }

    /// Visual indices of the workspace in the middle of the screen when the row is at its top and
    /// at its bottom end. The second one is the smaller one if the row is shorter than the screen.
    fn row_stops(&self) -> (f64, f64) {
        let zoom = self.overview_zoom();
        let gap = self.workspace_gap(zoom);
        let ws_height = self.workspace_size(zoom).h;
        let row = ws_height + gap;
        let height = self.view_size().h;
        // As in workspaces_render_geo().
        let middle = (height - ws_height) / 2.;
        let middle = round_logical_in_physical(self.scale().fractional_scale(), middle);

        let count = self.visible_workspace_count() as f64;
        (
            (middle - gap) / row,
            (middle + count * row - gap - height) / row,
        )
    }

    /// How far a drag near an edge of the screen can scroll the row, in visual indices; `None` if
    /// all of it is in sight.
    pub(super) fn row_scroll_range(&self) -> Option<(f64, f64)> {
        let (first, last) = self.row_stops();
        let gap = self.workspace_gap(self.overview_zoom());
        let row = self.workspace_size_with_gap(self.overview_zoom()).h;
        // Rows that are too long scroll with the aim.
        if self.is_in_rows() {
            return None;
        }
        // The sizes are rounded, so a row that just fits may miss it by some pixels.
        if last - first < gap / row / 2. {
            return None;
        }

        // Not further than to the first or last workspace while the zoom is still close to 1.
        let max = (self.visible_workspace_count() - 1) as f64;
        let first = first.max(0.);
        Some((first, last.min(max).max(first)))
    }

    /// How much wider a drag has opened the gap above the workspace at `idx`, on the output.
    pub(super) fn workspace_gap_parting(&self, idx: usize) -> f64 {
        let height = self.workspace_size(self.overview_zoom()).h;
        let value = self.workspace_partings.value_at(self.visual_idx(idx));
        value * WS_PART * height * self.overview_share()
    }

    /// How far down each workspace, and the place after the last one, is drawn from its place in
    /// the row, on the output. Empty if they are all in place.
    pub(super) fn workspace_offsets(&self) -> Vec<f64> {
        if self.workspace_partings.0.is_empty() && self.workspace_moves.is_empty() {
            return Vec::new();
        }

        let zoom = self.overview_zoom();
        let share = self.overview_share();
        let part = self.workspace_size(zoom).h * WS_PART / 2. * share;
        let row = self.workspace_size_with_gap(zoom).h;

        let partings = self
            .workspace_partings
            .offsets(self.visible_workspace_count() + 1);
        let offset = |visual_idx: usize, moved: f64| {
            partings.get(visual_idx).copied().unwrap_or(0.) * part + moved * row
        };

        let mut visual_idx = 0;
        let mut last_moved = 0.;
        let mut offsets = Vec::with_capacity(self.workspaces.len() + 1);
        for ws in &self.workspaces {
            let moved = self.workspace_move(ws.id());
            offsets.push(offset(visual_idx, moved));
            if !ws.is_hidden() {
                visual_idx += 1;
                last_moved = moved;
            }
        }
        offsets.push(offset(visual_idx, last_moved));
        offsets
    }

    /// Whether workspaces part, close up, or are on the way to new places.
    pub(super) fn are_workspaces_moving(&self) -> bool {
        self.workspace_partings.are_animations_ongoing()
            || self.workspace_moves.iter().any(|m| !m.amount.is_done())
    }

    /// How far down a workspace still is from its place in the row, in rows.
    fn workspace_move(&self, id: WorkspaceId) -> f64 {
        let move_ = self.workspace_moves.iter().find(|move_| move_.id == id);
        let Some(move_) = move_.filter(|move_| !move_.amount.is_done()) else {
            return 0.;
        };
        // Nothing is left of it when the overview closes in the meantime. When it opens instead,
        // the distance is right from the start.
        move_.amount.value() * (self.overview_share() / move_.share).min(1.)
    }

    /// Adds, removes or reorders workspaces so that in the overview they move to their new places
    /// smoothly. An added one comes out of the gap that it is in.
    ///
    /// May be nested: what the inner call has taken care of is not a change for the outer one.
    pub(super) fn animate_workspace_moves(&mut self, change: impl FnOnce(&mut Self)) {
        if self.overview_progress.is_none() || self.has_rows() {
            change(self);
            // The rows have a way of their own to get there.
            if self.are_rows_stale() {
                self.refresh_rows();
            }
            return;
        }

        let tops = |mon: &Self| -> Vec<(WorkspaceId, f64)> {
            mon.workspaces_with_render_geo_cull(false)
                .map(|(ws, geo)| (ws.id(), geo.loc.y))
                .collect()
        };
        let before = tops(self);
        change(self);
        let after = tops(self);

        // Hardly anything of the overview is there yet, or any more.
        let share = self.overview_share();
        if share < 0.01 {
            return;
        }
        let row = self.workspace_size_with_gap(self.overview_zoom()).h;

        let old_top = |id: WorkspaceId| before.iter().find(|(x, _)| *x == id).map(|(_, y)| *y);
        let config = self.options.animations.window_movement.0;
        for (idx, (id, top)) in after.iter().enumerate() {
            let from = old_top(*id).or_else(|| {
                let above = after[..idx].iter().rev().find_map(|(id, _)| old_top(*id));
                let below = after[idx + 1..].iter().find_map(|(id, _)| old_top(*id));
                match (above, below) {
                    (Some(above), Some(below)) => Some((above + below) / 2.),
                    (Some(above), None) => Some(above + row / 2.),
                    (None, Some(below)) => Some(below - row / 2.),
                    (None, None) => None,
                }
            });
            let Some(from) = from else { continue };
            if (from - top).abs() < 1. {
                continue;
            }

            let from = self.workspace_move(*id) + (from - top) / row;
            self.workspace_moves.retain(|move_| move_.id != *id);
            self.workspace_moves.push(WorkspaceMove {
                id: *id,
                amount: Animation::new(self.clock.clone(), from, 0., 0., config),
                share,
            });
            self.overview_needs_redraw = true;
        }
    }
}

impl<W: LayoutElement> Layout<W> {
    /// Whether anything of the overview is on the screen, also while it closes.
    pub fn is_overview_on_screen(&self) -> bool {
        self.overview_progress.is_some()
    }

    /// Whether the layout is drawn with the focus, as of the last [`Self::refresh`].
    pub fn is_active(&self) -> bool {
        self.is_active
    }

    /// Fits the overview zoom of every monitor, see [`Monitor::refresh_overview_zoom`].
    ///
    /// Not under a dragged window: the places to drop it would move away from the pointer.
    pub(super) fn refresh_overview_zoom(&mut self) {
        if self.interactive_move.is_some() && self.overview_progress.is_some() {
            // But a workspace that came or went has to get its place in the rows.
            for mon in self.monitors_mut() {
                if mon.are_rows_stale() {
                    mon.refresh_rows();
                }
            }
            return;
        }

        for mon in self.monitors_mut() {
            mon.refresh_overview_zoom();
        }
    }

    /// Starts and finishes the zoom animations.
    pub(super) fn advance_overview_zoom(&mut self) {
        for mon in self.monitors_mut() {
            mon.watch_strips();
        }
        self.refresh_overview_zoom();

        for mon in self.monitors_mut() {
            mon.overview_target_zoom.advance();
        }
    }

    /// Where the interactively moved window is held: an output and the position on it.
    pub fn interactive_move_position(&self) -> Option<(&Output, Point<f64, Logical>)> {
        let move_ = self.interactive_move.as_ref()?.moving()?;
        Some((&move_.output, move_.pointer_pos_within_output))
    }

    /// Tells whether an interactively moved window is over something that takes it instead of the
    /// workspaces. Nothing parts for it then.
    pub fn set_interactive_move_captured(&mut self, captured: bool) {
        self.interactive_move_captured = captured;
    }

    /// Parts the neighbours of the place where the interactively moved window would be dropped,
    /// and closes the partings everywhere else.
    pub(super) fn update_partings(&mut self) {
        self.update_insert_hint(None);

        let is_dropping = self.overview_open && !self.interactive_move_captured;
        match &mut self.monitor_set {
            MonitorSet::Normal { monitors, .. } => {
                for mon in monitors {
                    mon.update_partings(is_dropping);
                }
            }
            MonitorSet::NoOutputs { workspaces } => {
                for ws in workspaces {
                    ws.scrolling_mut().part_columns(None);
                }
            }
        }
    }

    /// Updates the texts of the workspace labels on every monitor.
    pub(super) fn update_overview_labels(&mut self) {
        for mon in self.monitors_mut() {
            mon.update_labels();
        }
    }

    /// Dims all windows in the open overview except these; `None` ends that. Does nothing unless
    /// the overview is open.
    ///
    /// It lasts until the overview starts to close, also for windows that open later.
    pub fn set_overview_highlight(&mut self, ids: Option<HashSet<W::Id>>) {
        if !self.overview_open {
            return;
        }

        if self.overview_highlight != ids {
            // The first match gets the aim.
            self.overview_aim = None;
        }
        self.overview_highlight = ids;
        self.sync_overview_aim();
        self.update_dimming();
    }

    /// Ends the highlight, if there is one.
    pub(super) fn clear_overview_highlight(&mut self) {
        if self.overview_highlight.take().is_some() {
            self.update_dimming();
        }
    }

    /// Starts to dim the windows that are not in the highlight, and to bring back the other ones.
    pub(super) fn update_dimming(&mut self) {
        let config = self.options.animations.overview_open_close.0;

        // The dragged window is never dimmed. Whatever moves it redraws its output.
        if let Some(InteractiveMoveState::Moving(move_)) = &mut self.interactive_move {
            move_.tile.dim_to(1., config);
        }

        let dimmed_alpha = match self.options.overview.rows.off {
            true => DIMMED_ALPHA,
            false => ROWS_DIMMED_ALPHA,
        };
        let highlight = self.overview_highlight.as_ref();
        let update = |ws: &mut Workspace<W>| {
            let mut changed = false;
            for tile in ws.tiles_mut() {
                let is_dimmed = highlight.is_some_and(|ids| !ids.contains(tile.window().id()));
                let alpha = if is_dimmed { dimmed_alpha } else { 1. };
                changed |= tile.dim_to(f64::from(alpha), config);
            }
            changed
        };
        match &mut self.monitor_set {
            MonitorSet::Normal { monitors, .. } => {
                for mon in monitors {
                    for ws in &mut mon.workspaces {
                        mon.overview_needs_redraw |= update(ws);
                    }
                }
            }
            MonitorSet::NoOutputs { workspaces } => {
                for ws in workspaces {
                    update(ws);
                }
            }
        }
    }

    /// Outputs where the overview zoom started to change, or workspaces or columns to part, or
    /// windows to dim, or where a workspace label changed, since the last call. What caused it may
    /// have happened on another output, so they need a redraw for the change to show.
    pub fn take_overview_redraws(&mut self) -> Vec<Output> {
        self.monitors_mut()
            .filter_map(|mon| {
                std::mem::take(&mut mon.overview_needs_redraw).then(|| mon.output().clone())
            })
            .collect()
    }

    /// Fits the focus ring of the interactively moved window to the zoom that it is drawn at, see
    /// [`Tile::set_ring_zoom`].
    pub(super) fn update_dragged_ring_zoom(&mut self) {
        let Some(InteractiveMoveState::Moving(move_)) = &self.interactive_move else {
            return;
        };
        let zoom = self.interactive_move_overview_zoom() * self.interactive_move_canvas_zoom(move_);
        let mon = self.monitor_for_output(&move_.output);
        let share = mon.map_or(0., Monitor::overview_share);
        if let Some(InteractiveMoveState::Moving(move_)) = &mut self.interactive_move {
            move_.tile.set_ring_zoom(zoom, share);
        }
    }

    /// Overview zoom of the monitor that the interactively moved window is over; 1 if no window
    /// is moved, or its output is gone.
    pub(super) fn interactive_move_overview_zoom(&self) -> f64 {
        self.interactive_move
            .as_ref()
            .and_then(|state| state.moving())
            .and_then(|move_| self.monitor_for_output(&move_.output))
            .map_or(1., |mon| mon.overview_zoom())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_fits_workspaces_and_strips() {
        let z = |n, w| (fitted_zoom(n, w, 0.5) * 1000.).round() / 1000.;
        assert_eq!(z(1, 1.), 0.455); // two rows are always in sight
        assert_eq!(z(2, 1.), 0.455);
        assert_eq!(z(3, 1.), 0.303);
        assert_eq!(z(9, 1.), 0.303); // more scroll, they do not shrink further
        assert_eq!(z(2, 2.5), 0.4); // a strip 2.5 screens wide
        assert_eq!(z(2, 9.), 0.3); // the floor
        assert_eq!(fitted_zoom(2, 1., 0.2), 0.2); // a smaller configured zoom wins
    }

    #[test]
    fn label_texts() {
        assert_eq!(label_text(Some(2), Some("code"), 4), "02  code  ·  4");
        assert_eq!(label_text(Some(5), None, 1), "05  ·  1");
        assert_eq!(label_text(Some(6), None, 0), "06  ·  empty");
        assert_eq!(label_text(None, None, 1), "fullscreen");
    }
}
