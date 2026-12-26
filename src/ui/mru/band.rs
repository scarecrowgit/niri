//! ashd: the switcher as a band across the screen (`recent-windows { band {} }`).
//!
//! The choice, its keys and the order of the windows are the ones of the normal look. Here are the
//! places of everything, and the drawing of what the normal look does not have.

use std::cell::RefCell;
use std::collections::HashMap;

use anyhow::ensure;
use niri_config::switcher_band::{BandKey, IconPath, PathStep, SwitcherBand};
use niri_config::{Color, CornerRadius, IconStroke};
use pango::FontDescription;
use pangocairo::cairo::{self, ImageSurface};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::Kind;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::utils::{Logical, Point, Rectangle, Size, Transform};

use super::{MruTexture, Thumbnail, WindowMruUiRenderElement};
use crate::layout::focus_frame::FramedTile;
use crate::layout::title_bar::{set_source, LabelStyle};
use crate::layout::LayoutElement as _;
use crate::render_helpers::caption::set_icon_stroke;
use crate::render_helpers::primary_gpu_texture::PrimaryGpuTextureRenderElement;
use crate::render_helpers::renderer::NiriRenderer;
use crate::render_helpers::solid_color::{SolidColorBuffer, SolidColorRenderElement};
use crate::render_helpers::texture::{TextureBuffer, TextureRenderElement};
use crate::render_helpers::RenderCtx;
use crate::utils::{round_logical_in_physical, round_logical_in_physical_max1, with_toplevel_role};
use crate::window::Mapped;

/// From a preview to the row with its title, and the height of that row.
const TITLE_TOP: f64 = 16.;
const ROW: f64 = 20.;
const TITLE_SIZE: f64 = 13.;

const ICON_SIZE: f64 = 16.;
const ICON_GAP: f64 = 8.;
/// The box that the paths of the icons are drawn in, and the width of their lines there.
const ICON_BOX: f64 = 24.;
const ICON_STROKE: f64 = 1.6;

/// From the top of the row of keys to the bottom of the band.
const KEYS_BOTTOM: f64 = 48.;
const KEY_SIZE: f64 = 11.;
const KEY_PADDING: f64 = 7.;
const KEY_GAP: f64 = 6.;
/// More than the gap after what a key does.
const KEY_LABEL_MARGIN: f64 = 12.;

/// How much of the next window peeks from the side of the screen.
pub(super) const STRUT: f64 = 96.;

/// Where things are on an output, from the top to the bottom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BandLayout {
    pub top: f64,
    pub height: f64,
    pub line_width: f64,
    /// Top of the highest previews. Lower ones are in the middle of their height.
    pub previews: f64,
    pub preview_height: f64,
    pub titles: f64,
    pub keys: f64,
}

impl BandLayout {
    pub fn new(
        config: &SwitcherBand,
        output_size: Size<f64, Logical>,
        preview_height: f64,
        scale: f64,
    ) -> Self {
        let round = |logical: f64| round_logical_in_physical(scale, logical);
        let height = round(config.height.min(output_size.h));
        let top = round((output_size.h - height) / 2.);
        let previews = top + round(config.padding);
        let preview_height = round(preview_height);
        Self {
            top,
            height,
            line_width: round_logical_in_physical_max1(scale, config.line_width),
            previews,
            preview_height,
            titles: previews + preview_height + round(TITLE_TOP),
            keys: top + height - round(KEYS_BOTTOM),
        }
    }

    /// What of a preview takes the pointer: with its title and everything around that.
    pub fn target(&self, preview: Rectangle<f64, Logical>) -> Rectangle<f64, Logical> {
        let bottom = self.titles + ROW;
        Rectangle::new(
            Point::from((preview.loc.x, self.previews)),
            Size::from((preview.size.w, bottom - self.previews)),
        )
    }
}

fn upload(
    renderer: &mut GlesRenderer,
    surface: ImageSurface,
    scale: f64,
) -> anyhow::Result<MruTexture> {
    let size = (surface.width(), surface.height());
    let data = surface.take_data()?;
    let buffer = TextureBuffer::from_memory(
        renderer,
        &data,
        Fourcc::Argb8888,
        size,
        false,
        scale,
        Transform::Normal,
        Vec::new(),
    )?;
    Ok(buffer)
}

