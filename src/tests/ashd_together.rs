//! ashd: the light on the focused window, the switcher as a band and the overview in rows, all of
//! them on: one light at a time, and who gets the keys and the choice.

use std::collections::HashSet;

use niri_config::Config;
use smithay::backend::allocator::Fourcc;
use smithay::backend::input::{InputEvent, InputTime, KeyState, Keycode};
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::utils::{Point, Scale, Size, Transform};

use super::client::ClientId;
use super::test_input_backend::{TestInputBackend, TestKeyboardKeyEvent};
use super::*;
use crate::niri::State;
use crate::render_helpers::{render_to_vec, RenderCtx, RenderTarget};

// evdev + 8.
const LWIN: u32 = 125 + 8;
const TAB: u32 = 15 + 8;
const ESC: u32 = 1 + 8;

const ALL_ON: &str = r##"
    hotkey-overlay { skip-at-startup; }
    prefer-no-csd
    layout {
        gaps 12
        focus-ring { off; }
        focus-frame { glow {}; }
        focus-beam {}
    }
    recent-windows {
        open-delay-ms 0
        previews { max-height 236; max-scale 1; }
        band { frame {}; }
    }
    overview { rows {}; }
"##;

/// Where there is light now.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Light {
    Nowhere,
    Window(u64),
    Band,
}

fn map_window(f: &mut Fixture, id: ClientId) -> u64 {
    let window = f.client(id).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(id);
    let window = f.client(id).window(&surface);
    window.attach_new_buffer();
    window.set_size(800, 1056);
    window.ack_last_and_commit();
    f.double_roundtrip(id);
    focus(f).unwrap()
}

/// Two windows on the first workspace and one on the second, used in this order. The focus is on
/// the last one.
fn set_up(config: &str) -> (Fixture, ClientId, [u64; 3]) {
    let mut f = Fixture::with_config(Config::parse_mem(config).unwrap());
    f.add_output(1, (1920, 1080));
    let id = f.add_client();
    let first = map_window(&mut f, id);
    let second = map_window(&mut f, id);
    f.niri().layout.switch_workspace_down();
    let third = map_window(&mut f, id);
    settle(&mut f, id);
    (f, id, [first, second, third])
}

fn settle(f: &mut Fixture, id: ClientId) {
    for _ in 0..3 {
        f.niri_complete_animations();
        f.niri().update_render_elements(None);
        f.double_roundtrip(id);
    }
}

fn focus(f: &mut Fixture) -> Option<u64> {
    f.niri().layout.focus().map(|mapped| mapped.id().get())
}

fn aim(f: &mut Fixture) -> Option<u64> {
    let aim = f.niri().layout.overview_aim();
    aim.map(|mapped| mapped.id().get())
}

fn set_aim(f: &mut Fixture, id: u64) {
    let layout = &mut f.niri().layout;
    let mut windows = layout.windows().map(|(_, mapped)| mapped);
    let window = windows.find(|mapped| mapped.id().get() == id).unwrap();
    let window = window.window.clone();
    drop(windows);
    layout.set_overview_aim(Some(window));
}

/// The light, which is never at two places on the screen, and the opacity of the beam. Workspaces
/// out of sight are not updated, so what is lit there does not count.
#[track_caller]
fn light(f: &mut Fixture) -> (Light, f64) {
    f.niri().update_render_elements(None);
    let in_band = f.niri().window_mru_ui.has_light();
    let layout = &f.niri().layout;
    let mon = layout.monitors().next().unwrap();
    let tiles = mon.workspaces_with_render_geo();
    let tiles = tiles.flat_map(|(ws, _)| ws.tiles());
    let lit = tiles.filter(|tile| tile.focus_frame().is_lit());
    let lit: Vec<_> = lit.map(|tile| tile.window().id().get()).collect();
    let light = match (&lit[..], in_band) {
        ([], false) => Light::Nowhere,
        ([], true) => Light::Band,
        ([id], false) => Light::Window(*id),
        _ => panic!("light on {lit:?}, in the band: {in_band}"),
    };
    (light, mon.beam_opacity())
}

fn key(f: &mut Fixture, id: ClientId, code: u32, state: KeyState) {
    f.niri_state()
        .process_input_event(InputEvent::<TestInputBackend>::Keyboard {
            event: TestKeyboardKeyEvent {
                time: InputTime::from_micros(0),
                code: Keycode::new(code),
                state,
                count: 1,
            },
        });
    f.double_roundtrip(id);
}

