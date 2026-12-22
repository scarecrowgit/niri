//! ashd: the overview together with the rest of niri.

use super::*;
use crate::niri::{Niri, RedrawState};

fn is_redraw_queued(niri: &mut Niri, output: &smithay::output::Output) -> bool {
    let state = niri.output_state.get_mut(output).unwrap();
    // Leaves it idle for the next check.
    matches!(std::mem::take(&mut state.redraw_state), RedrawState::Queued)
}

#[test]
fn overview_zoom_redraws_the_other_outputs_on_hotplug() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));
    f.add_output(2, (1280, 720));
    let (first, second) = (f.niri_output(1), f.niri_output(2));
    f.niri().layout.open_overview();
    f.niri_complete_animations();

    // The first output stays where it is, but its workspaces may be other ones now.
    is_redraw_queued(f.niri(), &first);
    f.niri().remove_output(&second);
    assert!(is_redraw_queued(f.niri(), &first));

    f.add_output(3, (1280, 720));
    assert!(is_redraw_queued(f.niri(), &first));
}