fn draw_icon(
    path: &IconPath,
    stroke: IconStroke,
    color: Color,
    scale: f64,
) -> anyhow::Result<ImageSurface> {
    let size = (ICON_SIZE * scale).ceil() as i32;
    let surface = ImageSurface::create(cairo::Format::ARgb32, size, size)?;
    let cr = cairo::Context::new(&surface)?;
    cr.scale(f64::from(size) / ICON_BOX, f64::from(size) / ICON_BOX);
    for step in &path.0 {
        match *step {
            PathStep::Move(x, y) => cr.move_to(x, y),
            PathStep::Line(x, y) => cr.line_to(x, y),
            PathStep::Curve([ax, ay, bx, by, x, y]) => cr.curve_to(ax, ay, bx, by, x, y),
            PathStep::Close => cr.close_path(),
        }
    }
    cr.set_line_width(ICON_STROKE);
    set_icon_stroke(&cr, stroke);
    set_source(&cr, color);
    cr.stroke()?;
    drop(cr);
    Ok(surface)
}

/// The keys in frames, each with what it does.
fn draw_keys(config: &SwitcherBand, scale: f64) -> anyhow::Result<ImageSurface> {
    let round = |logical: f64| (logical * scale).round();
    let surface = ImageSurface::create(cairo::Format::ARgb32, 0, 0)?;
    let cr = cairo::Context::new(&surface)?;
    let layout = |family: &str, size: f64, text: &str| {
        let mut font = FontDescription::from_string(family);
        font.set_absolute_size((size * scale * f64::from(pango::SCALE)).round());
        let layout = pangocairo::functions::create_layout(&cr);
        layout.context().set_round_glyph_positions(false);
        layout.set_single_paragraph_mode(true);
        layout.set_font_description(Some(&font));
        layout.set_text(text);
        layout
    };

    let mut x = 0.;
    let mut parts = Vec::new();
    for BandKey { key, label } in &config.keys {
        let key = layout(&config.key_font, KEY_SIZE, key);
        let width = f64::from(key.pixel_size().0) + round(KEY_PADDING) * 2.;
        // The one for a single letter is a square at least.
        let width = width.max(round(ROW));
        parts.push((x, Some(width), key));
        x += width + round(KEY_GAP);

        let label = layout(&config.font, TITLE_SIZE, label);
        let width = f64::from(label.pixel_size().0);
        parts.push((x, None, label));
        x += width + round(KEY_LABEL_MARGIN) + round(KEY_GAP);
    }
    let width = (x - round(KEY_LABEL_MARGIN) - round(KEY_GAP)) as i32;
    ensure!(width > 0);
    let height = round(ROW);

    let surface = ImageSurface::create(cairo::Format::ARgb32, width.min(16383), height as i32)?;
    let cr = cairo::Context::new(&surface)?;
    let line = config.line_width.max(1. / scale) * scale;
    let line = line.round().max(1.);
    for (x, frame, layout) in parts {
        let (w, h) = layout.pixel_size();
        let mut text_x = x;
        if let Some(width) = frame {
            text_x += ((width - f64::from(w)) / 2.).round();
            let (x0, y0) = (x + line / 2., line / 2.);
            let (x1, y1) = (x + width - line / 2., height - line / 2.);
            // Of the middle of the line. A key is never narrower than it is high.
            let r = (config.key_radius * scale - line / 2.).min((y1 - y0) / 2.);
            if r > 0. {
                let quarter = std::f64::consts::FRAC_PI_2;
                cr.new_sub_path();
                cr.arc(x1 - r, y0 + r, r, -quarter, 0.);
                cr.arc(x1 - r, y1 - r, r, 0., quarter);
                cr.arc(x0 + r, y1 - r, r, quarter, quarter * 2.);
                cr.arc(x0 + r, y0 + r, r, quarter * 2., quarter * 3.);
                cr.close_path();
            } else {
                cr.rectangle(x0, y0, x1 - x0, y1 - y0);
            }
            cr.set_line_width(line);
            set_source(&cr, config.line_color);
            cr.stroke()?;
        }
        cr.move_to(text_x, ((height - f64::from(h)) / 2.).round());
        set_source(&cr, config.text_color);
        pangocairo::functions::update_layout(&cr, &layout);
        pangocairo::functions::show_layout(&cr, &layout);
    }
    drop(cr);
    Ok(surface)
}

