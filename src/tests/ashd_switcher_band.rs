//! ashd: the recent-windows switcher as a band (`recent-windows { band {} }`).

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
const DELETE: u32 = 111 + 8;

const SIZE: (u16, u16) = (1920, 1080);

/// The gray of the windows.
const WINDOW: u8 = 0x30;

/// The desktop of the design with its switcher.
const DESIGN: &str = r##"
    hotkey-overlay { skip-at-startup; }
    window-rule { draw-border-with-background false; }
    layout {
        gaps 12
        background-color "#0A0A0A"
        focus-ring { off; }
        border { width 1; active-color "#222222"; inactive-color "#222222"; }
        focus-frame { fade top=0.8 bottom=0.28; glow {}; }
        focus-beam {}
    }
    recent-windows {
        open-delay-ms 0
        previews { max-height 236; max-scale 1; }
        band {
            icon "M3 3h18v18H3z"
            key "Tab" "Next"
            key "Esc" "Stay here"
            frame { fade top=0.8 bottom=0.28; }
        }
    }
"##;

/// Without a renderer: that takes EGL, which there is not in the sandbox of a nix build. Tests that
/// draw add one, and their names start with `egl_`, which that build skips.
fn set_up(config: &str) -> (Fixture, ClientId) {
    let mut f = Fixture::with_config(Config::parse_mem(config).unwrap());
    f.add_output(1, SIZE);
    let id = f.add_client();
    for size in [(910, 1004), (449, 496)] {
        let window = f.client(id).create_window();
        let surface = window.surface.clone();
        window.commit();
        f.roundtrip(id);
        let window = f.client(id).window(&surface);
        window.attach_gray_buffer(WINDOW);
        window.set_size(size.0, size.1);
        window.ack_last_and_commit();
        f.double_roundtrip(id);
        f.niri_complete_animations();
    }
    settle(&mut f);
    (f, id)
}

fn settle(f: &mut Fixture) {
    for _ in 0..3 {
        f.niri_complete_animations();
        f.niri().update_render_elements(None);
    }
    f.niri_complete_animations();
    f.niri().update_render_elements(None);
}

fn key(f: &mut Fixture, id: ClientId, code: u32, pressed: bool) {
    let state = f.niri_state();
    state.process_input_event(InputEvent::<TestInputBackend>::Keyboard {
        event: TestKeyboardKeyEvent {
            time: InputTime::from_micros(0),
            code: Keycode::new(code),
            state: match pressed {
                true => KeyState::Pressed,
                false => KeyState::Released,
            },
            count: 1,
        },
    });
    f.double_roundtrip(id);
}

struct Picture(Vec<u8>);

impl Picture {
    fn at(&self, x: usize, y: usize) -> [u8; 3] {
        let idx = (y * usize::from(SIZE.0) + x) * 4;
        [self.0[idx], self.0[idx + 1], self.0[idx + 2]]
    }

    fn assert_close(&self, x: usize, y: usize, expected: [u8; 3]) {
        let color = self.at(x, y);
        let is_close = std::iter::zip(color, expected).all(|(a, b)| a.abs_diff(b) <= 4);
        assert!(is_close, "{color:?} instead of {expected:?} at {x}, {y}");
    }

    /// Whether anything in this rectangle is brighter than `level`.
    fn has_brighter(&self, (x, y): (usize, usize), (w, h): (usize, usize), level: u8) -> bool {
        let mut points = (y..y + h).flat_map(|y| (x..x + w).map(move |x| (x, y)));
        points.any(|(x, y)| self.at(x, y)[0] > level)
    }
}

fn draw(f: &mut Fixture) -> Picture {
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
        render_to_vec(
            renderer,
            Size::from((i32::from(SIZE.0), i32::from(SIZE.1))),
            Scale::from(1.),
            Transform::Normal,
            Fourcc::Abgr8888,
            elements.iter().rev(),
        )
    };
    let pixels = backend.headless().with_primary_renderer(render).unwrap();
    Picture(pixels.unwrap())
}

fn is_lit(f: &mut Fixture) -> bool {
    f.niri().update_render_elements(None);
    let mut workspaces = f.niri().layout.workspaces();
    workspaces.any(|(_, _, ws)| ws.tiles().any(|tile| tile.focus_frame().is_lit()))
}

