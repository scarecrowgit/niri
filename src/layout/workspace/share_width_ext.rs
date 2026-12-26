//! ashd: columns that share the width of the screen, workspace side (see
//! `crate::layout::scrolling::share_width`).

use super::Workspace;
use crate::layout::{LayoutElement, RemovedTile};

impl<W: LayoutElement> Workspace<W> {
    /// A window that shared the screen does not float wider than the default column width: it is
    /// only so wide because there were few columns.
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
        // Without one the window is going to choose, as after fullscreen.
        let Some(mut size) = window.expected_size() else {
            return 0.;
        };
        let rules = window.rules();
        let default = self.options.layout.default_column_width;
        let default = self.scrolling.new_window_size(default, None, rules).w;
        if default == 0 || size.w <= default {
            return 0.;
        }

        size.w = default;
        tile.floating_window_size = Some(size);
        tile.window_size().w - f64::from(default)
    }
}
