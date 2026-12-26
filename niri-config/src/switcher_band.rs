//! ashd: the recent-windows switcher as a band across the screen (`recent-windows { band {} }`):
//! previews of one height, an icon and the title under each, and a row of key hints.
//!
//! Off unless the block is present:
//!
//! ```kdl
//! recent-windows {
//!     previews { max-height 236; max-scale 1; }
//!     band {
//!         height 400
//!         padding 40
//!         gap 20
//!         background-color "#0A0A0A"
//!         line-color "#2E2E2E"
//!         line-width 1
//!         scrim-color "#0A0A0AA8"
//!         font "Geist"
//!         key-font "Geist Mono"
//!         text-color "#808080"
//!         active-text-color "#FFFFFF"
//!         key-radius 5
//!         icon-cap "round"
//!         icon-join "round"
//!         icon "M5 4h14a2 2 0 0 1 2 2v12a2 2 0 0 1 -2 2h-14z" app-id="^kitty$"
//!         icon "M3 5h18v14h-18z"
//!         key "Tab" "Next"
//!         frame { fade top=0.8 bottom=0.28; }
//!     }
//! }
//! ```

use std::f64::consts::{PI, TAU};
use std::str::FromStr;

use miette::miette;

use crate::appearance::Color;
use crate::focus_light::{FocusFrame, FocusFramePart};
use crate::icon_stroke::{IconCap, IconJoin, IconStroke};
use crate::utils::{MergeWith, RegexEq};
use crate::FloatOrInt;

/// Final config of the band.
#[derive(Debug, Clone, PartialEq)]
pub struct SwitcherBand {
    pub off: bool,
    /// Height of the band with its lines, in the middle of the screen.
    pub height: f64,
    /// From the top of the band to the previews.
    pub padding: f64,
    /// Between the previews.
    pub gap: f64,
    pub background_color: Color,
    /// The lines at the top and at the bottom, and around the previews.
    pub line_color: Color,
    pub line_width: f64,
    /// Over everything else on all outputs.
    pub scrim_color: Color,
    /// Font family of the titles and the names of the keys' actions, and of the keys.
    pub font: String,
    pub key_font: String,
    pub text_color: Color,
    /// The title of the chosen window.
    pub active_text_color: Color,
    /// Of the corners of the frame around a key.
    pub key_radius: f64,
    /// Of the icons that have none of their own.
    pub icon_cap: IconCap,
    pub icon_join: IconJoin,
    pub icons: Vec<BandIcon>,
    pub keys: Vec<BandKey>,
    /// Around the chosen window.
    pub frame: FocusFrame,
}

impl Default for SwitcherBand {
    fn default() -> Self {
        Self {
            off: true,
            height: 400.,
            padding: 40.,
            gap: 20.,
            background_color: Color::from_rgba8_unpremul(0x0a, 0x0a, 0x0a, 0xff),
            line_color: Color::from_rgba8_unpremul(0x2e, 0x2e, 0x2e, 0xff),
            line_width: 1.,
            scrim_color: Color::from_rgba8_unpremul(0x0a, 0x0a, 0x0a, 0xa8),
            font: String::from("sans"),
            key_font: String::from("monospace"),
            text_color: Color::from_rgba8_unpremul(0x80, 0x80, 0x80, 0xff),
            active_text_color: Color::from_rgba8_unpremul(0xff, 0xff, 0xff, 0xff),
            key_radius: 5.,
            icon_cap: IconCap::Round,
            icon_join: IconJoin::Round,
            icons: Vec::new(),
            keys: Vec::new(),
            frame: FocusFrame::default(),
        }
    }
}

impl SwitcherBand {
    /// The icon for windows of this app, or the one for all others, and how it is drawn.
    pub fn icon(&self, app_id: Option<&str>) -> Option<(&IconPath, IconStroke)> {
        let is_for_app = |icon: &&BandIcon| {
            let regex = icon.app_id.as_ref();
            regex.is_some_and(|regex| app_id.is_some_and(|id| regex.0.is_match(id)))
        };
        let icon = self.icons.iter().find(is_for_app);
        let icon = icon.or_else(|| self.icons.iter().find(|icon| icon.app_id.is_none()));
        let stroke = IconStroke {
            cap: self.icon_cap,
            join: self.icon_join,
        };
        icon.map(|icon| (&icon.path, stroke.or_own(icon.cap, icon.join)))
    }
}

