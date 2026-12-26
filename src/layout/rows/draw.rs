//! What the overview in rows draws besides the windows: lines around them, captions, numbers and
//! the boxes of empty workspaces.

use niri_config::{BlockOutFrom, Color};
use smithay::backend::renderer::element::utils::{
    Relocate, RelocateRenderElement, RescaleRenderElement,
};
use smithay::backend::renderer::element::{Id, Kind};
use smithay::backend::renderer::Color32F;
use smithay::utils::{Logical, Point, Rectangle, Size};

use super::place::{CAPTION_GAP, CAPTION_LINE, MAX_CAPTIONS};
use super::{Cell, RowsWindow};
use crate::layout::monitor::{
    InsertWorkspace, Monitor, MonitorInnerRenderElement, MonitorRenderElement,
};
use crate::layout::scratch::visual_ws_idx;
use crate::layout::{LayoutElement, SizingMode};
use crate::render_helpers::caption::{find_ignoring_case, Caption, CaptionCache};
use crate::render_helpers::primary_gpu_texture::PrimaryGpuTextureRenderElement;
use crate::render_helpers::renderer::NiriRenderer;
use crate::render_helpers::solid_color::{SolidColorBuffer, SolidColorRenderElement};
use crate::render_helpers::texture::TextureRenderElement;
use crate::render_helpers::RenderTarget;
use crate::utils::round_logical_in_physical_max1;

/// Text sizes on the screen, in logical pixels.
const CAPTION_SIZE: f64 = 13.;
const NUMBER_SIZE: f64 = 12.;

/// Distance from a number to its strip.
const NUMBER_GAP: f64 = 14.;
/// Room for a number to the left of a strip.
const NUMBER_WIDTH: f64 = 26.;

/// A caption ends this much before the end of its window.
const CAPTION_END: f64 = 8.;

/// Lines and texts come at the end of the way into the rows, from this share of it on: they are
/// over all windows, and before that some windows are over other ones.
const DECOR_START: f64 = 0.7;

/// The icon of an app without one in the config: a window.
const PLAIN_ICON: &str =
    "M5 4h14a2 2 0 0 1 2 2v12a2 2 0 0 1 -2 2h-14a2 2 0 0 1 -2 -2v-12a2 2 0 0 1 2 -2zM3 9h18";

/// Where a text is in its area. It is always in the middle vertically.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Align {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Text {
    pub caption: Caption,
    pub area: Rectangle<f64, Logical>,
    pub align: Align,
    pub alpha: f32,
    /// A title that is not for everyone.
    pub block_out_from: Option<BlockOutFrom>,
}

#[derive(Debug)]
pub(super) struct RowsPicture {
    /// What was searched for.
    query: Option<String>,
    cache: CaptionCache,
    pub(super) texts: Vec<Text>,
    /// Pieces of lines, at these places.
    pub(super) lines: Vec<(Point<f64, Logical>, SolidColorBuffer)>,
    cover_id: Id,
}

impl Default for RowsPicture {
    fn default() -> Self {
        Self {
            query: None,
            cache: CaptionCache::default(),
            texts: Vec::new(),
            lines: Vec::new(),
            cover_id: Id::new(),
        }
    }
}

impl RowsPicture {
    /// Returns whether that is a change.
    pub(super) fn set_query(&mut self, query: Option<&str>) -> bool {
        let query = query.filter(|query| !query.trim().is_empty());
        let is_other = self.query.as_deref() != query;
        if is_other {
            self.query = query.map(String::from);
        }
        is_other
    }

    fn set_lines(&mut self, lines: Vec<(Rectangle<f64, Logical>, Color32F)>) {
        self.lines.resize_with(lines.len(), Default::default);
        for ((loc, buffer), (rect, color)) in self.lines.iter_mut().zip(lines) {
            *loc = rect.loc;
            buffer.update(rect.size, color);
        }
    }
}

#[cfg(test)]
impl<Id> super::Rows<Id> {
    /// The damage counters of all lines.
    pub fn line_commits(&self) -> Vec<smithay::backend::renderer::utils::CommitCounter> {
        use smithay::backend::renderer::element::Element as _;
        let lines = self.picture.lines.iter().map(|(loc, buffer)| {
            let elem = SolidColorRenderElement::from_buffer(buffer, *loc, 1., Kind::Unspecified);
            elem.current_commit()
        });
        lines.collect()
    }

