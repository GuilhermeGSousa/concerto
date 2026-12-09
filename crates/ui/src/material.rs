use concerto_color::{Color, LinearRgba, Srgba};
use concerto_ecs::component::Component;
use concerto_foundation::assets::{Asset, LoadableAsset, handle::AssetHandle};
use concerto_render::{AsBindGroup, assets::texture::Texture, assets::vertex::VertexBufferLayout};

use glam::Vec2;

use crate::{node::UIBox, vertex::UIVertex};

const CURVE_STEPS: usize = 24;
const CURVE_WIDTH: f32 = 2.0;
const GRID_WIDTH: f32 = 1.0;
const GRID_MAJOR_EVERY: u32 = 8;

/// What a [`UIMaterial`] draws inside its node.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum UIShape {
    /// The node's box, with its border, rounded corners, rotation, gradient and texture.
    #[default]
    Box,
    /// A stroked curve, in `color`, with the box's other settings ignored.
    Curve(UICurve),
    /// The lines of a square grid over the whole node, the minor ones in `color`, with the box's
    /// other settings ignored.
    Grid(UIGrid),
}

/// The lines of a square grid, the shape [`UIShape::Grid`] draws.
///
/// Lines run both ways, `spacing` logical pixels apart, and one of each passes through `origin`,
/// in logical pixels from the top left of the node. Every `major_every`th line, counted from the
/// ones through `origin`, is a major line in `major_color`; the rest are minor lines in the
/// material's colour. As `spacing` falls from 12 to 6 logical pixels the minor lines fade out and
/// the major lines take on the minor lines' colour, so a grid zoomed far out keeps the weight of a
/// minor grid.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct UIGrid {
    /// The distance between neighbouring lines, in logical pixels.
    pub spacing: f32,
    /// A point both a horizontal and a vertical major line pass through.
    pub origin: Vec2,
    /// How many spaces apart the major lines are; 1 makes every line major.
    pub major_every: u32,
    /// The colour of the major lines.
    pub major_color: Color,
    /// The width of every line, in logical pixels.
    pub width: f32,
}

impl UIGrid {
    /// A grid of 1 px lines `spacing` apart through the node's top left, every 8th a major line in
    /// `major_color`.
    pub fn new(spacing: f32, major_color: Color) -> Self {
        Self {
            spacing,
            origin: Vec2::ZERO,
            major_every: GRID_MAJOR_EVERY,
            major_color,
            width: GRID_WIDTH,
        }
    }

    /// Moves the grid so that major lines pass through `origin`.
    pub fn with_origin(mut self, origin: Vec2) -> Self {
        self.origin = origin;
        self
    }

    /// Makes every `every`th line a major line.
    pub fn with_major_every(mut self, every: u32) -> Self {
        self.major_every = every;
        self
    }

    /// Sets the width of every line, in logical pixels.
    pub fn with_width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }
}

/// A stroked cubic Bézier, the shape [`UIShape::Curve`] draws.
///
/// Its points are in logical pixels from the top left of the node it is drawn in. The stroke
/// runs from `from` to `to`, leaving `from` towards `from_handle` and arriving at `to` from
/// `to_handle`.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct UICurve {
    /// Where the curve starts.
    pub from: Vec2,
    /// The control point that sets the direction the curve leaves `from` in.
    pub from_handle: Vec2,
    /// The control point that sets the direction the curve reaches `to` from.
    pub to_handle: Vec2,
    /// Where the curve ends.
    pub to: Vec2,
    /// The width of the stroke, in logical pixels.
    pub width: f32,
    /// The length of an arrowhead whose tip is at `to`, as wide at its base as it is long.
    ///
    /// The arrowhead points along the curve where it ends, and the stroke stops at its base.
    pub arrow: Option<f32>,
}

impl UICurve {
    /// A curve 2 px wide, without an arrowhead.
    pub fn new(from: Vec2, from_handle: Vec2, to_handle: Vec2, to: Vec2) -> Self {
        Self {
            from,
            from_handle,
            to_handle,
            to,
            width: CURVE_WIDTH,
            arrow: None,
        }
    }

    /// Sets the stroke's width, in logical pixels.
    pub fn with_width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// Ends the curve in an arrowhead `size` logical pixels long.
    pub fn with_arrow(mut self, size: f32) -> Self {
        self.arrow = Some(size);
        self
    }

    /// The point a fraction `t` along the curve's parameter, `from` at 0 and `to` at 1.
    pub fn point_at(&self, t: f32) -> Vec2 {
        let rest = 1.0 - t;
        self.from * (rest * rest * rest)
            + self.from_handle * (3.0 * rest * rest * t)
            + self.to_handle * (3.0 * rest * t * t)
            + self.to * (t * t * t)
    }

