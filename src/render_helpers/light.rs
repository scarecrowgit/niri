//! ashd: render elements of the light on the focused window ([`crate::layout::focus_frame`],
//! [`crate::layout::beam`]).

use std::collections::HashMap;
use std::rc::Rc;

use niri_config::focus_light::MAX_STOPS;
use niri_config::{Color, CornerRadius};
use smithay::backend::renderer::element::{Element, Id, Kind, RenderElement, UnderlyingStorage};
use smithay::backend::renderer::gles::{GlesError, GlesFrame, GlesRenderer, Uniform};
use smithay::backend::renderer::utils::{CommitCounter, DamageSet, OpaqueRegions};
use smithay::utils::user_data::UserDataMap;
use smithay::utils::{Buffer, Logical, Physical, Point, Rectangle, Scale, Size, Transform};

use super::renderer::NiriRenderer;
use super::shader_element::ShaderRenderElement;
use super::shaders::{ProgramType, Shaders};
use crate::backend::tty::{TtyFrame, TtyRenderer, TtyRendererError};
use crate::render_helpers::renderer::AsGlesFrame as _;

/// Where and how a part of the frame or of its glow is drawn. All positions are relative to the
/// box that the colours run through.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameParams {
    /// What this element covers.
    pub area: Rectangle<f64, Logical>,
    /// The outer edge of the frame, or the rectangle that is blurred.
    pub box_size: Size<f64, Logical>,
    pub box_radius: CornerRadius,
    /// Size of a pixel of the screen.
    pub pixel: f64,
    pub width: f64,
    /// 0 draws the frame, anything else a glow.
    pub sigma: f64,
    /// What the glow does not cover.
    pub hole: Rectangle<f64, Logical>,
    pub hole_radius: CornerRadius,
    /// Opacity at the top and at the bottom.
    pub fade: (f64, f64),
    /// Only what is to the left of this is there.
    pub reveal: f64,
    /// The share of the gradient that a step in each direction is.
    pub gradient: (f64, f64),
    /// The last one repeats if there are less.
    pub stops: [(Color, f64); MAX_STOPS],
}

/// The path of the beam and its look, in the coordinates that the element is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeamParams {
    /// What this element covers.
    pub area: Rectangle<f64, Logical>,
    pub start: Point<f64, Logical>,
    pub end: Point<f64, Logical>,
    pub run_x: f64,
    pub bend: f64,
    pub pixel: f64,
    pub color: Color,
    pub width: f64,
    pub opacity: f64,
    /// Width, standard deviation and opacity.
    pub glow: (f64, f64, f64),
    pub ramp: f64,
}

// There are a few of them at a time.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Copy, PartialEq)]
enum Params {
    Frame(FrameParams),
    Beam(BeamParams),
}

/// A piece of light. It has damage only when something about it changes.
#[derive(Debug, Clone)]
pub struct LightRenderElement {
    inner: ShaderRenderElement,
    params: Option<Params>,
}

fn point(point: Point<f64, Logical>) -> [f32; 2] {
    [point.x as f32, point.y as f32]
}

fn size(size: Size<f64, Logical>) -> [f32; 2] {
    [size.w as f32, size.h as f32]
}

impl LightRenderElement {
    fn empty(program: ProgramType) -> Self {
        Self {
            inner: ShaderRenderElement::empty(program, Kind::Unspecified),
            params: None,
        }
    }

    pub fn frame() -> Self {
        Self::empty(ProgramType::FocusFrame)
    }

    pub fn beam() -> Self {
        Self::empty(ProgramType::FocusBeam)
    }

