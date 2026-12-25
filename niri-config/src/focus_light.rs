//! ashd: light on the focused window: a frame of several colours with a glow, and a beam that runs
//! to it through the gaps.
//!
//! All of it is off unless its block is present:
//!
//! ```kdl
//! layout {
//!     focus-frame {
//!         width 1.5
//!         angle 100
//!         stop "#9B87F5" at=0
//!         stop "#5B9DFF" at=0.26
//!         stop "#4FD1B5" at=0.5
//!         stop "#F2C14E" at=0.75
//!         stop "#FF6B5B" at=1
//!         fade top=0.8 bottom=0.28
//!         light-up { duration-ms 520; curve "cubic-bezier" 0.16 1 0.3 1; }
//!
//!         glow {
//!             blur 18
//!             spread 1
//!             opacity 0.3
//!             light-up { duration-ms 700; curve "cubic-bezier" 0.16 1 0.3 1; }
//!         }
//!     }
//!
//!     focus-beam {
//!         color "#FFFFFF"
//!         width 1.25
//!         opacity 0.75
//!         glow width=5 blur=3 opacity=0.16
//!         from "screen"
//!         lane 5.5
//!         bend 3
//!         ramp 0.85
//!         dim 0.25
//!         travel { duration-ms 420; curve "cubic-bezier" 0.22 1 0.36 1; }
//!         fade { duration-ms 280; curve "cubic-bezier" 0.22 1 0.36 1; }
//!     }
//! }
//! ```

use knuffel::errors::DecodeError;

use crate::animations::{Animation, Curve, EasingParams, Kind};
use crate::appearance::Color;
use crate::utils::MergeWith;
use crate::FloatOrInt;

/// The most colours that a frame can have.
pub const MAX_STOPS: usize = 8;

const fn ease(duration_ms: u32, curve: (f64, f64, f64, f64)) -> Animation {
    Animation {
        off: false,
        kind: Kind::Easing(EasingParams {
            duration_ms,
            curve: Curve::CubicBezier(curve.0, curve.1, curve.2, curve.3),
        }),
    }
}

/// The curve for light that comes on.
const LIGHT: (f64, f64, f64, f64) = (0.16, 1., 0.3, 1.);
/// The curve for what moves.
const MOVE: (f64, f64, f64, f64) = (0.22, 1., 0.36, 1.);

/// An animation with a default of its own for the values that the config leaves out.
macro_rules! animation {
    ($name:ident, $duration:literal, $curve:expr) => {
        #[derive(Debug, Clone, Copy, PartialEq)]
        pub struct $name(pub Animation);

        impl Default for $name {
            fn default() -> Self {
                Self(ease($duration, $curve))
            }
        }

        impl<S: knuffel::traits::ErrorSpan> knuffel::Decode<S> for $name {
            fn decode_node(
                node: &knuffel::ast::SpannedNode<S>,
                ctx: &mut knuffel::decode::Context<S>,
            ) -> Result<Self, DecodeError<S>> {
                let default = Self::default().0;
                Animation::decode_node(node, ctx, default, |_, _| Ok(false)).map(Self)
            }
        }
    };
}

animation!(FrameLightUpAnim, 520, LIGHT);
animation!(GlowLightUpAnim, 700, LIGHT);
animation!(BeamTravelAnim, 420, MOVE);
animation!(BeamFadeAnim, 280, MOVE);

/// A colour of the frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradientStop {
    pub color: Color,
    /// Where on the gradient line, from 0 to 1.
    pub at: f64,
}

/// Final config of the frame around the focused window.
#[derive(Debug, Clone, PartialEq)]
pub struct FocusFrame {
    pub off: bool,
    /// Width in logical pixels of the screen, at any zoom. Not rounded to whole pixels.
    pub width: f64,
    /// Direction of the gradient in degrees, as in CSS: 0 is up, 90 is to the right.
    pub angle: f64,
    /// From 1 to [`MAX_STOPS`] colours, in the order of the gradient.
    pub stops: Vec<GradientStop>,
    /// Opacity at the top edge and at the bottom edge.
    pub fade: (f64, f64),
    /// The frame appears from the left to the right.
    pub light_up: FrameLightUpAnim,
    pub glow: FocusGlow,
}

/// The glow of the [`FocusFrame`], in its colours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FocusGlow {
    pub off: bool,
    /// Standard deviation of the blur in logical pixels, as in CSS `filter: blur()`.
    pub blur: f64,
    /// How much larger than the window the blurred rectangle is on every side.
    pub spread: f64,
    pub opacity: f64,
    pub light_up: GlowLightUpAnim,
}