/// One `band {}` section as parsed from the config.
#[derive(knuffel::Decode, Debug, Default, Clone, PartialEq)]
pub struct SwitcherBandPart {
    #[knuffel(child)]
    pub off: bool,
    #[knuffel(child)]
    pub on: bool,
    #[knuffel(child, unwrap(argument))]
    pub height: Option<FloatOrInt<1, 65535>>,
    #[knuffel(child, unwrap(argument))]
    pub padding: Option<FloatOrInt<0, 65535>>,
    #[knuffel(child, unwrap(argument))]
    pub gap: Option<FloatOrInt<0, 65535>>,
    #[knuffel(child)]
    pub background_color: Option<Color>,
    #[knuffel(child)]
    pub line_color: Option<Color>,
    #[knuffel(child, unwrap(argument))]
    pub line_width: Option<FloatOrInt<0, 1024>>,
    #[knuffel(child)]
    pub scrim_color: Option<Color>,
    #[knuffel(child, unwrap(argument))]
    pub font: Option<String>,
    #[knuffel(child, unwrap(argument))]
    pub key_font: Option<String>,
    #[knuffel(child)]
    pub text_color: Option<Color>,
    #[knuffel(child)]
    pub active_text_color: Option<Color>,
    #[knuffel(child, unwrap(argument))]
    pub key_radius: Option<FloatOrInt<0, 1024>>,
    #[knuffel(child, unwrap(argument))]
    pub icon_cap: Option<IconCap>,
    #[knuffel(child, unwrap(argument))]
    pub icon_join: Option<IconJoin>,
    #[knuffel(children(name = "icon"))]
    pub icons: Vec<BandIcon>,
    #[knuffel(children(name = "key"))]
    pub keys: Vec<BandKey>,
    #[knuffel(child)]
    pub frame: Option<FocusFramePart>,
}

impl MergeWith<SwitcherBandPart> for SwitcherBand {
    fn merge_with(&mut self, part: &SwitcherBandPart) {
        // The presence of the block turns it on, unless it says `off`.
        self.off = part.off && !part.on;

        merge!((self, part), height, padding, gap, line_width, frame);
        merge!((self, part), key_radius);
        merge_clone!(
            (self, part),
            background_color,
            line_color,
            scrim_color,
            font,
            key_font,
            text_color,
            active_text_color,
            icon_cap,
            icon_join,
        );

        // Those of a later block come first, so that they can replace earlier ones, as in the
        // overview in rows. The keys are a row of their own.
        self.icons.splice(0..0, part.icons.iter().cloned());
        if !part.keys.is_empty() {
            self.keys.clone_from(&part.keys);
        }
    }
}

/// An icon for the windows whose app id matches the regular expression, or without `app-id` for the
/// ones that have none.
#[derive(knuffel::Decode, Debug, Clone, PartialEq)]
pub struct BandIcon {
    #[knuffel(argument, str)]
    pub path: IconPath,
    #[knuffel(property, str)]
    pub app_id: Option<RegexEq>,
    #[knuffel(property)]
    pub cap: Option<IconCap>,
    #[knuffel(property)]
    pub join: Option<IconJoin>,
}

/// A hint: a key and what it does.
#[derive(knuffel::Decode, Debug, Clone, PartialEq)]
pub struct BandKey {
    #[knuffel(argument)]
    pub key: String,
    #[knuffel(argument)]
    pub label: String,
}

/// A step of an [`IconPath`], in absolute coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathStep {
    Move(f64, f64),
    Line(f64, f64),
    Curve([f64; 6]),
    Close,
}

/// The outline of an icon in a box of 24 × 24: the path data of an SVG (its `d`).
#[derive(Debug, Clone, PartialEq)]
pub struct IconPath(pub Vec<PathStep>);

/// Reads the numbers and flags of path data.
struct PathReader<'a> {
    rest: &'a str,
}