    /// The same curve moved by `by`.
    pub fn offset(self, by: Vec2) -> Self {
        Self {
            from: self.from + by,
            from_handle: self.from_handle + by,
            to_handle: self.to_handle + by,
            to: self.to + by,
            ..self
        }
    }

    /// The box that holds the whole stroke and arrowhead, in the curve's own coordinates.
    pub fn bounds(&self) -> UIBox {
        let points = [self.from, self.from_handle, self.to_handle, self.to];
        let grow = Vec2::splat(self.width / 2.0 + self.arrow.unwrap_or(0.0));
        let min = points.into_iter().reduce(Vec2::min).unwrap_or_default() - grow;
        let max = points.into_iter().reduce(Vec2::max).unwrap_or_default() + grow;
        UIBox {
            min,
            size: max - min,
        }
    }

    /// How far `point` is from the curve's centre line, or 0 inside its arrowhead.
    ///
    /// The curve is measured as 24 straight pieces, as the UI shader draws it.
    pub fn distance(&self, point: Vec2) -> f32 {
        let mut nearest = f32::INFINITY;
        let mut previous = self.from;
        for step in 1..=CURVE_STEPS {
            let next = self.point_at(step as f32 / CURVE_STEPS as f32);
            nearest = nearest.min(segment_distance(point, previous, next));
            previous = next;
        }
        match self.arrowhead() {
            Some(head) => nearest.min(head.distance(point)),
            None => nearest,
        }
    }

    pub(crate) fn scaled(self, by: f32) -> Self {
        Self {
            from: self.from * by,
            from_handle: self.from_handle * by,
            to_handle: self.to_handle * by,
            to: self.to * by,
            arrow: self.arrow.map(|size| size * by),
            ..self
        }
    }

    fn direction_at_end(&self) -> Vec2 {
        [self.to_handle, self.from_handle, self.from]
            .into_iter()
            .map(|before| self.to - before)
            .find(|run| run.length_squared() > f32::EPSILON)
            .map_or(Vec2::X, Vec2::normalize)
    }

    fn arrowhead(&self) -> Option<Arrowhead> {
        let size = self.arrow?;
        let direction = self.direction_at_end();
        let base = self.to - direction * size;
        let side = direction.perp() * (size / 2.0);
        Some(Arrowhead {
            tip: self.to,
            left: base + side,
            right: base - side,
        })
    }
}

struct Arrowhead {
    tip: Vec2,
    left: Vec2,
    right: Vec2,
}

impl Arrowhead {
    fn distance(&self, point: Vec2) -> f32 {
        let corners = [self.tip, self.left, self.right];
        let edges = [0, 1, 2].map(|index| {
            let start = corners[index];
            let end = corners[(index + 1) % 3];
            (end - start).perp_dot(point - start)
        });
        if edges.iter().all(|&edge| edge >= 0.0) || edges.iter().all(|&edge| edge <= 0.0) {
            return 0.0;
        }
        (0..3)
            .map(|index| segment_distance(point, corners[index], corners[(index + 1) % 3]))
            .fold(f32::INFINITY, f32::min)
    }
}

fn segment_distance(point: Vec2, start: Vec2, end: Vec2) -> f32 {
    let run = end - start;
    let along = (point - start).dot(run) / run.length_squared().max(f32::EPSILON);
    point.distance(start + run * along.clamp(0.0, 1.0))
}

/// A fill the UI shader computes per pixel in place of `color`'s RGB.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum UIGradient {
    /// No gradient: `color` fills the node.
    #[default]
    None,
    /// Saturation from 0 at the left to 1 at the right, value from 1 at the top to 0 at the bottom, at `hue` degrees, in sRGB.
    SaturationValue {
        /// The hue, in degrees.
        hue: f32,
    },
    /// Hue from 0 to 360 degrees, left to right, at full saturation and value.
    Hue,
    /// `color`, in sRGB, from alpha 0 at the left to 1 at the right, over a checkerboard of `cell` logical pixels.
    Alpha {
        /// The colour faded in.
        color: Srgba,
        /// The side of a checkerboard square, in logical pixels.
        cell: f32,
    },
}

/// Material for UI elements.
#[derive(Component, Asset, AsBindGroup, serde::Serialize, serde::Deserialize)]
#[material(
    vertex_shader = include_str!("shaders/ui.wgsl"),
    fragment_shader = include_str!("shaders/ui.wgsl"),
    camera = false,
    depth_stencil = "none",
    blend = "alpha",
    vertex_layouts = vec![UIVertex::describe()],
)]
#[require(concerto_render::components::render_entity::SyncWithRenderWorld)]
pub struct UIMaterial {
    /// Background fill colour (RGBA, values in `[0.0, 1.0]`).
    #[uniform(0)]
    pub color: LinearRgba,

