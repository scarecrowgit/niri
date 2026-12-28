//! ashd: columns that share the width of the screen (`layout { share-width-up-to N }`).
//!
//! While a strip has at most N columns they are of one width and fill the working area together;
//! with more of them each is a N-th of it, and the strip scrolls. A column whose width was chosen,
//! by the user or by a window rule, keeps it: see [`Column::shares_width`]. A maximized column
//! (`maximize-column`) stays full until that is toggled off. Both still count.
//!
//! A strip that fits on the screen is shown whole, from the left gap on.
//!
//! Windows need a moment to take a new width, and some never do. Nothing waits for them when a
//! column comes: [`Column::placed_width`] is the width that a column is going to have, and all other
//! ones stand where it says. Until the window has shrunk it reaches under its neighbors. When a
//! column went and the others are to grow, the view waits for them instead, for a while.

use std::time::Duration;

use niri_config::{CenterFocusedColumn, PresetSize};
use ordered_float::NotNan;
use smithay::utils::{Logical, Point};

use super::{Column, ColumnWidth, ScrollingSpace};
use crate::layout::LayoutElement;
use crate::utils::transaction::Transaction;

/// For how long the view waits for windows that are to grow, so that it can move together with them.
/// As long as the time limit of a transaction.
const MAX_WAIT: Duration = Duration::from_millis(300);

/// State of the shared widths of a strip.
#[derive(Debug, Default)]
pub(super) struct ShareWidth {
    /// The columns are being rearranged; the widths follow at the end.
    is_paused: bool,
    /// Until when the view waits for windows to grow.
    wait_until: Option<Duration>,
}

impl ShareWidth {
    pub(super) fn is_waiting(&self) -> bool {
        self.wait_until.is_some()
    }
}

impl<W: LayoutElement> ScrollingSpace<W> {
    /// The most columns that fill the screen together, 0 if they do not share it.
    fn share_up_to(&self) -> usize {
        usize::from(self.options.layout.share_width_up_to)
    }

    /// The width that one more column is going to have, if columns share the screen.
    pub(in crate::layout) fn shared_width_of_new(&self) -> Option<PresetSize> {
        let count = (self.columns.len() + 1).min(self.share_up_to());
        (count > 0).then(|| PresetSize::Proportion(1. / count as f64))
    }

    /// Gives the columns that share the screen the width for how many there are now.
    ///
    /// The view offset counts from the column at `view_idx`. The column `added` was not there before
    /// and is at its place at once.
    pub(super) fn share_widths(
        &mut self,
        added: Option<usize>,
        view_idx: usize,
        transaction: Transaction,
    ) {
        let count = self.columns.len().min(self.share_up_to());
        if count == 0 || self.share.is_paused {
            return;
        }

        let width = ColumnWidth::Proportion(1. / count as f64);
        let mut has_changed = false;
        for column in &mut self.columns {
            has_changed |= column.set_shared_width(width, &transaction);
        }
        self.place_columns(added, view_idx, true);
        if has_changed && self.has_growing_columns() {
            self.share.wait_until = Some(self.clock.now() + MAX_WAIT);
        }
    }

    /// Updates which columns take less room than their windows still have. The other ones move
    /// there from where they were, and the view stays where it is.
    ///
    /// Returns whether any of them moves.
    fn place_columns(&mut self, added: Option<usize>, view_idx: usize, is_sharing: bool) -> bool {
        if !is_sharing && !self.has_overlapping_columns() {
            return false;
        }

        let before: Vec<_> = self.column_xs(self.data.iter().copied()).collect();
        for (column, data) in self.columns.iter_mut().zip(&mut self.data) {
            column.update_placed_width(is_sharing);
            data.update(column);
        }
        let after: Vec<_> = self.column_xs(self.data.iter().copied()).collect();
        if before == after {
            return false;
        }

        let config = self.options.animations.window_resize.anim;
        for (idx, column) in self.columns.iter_mut().enumerate() {
            let offset = before[idx] - after[idx];
            if offset != 0. && added != Some(idx) {
                column.animate_move_x_from_with_config(offset, config);
            }
        }
        self.view_offset.offset(before[view_idx] - after[view_idx]);
        true
    }

    /// The columns with their positions from the front to the back, and whether it is the active
    /// one. Windows that still have to shrink are behind the ones that already have their place.
    pub(super) fn columns_front_to_back(
        &self,
    ) -> impl Iterator<Item = (&Column<W>, Point<f64, Logical>, bool)> {
        let columns = || {
            let columns = self.columns_with_render_positions().enumerate();
            columns.map(|(idx, (column, pos))| (column, pos, idx == 0))
        };
        let in_place = columns().filter(|(column, _, _)| column.placed_width.is_none());
        let to_shrink = columns().filter(|(column, _, _)| column.placed_width.is_some());
        in_place.chain(to_shrink)
    }

    /// Leaves the widths alone while the columns are taken apart or put together.
    pub(in crate::layout) fn pause_sharing(&mut self) {
        self.share.is_paused = true;
    }

    pub(in crate::layout) fn resume_sharing(&mut self) {
        self.share.is_paused = false;
        self.share_widths(None, self.active_column_idx, Transaction::new());
        self.show_whole_strip(None);
    }

