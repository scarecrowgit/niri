//! ashd: the frame around the focused window, its glow and the beam to it, as pixels.

use niri_config::Config;
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::utils::{Scale, Size, Transform};
use wayland_client::protocol::wl_surface::WlSurface;

use super::client::ClientId;
use super::*;
use crate::niri::State;
use crate::render_helpers::{render_to_vec, RenderCtx, RenderTarget};

/// What the shell writes for the desktop of the design: 1920 × 1080 with a rail of 64 on the left
/// and a bar of 52 at the bottom.
const DESIGN: &str = r##"
    hotkey-overlay { skip-at-startup; }
    // As for the windows with server-side decorations.
    window-rule { draw-border-with-background false; }
    layout {
        gaps 12
        background-color "#0A0A0A"
        struts { left 64; bottom 52; }
        focus-ring { off; }
        border { width 1; active-color "#222222"; inactive-color "#222222"; }
        focus-frame {
            width 1.5
            fade top=0.8 bottom=0.28
            glow { blur 18; spread 1; opacity 0.3; }
        }
        focus-beam { lane 5.5; }
    }
"##;

const SIZE: (u16, u16) = (1920, 1080);

/// The gray of the windows.
const WINDOW: u8 = 0x30;

fn map_window(f: &mut Fixture, id: ClientId, (width, height): (u16, u16)) -> WlSurface {
    let window = f.client(id).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(id);

    let window = f.client(id).window(&surface);
    window.attach_gray_buffer(WINDOW);
    window.set_size(width, height);
    window.ack_last_and_commit();
    f.double_roundtrip(id);
    surface
}

/// The strip of the design: two windows in the first column, the focus on the second column, and a
/// third one that goes off the screen.
fn set_up(config: &str) -> Fixture {
    let mut f = Fixture::with_config(Config::parse_mem(config).unwrap());
    f.niri_state().backend.headless().add_renderer().unwrap();
    f.add_output(1, SIZE);
    let id = f.add_client();
    map_window(&mut f, id, (447, 494));
    map_window(&mut f, id, (447, 494));
    f.niri().layout.consume_or_expel_window_left(None);
    map_window(&mut f, id, (908, 1002));
    map_window(&mut f, id, (601, 1002));
    f.niri_complete_animations();
    f.niri().layout.focus_column_first();
    f.niri_complete_animations();
    f.niri().layout.focus_right();
    settle(&mut f);
    f
}

fn settle(f: &mut Fixture) {
    for _ in 0..3 {
        f.niri_complete_animations();
        f.niri().update_render_elements(None);
    }
    f.niri_complete_animations();
    f.niri().update_render_elements(None);
    assert!(!f.niri().layout.are_animations_ongoing(None));
}

struct Picture(Vec<u8>);

