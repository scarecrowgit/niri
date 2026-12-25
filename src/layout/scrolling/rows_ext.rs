//! ashd: what the overview in rows has to know about a strip (see [`crate::layout::rows`]).

use std::time::Duration;

use super::{ColumnDisplay, ColumnId, ScrollingSpace, ViewOffset};
use crate::layout::LayoutElement;

/// A column of a strip.
pub struct RowsColumn<Id> {
    /// Left edge of the column in the strip, once everything has settled, and its width.
    pub x: f64,
    pub width: f64,
    /// The windows from the top to the bottom.
    pub windows: Vec<Id>,
    /// The only one of them that can be seen, in a tabbed column.
    pub shown_tab: Option<usize>,
}

/// Where the columns were in the strip.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StripState {
    /// Left edge of each column, settled.
    xs: Vec<(ColumnId, f64)>,
    /// How far from there they were drawn.
    offsets: Vec<f64>,
    active: Option<ColumnId>,
}

impl StripState {
    /// How far the strip has jumped to the left relative to its columns since `before`.
    ///
    /// When a column comes or goes, or changes its width, all the other ones are still drawn where
    /// they were in the workspace, and move from there. The scroll position sees to that. But the
    /// start of the strip has moved then, by this much.
    pub fn jump_since(&self, before: &Self) -> f64 {
        if self.xs == before.xs {
            return 0.;
        }
        let drawn = |state: &Self, id| {
            let idx = state.xs.iter().position(|(other, _)| *other == id)?;
            Some(state.xs[idx].1 + state.offsets[idx])
        };
        let ids = self
            .active
            .into_iter()
            .chain(self.xs.iter().map(|(id, _)| *id));
        let mut jumps = ids.filter_map(|id| Some(drawn(before, id)? - drawn(self, id)?));
        jumps.next().unwrap_or(0.)
    }
}

impl<W: LayoutElement> ScrollingSpace<W> {
    pub fn rows_strip_state(&self) -> StripState {
        let xs = self.column_xs(self.data.iter().copied());
        let ids = self.columns.iter().map(|column| column.id());
        let offsets = self.columns.iter().map(|column| column.render_offset().x);
        StripState {
            xs: ids.zip(xs).collect(),
            offsets: offsets.collect(),
            active: self.active_column().map(|column| column.id()),
        }
    }

    pub fn rows_columns(&self) -> Vec<RowsColumn<W::Id>> {
        let xs = self.column_xs(self.data.iter().copied());
        let columns = self.columns.iter().zip(&self.data).zip(xs);
        let columns = columns.map(|((column, data), x)| RowsColumn {
            x,
            width: data.width,
            windows: column
                .tiles
                .iter()
                .map(|t| t.window().id().clone())
                .collect(),
            shown_tab: (column.display_mode == ColumnDisplay::Tabbed)
                .then_some(column.active_tile_idx),
        });
        columns.collect()
    }

    /// Ends the animation of the view position, if it did not start after `started_by`.
    pub fn finish_view_animation(&mut self, started_by: Option<Duration>) {
        if let ViewOffset::Animation(anim) = &self.view_offset {
            if started_by.is_none_or(|time| anim.start_time() <= time) {
                self.view_offset = ViewOffset::Static(anim.to());
            }
        }
    }
}