impl Default for FocusFrame {
    fn default() -> Self {
        let stops = [
            ((0x9b, 0x87, 0xf5), 0.),
            ((0x5b, 0x9d, 0xff), 0.26),
            ((0x4f, 0xd1, 0xb5), 0.5),
            ((0xf2, 0xc1, 0x4e), 0.75),
            ((0xff, 0x6b, 0x5b), 1.),
        ];
        Self {
            off: true,
            width: 1.5,
            angle: 100.,
            stops: stops
                .map(|((r, g, b), at)| GradientStop {
                    color: Color::from_rgba8_unpremul(r, g, b, 0xff),
                    at,
                })
                .to_vec(),
            fade: (1., 1.),
            light_up: FrameLightUpAnim::default(),
            glow: FocusGlow::default(),
        }
    }
}

impl Default for FocusGlow {
    fn default() -> Self {
        Self {
            off: true,
            blur: 18.,
            spread: 1.,
            opacity: 0.3,
            light_up: GlowLightUpAnim::default(),
        }
    }
}

/// One `focus-frame {}` section as parsed from the config.
#[derive(knuffel::Decode, Debug, Default, Clone, PartialEq)]
pub struct FocusFramePart {
    #[knuffel(child)]
    pub off: bool,
    #[knuffel(child)]
    pub on: bool,
    #[knuffel(child, unwrap(argument))]
    pub width: Option<FloatOrInt<0, 1024>>,
    #[knuffel(child, unwrap(argument))]
    pub angle: Option<FloatOrInt<-360, 360>>,
    #[knuffel(children(name = "stop"))]
    pub stops: Vec<GradientStopPart>,
    #[knuffel(child)]
    pub fade: Option<FadePart>,
    #[knuffel(child)]
    pub light_up: Option<FrameLightUpAnim>,
    #[knuffel(child)]
    pub glow: Option<FocusGlowPart>,
}

#[derive(knuffel::Decode, Debug, Clone, Copy, PartialEq)]
pub struct GradientStopPart {
    #[knuffel(argument, str)]
    pub color: Color,
    /// Without it the colours are spread evenly.
    #[knuffel(property)]
    pub at: Option<FloatOrInt<0, 1>>,
}

#[derive(knuffel::Decode, Debug, Clone, Copy, PartialEq)]
pub struct FadePart {
    #[knuffel(property)]
    pub top: Option<FloatOrInt<0, 1>>,
    #[knuffel(property)]
    pub bottom: Option<FloatOrInt<0, 1>>,
}

/// One `glow {}` section in a `focus-frame {}` as parsed from the config.
#[derive(knuffel::Decode, Debug, Default, Clone, Copy, PartialEq)]
pub struct FocusGlowPart {
    #[knuffel(child)]
    pub off: bool,
    #[knuffel(child)]
    pub on: bool,
    #[knuffel(child, unwrap(argument))]
    pub blur: Option<FloatOrInt<0, 256>>,
    #[knuffel(child, unwrap(argument))]
    pub spread: Option<FloatOrInt<0, 1024>>,
    #[knuffel(child, unwrap(argument))]
    pub opacity: Option<FloatOrInt<0, 1>>,
    #[knuffel(child)]
    pub light_up: Option<GlowLightUpAnim>,
}

/// The stops with their places filled in; none comes before the previous one.
fn resolve_stops(parts: &[GradientStopPart]) -> Vec<GradientStop> {
    if parts.len() > MAX_STOPS {
        warn!("focus-frame has more than {MAX_STOPS} stops, the last ones are ignored");
    }
    let parts = &parts[..parts.len().min(MAX_STOPS)];
    let last = parts.len().saturating_sub(1).max(1);
    let mut min = 0.;
    let stops = parts.iter().enumerate().map(|(idx, part)| {
        let at = part.at.map_or(idx as f64 / last as f64, |at| at.0);
        min = f64::max(min, at);
        GradientStop {
            color: part.color,
            at: min,
        }
    });
    stops.collect()
}

impl MergeWith<FocusFramePart> for FocusFrame {
    fn merge_with(&mut self, part: &FocusFramePart) {
        // The presence of a block turns it on, unless it says `off`.
        self.off = part.off && !part.on;

        merge!((self, part), width, angle, glow);
        merge_clone!((self, part), light_up);

        if !part.stops.is_empty() {
            self.stops = resolve_stops(&part.stops);
        }
        if let Some(fade) = part.fade {
            self.fade.0 = fade.top.map_or(self.fade.0, |x| x.0);
            self.fade.1 = fade.bottom.map_or(self.fade.1, |x| x.0);
        }
    }
}

impl MergeWith<FocusGlowPart> for FocusGlow {
    fn merge_with(&mut self, part: &FocusGlowPart) {
        self.off = part.off && !part.on;

        merge!((self, part), blur, spread, opacity);
        merge_clone!((self, part), light_up);
    }
}