fn beam_opacity(f: &mut Fixture) -> f64 {
    let mon = f.niri().layout.monitors().next().unwrap();
    mon.beam_opacity()
}

#[test]
fn egl_band_has_the_places_and_colors_of_the_design() {
    let (mut f, id) = set_up(DESIGN);
    f.niri_state().backend.headless().add_renderer().unwrap();
    key(&mut f, id, LWIN, true);
    key(&mut f, id, TAB, true);
    settle(&mut f);
    let picture = draw(&mut f);

    // The lines of the band and nothing above it but the desktop in the dark.
    for y in [340, 739] {
        assert_eq!(picture.at(40, y), [0x2e; 3], "{y}");
    }
    assert_eq!(picture.at(40, 341), [0x0a; 3]);
    assert_eq!(picture.at(40, 738), [0x0a; 3]);
    // 66 % of the scrim over a window.
    let dark = (0.66 * 10. + 0.34 * f64::from(WINDOW)).round() as u8;
    picture.assert_close(300, 200, [dark; 3]);

    // Two previews of 214 with a gap of 20, in the middle: at 736 and at 970, 236 high.
    let first = 736;
    let second = 970;
    assert_eq!(picture.at(first, 500), [0x2e; 3]);
    assert_eq!(picture.at(first + 1, 500), [WINDOW; 3]);
    assert_eq!(picture.at(first + 213, 500), [0x2e; 3]);
    assert_eq!(picture.at(first + 214, 500), [0x0a; 3]);
    assert_eq!(picture.at(first + 100, 380), [0x2e; 3]);
    assert_eq!(picture.at(first + 100, 615), [0x2e; 3]);

    // The second one is the choice. The pixels are the ones of the chosen window in the picture of
    // the design (Switcher.png), which is of the same size.
    picture.assert_close(second, 500, [77, 81, 137]);
    picture.assert_close(second + 480 - 376, 380, [69, 153, 170]);
    // No glow around it.
    assert_eq!(picture.at(second + 100, 372), [0x0a; 3]);
    assert_eq!(picture.at(second - 10, 500), [0x0a; 3]);

    // An icon under each, the one of the choice in white, and the keys.
    assert!(!picture.has_brighter((first, 632), (16, 20), 0x90));
    assert!(picture.has_brighter((first, 632), (16, 20), 0x60));
    assert!(picture.has_brighter((second, 632), (16, 20), 0xc0));
    assert!(picture.has_brighter((800, 692), (320, 20), 0x60));
    assert!(!picture.has_brighter((800, 660), (320, 30), 0x10));
}

#[test]
fn one_light_at_a_time() {
    let (mut f, id) = set_up(DESIGN);
    assert!(is_lit(&mut f));
    assert_eq!(beam_opacity(&mut f), 1.);

    key(&mut f, id, LWIN, true);
    key(&mut f, id, TAB, true);
    settle(&mut f);
    assert!(f.niri().window_mru_ui.has_light());
    assert!(!is_lit(&mut f));
    assert_eq!(beam_opacity(&mut f), 0.25);

    // Not while the switcher fades out either.
    key(&mut f, id, TAB, false);
    key(&mut f, id, LWIN, false);
    assert!(!f.niri().window_mru_ui.is_open());
    assert!(f.niri().window_mru_ui.has_light());
    assert!(!is_lit(&mut f));
    settle(&mut f);
    assert!(!f.niri().window_mru_ui.has_light());
    assert!(is_lit(&mut f));
    assert_eq!(beam_opacity(&mut f), 1.);
}

#[test]
fn a_quick_tap_does_not_put_the_light_out() {
    let config = DESIGN.replace("open-delay-ms 0", "open-delay-ms 150");
    let (mut f, id) = set_up(&config);
    key(&mut f, id, LWIN, true);
    key(&mut f, id, TAB, true);
    assert!(f.niri().window_mru_ui.is_open());
    assert!(is_lit(&mut f));
    key(&mut f, id, TAB, false);
    key(&mut f, id, LWIN, false);
    assert!(is_lit(&mut f));
}