    pub fn update_frame(&mut self, params: FrameParams) {
        let new = Some(Params::Frame(params));
        if self.params == new {
            return;
        }
        self.params = new;

        let at = params.stops.map(|(_, at)| at as f32);
        let color = params.stops.map(|(color, _)| color.to_array_premul());
        let hole = [params.hole.loc.x, params.hole.loc.y];
        let hole = [hole[0], hole[1], params.hole.size.w, params.hole.size.h].map(|x| x as f32);
        self.update_inner(
            params.area.size,
            Rc::new([
                Uniform::new("elem_offset", point(params.area.loc)),
                Uniform::new("elem_size", size(params.area.size)),
                Uniform::new("box_size", size(params.box_size)),
                Uniform::new("box_radius", <[f32; 4]>::from(params.box_radius)),
                Uniform::new("px", params.pixel as f32),
                Uniform::new("width", params.width as f32),
                Uniform::new("sigma", params.sigma as f32),
                Uniform::new("hole", hole),
                Uniform::new("hole_radius", <[f32; 4]>::from(params.hole_radius)),
                Uniform::new("fade", [params.fade.0 as f32, params.fade.1 as f32]),
                Uniform::new("reveal", params.reveal as f32),
                Uniform::new(
                    "grad_vec",
                    [params.gradient.0 as f32, params.gradient.1 as f32],
                ),
                Uniform::new("at0", [at[0], at[1], at[2], at[3]]),
                Uniform::new("at1", [at[4], at[5], at[6], at[7]]),
                Uniform::new("color0", color[0]),
                Uniform::new("color1", color[1]),
                Uniform::new("color2", color[2]),
                Uniform::new("color3", color[3]),
                Uniform::new("color4", color[4]),
                Uniform::new("color5", color[5]),
                Uniform::new("color6", color[6]),
                Uniform::new("color7", color[7]),
            ]),
        );
    }

    pub fn update_beam(&mut self, params: BeamParams) {
        let new = Some(Params::Beam(params));
        if self.params == new {
            return;
        }
        self.params = new;

        let (width, sigma, opacity) = params.glow;
        self.update_inner(
            params.area.size,
            Rc::new([
                Uniform::new("elem_offset", point(params.area.loc)),
                Uniform::new("elem_size", size(params.area.size)),
                Uniform::new("px", params.pixel as f32),
                Uniform::new("start", point(params.start)),
                Uniform::new("end", point(params.end)),
                Uniform::new("run_x", params.run_x as f32),
                Uniform::new("bend", params.bend as f32),
                Uniform::new("color", params.color.to_array_premul()),
                Uniform::new("width", params.width as f32),
                Uniform::new("opacity", params.opacity as f32),
                Uniform::new("glow", [width as f32, sigma as f32, opacity as f32]),
                Uniform::new("ramp", params.ramp as f32),
            ]),
        );
    }

    fn update_inner(&mut self, size: Size<f64, Logical>, uniforms: Rc<[Uniform<'static>]>) {
        self.inner
            .update(size, None, 1., 1., uniforms, HashMap::new());
    }

    pub fn damage_all(&mut self) {
        self.inner.damage_all();
    }

    pub fn with_location(mut self, location: Point<f64, Logical>) -> Self {
        self.inner = self.inner.with_location(location);
        self
    }

    pub fn has_shader(&self, renderer: &mut impl NiriRenderer) -> bool {
        let program = match self.params {
            Some(Params::Beam(_)) => ProgramType::FocusBeam,
            _ => ProgramType::FocusFrame,
        };
        Shaders::get(renderer).program(program).is_some()
    }
}

impl Element for LightRenderElement {
    fn id(&self) -> &Id {
        self.inner.id()
    }

    fn current_commit(&self) -> CommitCounter {
        self.inner.current_commit()
    }

    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.inner.geometry(scale)
    }

    fn transform(&self) -> Transform {
        self.inner.transform()
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        self.inner.src()
    }

    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.inner.damage_since(scale, commit)
    }

    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        self.inner.opaque_regions(scale)
    }

    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }

    fn kind(&self) -> Kind {
        self.inner.kind()
    }
}

impl RenderElement<GlesRenderer> for LightRenderElement {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        RenderElement::<GlesRenderer>::draw(
            &self.inner,
            frame,
            src,
            dst,
            damage,
            opaque_regions,
            cache,
        )
    }

    fn underlying_storage(&self, renderer: &mut GlesRenderer) -> Option<UnderlyingStorage<'_>> {
        self.inner.underlying_storage(renderer)
    }
}

impl<'render> RenderElement<TtyRenderer<'render>> for LightRenderElement {
    fn draw(
        &self,
        frame: &mut TtyFrame<'_, '_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), TtyRendererError<'render>> {
        let frame = frame.as_gles_frame();
        RenderElement::<GlesRenderer>::draw(self, frame, src, dst, damage, opaque_regions, cache)?;
        Ok(())
    }

    fn underlying_storage(
        &self,
        renderer: &mut TtyRenderer<'render>,
    ) -> Option<UnderlyingStorage<'_>> {
        self.inner.underlying_storage(renderer)
    }
}