/// Where the beam comes in.
#[derive(knuffel::DecodeScalar, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum BeamFrom {
    /// At the left edge of the output, under the panels of the shell.
    #[default]
    Screen,
    /// At the left edge of the working area. In the overview this is the left edge of the output.
    WorkingArea,
}

/// Final config of the beam of light to the focused window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FocusBeam {
    pub off: bool,
    pub color: Color,
    /// Widths and distances are logical pixels of the screen, at any zoom.
    pub width: f64,
    pub opacity: f64,
    pub glow: BeamGlow,
    pub from: BeamFrom,
    /// How far above the windows the beam runs; `None` is the middle of the gap.
    pub lane: Option<f64>,
    /// Radius of its bends.
    pub bend: f64,
    /// The share of the way over which it goes from nothing to its full brightness.
    pub ramp: f64,
    /// Its opacity is multiplied with this while a surface of the shell has the keyboard.
    pub dim: f64,
    pub travel: BeamTravelAnim,
    pub fade: BeamFadeAnim,
}

/// The softer and wider line around the beam.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeamGlow {
    pub width: f64,
    /// Standard deviation of the blur.
    pub blur: f64,
    pub opacity: f64,
}

impl Default for FocusBeam {
    fn default() -> Self {
        Self {
            off: true,
            color: Color::from_rgba8_unpremul(0xff, 0xff, 0xff, 0xff),
            width: 1.25,
            opacity: 0.75,
            glow: BeamGlow {
                width: 5.,
                blur: 3.,
                opacity: 0.16,
            },
            from: BeamFrom::Screen,
            lane: None,
            bend: 3.,
            ramp: 0.85,
            dim: 0.25,
            travel: BeamTravelAnim::default(),
            fade: BeamFadeAnim::default(),
        }
    }
}

/// One `focus-beam {}` section as parsed from the config.
#[derive(knuffel::Decode, Debug, Default, Clone, Copy, PartialEq)]
pub struct FocusBeamPart {
    #[knuffel(child)]
    pub off: bool,
    #[knuffel(child)]
    pub on: bool,
    #[knuffel(child)]
    pub color: Option<Color>,
    #[knuffel(child, unwrap(argument))]
    pub width: Option<FloatOrInt<0, 1024>>,
    #[knuffel(child, unwrap(argument))]
    pub opacity: Option<FloatOrInt<0, 1>>,
    #[knuffel(child)]
    pub glow: Option<BeamGlowPart>,
    #[knuffel(child, unwrap(argument))]
    pub from: Option<BeamFrom>,
    #[knuffel(child, unwrap(argument))]
    pub lane: Option<FloatOrInt<0, 1024>>,
    #[knuffel(child, unwrap(argument))]
    pub bend: Option<FloatOrInt<0, 1024>>,
    #[knuffel(child, unwrap(argument))]
    pub ramp: Option<FloatOrInt<0, 1>>,
    #[knuffel(child, unwrap(argument))]
    pub dim: Option<FloatOrInt<0, 1>>,
    #[knuffel(child)]
    pub travel: Option<BeamTravelAnim>,
    #[knuffel(child)]
    pub fade: Option<BeamFadeAnim>,
}

#[derive(knuffel::Decode, Debug, Clone, Copy, PartialEq)]
pub struct BeamGlowPart {
    #[knuffel(property)]
    pub width: Option<FloatOrInt<0, 1024>>,
    #[knuffel(property)]
    pub blur: Option<FloatOrInt<0, 256>>,
    #[knuffel(property)]
    pub opacity: Option<FloatOrInt<0, 1>>,
}

impl MergeWith<FocusBeamPart> for FocusBeam {
    fn merge_with(&mut self, part: &FocusBeamPart) {
        self.off = part.off && !part.on;

        merge!((self, part), width, opacity, glow, bend, ramp, dim);
        merge_clone!((self, part), color, from, travel, fade);

        if let Some(x) = part.lane {
            self.lane = Some(x.0);
        }
    }
}