    /// Whether the strip fits on the screen and is therefore shown whole.
    pub(super) fn shows_whole_strip(&self) -> bool {
        let up_to = self.share_up_to();
        let count = self.columns.len();
        if up_to == 0 || count == 0 {
            return false;
        }

        let layout = &self.options.layout;
        if layout.always_center_single_column && count == 1 {
            return false;
        }
        if layout.center_focused_column == CenterFocusedColumn::Always && count > up_to {
            return false;
        }

        let is_normal = |column: &Column<W>| {
            column.sizing_mode().is_normal() && column.pending_sizing_mode().is_normal()
        };
        if !self.columns.iter().all(is_normal) {
            return false;
        }

        let columns = self.columns.iter();
        let total = columns.map(Column::width).sum::<f64>() + layout.gaps * (count + 1) as f64;
        // Every window is rounded to whole pixels.
        total <= self.working_area.size.w + count as f64
    }

    /// The offset of the view from this column with which the strip starts at the left gap.
    pub(super) fn whole_strip_view_offset(&self, idx: usize) -> f64 {
        -self.options.layout.gaps - self.working_area.loc.x - self.column_x(idx)
    }

    pub(in crate::layout) fn has_overlapping_columns(&self) -> bool {
        let mut columns = self.columns.iter();
        columns.any(|column| column.placed_width.is_some())
    }

    fn has_growing_columns(&self) -> bool {
        let mut columns = self.columns.iter();
        columns.any(|column| column.expected_width() >= column.tiles_width() + 1.)
    }

    /// Moves the view so that the whole strip is visible, if it fits.
    ///
    /// When columns are about to grow into a hole, the view moves together with them instead (see
    /// [`Self::update_view_after_resize`]).
    pub(super) fn show_whole_strip(&mut self, config: Option<niri_config::Animation>) {
        if self.shows_whole_strip() && !(self.share.is_waiting() && self.has_growing_columns()) {
            self.aim_view(config);
        }
    }

    /// Moves the view to where the active column wants it, unless something holds the view.
    fn aim_view(&mut self, config: Option<niri_config::Animation>) {
        let is_held = self.view_offset.is_gesture() && !self.view_offset.is_dnd_scroll();
        if self.columns.is_empty() || is_held || self.interactive_resize.is_some() {
            return;
        }
        let config = config.unwrap_or(self.options.animations.horizontal_view_movement.0);
        let idx = self.active_column_idx;
        self.animate_view_offset_to_column_with_config(None, idx, None, config);
    }

    /// After a column that is not the active one has changed its width: the width of the active
    /// one alone does not tell any more where the view belongs.
    pub(super) fn update_view_after_resize(&mut self, config: niri_config::Animation) {
        if !self.view_offset.is_gesture()
            && (self.shows_whole_strip() || self.columns.len() <= self.share_up_to())
        {
            self.aim_view(Some(config));
        }
    }

    /// Follows windows that were asked for yet another width, and ends the wait for windows that
    /// are to grow when they did, or when it took too long.
    pub(super) fn advance_sharing(&mut self) {
        if self.place_columns(None, self.active_column_idx, false) {
            self.update_view_after_resize(self.options.animations.window_resize.anim);
        }

        let Some(wait_until) = self.share.wait_until else {
            return;
        };
        let is_late = self.clock.should_complete_instantly() || wait_until <= self.clock.now();
        let is_pending = self.has_growing_columns();
        if is_late || !is_pending {
            self.share.wait_until = None;
            if is_pending || self.shows_whole_strip() {
                self.aim_view(None);
            }
        }
    }

    #[cfg(test)]
    pub(super) fn verify_shared_widths(&self) {
        let count = self.columns.len().min(self.share_up_to());
        if count == 0 || self.share.is_paused {
            return;
        }
        for column in self.columns.iter().filter(|column| column.shares_width) {
            let width = ColumnWidth::Proportion(1. / count as f64);
            assert_eq!(column.width, width, "columns must share the screen");
        }
    }
}

impl<W: LayoutElement> Column<W> {
    /// Returns whether the windows were asked for another width.
    fn set_shared_width(&mut self, width: ColumnWidth, transaction: &Transaction) -> bool {
        if !self.shares_width || self.width == width {
            return false;
        }
        self.width = width;
        let presets = &self.options.layout.preset_column_widths;
        let mut presets = presets.iter().map(|preset| ColumnWidth::from(*preset));
        self.preset_width_idx = presets.position(|preset| preset == width);

        // One that covers the screen or is maximized gets the width when that is over.
        if !self.pending_sizing_mode().is_normal() || self.is_full_width {
            return false;
        }
        self.update_tile_sizes_with_transaction(true, transaction.clone());
        true
    }

    /// Updates [`Column::placed_width`]. Only sharing begins it; it is over when the windows
    /// have shrunk, or are not going to.
    fn update_placed_width(&mut self, is_sharing: bool) {
        let can_begin = is_sharing && self.shares_width;
        if self.placed_width.is_none() && !can_begin {
            return;
        }
        let is_normal = self.sizing_mode().is_normal() && self.pending_sizing_mode().is_normal();
        let expected = self.expected_width();
        let shrinks = is_normal && expected <= self.tiles_width() - 1.;
        self.placed_width = shrinks.then_some(expected);
    }

    /// [`Self::tiles_width`] once the windows have the sizes that they were asked for.
    fn expected_width(&self) -> f64 {
        let widths = self.tiles.iter().map(|tile| {
            let size = tile.tile_expected_or_current_size();
            NotNan::new(size.w).unwrap()
        });
        widths.max().map_or(0., NotNan::into_inner) + self.extra_size().w
    }
}