fn tap(f: &mut Fixture, id: ClientId, code: u32) {
    key(f, id, code, KeyState::Pressed);
    key(f, id, code, KeyState::Released);
}

/// Super held, Tab tapped: the band is open with the window used before this one.
fn open_band(f: &mut Fixture, id: ClientId) {
    key(f, id, LWIN, KeyState::Pressed);
    tap(f, id, TAB);
    settle(f, id);
    assert!(f.niri().window_mru_ui.is_open());
}

#[test]
fn together_there_is_one_light() {
    let (mut f, id, [first, second, third]) = set_up(ALL_ON);
    assert_eq!(light(&mut f), (Light::Window(third), 1.));

    // The band over the desktop, and while it fades out.
    open_band(&mut f, id);
    assert_eq!(light(&mut f), (Light::Band, 0.25));
    tap(&mut f, id, ESC);
    key(&mut f, id, LWIN, KeyState::Released);
    assert_eq!(light(&mut f).0, Light::Band);
    settle(&mut f, id);
    assert_eq!(light(&mut f), (Light::Window(third), 1.));

    // The rows, on every step of the way in.
    f.niri().layout.open_overview();
    light(&mut f);
    settle(&mut f, id);
    assert_eq!(light(&mut f), (Light::Window(third), 1.));
    set_aim(&mut f, first);
    settle(&mut f, id);
    assert_eq!(light(&mut f), (Light::Window(first), 1.));

    // The band over the rows.
    open_band(&mut f, id);
    assert_eq!(light(&mut f), (Light::Band, 0.25));
    assert_eq!(aim(&mut f), Some(first));
    tap(&mut f, id, ESC);
    key(&mut f, id, LWIN, KeyState::Released);
    settle(&mut f, id);
    assert!(f.niri().layout.is_overview_open());
    assert_eq!(aim(&mut f), Some(first));
    assert_eq!(light(&mut f), (Light::Window(first), 1.));

    // A search, with and without a match.
    let find = |f: &mut Fixture, ids: Option<Vec<u64>>| {
        let layout = &mut f.niri().layout;
        let found = ids.map(|ids| -> HashSet<_> {
            let windows = layout.windows().map(|(_, mapped)| mapped);
            let windows = windows.filter(|mapped| ids.contains(&mapped.id().get()));
            windows.map(|mapped| mapped.window.clone()).collect()
        });
        layout.set_overview_search(found, Some("query"));
    };
    find(&mut f, Some(vec![second]));
    settle(&mut f, id);
    assert_eq!(light(&mut f), (Light::Window(second), 1.));
    find(&mut f, Some(vec![]));
    settle(&mut f, id);
    assert_eq!(light(&mut f), (Light::Nowhere, 0.));
    open_band(&mut f, id);
    assert_eq!(light(&mut f).0, Light::Band);
    tap(&mut f, id, ESC);
    key(&mut f, id, LWIN, KeyState::Released);
    settle(&mut f, id);
    find(&mut f, None);
    settle(&mut f, id);

    // And on every step of the way out.
    f.niri().layout.close_overview();
    light(&mut f);
    settle(&mut f, id);
    assert_eq!(light(&mut f), (Light::Window(third), 1.));
}

#[test]
fn together_a_choice_in_the_band_leaves_the_rows() {
    let (mut f, id, [first, second, _]) = set_up(ALL_ON);
    f.niri().layout.open_overview();
    set_aim(&mut f, first);
    settle(&mut f, id);

    // The last used windows, not the aim.
    open_band(&mut f, id);
    key(&mut f, id, LWIN, KeyState::Released);
    assert_eq!(focus(&mut f), Some(second));
    assert!(!f.niri().layout.is_overview_open());
    assert_eq!(light(&mut f).0, Light::Band);
    settle(&mut f, id);
    assert_eq!(light(&mut f), (Light::Window(second), 1.));

    // The vertical overview stays, as upstream.
    let config = ALL_ON.replace("rows {}", "rows { off; }");
    let (mut f, id, [_, second, _]) = set_up(&config);
    f.niri().layout.open_overview();
    settle(&mut f, id);
    open_band(&mut f, id);
    key(&mut f, id, LWIN, KeyState::Released);
    settle(&mut f, id);
    assert_eq!(focus(&mut f), Some(second));
    assert!(f.niri().layout.is_overview_open());
    assert_eq!(light(&mut f), (Light::Window(second), 1.));
}

