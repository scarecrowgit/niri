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

use crate::niri::{KeyboardFocus, Niri, State};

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

impl State {
    /// Writes what a hot corner did, or why it did nothing, into the log: once when the pointer
    /// comes there, and again if that changes. To be called after the pointer has moved.
    pub(super) fn log_hot_corner(&mut self, was_inside: bool, was_open: bool) {
        let pos = self.niri.seat.get_pointer().unwrap().current_location();
        let is_inside = self
            .niri
            .output_under(pos)
            .is_some_and(|(output, pos)| self.niri.is_inside_hot_corner(output, pos));
        if !is_inside {
            self.niri.hot_corner_outcome = None;
            return;
        }

        let Some(outcome) = self.hot_corner_outcome(was_inside, was_open) else {
            return;
        };
        if self.niri.hot_corner_outcome.as_ref() != Some(&outcome) {
            debug!("hot corner at {}, {}: {outcome}", pos.x, pos.y);
            self.niri.hot_corner_outcome = Some(outcome);
        }
    }

    /// `None` if nothing is new since the pointer came there.
    fn hot_corner_outcome(&self, was_inside: bool, was_open: bool) -> Option<String> {
        let contents = &self.niri.pointer_contents;
        let is_open = self.niri.layout.is_overview_open();
        if is_open != was_open {
            return Some(match is_open {
                true => "opened the overview".to_owned(),
                false => "closed the overview".to_owned(),
            });
        }

        let reason = if contents.hot_corner {
            let pointer = self.niri.seat.get_pointer().unwrap();
            if pointer.current_focus().is_some() {
                "a button is held on a surface".to_owned()
            } else if was_inside {
                return None;
            } else {
                "a window is resized or the view is dragged".to_owned()
            }
        } else if contents.hot_corner_held {
            if let Some(layer) = &contents.layer {
                format!("the surface {:?} is over it", layer.namespace())
            } else if self.niri.is_pointer_constrained() {
                "the client has locked or confined the pointer".to_owned()
            } else {
                "an overlay has the keyboard for itself".to_owned()
            }
        } else if contents.window.is_some() || contents.layer.is_some() {
            "there is a fullscreen window, and hot-corners-over-fullscreen is off".to_owned()
        } else {
            "the screen is locked, or a screen of niri is open".to_owned()
        };
        Some(format!("ignored, {reason}"))
    }
}