    /// Everything that is written, by workspaces from the active one on.
    pub fn captions(&self) -> Vec<Caption> {
        let texts = self.picture.texts.iter();
        texts.map(|text| text.caption.clone()).collect()
    }
}

/// The four sides of a line of this width along the inside of `rect`, without what `covers` hide.
fn outline(
    rect: Rectangle<f64, Logical>,
    width: f64,
    covers: &[Rectangle<f64, Logical>],
) -> Vec<Rectangle<f64, Logical>> {
    let Rectangle { loc, size } = rect;
    if size.w <= 2. * width || size.h <= 2. * width {
        return Vec::new();
    }
    let across = Size::from((size.w, width));
    let down = Size::from((width, size.h - 2. * width));
    let sides = vec![
        Rectangle::new(loc, across),
        Rectangle::new(loc + Point::from((0., size.h - width)), across),
        Rectangle::new(loc + Point::from((0., width)), down),
        Rectangle::new(loc + Point::from((size.w - width, width)), down),
    ];
    if covers.is_empty() {
        return sides;
    }
    let sides = sides.into_iter();
    let sides = sides.flat_map(|side| side.subtract_rects(covers.iter().copied()));
    sides.collect()
}

fn faded(color: Color, alpha: f64) -> Color32F {
    Color32F::from(color) * alpha as f32
}

impl<W: LayoutElement> Monitor<W> {
    /// Where an element of a workspace at `loc` ends up on the screen: its position and its size
    /// are rounded to pixels before and after scaling.
    fn rows_drawn_rect(
        &self,
        loc: Point<f64, Logical>,
        rect: Rectangle<f64, Logical>,
    ) -> Rectangle<f64, Logical> {
        let zoom = self.overview_zoom();
        let scale = self.scale().fractional_scale();
        let origin = loc.to_physical_precise_round::<f64, i32>(scale);
        let within = Rectangle::new((rect.loc - loc).downscale(zoom), rect.size.downscale(zoom));
        let within = within.to_physical_precise_round::<f64, i32>(scale);
        let mut drawn = within.to_f64().upscale(zoom).to_i32_round::<i32>();
        drawn.loc += origin;
        drawn.to_f64().to_logical(scale)
    }

    /// Computes everything that is drawn besides the windows, for the frame that is about to be
    /// drawn.
    pub(in crate::layout) fn update_rows_picture(&mut self) {
        let share = (self.overview_share() - DECOR_START) / (1. - DECOR_START);
        let share = share.clamp(0., 1.);
        if !self.is_in_rows() || share == 0. {
            let picture = &mut self.rows.picture;
            picture.texts.clear();
            picture.lines.clear();
            if self.overview_progress.is_none() {
                picture.cache.clear();
                picture.query = None;
            }
            return;
        }

        let mut lines = Vec::new();
        let mut texts = Vec::new();
        let windows = self.rows_windows();
        for cell in self.rows_cells() {
            let has_windows = self.workspaces[cell.ws_idx].has_windows();
            let windows = windows.iter().filter(|w| w.ws_idx == cell.ws_idx);
            if has_windows {
                self.outline_windows(&cell, windows.clone(), share, &mut lines);
                self.caption_windows(&cell, windows.collect(), share, &mut texts);
            } else {
                self.draw_empty_workspace(&cell, share, &mut lines, &mut texts);
            }
            texts.extend(self.number_of(&cell, share));
        }

        let picture = &mut self.rows.picture;
        picture.cache.next_frame();
        picture.texts = texts;
        picture.set_lines(lines);
    }

    fn rows_line_width(&self) -> f64 {
        round_logical_in_physical_max1(self.scale().fractional_scale(), 1.)
    }

