//! ashd: hot corners that do nothing under an overlay of the shell
//! (`gestures { hot-corners-off-under-overlay; }`).
//!
//! A hot corner takes the pointer away from everything, also from a surface over the whole screen
//! with a screen capture in it: the pointer that drags a region out to the corner opens the
//! overview instead, and the capture is lost.

use smithay::desktop::LayerSurface;
use smithay::wayland::shell::wlr_layer::{KeyboardInteractivity, Layer};

use crate::niri::{KeyboardFocus, Niri};

impl Niri {
    /// Whether the hot corner that the pointer is in does nothing now. `under` is the surface of
    /// the overlay layer there.
    ///
    /// That is while a surface of the overlay layer has the keyboard for itself. In the open
    /// overview it also has to take the pointer there: the search field of a shell does not, and
    /// the corner closes the overview then.
    pub fn is_hot_corner_held(&self, under: Option<&LayerSurface>) -> bool {
        if !self.config.borrow().gestures.hot_corners_off_under_overlay {
            return false;
        }
        let KeyboardFocus::LayerShell { surface } = &self.keyboard_focus else {
            return false;
        };
        if self.layout.is_overview_open() && under.map(LayerSurface::wl_surface) != Some(surface) {
            return false;
        }
        // Not from the layer map of the output: the caller has it locked.
        let mut layers = self.mapped_layer_surfaces.keys();
        layers.any(|layer| {
            layer.wl_surface() == surface
                && layer.layer() == Layer::Overlay
                && layer.cached_state().keyboard_interactivity == KeyboardInteractivity::Exclusive
        })
    }
}
