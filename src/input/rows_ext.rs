//! ashd: input of the overview in rows (`overview { rows {} }`, see [`crate::layout::rows`]).
//!
//! Keys, wheel and touchpad move the aim, the pointer takes it along, and what works on the
//! focused window works on the aimed one.

use niri_config::{Action, Bind, BoundAction, Key, Modifiers, Trigger};
use niri_ipc::OverviewDirection;
use smithay::backend::input::{AxisSource, MouseButton};
use smithay::input::keyboard::Keysym;
use smithay::utils::{Logical, Point};

use crate::niri::{PointContents, State};

/// The fingers on a touchpad move this far for every step of the aim.
const SWIPE_STEP: f64 = 100.;

/// Movement of the fingers that has not become a step yet.
#[derive(Debug, Default)]
pub struct AimSwipe {
    moved: Point<f64, Logical>,
}

impl AimSwipe {
    /// The next steps after this movement. A step in one direction forgets what there was of the
    /// other one, so that a crooked swipe goes straight.
    pub fn update(&mut self, delta: Point<f64, Logical>) -> Vec<OverviewDirection> {
        self.moved += delta;
        let mut steps = Vec::new();
        loop {
            let Point { x, y, .. } = self.moved;
            if f64::max(x.abs(), y.abs()) < SWIPE_STEP {
                return steps;
            }
            if x.abs() >= y.abs() {
                steps.push(match x > 0. {
                    true => OverviewDirection::Right,
                    false => OverviewDirection::Left,
                });
                self.moved = Point::from((x - SWIPE_STEP.copysign(x), 0.));
            } else {
                steps.push(match y > 0. {
                    true => OverviewDirection::Down,
                    false => OverviewDirection::Up,
                });
                self.moved = Point::from((0., y - SWIPE_STEP.copysign(y)));
            }
        }
    }
}

/// The keys of the overview in rows, while no surface has the keyboard.
pub(super) fn hardcoded_binds<'a>() -> impl Iterator<Item = &'a Bind> + Clone {
    const fn bind(key: Keysym, action: Action, repeat: bool) -> Bind {
        Bind {
            key: Key {
                trigger: Trigger::Keysym(key),
                modifiers: Modifiers::empty(),
            },
            action: BoundAction::Press(action),
            repeat,
            pass_through: None,
            cooldown: None,
            allow_when_locked: false,
            allow_inhibiting: false,
            hotkey_overlay_title: None,
        }
    }

    use OverviewDirection::{Down, Left, Right, Up};
    const BINDS: &[Bind] = &[
        bind(Keysym::Escape, Action::CloseOverview, false),
        bind(Keysym::Return, Action::ConfirmOverview, false),
        bind(Keysym::Left, Action::MoveOverviewAim(Left), true),
        bind(Keysym::Right, Action::MoveOverviewAim(Right), true),
        bind(Keysym::Up, Action::MoveOverviewAim(Up), true),
        bind(Keysym::Down, Action::MoveOverviewAim(Down), true),
    ];
    BINDS.iter()
}

