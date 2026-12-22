//! ashd: additions to niri's overview.
//!
//! Every monitor has a zoom of its own, chosen so that its workspaces and strips fit
//! ([`fitted_zoom`]). [`Monitor::overview_zoom`] is the zoom that is on screen: that one with the
//! progress of opening or closing applied.

use smithay::output::Output;

use super::canvas::AnimatedZoom;
use super::monitor::Monitor;
use super::{Layout, LayoutElement};

/// The overview does not zoom out further than this, unless the config asks for it.
pub const ZOOM_FLOOR: f64 = 0.3;

/// Height of a workspace with the gap below it, in screen heights.
const ROW_HEIGHT: f64 = 1.1;

/// Zoom of the open overview at which `workspaces` rows and the `widest` strip (in screen widths)
/// fit on the screen, between [`ZOOM_FLOOR`] and `max`.
///
/// Two rows are always in sight. More than three scroll instead of shrinking further.
pub fn fitted_zoom(workspaces: usize, widest: f64, max: f64) -> f64 {
    let rows = workspaces.clamp(2, 3) as f64;
    let zoom = f64::min(1. / (ROW_HEIGHT * rows), 1. / widest);
    zoom.clamp(ZOOM_FLOOR.min(max), max)
}

impl<W: LayoutElement> Monitor<W> {
    /// Fits the overview zoom to the current workspaces and columns: with an animation if the
    /// overview is on screen, at once otherwise.
    pub fn refresh_overview_zoom(&mut self) {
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
            self.overview_zoom_needs_redraw = true;
        }
    }
}

impl<W: LayoutElement> Layout<W> {
    /// Fits the overview zoom of every monitor, see [`Monitor::refresh_overview_zoom`].
    ///
    /// Not under a dragged window: the places to drop it would move away from the pointer.
    pub(super) fn refresh_overview_zoom(&mut self) {
        if self.interactive_move.is_some() && self.overview_progress.is_some() {
            return;
        }

        for mon in self.monitors_mut() {
            mon.refresh_overview_zoom();
        }
    }

    /// Starts and finishes the zoom animations.
    pub(super) fn advance_overview_zoom(&mut self) {
        self.refresh_overview_zoom();

        for mon in self.monitors_mut() {
            mon.overview_target_zoom.advance();
        }
    }

    /// Outputs whose overview zoom started to change since the last call. What changed it may have
    /// happened on another output, so they need a redraw for the change to show.
    pub fn take_overview_zoom_redraws(&mut self) -> Vec<Output> {
        self.monitors_mut()
            .filter_map(|mon| {
                std::mem::take(&mut mon.overview_zoom_needs_redraw).then(|| mon.output().clone())
            })
            .collect()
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
}
