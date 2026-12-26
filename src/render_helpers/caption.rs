//! ashd: lines of text with an icon, for the overview in rows.
//!
//! An icon is the path of an SVG in a box of 24x24, drawn as a line in the colour of the text.

use std::cell::RefCell;
use std::ops::Range;

use anyhow::ensure;
use niri_config::{Color, IconCap, IconJoin, IconStroke};
use pango::FontDescription;
use pangocairo::cairo::{self, ImageSurface};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture};
use smithay::utils::Transform;

use super::texture::TextureBuffer;

/// Size of an icon and its distance from the text, in logical pixels.
const ICON_SIZE: f64 = 15.;
const ICON_GAP: f64 = 8.;
/// Width of the lines of an icon, in its box of 24x24.
const ICON_STROKE: f64 = 1.6;

/// How far under the text the line under a match is.
const MARK_OFFSET: f64 = 4.;

/// Textures that were not drawn for this many frames are dropped.
const MAX_AGE: u32 = 120;

const MAX_TEXTURE_SIZE: i32 = 8192;

/// Everything that a caption looks like.
#[derive(Debug, Clone, PartialEq)]
pub struct Caption {
    pub text: String,
    /// The bytes of the text that are underlined and have the `mark_color`.
    pub mark: Option<Range<usize>>,
    pub mark_color: Color,
    /// The `d` of an SVG path.
    pub icon: Option<String>,
    pub icon_stroke: IconStroke,
    /// A Pango font description; its size is ignored.
    pub font: String,
    /// Size of the text in logical pixels.
    pub size: f64,
    pub color: Color,
    /// In physical pixels. What is wider ends in an ellipsis, or is wrapped.
    pub max_width: i32,
    /// The lines are wrapped and centered.
    pub wrap: bool,
    pub scale: f64,
}

#[derive(Debug)]
struct Entry {
    caption: Caption,
    texture: Option<TextureBuffer<GlesTexture>>,
    /// Frames since it was drawn.
    age: u32,
}

/// The textures of the captions on an output.
#[derive(Debug, Default)]
pub struct CaptionCache(RefCell<Vec<Entry>>);

impl CaptionCache {
    /// The texture of this caption. Rasterized unless it was drawn lately.
    pub fn get(
        &self,
        renderer: &mut GlesRenderer,
        caption: &Caption,
    ) -> Option<TextureBuffer<GlesTexture>> {
        let mut entries = self.0.borrow_mut();
        if let Some(entry) = entries.iter_mut().find(|entry| entry.caption == *caption) {
            entry.age = 0;
            return entry.texture.clone();
        }

        let texture = render(renderer, caption)
            .map_err(|err| trace!("error rendering caption: {err:?}"))
            .ok();
        entries.push(Entry {
            caption: caption.clone(),
            texture: texture.clone(),
            age: 0,
        });
        texture
    }

    /// Drops what is not used any more. To be called once per frame.
    pub fn next_frame(&self) {
        self.0.borrow_mut().retain_mut(|entry| {
            entry.age += 1;
            entry.age <= MAX_AGE
        });
    }

    pub fn clear(&self) {
        self.0.borrow_mut().clear();
    }
}

/// The first place in `text` with `query`, whatever the case of the letters.
pub fn find_ignoring_case(text: &str, query: &str) -> Option<Range<usize>> {
    let query: Vec<char> = query.trim().chars().flat_map(char::to_lowercase).collect();
    if query.is_empty() {
        return None;
    }
    // Lower case may take more letters than there were, so go by those of the text.
    let chars = text.char_indices().flat_map(|(idx, c)| {
        let end = idx + c.len_utf8();
        c.to_lowercase().map(move |lower| (lower, idx, end))
    });
    let chars: Vec<(char, usize, usize)> = chars.collect();
    let found = chars
        .windows(query.len())
        .find(|window| window.iter().map(|(c, _, _)| c).eq(&query))?;
    Some(found[0].1..found[query.len() - 1].2)
}

/// Sets how the lines of an icon end and meet.
pub fn set_icon_stroke(cr: &cairo::Context, stroke: IconStroke) {
    cr.set_line_cap(match stroke.cap {
        IconCap::Round => cairo::LineCap::Round,
        IconCap::Butt => cairo::LineCap::Butt,
        IconCap::Square => cairo::LineCap::Square,
    });
    cr.set_line_join(match stroke.join {
        IconJoin::Round => cairo::LineJoin::Round,
        IconJoin::Miter => cairo::LineJoin::Miter,
    });
    // The one of SVG, so that a sharp angle looks as it does elsewhere.
    cr.set_miter_limit(4.);
}