/// The pictures and the surfaces of the band. They are made again when the config changes.
#[derive(Debug, Default)]
pub(super) struct BandElements {
    background: RefCell<SolidColorBuffer>,
    lines: RefCell<[SolidColorBuffer; 2]>,
    icons: RefCell<Icons>,
    keys: RefCell<Option<(f64, Option<MruTexture>)>>,
}

type Icons = HashMap<(Option<String>, bool), (f64, Option<MruTexture>)>;

impl BandElements {
    fn icon(
        &self,
        renderer: &mut GlesRenderer,
        config: &SwitcherBand,
        app_id: Option<&str>,
        is_active: bool,
        scale: f64,
    ) -> Option<MruTexture> {
        let (path, stroke) = config.icon(app_id)?;
        let mut icons = self.icons.borrow_mut();
        let key = (app_id.map(str::to_owned), is_active);
        let entry = icons.entry(key).or_insert((0., None));
        if entry.0 != scale {
            let color = text_color(config, is_active);
            let icon = draw_icon(path, stroke, color, scale);
            let icon = icon.and_then(|surface| upload(renderer, surface, scale));
            let icon =
                icon.map_err(|err| warn!("error rendering an icon of the switcher: {err:?}"));
            *entry = (scale, icon.ok());
        }
        entry.1.clone()
    }

    /// Renders what is behind the previews, and the keys.
    pub(super) fn render<R: NiriRenderer>(
        &self,
        renderer: &mut R,
        config: &SwitcherBand,
        band: BandLayout,
        output_size: Size<f64, Logical>,
        scale: f64,
        push: &mut dyn FnMut(WindowMruUiRenderElement<R>),
    ) {
        if !config.keys.is_empty() {
            let mut keys = self.keys.borrow_mut();
            if keys.as_ref().is_none_or(|(at, _)| *at != scale) {
                let texture = draw_keys(config, scale);
                let texture =
                    texture.and_then(|keys| upload(renderer.as_gles_renderer(), keys, scale));
                let texture = texture
                    .map_err(|err| warn!("error rendering the keys of the switcher: {err:?}"));
                *keys = Some((scale, texture.ok()));
            }
            if let Some((_, Some(texture))) = &*keys {
                let x = (output_size.w - texture.logical_size().w) / 2.;
                push(texture_element(
                    texture.clone(),
                    Point::from((x, band.keys)),
                    1.,
                    scale,
                ));
            }
        }

        let mut lines = self.lines.borrow_mut();
        let line_tops = [band.top, band.top + band.height - band.line_width];
        for (line, y) in std::iter::zip(&mut *lines, line_tops) {
            line.update((output_size.w, band.line_width), config.line_color);
            let loc = Point::from((0., y));
            let line = SolidColorRenderElement::from_buffer(line, loc, 1., Kind::Unspecified);
            push(WindowMruUiRenderElement::SolidColor(line));
        }

        let mut background = self.background.borrow_mut();
        background.update((output_size.w, band.height), config.background_color);
        let loc = Point::from((0., band.top));
        let background =
            SolidColorRenderElement::from_buffer(&background, loc, 1., Kind::Unspecified);
        push(WindowMruUiRenderElement::SolidColor(background));
    }
}

fn text_color(config: &SwitcherBand, is_active: bool) -> Color {
    if is_active {
        config.active_text_color
    } else {
        config.text_color
    }
}

fn texture_element<R: NiriRenderer>(
    texture: MruTexture,
    loc: Point<f64, Logical>,
    alpha: f32,
    scale: f64,
) -> WindowMruUiRenderElement<R> {
    let loc = loc.to_physical_precise_round(scale).to_logical(scale);
    let texture = TextureRenderElement::from_texture_buffer(
        texture,
        loc,
        alpha,
        None,
        None,
        Kind::Unspecified,
    );
    WindowMruUiRenderElement::TextureElement(PrimaryGpuTextureRenderElement(texture))
}

