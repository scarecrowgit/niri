//! ashd: where hot corners work: not under an overlay of the shell
//! (`gestures { hot-corners-off-under-overlay; }`), but over a fullscreen window
//! (`gestures { hot-corners-over-fullscreen; }`).
//!
//! A hot corner takes the pointer away from everything, also from a surface over the whole screen
//! with a screen capture in it: the pointer that drags a region out to the corner opens the
//! overview instead, and the capture is lost.

use smithay::desktop::LayerSurface;
use smithay::output::Output;
use smithay::utils::{Logical, Point};
use smithay::wayland::pointer_constraints::with_pointer_constraint;
use smithay::wayland::shell::wlr_layer::{KeyboardInteractivity, Layer};

use crate::niri::{KeyboardFocus, Niri};

impl Niri {
    /// Whether this is in a hot corner that works over a fullscreen window.
    pub fn is_inside_fullscreen_hot_corner(
        &self,
        output: &Output,
        pos: Point<f64, Logical>,
    ) -> bool {
        let is_on = self.config.borrow().gestures.hot_corners_over_fullscreen;
        is_on && self.is_inside_hot_corner(output, pos)
    }

    /// Whether the client under the pointer has locked or confined it, as games do.
    pub fn is_pointer_constrained(&self) -> bool {
        let Some((surface, _)) = &self.pointer_contents.surface else {
            return false;
        };
        let pointer = self.seat.get_pointer().unwrap();
        with_pointer_constraint(surface, &pointer, |constraint| {
            constraint.is_some_and(|constraint| constraint.is_active())
        })
    }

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