fn set_source(cr: &cairo::Context, color: Color) {
    let [r, g, b, a] = color.to_array_unpremul();
    cr.set_source_rgba(r.into(), g.into(), b.into(), a.into());
}

fn render(
    renderer: &mut GlesRenderer,
    caption: &Caption,
) -> anyhow::Result<TextureBuffer<GlesTexture>> {
    let _span = tracy_client::span!("caption::render");

    let scale = caption.scale;
    let icon = caption.icon.as_deref();
    let icon = icon.map(parse_path).filter(|path| !path.is_empty());
    let text_x = match icon {
        Some(_) => ((ICON_SIZE + ICON_GAP) * scale).round() as i32,
        None => 0,
    };
    let max_text_width = caption.max_width - text_x;
    ensure!(max_text_width > 0);

    let mut font = FontDescription::from_string(&caption.font);
    font.set_absolute_size((caption.size * scale * f64::from(pango::SCALE)).round());

    // Measure on a scratch surface, then draw at the exact size.
    let measure = ImageSurface::create(cairo::Format::ARgb32, 1, 1)?;
    let cr = cairo::Context::new(&measure)?;
    let layout = pangocairo::functions::create_layout(&cr);
    layout.context().set_round_glyph_positions(false);
    layout.set_font_description(Some(&font));
    layout.set_width(max_text_width * pango::SCALE);
    if caption.wrap {
        layout.set_wrap(pango::WrapMode::WordChar);
        layout.set_alignment(pango::Alignment::Center);
        // The 1.5 of the design.
        layout.set_line_spacing(1.5 / 1.3);
    } else {
        layout.set_single_paragraph_mode(true);
        layout.set_ellipsize(pango::EllipsizeMode::End);
    }
    layout.set_text(&caption.text);
    if let Some(mark) = &caption.mark {
        let attrs = pango::AttrList::new();
        let [r, g, b, _] = caption.mark_color.to_array_unpremul();
        let [r, g, b] = [r, g, b].map(|x| (x * 65535.) as u16);
        let mut color = pango::AttrColor::new_foreground(r, g, b);
        color.set_start_index(mark.start as u32);
        color.set_end_index(mark.end as u32);
        attrs.insert(color);
        layout.set_attributes(Some(&attrs));
    }
    let (_, logical) = layout.pixel_extents();
    let mark_line = caption.mark.as_ref().map(|mark| {
        let start = layout.index_to_pos(mark.start as i32).x();
        let end = layout.index_to_pos(mark.end as i32).x();
        let pixels = |x: i32| f64::from(x) / f64::from(pango::SCALE);
        let y = pixels(layout.baseline()) + MARK_OFFSET * scale;
        (pixels(start), pixels(end), y)
    });
    drop(cr);

    let icon_size = match icon {
        Some(_) => (ICON_SIZE * scale).ceil() as i32,
        None => 0,
    };
    let text_width = logical.width().min(max_text_width);
    let width = (text_x + text_width).clamp(1, MAX_TEXTURE_SIZE);
    // Room for the line under a match.
    let below = (MARK_OFFSET * scale).ceil() as i32;
    let content = logical.height().max(icon_size);
    let height = (content + 2 * below).clamp(1, MAX_TEXTURE_SIZE);

    let surface = ImageSurface::create(cairo::Format::ARgb32, width, height)?;
    let cr = cairo::Context::new(&surface)?;
    set_source(&cr, caption.color);
    if let Some(icon) = icon {
        cr.save()?;
        let size = ICON_SIZE * scale;
        cr.translate(0., (f64::from(height) - size) / 2.);
        cr.scale(size / 24., size / 24.);
        cr.set_line_width(ICON_STROKE);
        set_icon_stroke(&cr, caption.icon_stroke);
        for segment in icon {
            match segment {
                Segment::Move(x, y) => cr.move_to(x, y),
                Segment::Line(x, y) => cr.line_to(x, y),
                Segment::Curve(x1, y1, x2, y2, x, y) => cr.curve_to(x1, y1, x2, y2, x, y),
                Segment::Close => cr.close_path(),
            }
        }
        cr.stroke()?;
        cr.restore()?;
    }

    pangocairo::functions::update_layout(&cr, &layout);
    let text_y = f64::from((height - logical.height()) / 2);
    // Wrapped lines are centered in all of the width; the texture is as wide as they are.
    let text_x = f64::from(text_x - logical.x());
    cr.move_to(text_x, text_y);
    pangocairo::functions::show_layout(&cr, &layout);
    if let Some((start, end, y)) = mark_line {
        set_source(&cr, caption.mark_color);
        let line = scale.round().max(1.);
        let end = end.min(f64::from(max_text_width));
        cr.rectangle(text_x + start, (text_y + y).round(), end - start, line);
        cr.fill()?;
    }

    drop(cr);
    let data = surface.take_data().unwrap();
    let buffer = TextureBuffer::from_memory(
        renderer,
        &data,
        Fourcc::Argb8888,
        (width, height),
        false,
        scale,
        Transform::Normal,
        Vec::new(),
    )?;
    Ok(buffer)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Segment {
    Move(f64, f64),
    Line(f64, f64),
    Curve(f64, f64, f64, f64, f64, f64),
    Close,
}

/// Reads numbers and flags of an SVG path.
struct Numbers<'a>(&'a str);