/// Whether the action does something to the focused window or its column, or moves the focus from
/// there.
fn works_on_focus(action: &Action) -> bool {
    use Action::*;
    matches!(
        action,
        CloseWindow
            | FullscreenWindow
            | ToggleWindowedFullscreen
            | ScreenshotWindow(..)
            | FocusColumnLeft
            | FocusColumnRight
            | FocusWindowDown
            | FocusWindowUp
            | FocusWindowOrWorkspaceDown
            | FocusWindowOrWorkspaceUp
            | FocusWorkspaceDown
            | FocusWorkspaceUp
            | MoveColumnLeft
            | MoveColumnRight
            | MoveColumnToFirst
            | MoveColumnToLast
            | MoveColumnToIndex(_)
            | MoveColumnLeftOrToMonitorLeft
            | MoveColumnRightOrToMonitorRight
            | MoveWindowDown
            | MoveWindowUp
            | MoveWindowDownOrToWorkspaceDown
            | MoveWindowUpOrToWorkspaceUp
            | ConsumeOrExpelWindowLeft
            | ConsumeOrExpelWindowRight
            | ConsumeWindowIntoColumn
            | ExpelWindowFromColumn
            | SwapWindowLeft
            | SwapWindowRight
            | ToggleColumnTabbedDisplay
            | SetColumnDisplay(_)
            | MoveWindowToWorkspaceDown(_)
            | MoveWindowToWorkspaceUp(_)
            | MoveWindowToWorkspace(..)
            | MoveColumnToWorkspaceDown(_)
            | MoveColumnToWorkspaceUp(_)
            | MoveColumnToWorkspace(..)
            | MoveWorkspaceDown
            | MoveWorkspaceUp
            | MoveWorkspaceToIndex(_)
            | MoveWindowToMonitorLeft
            | MoveWindowToMonitorRight
            | MoveWindowToMonitorDown
            | MoveWindowToMonitorUp
            | MoveWindowToMonitorPrevious
            | MoveWindowToMonitorNext
            | MoveWindowToMonitor(_)
            | MoveColumnToMonitorLeft
            | MoveColumnToMonitorRight
            | MoveColumnToMonitorDown
            | MoveColumnToMonitorUp
            | MoveColumnToMonitorPrevious
            | MoveColumnToMonitorNext
            | MoveColumnToMonitor(_)
            | SetWindowWidth(_)
            | SetWindowHeight(_)
            | ResetWindowHeight
            | SwitchPresetColumnWidth
            | SwitchPresetColumnWidthBack
            | SwitchPresetWindowWidth
            | SwitchPresetWindowWidthBack
            | SwitchPresetWindowHeight
            | SwitchPresetWindowHeightBack
            | MaximizeColumn
            | MaximizeWindowToEdges
            | SetColumnWidth(_)
            | ExpandColumnToAvailableWidth
            | ToggleWindowFloating
            | MoveWindowToFloating
            | MoveWindowToTiling
            | ToggleWindowRuleOpacity
            | SetDynamicCastWindow
            | HideWindow
            | ToggleWindowPinned
    )
}

impl State {
    /// Gives the focus to the aimed window if the action works on that.
    pub(super) fn focus_aim_for(&mut self, action: &Action) {
        if self.niri.layout.is_overview_in_rows() && works_on_focus(action) {
            self.niri.layout.focus_overview_aim();
        }
    }

    pub(super) fn do_rows_action(&mut self, action: Action) {
        let layout = &mut self.niri.layout;
        match action {
            Action::MoveOverviewAim(direction) => layout.move_overview_aim(direction),
            Action::SetOverviewAim(id) => {
                let window = id.and_then(|id| {
                    let mut windows = layout.windows().map(|(_, mapped)| mapped);
                    windows.find(|mapped| mapped.id().get() == id)
                });
                let window = window.map(|mapped| mapped.window.clone());
                // An id without a window changes nothing.
                if window.is_some() || id.is_none() {
                    layout.set_overview_aim(window);
                }
            }
            Action::ConfirmOverview => {
                layout.confirm_overview();
            }
            _ => return,
        }
        // FIXME: granular.
        self.niri.queue_redraw_all();
    }

    /// The pointer has moved: aims at the window that it came to.
    pub(super) fn hover_overview(&mut self, under: &PointContents, pos: Point<f64, Logical>) {
        if !self.niri.layout.is_overview_in_rows() {
            return;
        }
        if self.niri.seat.get_pointer().unwrap().is_grabbed() {
            return;
        }
        let place = self.niri.output_under(pos).filter(|_| under.overview);
        let place = place.map(|(output, pos)| (output.clone(), pos));
        let place = place.as_ref().map(|(output, pos)| (output, *pos));
        self.niri.layout.hover_overview(place);
    }

    /// Whether this button does nothing over the rows: there it would scroll a strip.
    pub(super) fn rows_ignore_button(&self, button: Option<MouseButton>, mod_down: bool) -> bool {
        let scrolls =
            button == Some(MouseButton::Right) || button == Some(MouseButton::Middle) && mod_down;
        scrolls && self.is_pointer_over_rows()
    }