impl PathReader<'_> {
    fn skip(&mut self) {
        let is_separator = |c: char| c.is_ascii_whitespace() || c == ',';
        self.rest = self.rest.trim_start_matches(is_separator);
    }

    /// The next letter, if it is one.
    fn command(&mut self) -> Option<char> {
        self.skip();
        let command = self.rest.chars().next()?;
        command.is_ascii_alphabetic().then(|| {
            self.rest = &self.rest[1..];
            command
        })
    }

    fn is_at_end(&mut self) -> bool {
        self.skip();
        self.rest.is_empty()
    }

    fn number(&mut self) -> Option<f64> {
        self.skip();
        let mut end = 0;
        let (mut has_dot, mut has_exponent) = (false, false);
        let mut previous = None;
        for c in self.rest.chars() {
            let fits = match c {
                '0'..='9' => true,
                '+' | '-' => matches!(previous, None | Some('e' | 'E')),
                '.' => !std::mem::replace(&mut has_dot, true) && !has_exponent,
                'e' | 'E' => previous.is_some() && !std::mem::replace(&mut has_exponent, true),
                _ => false,
            };
            if !fits {
                break;
            }
            previous = Some(c);
            end += 1;
        }
        let number: f64 = self.rest[..end].parse().ok()?;
        self.rest = &self.rest[end..];
        number.is_finite().then_some(number)
    }

    fn numbers<const N: usize>(&mut self) -> Option<[f64; N]> {
        let mut numbers = [0.; N];
        for number in &mut numbers {
            *number = self.number()?;
        }
        Some(numbers)
    }

    /// `0` or `1`, which need no separator after them.
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let flag = match self.rest.as_bytes().first()? {
            b'0' => false,
            b'1' => true,
            _ => return None,
        };
        self.rest = &self.rest[1..];
        Some(flag)
    }
}

/// Curves for an arc of an SVG path: see "Elliptical arc implementation notes" in its
/// specification.
#[allow(clippy::too_many_arguments)]
fn arc(
    steps: &mut Vec<PathStep>,
    (x0, y0): (f64, f64),
    (rx, ry): (f64, f64),
    angle: f64,
    is_large: bool,
    is_clockwise: bool,
    (x, y): (f64, f64),
) {
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if (x0, y0) == (x, y) {
        return;
    }
    if rx == 0. || ry == 0. {
        steps.push(PathStep::Line(x, y));
        return;
    }

    let (sin, cos) = angle.to_radians().sin_cos();
    let (dx, dy) = ((x0 - x) / 2., (y0 - y) / 2.);
    let (x1, y1) = (cos * dx + sin * dy, cos * dy - sin * dx);

    // Too small for the distance: just large enough.
    let size = (x1 / rx).powi(2) + (y1 / ry).powi(2);
    if size > 1. {
        rx *= size.sqrt();
        ry *= size.sqrt();
    }

    let below = (rx * y1).powi(2) + (ry * x1).powi(2);
    let factor = (((rx * ry).powi(2) - below) / below).max(0.).sqrt();
    let factor = if is_large == is_clockwise {
        -factor
    } else {
        factor
    };
    let (cx1, cy1) = (factor * rx * y1 / ry, -factor * ry * x1 / rx);
    let cx = cos * cx1 - sin * cy1 + (x0 + x) / 2.;
    let cy = sin * cx1 + cos * cy1 + (y0 + y) / 2.;

    let start = ((y1 - cy1) / ry).atan2((x1 - cx1) / rx);
    let end = ((-y1 - cy1) / ry).atan2((-x1 - cx1) / rx);
    let mut sweep = (end - start).rem_euclid(TAU);
    if !is_clockwise && sweep > 0. {
        sweep -= TAU;
    }

    let count = (sweep.abs() / (PI / 2.) - 1e-9).ceil().max(1.);
    let step = sweep / count;
    let reach = 4. / 3. * (step / 4.).tan();
    let on_ellipse = |px: f64, py: f64| {
        let (px, py) = (px * rx, py * ry);
        (cx + cos * px - sin * py, cy + sin * px + cos * py)
    };
    for idx in 0..count as usize {
        let (sin0, cos0) = (start + step * idx as f64).sin_cos();
        let (sin1, cos1) = (start + step * (idx + 1) as f64).sin_cos();
        let a = on_ellipse(cos0 - reach * sin0, sin0 + reach * cos0);
        let b = on_ellipse(cos1 + reach * sin1, sin1 - reach * cos1);
        let to = on_ellipse(cos1, sin1);
        steps.push(PathStep::Curve([a.0, a.1, b.0, b.1, to.0, to.1]));
    }
}

