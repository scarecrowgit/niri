//! ashd: what the beam to the focused window has to know about the strip (see
//! [`crate::layout::beam`]).

use smithay::utils::{Logical, Rectangle};

use super::ScrollingSpace;
use crate::layout::beam::BeamAnchor;
use crate::layout::LayoutElement;

impl<W: LayoutElement> ScrollingSpace<W> {
    /// Where the active window is drawn now and what is around it, in workspace coordinates.
    /// `None` without a window, for a fullscreen or maximized one, and without gaps to run in.
    pub fn beam_anchor(&self) -> Option<BeamAnchor<W::Id>> {
        let col = self.columns.get(self.active_column_idx)?;
        self.beam_anchor_of(col.tiles[col.active_tile_idx].window().id(), false)
    }

    /// [`Self::beam_anchor`] for this window; if `covering`, also for a fullscreen or maximized
    /// one: in the rows of the overview there is room around it.
    pub fn beam_anchor_of(&self, id: &W::Id, covering: bool) -> Option<BeamAnchor<W::Id>> {
        let gaps = self.options.layout.gaps;
        let mut cols = self.columns.iter().enumerate();
        let (col_idx, tile) = cols.find_map(|(idx, col)| {
            let mut tiles = col.tiles.iter();
            let tile = tiles.find(|tile| tile.window().id() == id);
            tile.map(|tile| (idx, tile))
        })?;
        if gaps < 2. || (tile.expanded_progress() > 0. && !covering) {
            return None;
        }

        let mut tiles = self.tiles_with_render_positions();
        let (_, pos, _) = tiles.find(|(tile, _, _)| tile.window().id() == id)?;
        drop(tiles);

        // The column before this one, wherever it is drawn now.
        let prev = col_idx.checked_sub(1);
        let prev = prev.map(|idx| &self.columns[idx]);
        let prev_right = prev.and_then(|prev| {
            let mut columns = self.columns_with_render_positions();
            let (_, pos) = columns.find(|(col, _)| std::ptr::eq(*col, prev))?;
            Some(pos.x + prev.width())
        });

        let area: Rectangle<f64, Logical> = self.working_area;
        Some(BeamAnchor {
            window: id.clone(),
            tile: Rectangle::new(pos, tile.animated_tile_size()),
            row_top: area.loc.y + gaps,
            prev_right,
            area_left: area.loc.x,
            gaps,
        })
    }
}