impl MergeWith<BeamGlowPart> for BeamGlow {
    fn merge_with(&mut self, part: &BeamGlowPart) {
        merge!((self, part), width, blur, opacity);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Config;

    fn layout(text: &str) -> crate::Layout {
        Config::parse_mem(&format!("layout {{\n{text}\n}}"))
            .unwrap()
            .layout
    }

    #[test]
    fn off_by_default() {
        let layout = Config::parse_mem("").unwrap().layout;
        assert!(layout.focus_frame.off);
        assert!(layout.focus_frame.glow.off);
        assert!(layout.focus_beam.off);
        assert_eq!(layout.focus_frame, FocusFrame::default());
        assert_eq!(layout.focus_beam, FocusBeam::default());
    }

    #[test]
    fn every_part_has_its_own_switch() {
        let frame = layout("focus-frame {}");
        assert!(!frame.focus_frame.off && frame.focus_frame.glow.off && frame.focus_beam.off);
        let glow = layout("focus-frame { glow {}; }");
        assert!(!glow.focus_frame.off && !glow.focus_frame.glow.off);
        let beam = layout("focus-beam {}");
        assert!(!beam.focus_beam.off && beam.focus_frame.off);

        let off = layout("focus-frame { off; glow { off; }; }\nfocus-beam { off; }");
        assert!(off.focus_frame.off && off.focus_frame.glow.off && off.focus_beam.off);
    }

    #[test]
    fn parses_everything() {
        let layout = layout(
            r##"
            focus-frame {
                width 2
                angle 45
                stop "#ff0000" at=0.1
                stop "#00ff00" at=0.6
                stop "#0000ff" at=0.4
                fade top=0.8 bottom=0.28
                light-up { duration-ms 100; }
                glow {
                    blur 9
                    spread 2.5
                    opacity 0.5
                    light-up { off; }
                }
            }
            focus-beam {
                color "#00ff00"
                width 2
                opacity 0.5
                glow width=7 blur=4 opacity=0.2
                from "working-area"
                lane 4
                bend 8
                ramp 0
                dim 0
                travel { duration-ms 200; curve "linear"; }
                fade { off; }
            }
            "##,
        );

        let frame = layout.focus_frame;
        assert_eq!(
            (frame.width, frame.angle, frame.fade),
            (2., 45., (0.8, 0.28))
        );
        // A stop does not come before the previous one, as in CSS.
        let at: Vec<f64> = frame.stops.iter().map(|stop| stop.at).collect();
        assert_eq!(at, [0.1, 0.6, 0.6]);
        assert_eq!(
            frame.stops[2].color,
            Color::from_rgba8_unpremul(0, 0, 0xff, 0xff)
        );
        // The rest of an animation is the default of that animation.
        assert_eq!(frame.light_up.0, ease(100, LIGHT));
        assert_eq!(
            (frame.glow.blur, frame.glow.spread, frame.glow.opacity),
            (9., 2.5, 0.5)
        );
        assert!(frame.glow.light_up.0.off);

        let beam = layout.focus_beam;
        assert_eq!(beam.color, Color::from_rgba8_unpremul(0, 0xff, 0, 0xff));
        assert_eq!((beam.width, beam.opacity), (2., 0.5));
        assert_eq!(
            beam.glow,
            BeamGlow {
                width: 7.,
                blur: 4.,
                opacity: 0.2
            }
        );
        assert_eq!(beam.from, BeamFrom::WorkingArea);
        assert_eq!(beam.lane, Some(4.));
        assert_eq!((beam.bend, beam.ramp, beam.dim), (8., 0., 0.));
        assert_eq!(
            beam.travel.0.kind,
            Kind::Easing(EasingParams {
                duration_ms: 200,
                curve: Curve::Linear
            })
        );
        assert!(beam.fade.0.off);
    }

    #[test]
    fn stops_without_a_place_are_spread_evenly() {
        let at = |text: &str| -> Vec<f64> {
            let frame = layout(&format!("focus-frame {{\n{text}\n}}")).focus_frame;
            frame.stops.iter().map(|stop| stop.at).collect()
        };
        assert_eq!(at(r##"stop "#fff""##), [0.]);
        assert_eq!(
            at(r##"stop "#fff"; stop "#000"; stop "#f00""##),
            [0., 0.5, 1.]
        );
        assert_eq!(at(&"stop \"#fff\";".repeat(9)).len(), MAX_STOPS);
        // The five colours stay if the config has none.
        assert_eq!(at("width 2"), [0., 0.26, 0.5, 0.75, 1.]);
    }

    #[test]
    fn blocks_merge() {
        // A theme, then something for one output.
        let config = Config::parse_mem(
            r##"
            layout {
                focus-frame { width 3; stop "#fff"; glow { blur 5; }; }
                focus-beam { lane 5.5; }
            }
            output "eDP-1" {
                layout {
                    focus-frame { fade bottom=0.5; glow { opacity 0.1; }; }
                    focus-beam { off; }
                }
            }
            "##,
        )
        .unwrap();
        let mut layout = config.layout;
        layout.merge_with(config.outputs.0[0].layout.as_ref().unwrap());

        assert_eq!(layout.focus_frame.width, 3.);
        assert_eq!(layout.focus_frame.stops.len(), 1);
        assert_eq!(layout.focus_frame.fade, (1., 0.5));
        assert!(!layout.focus_frame.glow.off);
        assert_eq!(layout.focus_frame.glow.blur, 5.);
        assert_eq!(layout.focus_frame.glow.opacity, 0.1);
        assert!(layout.focus_beam.off);
        assert_eq!(layout.focus_beam.lane, Some(5.5));
    }
}