impl Thumbnail {
    /// Renders the frame or the line around the preview, which goes over its edge.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_band_edge<R: NiriRenderer>(
        &self,
        renderer: &mut R,
        config: &SwitcherBand,
        preview_geo: Rectangle<f64, Logical>,
        scale: f64,
        is_active: bool,
        is_urgent: bool,
        alpha: f32,
        push: &mut dyn FnMut(WindowMruUiRenderElement<R>),
    ) {
        let width = round_logical_in_physical_max1(scale, config.line_width);

        // Without a frame the line shows the choice.
        let mut frame = self.frame.borrow_mut();
        let is_framed = is_active && !config.frame.off;
        if is_framed {
            frame.update_render_elements(FramedTile {
                size: preview_geo.size,
                radius: CornerRadius::default(),
                border: width,
                scale,
                alpha: f64::from(alpha),
                glow_alpha: 1.,
            });
            frame.render(renderer, preview_geo.loc, &mut |elem| {
                push(WindowMruUiRenderElement::Light(elem))
            });
        }

        // The frame is not solid: under it is the band and not the edge of the window.
        let color = if is_framed {
            config.background_color
        } else if is_active || is_urgent {
            config.active_text_color
        } else {
            config.line_color
        };
        let mut line = self.border.borrow_mut();
        let mut line_config = *line.config();
        line_config.off = width == 0.;
        line_config.width = width;
        line_config.active_color = color;
        line.update_config(line_config);
        line.set_thicken_corners(false);
        let size = preview_geo.size;
        let inner = Size::from(((size.w - width * 2.).max(0.), (size.h - width * 2.).max(0.)));
        line.update_render_elements(
            inner,
            true,
            true,
            false,
            Rectangle::default(),
            CornerRadius::default(),
            scale,
            alpha,
        );
        let loc = preview_geo.loc + Point::from((width, width));
        line.render(renderer, loc, &mut |elem| {
            push(WindowMruUiRenderElement::FocusRing(elem))
        });
    }

    /// Renders the icon and the title under the preview, and the glow of the frame.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_band_title<R: NiriRenderer>(
        &self,
        mut ctx: RenderCtx<R>,
        config: &SwitcherBand,
        elements: &BandElements,
        band: BandLayout,
        mapped: &Mapped,
        preview_geo: Rectangle<f64, Logical>,
        scale: f64,
        is_active: bool,
        alpha: f32,
        push: &mut dyn FnMut(WindowMruUiRenderElement<R>),
    ) {
        let renderer = ctx.as_gles().renderer;
        let x = preview_geo.loc.x;
        let mut text_x = 0.;
        let app_id = self.app_id.as_deref();
        if let Some(icon) = elements.icon(renderer, config, app_id, is_active, scale) {
            let y = band.titles + (ROW - ICON_SIZE) / 2.;
            if ICON_SIZE <= preview_geo.size.w {
                push(texture_element(icon, Point::from((x, y)), alpha, scale));
            }
            text_x = ICON_SIZE + ICON_GAP;
        }

        // The title of a window that is hidden in captures is, too.
        let is_hidden = ctx.target.should_block_out(mapped.rules().block_out_from);
        let title = with_toplevel_role(mapped.toplevel(), |role| role.title.clone());
        let max_width = ((preview_geo.size.w - text_x) * scale).floor() as i32;
        if let Some(title) = title.filter(|title| !is_hidden && !title.trim().is_empty()) {
            let style = LabelStyle {
                size: TITLE_SIZE,
                text_color: text_color(config, is_active),
                background_color: None,
            };
            let renderer = ctx.as_gles().renderer;
            // Less than this is not even an ellipsis.
            let title = (max_width >= 12)
                .then(|| {
                    let labels = &self.band_title;
                    labels.get(renderer, &title, &config.font, style, max_width, scale)
                })
                .flatten();
            if let Some(title) = title {
                let y = band.titles + (ROW - title.logical_size().h) / 2.;
                let loc = Point::from((x + text_x, y));
                push(texture_element(title, loc, alpha, scale));
            }
        }

        if is_active && !config.frame.off {
            let frame = self.frame.borrow();
            frame.render_glow(ctx.renderer, preview_geo.loc, &mut |elem| {
                push(WindowMruUiRenderElement::Light(elem))
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use niri_config::{IconCap, IconJoin};

    use super::*;

    #[test]
    fn layout_of_the_design() {
        let config = SwitcherBand::default();
        let band = BandLayout::new(&config, Size::from((1920., 1080.)), 236., 1.);
        let expected = BandLayout {
            top: 340.,
            height: 400.,
            line_width: 1.,
            previews: 380.,
            preview_height: 236.,
            titles: 632.,
            keys: 692.,
        };
        assert_eq!(band, expected);

        // Whole pixels at another scale, and no higher than the screen.
        let band = BandLayout::new(&config, Size::from((1664., 1109.)), 236., 1.5);
        for y in [band.top, band.previews, band.titles, band.keys] {
            assert!((y * 1.5 - (y * 1.5).round()).abs() < 1e-9);
        }
        let band = BandLayout::new(&config, Size::from((800., 300.)), 236., 1.);
        assert_eq!((band.top, band.height), (0., 300.));
    }

    #[test]
    fn keys_and_icons_are_drawn() {
        let mut config = SwitcherBand::default();
        assert!(draw_keys(&config, 1.).is_err());
        let hint = |key: &str, label: &str| BandKey {
            key: key.to_owned(),
            label: label.to_owned(),
        };
        config.keys = vec![hint("Tab", "Next")];
        let one = draw_keys(&config, 1.).unwrap();
        assert_eq!(one.height(), 20);
        config.keys.push(hint("Esc", "Stay here"));
        let two = draw_keys(&config, 1.).unwrap();
        assert!(two.width() > one.width() + 18);
        assert_eq!(draw_keys(&config, 1.5).unwrap().height(), 30);

        let icon: IconPath = "M3 12h18".parse().unwrap();
        let stroke = IconStroke::default();
        let mut icon = draw_icon(&icon, stroke, config.text_color, 1.5).unwrap();
        assert_eq!((icon.width(), icon.height()), (24, 24));
        let stride = icon.stride() as usize;
        let data = icon.data().unwrap();
        let alpha = |x: usize, y: usize| data[y * stride + x * 4 + 3];
        assert!(alpha(12, 12) > 100 && alpha(12, 5) == 0 && alpha(1, 12) == 0);
    }

    /// The alpha of every pixel, by rows.
    fn alphas(mut surface: ImageSurface) -> Vec<Vec<u8>> {
        let stride = surface.stride() as usize;
        let width = surface.width() as usize;
        let data = surface.data().unwrap();
        let rows = data.chunks(stride);
        rows.map(|row| (0..width).map(|x| row[x * 4 + 3]).collect())
            .collect()
    }

    #[test]
    fn corners_of_a_key_follow_the_radius() {
        let corner = |radius: f64, scale: f64| {
            let config = SwitcherBand {
                key_radius: radius,
                keys: vec![BandKey {
                    key: String::from("A"),
                    label: String::from("b"),
                }],
                ..Default::default()
            };
            let keys = alphas(draw_keys(&config, scale).unwrap());
            // The sides are there with any radius.
            let middle = keys.len() / 2;
            assert!(keys[middle][0] > 200 && keys[0][middle] > 200, "{radius}");
            keys[0][0]
        };
        for scale in [1., 1.5, 2.] {
            assert_eq!(corner(0., scale), 255);
            assert_eq!(corner(5., scale), 0);
            // More than there is room for is a circle.
            assert_eq!(corner(1000., scale), 0);
        }
    }

    #[test]
    fn ends_and_corners_of_an_icon() {
        // A line that ends at x = 12, and a corner at (18, 6), at 4 pixels per unit.
        let path: IconPath = "M6 18H12M6 6H18V18".parse().unwrap();
        let scale = 6.;
        let draw = |cap, join| {
            let color = SwitcherBand::default().text_color;
            alphas(draw_icon(&path, IconStroke { cap, join }, color, scale).unwrap())
        };
        // Inked pixels past the end of the line, in its middle and at its edge.
        let past_end = |icon: &[Vec<u8>], y: usize| (48..60).filter(|x| icon[y][*x] > 200).count();

        let round = draw(IconCap::Round, IconJoin::Round);
        let butt = draw(IconCap::Butt, IconJoin::Miter);
        let square = draw(IconCap::Square, IconJoin::Miter);
        assert_eq!(past_end(&butt, 72), 0);
        assert_eq!((past_end(&round, 72), past_end(&square, 72)), (3, 3));
        assert_eq!(past_end(&square, 69), 3);
        assert!(past_end(&round, 69) < 3);
        // The outer pixel of the corner: 18.8 and 5.2 are its edges.
        assert!(round[21][74] < 60);
        assert!(butt[21][74] > 200 && square[21][74] > 200);
    }
}