    /// Border outline colour (RGBA).
    ///
    /// Only visible when [`border_width`](Self::border_width) is above 0.
    #[uniform(1)]
    pub border_color: LinearRgba,

    /// GPU-side shape parameters, managed by the engine.
    ///
    /// Do not set it; set [`border_width`](Self::border_width) and
    /// [`corner_radius`](Self::corner_radius) instead. It also carries the node's
    /// laid-out size.
    #[uniform(2)]
    pub border_params: [f32; 4],

    /// GPU-side shape flags, managed by the engine.
    ///
    /// Do not set it; set [`rotation`](Self::rotation), [`texture`](Self::texture)
    /// and [`gradient`](Self::gradient) instead.
    #[uniform(3)]
    pub flags: [f32; 4],

    /// Optional texture, multiplied by [`color`](Self::color).
    #[texture(4)]
    #[sampler(5)]
    pub texture: Option<AssetHandle<Texture>>,

    /// GPU-side gradient parameters, managed by the engine.
    ///
    /// Do not set it; set [`gradient`](Self::gradient) instead.
    #[uniform(6)]
    pub gradient_params: [f32; 4],

    /// GPU-side gradient colour, managed by the engine.
    ///
    /// Do not set it; set [`gradient`](Self::gradient) instead.
    #[uniform(7)]
    pub gradient_color: [f32; 4],

    /// Border width in logical pixels.
    ///
    /// The engine derives [`border_params`](Self::border_params) from it.
    pub border_width: f32,

    /// Corner radius in logical pixels, clamped to half the node's shorter side.
    pub corner_radius: f32,

    /// Rotation of the drawn shape within its node, in radians.
    pub rotation: f32,

    /// A computed fill drawn in place of [`color`](Self::color)'s RGB.
    ///
    /// Its alpha still comes from `color`.
    pub gradient: UIGradient,

    /// GPU-side shape data, managed by the engine.
    ///
    /// Do not set it; set [`shape`](Self::shape) instead.
    #[uniform(8)]
    pub shape_a: [f32; 4],

    /// GPU-side shape data, managed by the engine.
    ///
    /// Do not set it; set [`shape`](Self::shape) instead.
    #[uniform(9)]
    pub shape_b: [f32; 4],

    /// GPU-side shape data, managed by the engine.
    ///
    /// Do not set it; set [`shape`](Self::shape) instead.
    #[uniform(10)]
    pub shape_c: [f32; 4],

    /// What the material draws: the node's box, a curve inside it, or a grid over it.
    pub shape: UIShape,
}

impl LoadableAsset for UIMaterial {}

impl UIMaterial {
    /// A plain filled rectangle with no border.
    pub fn flat(color: Color) -> Self {
        Self {
            color: color.to_linear(),
            border_color: LinearRgba::TRANSPARENT,
            border_width: 0.0,
            corner_radius: 0.0,
            border_params: [0.0; 4],
            flags: [0.0; 4],
            texture: None,
            gradient_params: [0.0; 4],
            gradient_color: [0.0; 4],
            rotation: 0.0,
            gradient: UIGradient::None,
            shape_a: [0.0; 4],
            shape_b: [0.0; 4],
            shape_c: [0.0; 4],
            shape: UIShape::Box,
        }
    }

    /// A curve stroked in `color`, its points relative to the node's top left.
    pub fn curve(color: Color, curve: UICurve) -> Self {
        Self {
            shape: UIShape::Curve(curve),
            ..Self::flat(color)
        }
    }

    /// A grid's lines over the whole node, the minor ones in `color`.
    pub fn grid(color: Color, grid: UIGrid) -> Self {
        Self {
            shape: UIShape::Grid(grid),
            ..Self::flat(color)
        }
    }

    /// A filled rectangle with a solid-colour border.
    pub fn with_border(color: Color, border_color: Color, border_width: f32) -> Self {
        Self {
            color: color.to_linear(),
            border_color: border_color.to_linear(),
            border_width,
            corner_radius: 0.0,
            border_params: [border_width, 0.0, 0.0, 0.0],
            flags: [0.0; 4],
            texture: None,
            gradient_params: [0.0; 4],
            gradient_color: [0.0; 4],
            rotation: 0.0,
            gradient: UIGradient::None,
            shape_a: [0.0; 4],
            shape_b: [0.0; 4],
            shape_c: [0.0; 4],
            shape: UIShape::Box,
        }
    }
}

impl Default for UIMaterial {
    fn default() -> Self {
        Self::flat(Color::WHITE)
    }
}