impl Numbers<'_> {
    fn skip_separators(&mut self) {
        let is_separator = |c: char| c.is_ascii_whitespace() || c == ',';
        self.0 = self.0.trim_start_matches(is_separator);
    }

    fn number(&mut self) -> Option<f64> {
        self.skip_separators();
        let bytes = self.0.as_bytes();
        let (mut end, mut has_dot, mut has_exponent) = (0, false, false);
        while let Some(byte) = bytes.get(end) {
            match byte {
                b'0'..=b'9' => (),
                b'.' if !has_dot && !has_exponent => has_dot = true,
                b'e' | b'E' if end > 0 && !has_exponent => has_exponent = true,
                b'+' | b'-' if end == 0 || matches!(bytes[end - 1], b'e' | b'E') => (),
                _ => break,
            }
            end += 1;
        }
        let (number, rest) = self.0.split_at(end);
        let number = number.parse().ok()?;
        self.0 = rest;
        Some(number)
    }

    fn numbers<const N: usize>(&mut self) -> Option<[f64; N]> {
        let mut numbers = [0.; N];
        for number in &mut numbers {
            *number = self.number()?;
        }
        Some(numbers)
    }

    /// A 0 or 1, which may have nothing between it and the next number.
    fn flag(&mut self) -> Option<bool> {
        self.skip_separators();
        let flag = match self.0.as_bytes().first()? {
            b'0' => false,
            b'1' => true,
            _ => return None,
        };
        self.0 = &self.0[1..];
        Some(flag)
    }
}

/// The segments of an SVG path, up to the first thing in it that is wrong.
fn parse_path(path: &str) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut rest = Numbers(path);
    // Where the pen is, where the figure started, and the last control point for S and T.
    let (mut at, mut start) = ((0., 0.), (0., 0.));
    let mut cubic = None;
    let mut quadratic = None;
    let mut command = None;

    loop {
        rest.skip_separators();
        let Some(next) = rest.0.chars().next() else {
            return segments;
        };
        if next.is_ascii_alphabetic() {
            command = Some(next);
            rest.0 = &rest.0[1..];
        }
        let Some(letter) = command else {
            return segments;
        };

        let pen = at;
        let base = if letter.is_ascii_lowercase() {
            pen
        } else {
            (0., 0.)
        };
        let abs = |x: f64, y: f64| (base.0 + x, base.1 + y);
        let (last_cubic, last_quadratic) = (cubic.take(), quadratic.take());
        let mirrored = |control: Option<(f64, f64)>| {
            let control = control.unwrap_or(pen);
            (2. * pen.0 - control.0, 2. * pen.1 - control.1)
        };

        let mut parse = || -> Option<()> {
            let mut curve = |c1: (f64, f64), c2: (f64, f64), to: (f64, f64)| {
                segments.push(Segment::Curve(c1.0, c1.1, c2.0, c2.1, to.0, to.1));
            };
            let quadratic_to = |c: (f64, f64), to: (f64, f64)| {
                let towards = |p: (f64, f64)| {
                    let mix = |a: f64, b: f64| a + (b - a) * 2. / 3.;
                    (mix(p.0, c.0), mix(p.1, c.1))
                };
                (towards(pen), towards(to))
            };
            match letter.to_ascii_uppercase() {
                'M' => {
                    let [x, y] = rest.numbers()?;
                    at = abs(x, y);
                    start = at;
                    segments.push(Segment::Move(at.0, at.1));
                    // More of them are lines.
                    command = Some(if letter == 'm' { 'l' } else { 'L' });
                }
                'L' => {
                    let [x, y] = rest.numbers()?;
                    at = abs(x, y);
                    segments.push(Segment::Line(at.0, at.1));
                }
                'H' => {
                    at.0 = base.0 + rest.number()?;
                    segments.push(Segment::Line(at.0, at.1));
                }
                'V' => {
                    at.1 = base.1 + rest.number()?;
                    segments.push(Segment::Line(at.0, at.1));
                }
                'C' => {
                    let [x1, y1, x2, y2, x, y] = rest.numbers()?;
                    let (c1, c2, to) = (abs(x1, y1), abs(x2, y2), abs(x, y));
                    curve(c1, c2, to);
                    (at, cubic) = (to, Some(c2));
                }
                'S' => {
                    let [x2, y2, x, y] = rest.numbers()?;
                    let (c1, c2, to) = (mirrored(last_cubic), abs(x2, y2), abs(x, y));
                    curve(c1, c2, to);
                    (at, cubic) = (to, Some(c2));
                }
                'Q' | 'T' => {
                    let control = if letter.eq_ignore_ascii_case(&'q') {
                        let [x, y] = rest.numbers()?;
                        abs(x, y)
                    } else {
                        mirrored(last_quadratic)
                    };
                    let [x, y] = rest.numbers()?;
                    let to = abs(x, y);
                    let (c1, c2) = quadratic_to(control, to);
                    curve(c1, c2, to);
                    (at, quadratic) = (to, Some(control));
                }
                'A' => {
                    let [rx, ry, angle] = rest.numbers()?;
                    let (large, sweep) = (rest.flag()?, rest.flag()?);
                    let [x, y] = rest.numbers()?;
                    let to = abs(x, y);
                    for [c1, c2, to] in arc(at, to, (rx, ry), angle, large, sweep) {
                        curve(c1, c2, to);
                    }
                    at = to;
                }
                'Z' => {
                    segments.push(Segment::Close);
                    at = start;
                    // Numbers cannot follow.
                    command = None;
                }
                _ => return None,
            }
            Some(())
        };
        if parse().is_none() {
            return segments;
        }
    }
}

