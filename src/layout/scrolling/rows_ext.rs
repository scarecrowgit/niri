//! ashd: what the overview in rows has to know about a strip (see [`crate::layout::rows`]).

use std::time::Duration;

use super::{ColumnDisplay, ScrollingSpace, ViewOffset};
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

impl<W: LayoutElement> ScrollingSpace<W> {
    pub fn rows_columns(&self) -> Vec<RowsColumn<W::Id>> {
        let xs = self.column_xs(self.data.iter().copied());
        let columns = self.columns.iter().zip(&self.data).zip(xs);
        let columns = columns.map(|((column, data), x)| RowsColumn {
            x,
            width: data.width,
            windows: column.tiles.iter().map(|t| t.window().id().clone()).collect(),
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