#[test]
fn the_normal_switcher_leaves_the_light() {
    let config = DESIGN.replace("band {", "band { off;");
    let (mut f, id) = set_up(&config);
    key(&mut f, id, LWIN, true);
    key(&mut f, id, TAB, true);
    settle(&mut f);
    assert!(f.niri().window_mru_ui.is_open());
    assert!(is_lit(&mut f));
    // Its light is not one either without the frame.
    let config = DESIGN.replace("            frame {", "            frame { off;");
    let (mut f, id) = set_up(&config);
    key(&mut f, id, LWIN, true);
    key(&mut f, id, TAB, true);
    settle(&mut f);
    assert!(!f.niri().window_mru_ui.has_light());
    assert!(is_lit(&mut f));
}

#[test]
fn the_frame_rests() {
    let (mut f, id) = set_up(DESIGN);
    key(&mut f, id, LWIN, true);
    key(&mut f, id, TAB, true);
    f.niri().advance_animations();
    assert!(f.niri().window_mru_ui.are_animations_ongoing());
    settle(&mut f);
    assert!(!f.niri().window_mru_ui.are_animations_ongoing());
}

#[test]
fn delete_closes_the_choice_in_the_band_only() {
    for (config, closes) in [
        (DESIGN.to_owned(), true),
        (DESIGN.replace("band {", "band { off;"), false),
    ] {
        let (mut f, id) = set_up(&config);
        key(&mut f, id, LWIN, true);
        key(&mut f, id, TAB, true);
        settle(&mut f);
        key(&mut f, id, DELETE, true);
        key(&mut f, id, DELETE, false);
        let windows = f.client(id).state.windows.iter();
        let asked = windows.filter(|window| window.close_requested).count();
        assert_eq!(asked, usize::from(closes));
    }
}

#[test]
fn the_pointer_chooses_by_preview_and_title() {
    let (mut f, id) = set_up(DESIGN);
    key(&mut f, id, LWIN, true);
    key(&mut f, id, TAB, true);
    settle(&mut f);
    let ui = &mut f.niri().window_mru_ui;
    let second = ui.current_window_id();
    let first = ui.pointer_motion(Point::from((740., 400.)));
    assert!(first.is_some() && first != second);
    // On the title.
    assert_eq!(ui.pointer_motion(Point::from((980., 640.))), second);
    assert_eq!(ui.pointer_motion(Point::from((740., 651.))), first);
    // Between them, above, and on the keys.
    for pos in [(960., 500.), (740., 375.), (960., 700.)] {
        assert_eq!(ui.pointer_motion(Point::from(pos)), None, "{pos:?}");
    }
}

#[test]
fn a_row_that_fits_is_in_the_middle_and_a_longer_one_scrolls() {
    let (mut f, id) = set_up(DESIGN);
    // Seven more of 214 and 20 between them: 2 + 5 fit in 1920 - 40, 2 + 7 do not.
    let open = |f: &mut Fixture, count: usize| {
        for _ in 0..count {
            let window = f.client(id).create_window();
            let surface = window.surface.clone();
            window.commit();
            f.roundtrip(id);
            let window = f.client(id).window(&surface);
            window.attach_gray_buffer(WINDOW);
            window.set_size(910, 1004);
            window.ack_last_and_commit();
            f.double_roundtrip(id);
        }
        settle(f);
    };
    // Where the first preview starts: the first place where the pointer chooses something.
    let first_x = |f: &mut Fixture, id: ClientId| {
        key(f, id, LWIN, true);
        key(f, id, TAB, true);
        settle(f);
        let ui = &mut f.niri().window_mru_ui;
        let mut places = (0..1920).map(|x| Point::from((f64::from(x) + 0.5, 500.)));
        let x = places.position(|pos| ui.pointer_motion(pos).is_some());
        key(f, id, TAB, false);
        key(f, id, LWIN, false);
        settle(f);
        x.unwrap()
    };
    open(&mut f, 5);
    let width = 7 * 214 + 6 * 20;
    assert_eq!(first_x(&mut f, id), (1920 - width) / 2);
    open(&mut f, 2);
    // The first one is at the side with room for a part of a previous one.
    assert_eq!(first_x(&mut f, id), 96 + 20);
}