/// An arc of an SVG path as cubic curves, by the implementation notes of SVG.
fn arc(
    from: (f64, f64),
    to: (f64, f64),
    radii: (f64, f64),
    angle: f64,
    large: bool,
    sweep: bool,
) -> Vec<[(f64, f64); 3]> {
    let (mut rx, mut ry) = (radii.0.abs(), radii.1.abs());
    if from == to {
        return Vec::new();
    }
    if rx == 0. || ry == 0. {
        return vec![[from, to, to]];
    }

    let (sin, cos) = angle.to_radians().sin_cos();
    let (dx, dy) = ((from.0 - to.0) / 2., (from.1 - to.1) / 2.);
    let (x, y) = (cos * dx + sin * dy, cos * dy - sin * dx);
    // Radii that are too small to get there grow.
    let lambda = (x / rx).powi(2) + (y / ry).powi(2);
    if lambda > 1. {
        rx *= lambda.sqrt();
        ry *= lambda.sqrt();
    }
    let squares = (rx * y).powi(2) + (ry * x).powi(2);
    let factor = f64::max((rx * ry).powi(2) / squares - 1., 0.).sqrt();
    let factor = if large == sweep { -factor } else { factor };
    let (cx, cy) = (factor * rx * y / ry, -factor * ry * x / rx);
    let center = (
        cos * cx - sin * cy + (from.0 + to.0) / 2.,
        sin * cx + cos * cy + (from.1 + to.1) / 2.,
    );

    let start = f64::atan2((y - cy) / ry, (x - cx) / rx);
    let end = f64::atan2((-y - cy) / ry, (-x - cx) / rx);
    let full = std::f64::consts::TAU;
    let turn = match sweep {
        true => (end - start).rem_euclid(full),
        false => -(start - end).rem_euclid(full),
    };

    let count = (turn.abs() / std::f64::consts::FRAC_PI_2 - 1e-9).ceil();
    let step = turn / count;
    let handle = 4. / 3. * (step / 4.).tan();
    let point = |x: f64, y: f64| {
        let (x, y) = (x * rx, y * ry);
        (center.0 + cos * x - sin * y, center.1 + sin * x + cos * y)
    };
    let curves = (0..count as u32).map(|idx| {
        let (a, b) = (
            start + step * f64::from(idx),
            start + step * f64::from(idx + 1),
        );
        let (sin_a, cos_a) = a.sin_cos();
        let (sin_b, cos_b) = b.sin_cos();
        [
            point(cos_a - handle * sin_a, sin_a + handle * cos_a),
            point(cos_b + handle * sin_b, sin_b - handle * cos_b),
            point(cos_b, sin_b),
        ]
    });
    curves.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The points of a path, to a thousandth; a curve is its end.
    fn ends(path: &str) -> Vec<(f64, f64)> {
        let round = |x: f64| (x * 1000.).round() / 1000. + 0.;
        let ends = parse_path(path).into_iter().filter_map(|segment| {
            let (x, y) = match segment {
                Segment::Move(x, y) | Segment::Line(x, y) => (x, y),
                Segment::Curve(_, _, _, _, x, y) => (x, y),
                Segment::Close => return None,
            };
            Some((round(x), round(y)))
        });
        ends.collect()
    }

    #[test]
    fn paths_of_the_design() {
        // The terminal: a rounded box, an arrow, a line.
        let terminal = "M5 4h14a2 2 0 0 1 2 2v12a2 2 0 0 1 -2 2h-14a2 2 0 0 1 -2 -2v-12a2 2 0 0 1 \
                        2 -2zM7 9.5L10 12 7 14.5M12 15L16.5 15";
        let expected = [
            (5., 4.),
            (19., 4.),
            (21., 6.),
            (21., 18.),
            (19., 20.),
            (5., 20.),
            (3., 18.),
            (3., 6.),
            (5., 4.),
            (7., 9.5),
            (10., 12.),
            (7., 14.5),
            (12., 15.),
            (16.5, 15.),
        ];
        assert_eq!(ends(terminal), expected);

        // The browser: circles of two arcs, each of two quarters.
        let circle = [(3., 12.), (12., 21.), (21., 12.), (12., 3.), (3., 12.)];
        assert_eq!(ends("M3 12a9 9 0 1 0 18 0a9 9 0 1 0 -18 0z"), circle);
        // The chat: numbers without anything between them.
        let chat = "M20.5 12a8.5 8.5 0 0 1-12.4 7.6L3.5 20.5l1-4.4A8.5 8.5 0 1 1 20.5 12z";
        let ends = ends(chat);
        assert!(ends.contains(&(8.1, 19.6)) && ends.contains(&(4.5, 16.1)));
        assert_eq!(ends.last(), Some(&(20.5, 12.)));
    }

    #[test]
    fn path_syntax() {
        let lines = [(1., 1.), (3., 1.), (3., 4.), (1., 1.)];
        assert_eq!(ends("m1 1 2 0 0,3L1,1"), lines);
        assert_eq!(ends("M.5.5L1e1-2"), [(0.5, 0.5), (10., -2.)]);
        assert_eq!(ends("M0 0a1 1 0 01 2 0")[1..], [(1., -1.), (2., 0.)]);
        // Control points are mirrored.
        assert_eq!(
            parse_path("M0 0C0 1 2 1 2 0S4 -1 4 0")[2],
            Segment::Curve(2., -1., 4., -1., 4., 0.)
        );
        assert_eq!(
            parse_path("M0 0Q3 3 6 0t6 0")[2],
            Segment::Curve(8., -2., 10., -2., 12., 0.)
        );
        // Relative to the start of the figure after closing it.
        assert_eq!(ends("M1 1h2v2zl1 1")[3], (2., 2.));

        // What is wrong ends it.
        for wrong in [
            "",
            "5 5",
            "M",
            "M1",
            "x",
            "M1 1L",
            "M1 1zz9",
            "M1 1A1 1 0 2 0 3 3",
            "é",
        ] {
            assert!(parse_path(wrong).len() <= 3, "{wrong}");
        }
        assert_eq!(ends("M1 1a0 5 0 0 1 3 0"), [(1., 1.), (4., 1.)]);
        assert_eq!(ends("M1 1a5 5 0 0 1 0 0"), [(1., 1.)]);
        // Radii that are too small.
        assert_eq!(
            ends("M0 0a1 1 0 0 1 10 0"),
            [(0., 0.), (5., -5.), (10., 0.)]
        );
    }

    #[test]
    fn matches_in_any_case() {
        assert_eq!(find_ignoring_case("NixOS manual", "nixos"), Some(0..5));
        assert_eq!(find_ignoring_case("~/nix-new", " NEW "), Some(6..9));
        assert_eq!(find_ignoring_case("Привет, мир", "МИР"), Some(14..20));
        assert_eq!(find_ignoring_case("İx", "x"), Some(2..3));
        assert_eq!(find_ignoring_case("zen", "zenith"), None);
        assert_eq!(find_ignoring_case("zen", "  "), None);
        assert_eq!(find_ignoring_case("", "a"), None);
    }
}
