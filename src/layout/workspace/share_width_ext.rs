//! ashd: columns that share the width of the screen, workspace side (see
//! `crate::layout::scrolling::share_width`).

use smithay::utils::Size;

use super::Workspace;
use crate::layout::{LayoutElement, RemovedTile};

impl<W: LayoutElement> Workspace<W> {
    /// A window that shared the screen floats in the default column width, and not in one that is
    /// only so large because there were few columns.
    ///
    /// Returns by how much the tile is going to be narrower.
    pub(super) fn unshare_floating_size(&self, removed: &mut RemovedTile<W>) -> f64 {
        let tile = &mut removed.tile;
        let has_own_size = tile.keeps_width || removed.is_full_width;
        if has_own_size
            || tile.floating_window_size.is_some()
            || self.scrolling.shared_width_of_new().is_none()
        {
            return 0.;
        }

        let window = tile.window();
        let default = self.options.layout.default_column_width;
        let width = self
            .scrolling
            .new_window_size(default, None, window.rules());
        if width.w == 0 {
            // The window is to choose, as it is.
            return 0.;
        }
        let height = window.expected_size().unwrap_or_else(|| window.size()).h;
        let shrinks_by = tile.window_size().w - f64::from(width.w);
        tile.floating_window_size = Some(Size::from((width.w, height)));
        shrinks_by
    }
}