impl Picture {
    fn at(&self, x: usize, y: usize) -> [u8; 3] {
        let idx = (y * usize::from(SIZE.0) + x) * 4;
        [self.0[idx], self.0[idx + 1], self.0[idx + 2]]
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

/// How many rectangles of the output are to be drawn again since the last call.
fn damage(f: &mut Fixture, tracker: &mut OutputDamageTracker) -> usize {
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
        let (damage, _) = tracker.damage_output(1, &elements).unwrap();
        damage.map_or(0, |damage| damage.len())
    };
    backend.headless().with_primary_renderer(render).unwrap()
}

#[test]
fn egl_light_has_the_colors_of_the_design() {
    let mut f = set_up(DESIGN);
    let picture = draw(&mut f);

    // Pixels of the picture of the design (Main.png).
    for (x, y, expected) in [
        // The frame: top, left, right.
        (900, 12, [72, 140, 187]),
        (537, 600, [71, 77, 129]),
        (1446, 600, [130, 71, 49]),
        // The glow above, to the left, to the right, and below.
        (900, 8, [19, 31, 38]),
        (900, 4, [18, 26, 33]),
        (530, 600, [22, 24, 36]),
        (1450, 600, [41, 26, 19]),
        (1458, 600, [29, 19, 16]),
        (1000, 1020, [25, 33, 26]),
        // The beam gets brighter on its way.
        (100, 6, [54, 54, 54]),
        (200, 6, [97, 97, 97]),
        (300, 6, [139, 139, 139]),
        (400, 6, [178, 178, 178]),
        (500, 6, [199, 199, 199]),
        // Its own glow.
        (300, 4, [22, 22, 22]),
        (300, 9, [20, 20, 20]),
    ] {
        let color = picture.at(x, y);
        let is_close = std::iter::zip(color, expected).all(|(a, b)| a.abs_diff(b) <= 6);
        assert!(is_close, "{color:?} instead of {expected:?} at {x}, {y}");
    }

    // The glow is under the other windows, and no light is over any of them.
    for (x, y) in [(523, 300), (523, 600), (1461, 600), (540, 600), (1444, 14)] {
        assert_eq!(picture.at(x, y), [WINDOW; 3], "{x}, {y}");
    }
    // The border of the others is there.
    assert_eq!(picture.at(76, 300), [0x22; 3]);
}

#[test]
fn egl_every_part_can_be_switched_off() {
    let all = draw(&mut set_up(DESIGN));
    let without = |name: &str, replacement: &str| {
        assert!(DESIGN.contains(name));
        let mut f = set_up(&DESIGN.replace(name, replacement));
        draw(&mut f)
    };
    let background = [0x0a; 3];
    // Something of the beam, of the glow, and of the frame.
    let (beam, glow, frame) = ((300, 6), (1000, 1020), (900, 12));

    let no_beam = without("focus-beam {", "focus-beam { off;");
    assert_eq!(no_beam.at(beam.0, beam.1), background);
    assert_eq!(no_beam.at(glow.0, glow.1), all.at(glow.0, glow.1));
    assert_eq!(no_beam.at(frame.0, frame.1), all.at(frame.0, frame.1));

    let no_glow = without("glow {", "glow { off;");
    assert_eq!(no_glow.at(beam.0, beam.1), all.at(beam.0, beam.1));
    assert_eq!(no_glow.at(glow.0, glow.1), background);
    assert_eq!(no_glow.at(frame.0, frame.1), all.at(frame.0, frame.1));

    // Without the frame the border is back.
    let no_frame = without("focus-frame {", "focus-frame { off;");
    assert_eq!(no_frame.at(beam.0, beam.1), all.at(beam.0, beam.1));
    assert_eq!(no_frame.at(glow.0, glow.1), background);
    assert_eq!(no_frame.at(frame.0, frame.1), [0x22; 3]);

    // One colour without a fade is a plain frame.
    let plain = without("fade top=0.8 bottom=0.28", r##"stop "#E0A458""##);
    for (x, y) in [(900, 12), (537, 600), (1446, 600), (1000, 1015)] {
        assert_eq!(plain.at(x, y), [0xe0, 0xa4, 0x58], "{x}, {y}");
    }
}

#[test]
fn egl_idle_light_has_no_damage() {
    let mut f = set_up(DESIGN);
    let mut tracker = OutputDamageTracker::new(
        (i32::from(SIZE.0), i32::from(SIZE.1)),
        Scale::from(1.),
        Transform::Normal,
    );
    assert_ne!(damage(&mut f, &mut tracker), 0);
    for _ in 0..3 {
        assert_eq!(damage(&mut f, &mut tracker), 0);
    }

    f.niri().layout.focus_left();
    assert_ne!(damage(&mut f, &mut tracker), 0);
    assert!(f.niri().layout.are_animations_ongoing(None));
    settle(&mut f);
    assert_ne!(damage(&mut f, &mut tracker), 0);
    assert_eq!(damage(&mut f, &mut tracker), 0);
}