#[test]
fn together_the_aim_waits_under_the_band() {
    let (mut f, id, [_, second, third]) = set_up(ALL_ON);
    open_band(&mut f, id);
    // Not by the keys: they are the ones of the band.
    f.niri().layout.open_overview();
    settle(&mut f, id);
    assert_eq!(light(&mut f), (Light::Band, 0.25));
    assert_eq!(aim(&mut f), Some(third));

    // The pointer chooses in the band and does not aim.
    f.niri_state().move_cursor(Point::from((960., 500.)));
    f.double_roundtrip(id);
    assert_eq!(aim(&mut f), Some(third));
    // The shell can.
    set_aim(&mut f, second);
    settle(&mut f, id);
    assert_eq!(aim(&mut f), Some(second));
    assert_eq!(light(&mut f), (Light::Band, 0.25));

    tap(&mut f, id, ESC);
    key(&mut f, id, LWIN, KeyState::Released);
    settle(&mut f, id);
    assert_eq!(aim(&mut f), Some(second));
    assert_eq!(light(&mut f), (Light::Window(second), 1.));
}

#[test]
fn egl_together_the_aimed_window_has_an_edge_under_the_band() {
    // A low band without a scrim, and only one color for the outlines.
    let config = ALL_ON
        .replace(
            "band {",
            "band { height 20; padding 0; scrim-color \"#00000000\";",
        )
        .replace(
            "rows {}",
            "backdrop-color \"#000000\"; rows { outline-color \"#00ff00\"; }",
        );
    let mut f = Fixture::with_config(Config::parse_mem(&config).unwrap());
    f.niri_state().backend.headless().add_renderer().unwrap();
    f.add_output(1, (1920, 1080));
    let id = f.add_client();
    let first = map_window(&mut f, id);
    map_window(&mut f, id);
    f.niri().layout.open_overview();
    set_aim(&mut f, first);
    settle(&mut f, id);

    // The pixel on the left edge of the aimed window, near its top.
    let mon = f.niri().layout.monitors().next().unwrap();
    let windows = mon.rows_windows();
    let (x, y) = (windows[0].rect.loc.x.round(), windows[0].rect.loc.y + 20.);
    let is_green = |f: &mut Fixture| {
        f.niri().update_render_elements(None);
        let output = f.niri_output(1);
        let State { backend, niri, .. } = f.niri_state();
        let render = |renderer: &mut GlesRenderer| {
            let ctx = RenderCtx {
                renderer,
                target: RenderTarget::Output,
                xray: None,
            };
            let elements = niri.render_to_vec(ctx, &output, false);
            let size = Size::from((1920, 1080));
            let (scale, transform) = (Scale::from(1.), Transform::Normal);
            let elements = elements.iter().rev();
            render_to_vec(renderer, size, scale, transform, Fourcc::Abgr8888, elements)
        };
        let pixels = backend.headless().with_primary_renderer(render).unwrap();
        let idx = (y as usize * 1920 + x as usize) * 4;
        pixels.unwrap()[idx..idx + 3] == [0, 255, 0]
    };
    // It has the frame instead.
    assert!(!is_green(&mut f));
    open_band(&mut f, id);
    assert!(is_green(&mut f));
}

#[test]
fn together_the_box_of_an_empty_workspace_gives_its_light_to_the_band() {
    let (mut f, id, _) = set_up(ALL_ON);
    f.niri().layout.switch_workspace_down();
    f.niri().layout.toggle_overview();
    settle(&mut f, id);
    let is_box_lit = |f: &mut Fixture| f.niri().layout.monitors().next().unwrap().is_box_lit();
    assert_eq!(light(&mut f).0, Light::Nowhere);
    assert!(is_box_lit(&mut f));

    open_band(&mut f, id);
    assert_eq!(light(&mut f).0, Light::Band);
    assert!(!is_box_lit(&mut f));

    tap(&mut f, id, ESC);
    settle(&mut f, id);
    assert_eq!(light(&mut f).0, Light::Nowhere);
    assert!(is_box_lit(&mut f));
}