impl FromStr for IconPath {
    type Err = miette::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut reader = PathReader { rest: s };
        let mut steps = Vec::new();
        parse_path(&mut reader, &mut steps).ok_or_else(|| {
            let at = s.len() - reader.rest.len();
            miette!("invalid path data at character {}", at + 1)
        })?;
        Ok(Self(steps))
    }
}

fn parse_path(reader: &mut PathReader, steps: &mut Vec<PathStep>) -> Option<()> {
    let (mut x, mut y) = (0., 0.);
    let mut start = (0., 0.);
    // The last control point, for the smooth curves.
    let mut cubic = None;
    let mut quadratic = None;
    let mut command = None;

    while !reader.is_at_end() {
        // Without a letter the last command goes on, a move as a line.
        let letter = match (reader.command(), command) {
            (Some(letter), _) => letter,
            (None, Some('M')) => 'L',
            (None, Some('m')) => 'l',
            (None, Some('Z' | 'z') | None) => return None,
            (None, Some(letter)) => letter,
        };
        if command.is_none() && !matches!(letter, 'M' | 'm') {
            return None;
        }
        command = Some(letter);

        let (ox, oy) = if letter.is_ascii_lowercase() {
            (x, y)
        } else {
            (0., 0.)
        };
        let last_cubic = cubic.take();
        let last_quadratic = quadratic.take();
        let mirrored = |point: Option<(f64, f64)>| {
            point.map_or((x, y), |(px, py)| (2. * x - px, 2. * y - py)) //
        };
        let mut from_quadratic = |(qx, qy): (f64, f64), (nx, ny): (f64, f64)| {
            let two_thirds = |from: f64, to: f64| from + (to - from) * 2. / 3.;
            steps.push(PathStep::Curve([
                two_thirds(x, qx),
                two_thirds(y, qy),
                two_thirds(nx, qx),
                two_thirds(ny, qy),
                nx,
                ny,
            ]));
        };

        match letter.to_ascii_uppercase() {
            'M' => {
                let [dx, dy] = reader.numbers()?;
                (x, y) = (ox + dx, oy + dy);
                start = (x, y);
                steps.push(PathStep::Move(x, y));
            }
            'L' => {
                let [dx, dy] = reader.numbers()?;
                (x, y) = (ox + dx, oy + dy);
                steps.push(PathStep::Line(x, y));
            }
            'H' => {
                x = ox + reader.number()?;
                steps.push(PathStep::Line(x, y));
            }
            'V' => {
                y = oy + reader.number()?;
                steps.push(PathStep::Line(x, y));
            }
            'C' => {
                let [ax, ay, bx, by, dx, dy] = reader.numbers()?;
                let to = (ox + dx, oy + dy);
                let b = (ox + bx, oy + by);
                steps.push(PathStep::Curve([ox + ax, oy + ay, b.0, b.1, to.0, to.1]));
                cubic = Some(b);
                (x, y) = to;
            }
            'S' => {
                let [bx, by, dx, dy] = reader.numbers()?;
                let a = mirrored(last_cubic);
                let to = (ox + dx, oy + dy);
                let b = (ox + bx, oy + by);
                steps.push(PathStep::Curve([a.0, a.1, b.0, b.1, to.0, to.1]));
                cubic = Some(b);
                (x, y) = to;
            }
            'Q' => {
                let [qx, qy, dx, dy] = reader.numbers()?;
                let q = (ox + qx, oy + qy);
                let to = (ox + dx, oy + dy);
                from_quadratic(q, to);
                quadratic = Some(q);
                (x, y) = to;
            }
            'T' => {
                let [dx, dy] = reader.numbers()?;
                let q = mirrored(last_quadratic);
                let to = (ox + dx, oy + dy);
                from_quadratic(q, to);
                quadratic = Some(q);
                (x, y) = to;
            }
            'A' => {
                let [rx, ry, angle] = reader.numbers()?;
                let (is_large, is_clockwise) = (reader.flag()?, reader.flag()?);
                let [dx, dy] = reader.numbers()?;
                let to = (ox + dx, oy + dy);
                arc(steps, (x, y), (rx, ry), angle, is_large, is_clockwise, to);
                (x, y) = to;
            }
            'Z' => {
                steps.push(PathStep::Close);
                (x, y) = start;
            }
            _ => return None,
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::PathStep::*;
    use super::*;
    use crate::Config;

    fn path(s: &str) -> Vec<PathStep> {
        s.parse::<IconPath>().unwrap().0
    }

    #[test]
    fn path_commands() {
        assert_eq!(path(""), []);
        assert_eq!(
            path("M7 9.5L10 12 7 14.5M12 15h4.5v-2V3H1z l1,1"),
            [
                Move(7., 9.5),
                Line(10., 12.),
                Line(7., 14.5),
                Move(12., 15.),
                Line(16.5, 15.),
                Line(16.5, 13.),
                Line(16.5, 3.),
                Line(1., 3.),
                Close,
                Line(13., 16.),
            ]
        );
        // Numbers without anything between them, and a move that goes on as a line.
        assert_eq!(path("m1.5.5-1-1e0"), [Move(1.5, 0.5), Line(0.5, -0.5)]);
        assert_eq!(
            path("M0 0c0 1 2 3 4 3s4 2 4 3"),
            [
                Move(0., 0.),
                Curve([0., 1., 2., 3., 4., 3.]),
                Curve([6., 3., 8., 5., 8., 6.]),
            ]
        );
        assert_eq!(
            path("M0 0q3 3 6 0t6 0"),
            [
                Move(0., 0.),
                Curve([2., 2., 4., 2., 6., 0.]),
                Curve([8., -2., 10., -2., 12., 0.]),
            ]
        );
    }

    #[test]
    fn path_arcs() {
        // The circle of an icon in two halves: every curve ends on it.
        for text in [
            "M3 12a9 9 0 1 0 18 0a9 9 0 1 0-18 0z",
            "M3 12a9 9 0 1018 0a9 9 0 10-18 0z",
        ] {
            let steps = path(text);
            let curves: Vec<_> = steps
                .iter()
                .filter_map(|step| match step {
                    Curve([.., x, y]) => Some((*x, *y)),
                    _ => None,
                })
                .collect();
            assert_eq!(curves.len(), 4);
            for (x, y) in &curves {
                assert!((f64::hypot(x - 12., y - 12.) - 9.).abs() < 1e-9);
            }
            // Counterclockwise on the screen: down from the left first.
            let (x, y) = curves[0];
            assert!((x - 12.).abs() < 1e-9 && (y - 21.).abs() < 1e-9, "{x} {y}");
            let (x, y) = curves[3];
            assert!((x - 3.).abs() < 1e-9 && (y - 12.).abs() < 1e-9);
        }
        // A corner is one curve.
        let steps = path("M19 4a2 2 0 0 1 2 2");
        let [Move(..), Curve([ax, ay, bx, by, x, y])] = steps[..] else {
            panic!("{steps:?}");
        };
        assert!((ay - 4.).abs() < 1e-9 && ax > 20. && (bx - 21.).abs() < 1e-9 && by < 5.);
        assert!((x - 21.).abs() < 1e-9 && (y - 6.).abs() < 1e-9);
        // Without a radius it is a line, and to the same place nothing.
        assert_eq!(path("M0 0a0 5 0 0 1 3 3"), [Move(0., 0.), Line(3., 3.)]);
        assert_eq!(path("M1 1A5 5 0 0 1 1 1"), [Move(1., 1.)]);
    }

    #[test]
    fn invalid_paths() {
        for text in [
            "L1 1",
            "1 1",
            "M1",
            "M1 1 x",
            "M1 1L2",
            "M0 0a1 1 0 2 0 1 1",
            "M0 0z1 1",
            "é",
        ] {
            assert!(text.parse::<IconPath>().is_err(), "{text}");
        }
        assert!(Config::parse_mem("recent-windows { band { icon \"nope\"; }; }").is_err());
    }

    #[test]
    fn band_off_by_default() {
        let config = Config::parse_mem("recent-windows { debounce-ms 1; }").unwrap();
        assert_eq!(config.recent_windows.band, SwitcherBand::default());
        assert!(config.recent_windows.band.off);
    }

    #[test]
    fn band_parses_and_merges() {
        let part = |text: &str| -> SwitcherBandPart {
            knuffel::parse("band.kdl", text).unwrap() //
        };
        let mut band = SwitcherBand::default();
        band.merge_with(&part(
            r##"
            height 300
            line-color "#ff0000"
            font "Geist"
            icon "M0 0h1"
            icon "M0 0h2" app-id="^kitty$"
            icon "M0 0h4" app-id="^org\\."
            key "Tab" "Next"
            key "Esc" "Stay here"
            frame { width 2; }
            "##,
        ));
        assert_eq!(band.keys.len(), 2);
        // Another file, included later.
        band.merge_with(&part(
            r##"
            gap 7
            icon "M0 0h3" app-id="^kitty$"
            key "Tab" "Weiter"
            "##,
        ));

        assert!(!band.off && !band.frame.off);
        assert_eq!((band.height, band.gap, band.padding), (300., 7., 40.));
        assert_eq!(band.frame.width, 2.);
        assert_eq!(band.font, "Geist");

        let icon = |app_id| band.icon(app_id).unwrap().0 .0[1];
        assert_eq!(icon(Some("kitty")), Line(3., 0.));
        assert_eq!(icon(Some("org.gnome.Maps")), Line(4., 0.));
        assert_eq!(icon(Some("kitty-two")), Line(1., 0.));
        assert_eq!(icon(None), Line(1., 0.));
        let keys: Vec<_> = band.keys.iter().map(|key| key.label.as_str()).collect();
        assert_eq!(keys, ["Weiter"]);
    }

    #[test]
    fn band_strokes_and_key_radius() {
        let band = |text: &str| {
            let text = format!("recent-windows {{ band {{ {text}; }}; }}");
            Config::parse_mem(&text).map(|config| config.recent_windows.band)
        };
        let stroke = |band: &SwitcherBand, app_id| band.icon(Some(app_id)).unwrap().1;
        let (round, square) = (
            IconStroke::default(),
            IconStroke {
                cap: IconCap::Square,
                join: IconJoin::Miter,
            },
        );

        let icons = r#"icon "M0 0h1"; icon "M0 0h2" app-id="own" cap="round" join="round""#;
        let plain = band(icons).unwrap();
        assert_eq!(plain.key_radius, 5.);
        assert_eq!((stroke(&plain, "a"), stroke(&plain, "own")), (round, round));

        let strict = r#"key-radius 0; icon-cap "square"; icon-join "miter""#;
        let mut strict = band(&format!("{strict}; {icons}")).unwrap();
        assert_eq!(strict.key_radius, 0.);
        assert_eq!(stroke(&strict, "a"), square);
        // The icon's own, or one half of it.
        assert_eq!(stroke(&strict, "own"), round);
        let half = r#"icon-cap "square"; icon-join "miter"; icon "M0 0h1" cap="butt""#;
        let half = stroke(&band(half).unwrap(), "a");
        assert_eq!((half.cap, half.join), (IconCap::Butt, IconJoin::Miter));

        // A later block without them leaves them.
        strict.merge_with(&SwitcherBandPart::default());
        assert_eq!((strict.key_radius, strict.icon_cap), (0., IconCap::Square));

        for wrong in [
            "key-radius -1",
            r#"icon-cap "flat""#,
            r#"icon-join "butt""#,
            r#"icon "M0 0h1" cap="sharp""#,
        ] {
            assert!(band(wrong).is_err(), "{wrong}");
        }
    }
}
