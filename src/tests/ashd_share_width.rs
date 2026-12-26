//! ashd: what clients are told with `share-width-up-to`.

use niri_config::Config;
use wayland_client::protocol::wl_surface::WlSurface;

use super::client::ClientId;
use super::*;

const FULL: i32 = 1888;
const HALF: i32 = 936;

fn set_up(layout: &str) -> (Fixture, ClientId) {
    let config = format!("layout {{ gaps 16; {layout} }}");
    let mut f = Fixture::with_config(Config::parse_mem(&config).unwrap());
    f.add_output(1, (1920, 1080));
    let id = f.add_client();
    (f, id)
}

/// The widths that the window was asked for since the last time.
fn asked(f: &mut Fixture, id: ClientId, surface: &WlSurface) -> Vec<i32> {
    let window = f.client(id).window(surface);
    let mut widths: Vec<_> = window.recent_configures().map(|c| c.size.0).collect();
    widths.dedup();
    widths
}

/// Draws what it was asked for last.
fn answer(f: &mut Fixture, id: ClientId, surface: &WlSurface) {
    let window = f.client(id).window(surface);
    let (width, height) = window.configures_received.last().unwrap().1.size;
    window.attach_new_buffer();
    window.set_size(width as u16, height as u16);
    window.ack_last_and_commit();
    f.double_roundtrip(id);
}

/// Asks for a window; it is there after an [`answer`].
fn create(f: &mut Fixture, id: ClientId) -> WlSurface {
    let window = f.client(id).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(id);
    surface
}

#[test]
fn a_window_opens_in_its_width() {
    let (mut f, id) = set_up("share-width-up-to 2;");
    let first = create(&mut f, id);
    assert_eq!(asked(&mut f, id, &first), [FULL]);
    answer(&mut f, id, &first);
    assert_eq!(asked(&mut f, id, &first), [FULL]);

    // Before it is there it is asked for a half, and the first one is left alone.
    let second = create(&mut f, id);
    assert_eq!(asked(&mut f, id, &second), [HALF]);
    f.double_roundtrip(id);
    assert!(asked(&mut f, id, &first).is_empty());
    // Then the first one is asked for its half.
    answer(&mut f, id, &second);
    assert_eq!(asked(&mut f, id, &second), [HALF]);
    f.double_roundtrip(id);
    assert_eq!(asked(&mut f, id, &first).last(), Some(&HALF));
    answer(&mut f, id, &first);

    // Nobody else changes for a third.
    let third = create(&mut f, id);
    assert_eq!(asked(&mut f, id, &third), [HALF]);
    answer(&mut f, id, &third);
    for surface in [&first, &second, &third] {
        let widths = asked(&mut f, id, surface);
        assert!(widths.iter().all(|width| *width == HALF), "{widths:?}");
    }
}

#[test]
fn off_every_window_opens_in_the_default_width() {
    for layout in ["", "share-width-up-to 0;"] {
        let (mut f, id) = set_up(layout);
        for _ in 0..3 {
            let surface = create(&mut f, id);
            assert_eq!(asked(&mut f, id, &surface), [HALF]);
            answer(&mut f, id, &surface);
            assert_eq!(asked(&mut f, id, &surface), [HALF]);
        }
    }
}

#[test]
fn a_window_over_a_fullscreen_one_opens_for_the_workspace_it_goes_to() {
    let (mut f, id) = set_up("share-width-up-to 2; fullscreen-workspaces;");
    let first = create(&mut f, id);
    answer(&mut f, id, &first);
    f.client(id).window(&first).set_fullscreen(None);
    f.double_roundtrip(id);
    answer(&mut f, id, &first);

    // Nothing else is on the workspace that the first one came from.
    let second = create(&mut f, id);
    assert_eq!(asked(&mut f, id, &second), [FULL]);
    answer(&mut f, id, &second);
    f.double_roundtrip(id);
    assert_eq!(asked(&mut f, id, &second), [FULL]);
}