    fn outline_windows<'a>(
        &self,
        cell: &Cell,
        windows: impl Iterator<Item = &'a RowsWindow<W::Id>>,
        share: f64,
        lines: &mut Vec<(Rectangle<f64, Logical>, Color32F)>,
    ) where
        W::Id: 'a,
    {
        let config = &self.options.overview.rows;
        let ws = &self.workspaces[cell.ws_idx];
        let width = self.rows_line_width();
        let mut push = |rect, color, covers: &[_]| {
            let sides = outline(rect, width, covers).into_iter();
            lines.extend(sides.map(|side| (side, color)));
        };

        if ws.is_rows_canvas() {
            let scale = self.scale().fractional_scale();
            let rect = cell.rect.to_physical_precise_round::<f64, i32>(scale);
            let color = faded(config.outline_color, share);
            push(rect.to_f64().to_logical(scale), color, &[]);
            return;
        }

        let windows: Vec<_> = windows.filter(|window| window.is_stop).collect();
        let floating = windows.iter().filter(|window| ws.is_floating(&window.id));
        // Each one is over the ones after it.
        let floating: Vec<_> = floating
            .map(|window| (&window.id, self.rows_drawn_rect(cell.loc, window.rect)))
            .collect();

        for window in windows {
            let mut tiles = ws.tiles();
            let Some(tile) = tiles.find(|tile| *tile.window().id() == window.id) else {
                continue;
            };
            // The frame, or the ring, is there instead. A ring is not on one that covers the
            // screen.
            let has_ring = tile.sizing_mode() == SizingMode::Normal && !tile.focus_ring().is_off();
            let has_light = !tile.options().layout.focus_frame.off || has_ring;
            let is_lit = tile.takes_light(false) || (!self.overview_open && self.is_active(window));
            // The light is in the switcher.
            let is_covered = !tile.options().layout.focus_frame.off && !tile.focus_frame().is_lit();
            let is_lit = is_lit && !is_covered;
            let color = match is_lit {
                true if has_light => continue,
                true => config.active_color,
                false => config.outline_color,
            };
            let color = faded(color, share * f64::from(tile.dimming_alpha()));
            let above = floating.iter().take_while(|(id, _)| **id != window.id);
            let above: Vec<_> = above.map(|(_, rect)| *rect).collect();
            push(self.rows_drawn_rect(cell.loc, window.rect), color, &above);
        }
    }

    fn is_active(&self, window: &RowsWindow<W::Id>) -> bool {
        self.active_window().map(|window| window.id()) == Some(&window.id)
    }

    /// A caption in the style of this output, without a limit to its width.
    fn plain_caption(&self, text: String, color: Color) -> Caption {
        let config = &self.options.overview.rows;
        Caption {
            text,
            mark: None,
            mark_color: config.active_color,
            icon: None,
            icon_stroke: Default::default(),
            font: config.font.clone(),
            size: CAPTION_SIZE,
            color,
            max_width: i32::from(i16::MAX),
            wrap: false,
            scale: self.scale().fractional_scale(),
        }
    }

    fn caption_windows(
        &self,
        cell: &Cell,
        windows: Vec<&RowsWindow<W::Id>>,
        share: f64,
        texts: &mut Vec<Text>,
    ) {
        let config = &self.options.overview.rows;
        let ws = &self.workspaces[cell.ws_idx];
        let columns = ws.scrolling().rows_columns();
        let scale = self.scale().fractional_scale();
        let zoom = self.rows.settled.zoom;
        let query = self.rows.picture.query.as_deref();
        let is_canvas = ws.is_rows_canvas();
        let is_searching = query.is_some();

        for window in &windows {
            let in_column = windows.iter().filter(|w| w.column == window.column).count();
            // On a canvas there is one line for all of them.
            let is_shown = match is_canvas {
                true => window.is_stop,
                false => window.line < MAX_CAPTIONS,
            };
            let mut tiles = ws.tiles();
            let tile = tiles.find(|tile| *tile.window().id() == window.id);
            let Some(tile) = tile.filter(|_| is_shown) else {
                continue;
            };

            // Under the first window of its column, in its width. The width is the one that the
            // window is going to have, so that the text is not drawn again on every frame.
            let head = windows.iter().find(|w| w.column == window.column);
            let left = match is_canvas {
                true => cell.rect.loc.x,
                false => head.map_or(cell.rect.loc.x, |head| head.rect.loc.x),
            };
            let width = match columns.get(window.column) {
                _ if is_canvas => ws.rows_inner_area().size.w,
                Some(column) => column.width,
                None => tile.tile_size().w,
            };
            let width = width * zoom - CAPTION_END;
            let top = cell.rect.loc.y + cell.rect.size.h;
            let top = top + CAPTION_GAP + window.line as f64 * CAPTION_LINE;
            let area = Rectangle::new(
                Point::from((left, top)),
                Size::from((f64::max(width, 1.), CAPTION_LINE)),
            );

            let is_aimed = match self.overview_open {
                true => self.rows.aim.as_ref() == Some(&window.id),
                false => self.is_active(window) && cell.ws_idx == self.active_workspace_idx,
            };
            let mut caption = self.plain_caption(String::new(), config.color);
            caption.max_width = (width * scale).floor() as i32;
            let mut block_out_from = None;

            let is_last_line = window.line == MAX_CAPTIONS - 1;
            if !is_canvas && is_last_line && in_column > MAX_CAPTIONS {
                caption.text = format!("+{} more", in_column - window.line);
            } else {
                let (title, app_id) = tile.window().title_bar_text();
                let is_given = |text: &String| !text.trim().is_empty();
                let title = title.filter(is_given).or(app_id.clone());
                let title = title.unwrap_or_default().replace('\n', " ");
                if self.rows.icons {
                    let app_id = app_id.unwrap_or_default();
                    let (icon, stroke) = config.icon(&app_id);
                    let icon = icon.map_or(PLAIN_ICON, |icon| &icon.path);
                    caption.icon = Some(String::from(icon));
                    caption.icon_stroke = stroke;
                }
                if is_aimed {
                    caption.color = config.active_color;
                }
                if is_searching {
                    caption.mark = find_ignoring_case(&title, query.unwrap_or_default());
                }
                caption.text = title;
                if is_canvas && windows.len() > 1 {
                    caption.text += &format!("  +{}", windows.len() - 1);
                }
                block_out_from = tile.window().rules().block_out_from;
            }

            texts.push(Text {
                caption,
                area,
                align: Align::Left,
                alpha: share as f32 * tile.dimming_alpha(),
                block_out_from,
            });
        }
    }

    fn number_of(&self, cell: &Cell, share: f64) -> Option<Text> {
        let config = &self.options.overview.rows;
        let number = visual_ws_idx(&self.workspaces, cell.ws_idx)? + 1;
        // The user is on this one, wherever the light is.
        let id = self.workspaces[cell.ws_idx].id();
        let color = match self.rows.stand {
            Some((stand, _)) if stand == id => config.active_color,
            _ => config.number_color,
        };
        let mut caption = self.plain_caption(number.to_string(), color);
        caption.font.clone_from(&config.number_font);
        caption.size = NUMBER_SIZE;
        let loc = Point::from((
            cell.rect.loc.x - NUMBER_GAP - NUMBER_WIDTH,
            cell.rect.loc.y + cell.rect.size.h + CAPTION_GAP,
        ));
        Some(Text {
            caption,
            area: Rectangle::new(loc, Size::from((NUMBER_WIDTH, CAPTION_LINE))),
            align: Align::Right,
            alpha: share as f32,
            block_out_from: None,
        })
    }

    fn draw_empty_workspace(
        &self,
        cell: &Cell,
        share: f64,
        lines: &mut Vec<(Rectangle<f64, Logical>, Color32F)>,
        texts: &mut Vec<Text>,
    ) {
        let config = &self.options.overview.rows;
        let id = self.workspaces[cell.ws_idx].id();
        let hint = self.insert_hint.as_ref().map(|hint| hint.workspace);
        let takes_window = hint == Some(InsertWorkspace::Existing(id));
        let lit = self.rows.hovered.or_else(|| {
            let stand = self.rows.stand.filter(|(_, is_lit)| *is_lit);
            stand.map(|(id, _)| id)
        });
        let is_lit = takes_window || (hint.is_none() && lit == Some(id));
        let (line_color, text_color) = match is_lit {
            true => (config.number_color, config.active_color),
            false => (config.empty_color, config.number_color),
        };

        let scale = self.scale().fractional_scale();
        let rect = cell.rect.to_physical_precise_round::<f64, i32>(scale);
        let rect = rect.to_f64().to_logical(scale);
        let sides = outline(rect, self.rows_line_width(), &[]).into_iter();
        lines.extend(sides.map(|side| (side, faded(line_color, share))));

        if config.empty_text.is_empty() {
            return;
        }
        let mut caption = self.plain_caption(config.empty_text.clone(), text_color);
        let place = self.rows.settled.place(id).unwrap_or(cell.rect);
        caption.max_width = ((place.size.w - 8.) * scale).floor() as i32;
        caption.wrap = true;
        texts.push(Text {
            caption,
            area: rect,
            align: Align::Center,
            alpha: share as f32,
            block_out_from: None,
        });
    }

    /// Draws everything besides the windows. It is over them.
    pub(in crate::layout) fn render_rows<R: NiriRenderer>(
        &self,
        renderer: &mut R,
        target: RenderTarget,
        push: &mut dyn FnMut(MonitorRenderElement<R>),
    ) {
        let picture = &self.rows.picture;
        if picture.texts.is_empty() && picture.lines.is_empty() {
            return;
        }
        let _span = tracy_client::span!("Monitor::render_rows");

        let push = &mut |elem: MonitorInnerRenderElement<R>| {
            let elem = RescaleRenderElement::from_element(elem, Point::default(), 1.);
            let relative = Relocate::Relative;
            push(RelocateRenderElement::from_element(
                elem,
                Point::default(),
                relative,
            ));
        };

        let scale = self.scale().fractional_scale();
        let view = Rectangle::from_size(self.view_size());
        for text in &picture.texts {
            let is_hidden = target.should_block_out(text.block_out_from);
            if text.alpha == 0. || is_hidden || !text.area.overlaps(view) {
                continue;
            }
            let texture = picture
                .cache
                .get(renderer.as_gles_renderer(), &text.caption);
            let Some(texture) = texture else { continue };

            let size = texture.logical_size();
            // A texture may be larger than its area.
            let (free_x, free_y) = (text.area.size.w - size.w, text.area.size.h - size.h);
            let x = match text.align {
                Align::Left => 0.,
                Align::Center => free_x / 2.,
                Align::Right => free_x,
            };
            let loc = text.area.loc + Point::from((x, free_y / 2.));
            let loc = loc.to_physical_precise_round(scale).to_logical(scale);
            let elem = TextureRenderElement::from_texture_buffer(
                texture,
                loc,
                text.alpha,
                None,
                None,
                Kind::Unspecified,
            );
            push(MonitorInnerRenderElement::Label(
                PrimaryGpuTextureRenderElement(elem),
            ));
        }

        for (loc, buffer) in &picture.lines {
            // The opacity is in the colour, so that a change of it is damage.
            let elem = SolidColorRenderElement::from_buffer(buffer, *loc, 1., Kind::Unspecified);
            push(MonitorInnerRenderElement::SolidColor(elem));
        }
    }

    /// Whether the backdrop is all there is behind the windows.
    pub fn is_background_covered(&self) -> bool {
        self.is_in_rows() && self.overview_share() == 1.
    }

    /// The backdrop as it comes over the background of the desktop.
    pub fn rows_cover(&self, backdrop: Color32F) -> SolidColorRenderElement {
        let share = self.overview_share() as f32;
        let commit = (f64::from(share) * 1e6) as usize;
        SolidColorRenderElement::new(
            self.rows.picture.cover_id.clone(),
            Rectangle::from_size(self.view_size()),
            commit.into(),
            backdrop * share,
            Kind::Unspecified,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rectangle<f64, Logical> {
        Rectangle::new(Point::from((x, y)), Size::from((w, h)))
    }

    #[test]
    fn outlines_are_inside_and_under_what_covers_them() {
        let area = |rects: &[Rectangle<f64, Logical>]| -> f64 {
            rects.iter().map(|rect| rect.size.w * rect.size.h).sum()
        };
        let whole = outline(rect(10., 10., 100., 50.), 1., &[]);
        assert_eq!(area(&whole), 2. * 100. + 2. * 48.);
        for (idx, side) in whole.iter().enumerate() {
            assert!(rect(10., 10., 100., 50.).contains_rect(*side));
            assert!(whole[idx + 1..].iter().all(|other| !side.overlaps(*other)));
        }

        // The left half of it is covered.
        let half = outline(rect(10., 10., 100., 50.), 1., &[rect(0., 0., 60., 100.)]);
        assert_eq!(area(&half), 2. * 50. + 48.);
        assert_eq!(outline(rect(0., 0., 2., 50.), 1., &[]), []);
    }

    #[test]
    fn an_empty_query_is_none() {
        let mut picture = RowsPicture::default();
        assert!(!picture.set_query(Some(" ")));
        assert!(picture.set_query(Some("zen")));
        assert!(!picture.set_query(Some("zen")));
        assert!(picture.set_query(None));
    }
}