    fn is_pointer_over_rows(&self) -> bool {
        let pos = self.niri.seat.get_pointer().unwrap().current_location();
        self.niri.layout.is_overview_in_rows() && self.niri.contents_under(pos).overview
    }

    /// Closes the overview after a click beside all windows and workspaces. Returns whether that
    /// is what it was. In a hot corner it is not: the overview has just opened there.
    pub(super) fn click_rows_backdrop(&mut self, button: Option<MouseButton>) -> bool {
        let pos = self.niri.seat.get_pointer().unwrap().current_location();
        let is_click = button == Some(MouseButton::Left)
            && self.is_pointer_over_rows()
            && !self.niri.contents_under(pos).hot_corner;
        if is_click {
            self.niri.layout.close_overview();
            // FIXME: granular.
            self.niri.queue_redraw_all();
        }
        is_click
    }

    fn move_aim(&mut self, steps: impl IntoIterator<Item = OverviewDirection>) {
        for direction in steps {
            self.do_rows_action(Action::MoveOverviewAim(direction));
        }
    }

    /// Scrolling over the rows with the wheel or two fingers. Returns whether that is all of it.
    pub(super) fn scroll_rows(
        &mut self,
        source: AxisSource,
        amount: Point<f64, Logical>,
        amount_v120: (Option<f64>, Option<f64>),
        modifiers: Modifiers,
        is_over_overview: bool,
    ) -> bool {
        let is_ours = is_over_overview && self.niri.layout.is_overview_in_rows();
        if !is_ours || !(modifiers.is_empty() || modifiers == Modifiers::SHIFT) {
            return false;
        }

        if source == AxisSource::Wheel {
            // A wheel has one direction, so it goes through the windows in reading order.
            let (horizontal, vertical) = amount_v120;
            let horizontal = horizontal.unwrap_or(0.);
            let vertical = vertical.unwrap_or(0.);
            let ticks = i32::from(self.niri.horizontal_wheel_tracker.accumulate(horizontal))
                + i32::from(self.niri.vertical_wheel_tracker.accumulate(vertical));
            let direction = match ticks > 0 {
                true => OverviewDirection::Right,
                false => OverviewDirection::Left,
            };
            self.move_aim((0..ticks.abs()).map(|_| direction));
            return true;
        }

        if amount == Point::default() {
            // The fingers were lifted.
            self.niri.overview_aim_swipe = None;
            return true;
        }
        let swipe = self.niri.overview_aim_swipe.get_or_insert_with(|| {
            debug!("touchpad scroll: 2 fingers in the overview, decided to move the aim");
            AimSwipe::default()
        });
        let steps = swipe.update(amount);
        self.move_aim(steps);
        true
    }

    /// A swipe of three fingers over the touchpad moves the aim if it began over the rows. Returns
    /// whether it is one.
    pub(super) fn swipe_rows(&mut self, delta: Point<f64, Logical>) -> bool {
        let Some(swipe) = &mut self.niri.overview_aim_swipe else {
            return false;
        };
        let steps = swipe.update(delta);
        self.move_aim(steps);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swipes_become_steps() {
        use OverviewDirection::*;
        let mut swipe = AimSwipe::default();
        let mut step = |x: f64, y: f64| swipe.update(Point::from((x, y)));
        assert_eq!(step(60., 10.), []);
        assert_eq!(step(60., 10.), [Right]);
        assert_eq!(step(-60., 0.), []);
        assert_eq!(step(-80., 0.), [Left]);
        // What went to the side does not count after a step.
        assert_eq!(step(60., 99.), []);
        assert_eq!(step(0., 151.), [Down, Down]);
        assert_eq!(step(0., -140.), []);
        assert_eq!(step(0., -120.), [Up, Up]);
        // As far as three steps at once.
        assert_eq!(AimSwipe::default().update((350., 0.).into()), [Right; 3]);
    }
}
