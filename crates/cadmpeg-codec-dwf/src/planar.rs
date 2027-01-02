// SPDX-License-Identifier: Apache-2.0
//! Shared 2D planar geometry representation, affine transforms, unit scaling,
//! and neutral CADIR lowering for Autodesk `W2D` and `DWFx` XPS `FixedPage`
//! streams.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::construction::{Construction, FrameValue};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, EntityForm, EntityRole, Planar, PlanarCurve, Sketch,
    SketchEntity, SketchLoop, SketchOrigin, SketchPlane, SketchSolve, SketchText, TextAlign,
    TextContent, TextHorizontalBox,
};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::BoundaryUse;
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, BodyId, CoedgeId, CurveId, EdgeId, FaceId, LayerId, LoopId,
    PointId, ProductDefinitionId, RegionId, ShellId, SurfaceId, TessellationId, VertexId,
};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::scalar::{
    Angle, FinitePoint2, FinitePoint3, FiniteVector3, Length, ParameterInterval, PositiveLength,
    UnitVector2, UnitVector3,
};
use cadmpeg_ir::tessellation::{Meshed, ShadedVertex, Tessellation, TessellationMesh};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Color, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop,
    LoopBoundary, LoopRing, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::CadIr;

/// Minimum non-zero curve extent or radius accepted into neutral geometry (mm).
pub(crate) const MIN_CURVE_EXTENT: f64 = 1e-9;

/// Relative tolerance for treating transformed circle axes as conformal.
const CONFORMAL_AXIS_TOL: f64 = 1e-6;

/// Millimeters per inch (exact international inch).
#[cfg(test)]
pub(crate) const MM_PER_INCH: f64 = cadmpeg_ir::design::units::UnitSymbol::In.canonical().0;

/// Millimeters per XPS/CSS 96-DPI device-independent pixel.
pub(crate) const XPS_PX_TO_MM: f64 = cadmpeg_ir::design::units::MM_PER_CSS_PX;

/// Converts a DWF/XPS unit token into millimeters per source unit.
pub(crate) fn unit_to_mm(name: &str) -> Option<f64> {
    use cadmpeg_ir::design::units::UnitSymbol;
    let lower = name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "mm" | "millimeter" | "millimeters" | "millimetre" | "millimetres" => {
            Some(UnitSymbol::Mm.canonical().0)
        }
        "cm" | "centimeter" | "centimeters" | "centimetre" | "centimetres" => {
            Some(UnitSymbol::Cm.canonical().0)
        }
        "m" | "meter" | "meters" | "metre" | "metres" => Some(UnitSymbol::M.canonical().0),
        "km" | "kilometer" | "kilometers" | "kilometre" | "kilometres" => {
            Some(UnitSymbol::Km.canonical().0)
        }
        "um" | "micron" | "microns" | "micrometer" | "micrometers" => {
            Some(UnitSymbol::Um.canonical().0)
        }
        "in" | "inch" | "inches" => Some(UnitSymbol::In.canonical().0),
        "ft" | "foot" | "feet" => Some(UnitSymbol::Ft.canonical().0),
        "yd" | "yard" | "yards" => Some(UnitSymbol::Yd.canonical().0),
        "pt" | "point" | "points" => Some(cadmpeg_ir::design::units::MM_PER_POINT),
        "px" | "pixel" | "pixels" => Some(XPS_PX_TO_MM),
        _ => None,
    }
}

/// 8-bit RGBA color value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Rgba {
    pub(crate) r: u8,
    pub(crate) g: u8,
    pub(crate) b: u8,
    pub(crate) a: u8,
}

impl Rgba {
    pub(crate) const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub(crate) const fn with_alpha(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
}

/// Resolved stroke/fill appearance for a 2D curve or text item.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct StrokeStyle {
    pub(crate) color: Option<Rgba>,
    pub(crate) line_weight_mm: Option<f64>,
}

/// 2D affine transform `[a, b, c, d, e, f]` mapping `(x, y)` to
/// `(a*x + c*y + e, b*x + d*y + f)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Affine2 {
    pub(crate) a: f64,
    pub(crate) b: f64,
    pub(crate) c: f64,
    pub(crate) d: f64,
    pub(crate) e: f64,
    pub(crate) f: f64,
}

impl Default for Affine2 {
    fn default() -> Self {
        Self::identity()
    }
}

impl Affine2 {
    pub(crate) const fn identity() -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: 0.0,
            f: 0.0,
        }
    }

    pub(crate) const fn new(m00: f64, m10: f64, m01: f64, m11: f64, tx: f64, ty: f64) -> Self {
        Self {
            a: m00,
            b: m10,
            c: m01,
            d: m11,
            e: tx,
            f: ty,
        }
    }

    pub(crate) const fn uniform_scale(scale: f64) -> Self {
        Self::new(scale, 0.0, 0.0, scale, 0.0, 0.0)
    }

    pub(crate) fn is_finite(self) -> bool {
        self.a.is_finite()
            && self.b.is_finite()
            && self.c.is_finite()
            && self.d.is_finite()
            && self.e.is_finite()
            && self.f.is_finite()
    }

    /// Composes `self` after `inner`: `(self * inner)(p) = self(inner(p))`.
    pub(crate) fn mul(self, inner: Self) -> Self {
        Self {
            a: self.a * inner.a + self.c * inner.b,
            b: self.b * inner.a + self.d * inner.b,
            c: self.a * inner.c + self.c * inner.d,
            d: self.b * inner.c + self.d * inner.d,
            e: self.a * inner.e + self.c * inner.f + self.e,
            f: self.b * inner.e + self.d * inner.f + self.f,
        }
    }

    pub(crate) fn apply_point(self, p: [f64; 2]) -> Option<[f64; 2]> {
        let x = self.a * p[0] + self.c * p[1] + self.e;
        let y = self.b * p[0] + self.d * p[1] + self.f;
        (x.is_finite() && y.is_finite()).then_some([x, y])
    }

    pub(crate) fn apply_vec(self, v: [f64; 2]) -> Option<[f64; 2]> {
        let x = self.a * v[0] + self.c * v[1];
        let y = self.b * v[0] + self.d * v[1];
        (x.is_finite() && y.is_finite()).then_some([x, y])
    }

    /// Transforms a circle or circular arc into an exact circle, arc, or ellipse.
    pub(crate) fn apply_arc(
        self,
        center: [f64; 2],
        radius: f64,
        range: Option<[f64; 2]>,
    ) -> Option<PlanarCurve2> {
        if !radius.is_finite() || radius <= MIN_CURVE_EXTENT {
            return None;
        }
        let tc = self.apply_point(center)?;
        let u = self.apply_vec([radius, 0.0])?;
        let v = self.apply_vec([0.0, radius])?;
        let det = self.a * self.d - self.b * self.c;
        if det.abs() <= MIN_CURVE_EXTENT * MIN_CURVE_EXTENT {
            return None;
        }
        let dot = u[0] * v[0] + u[1] * v[1];
        let lu = u[0].portable_hypot(u[1]);
        let lv = v[0].portable_hypot(v[1]);
        if lu <= MIN_CURVE_EXTENT || lv <= MIN_CURVE_EXTENT {
            return None;
        }
        let conformal = dot.abs() <= CONFORMAL_AXIS_TOL * lu * lv
            && (lu - lv).abs() <= CONFORMAL_AXIS_TOL * lu.max(lv);
        if conformal {
            match range {
                None => Some(PlanarCurve2::Circle {
                    center: tc,
                    radius: lu,
                }),
                Some([a0, a1]) => {
                    let (s0, c0) = a0.portable_sin_cos();
                    let (s1, c1) = a1.portable_sin_cos();
                    let p0 = self.apply_vec([radius * c0, radius * s0])?;
                    let p1 = self.apply_vec([radius * c1, radius * s1])?;
                    let t0 = f64::portable_atan2(p0[1], p0[0]);
                    let t1 = f64::portable_atan2(p1[1], p1[0]);
                    let (start, end) = if det < 0.0 { (t1, t0) } else { (t0, t1) };
                    Some(PlanarCurve2::Arc {
                        center: tc,
                        radius: lu,
                        start,
                        end,
                    })
                }
            }
        } else {
            // Convert transformed conjugate axes `(u, v)` into principal axes via
            // symmetric eigendecomposition of `M M^T` where `M = [u, v]`.
            let (major, radii, phase) = conjugate_axes_to_ellipse(u, v)?;
            match range {
                None => Some(PlanarCurve2::Ellipse {
                    center: tc,
                    major,
                    radii,
                    range: None,
                }),
                Some([a0, a1]) => {
                    let p0 = map_ellipse_param(u, v, major, radii, a0)?;
                    let p1 = map_ellipse_param(u, v, major, radii, a1)?;
                    let (start, end) = if det < 0.0 {
                        (p1 - phase, p0 - phase)
                    } else {
                        (p0 - phase, p1 - phase)
                    };
                    Some(PlanarCurve2::Ellipse {
                        center: tc,
                        major,
                        radii,
                        range: Some([start + phase, end + phase]),
                    })
                }
            }
        }
    }

    /// Transforms an axis-aligned or tilted ellipse into CAD coordinates.
    pub(crate) fn apply_ellipse(
        self,
        center: [f64; 2],
        rx: f64,
        ry: f64,
        tilt_rad: f64,
        range: Option<[f64; 2]>,
    ) -> Option<PlanarCurve2> {
        if !rx.is_finite() || !ry.is_finite() || rx <= MIN_CURVE_EXTENT || ry <= MIN_CURVE_EXTENT {
            return None;
        }
        let tc = self.apply_point(center)?;
        let (st, ct) = tilt_rad.portable_sin_cos();
        let u = self.apply_vec([rx * ct, rx * st])?;
        let v = self.apply_vec([-ry * st, ry * ct])?;
        let det = self.a * self.d - self.b * self.c;
        if det.abs() <= MIN_CURVE_EXTENT * MIN_CURVE_EXTENT {
            return None;
        }
        let (major, radii, _) = conjugate_axes_to_ellipse(u, v)?;
        let mapped_range = match range {
            None => None,
            Some([a0, a1]) => {
                let t0 = map_ellipse_param(u, v, major, radii, a0)?;
                let t1 = map_ellipse_param(u, v, major, radii, a1)?;
                Some(if det < 0.0 { [t1, t0] } else { [t0, t1] })
            }
        };
        Some(PlanarCurve2::Ellipse {
            center: tc,
            major,
            radii,
            range: mapped_range,
        })
    }
}

fn conjugate_axes_to_ellipse(
    axis_u: [f64; 2],
    axis_v: [f64; 2],
) -> Option<([f64; 2], [f64; 2], f64)> {
    let cxx = axis_u[0] * axis_u[0] + axis_v[0] * axis_v[0];
    let cxy = axis_u[0] * axis_u[1] + axis_v[0] * axis_v[1];
    let cyy = axis_u[1] * axis_u[1] + axis_v[1] * axis_v[1];
    let trace = cxx + cyy;
    let diff = cxx - cyy;
    let disc = diff.portable_hypot(2.0 * cxy);
    let l1 = 0.5 * (trace + disc);
    let l2 = 0.5 * (trace - disc);
    if !l1.is_finite() || !l2.is_finite() || l1 <= 0.0 || l2 <= 0.0 {
        return None;
    }
    let r_major = l1.sqrt();
    let r_minor = l2.sqrt();
    if r_major <= MIN_CURVE_EXTENT || r_minor <= MIN_CURVE_EXTENT {
        return None;
    }
    let angle = if cxy.abs() <= 1e-18 && diff >= 0.0 {
        0.0
    } else if cxy.abs() <= 1e-18 {
        std::f64::consts::FRAC_PI_2
    } else {
        0.5 * f64::portable_atan2(2.0 * cxy, diff)
    };
    let (sa, ca) = angle.portable_sin_cos();
    Some(([ca, sa], [r_major, r_minor], 0.0))
}

fn map_ellipse_param(
    u: [f64; 2],
    v: [f64; 2],
    major: [f64; 2],
    radii: [f64; 2],
    theta: f64,
) -> Option<f64> {
    let (s, c) = theta.portable_sin_cos();
    let px = u[0] * c + v[0] * s;
    let py = u[1] * c + v[1] * s;
    let minor = [-major[1], major[0]];
    let local_x = (px * major[0] + py * major[1]) / radii[0];
    let local_y = (px * minor[0] + py * minor[1]) / radii[1];
    let out = f64::portable_atan2(local_y, local_x);
    out.is_finite().then_some(out)
}

/// One lowered 2D curve in canonical CAD XY millimeters.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PlanarCurve2 {
    Line {
        start: [f64; 2],
        end: [f64; 2],
    },
    Circle {
        center: [f64; 2],
        radius: f64,
    },
    Arc {
        center: [f64; 2],
        radius: f64,
        start: f64,
        end: f64,
    },
    Ellipse {
        center: [f64; 2],
        major: [f64; 2],
        radii: [f64; 2],
        range: Option<[f64; 2]>,
    },
    QuadraticBezier {
        poles: [[f64; 2]; 3],
    },
    CubicBezier {
        poles: [[f64; 2]; 4],
    },
}

/// One closed sequence of curves belonging to a single layer/sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlanarLoop2 {
    pub(crate) curve_indices: Vec<usize>,
}

/// One lowered 2D text annotation in canonical CAD XY millimeters.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlanarText2 {
    pub(crate) content: String,
    pub(crate) anchor: [f64; 2],
    pub(crate) font: Option<String>,
    pub(crate) height_mm: Option<f64>,
    pub(crate) angle_rad: Option<f64>,
    pub(crate) style: StrokeStyle,
}

/// One closed polygon with optional interior hole loops for planar sheet lowering.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlanarContourSet2 {
    pub(crate) outer: Vec<[f64; 2]>,
    pub(crate) holes: Vec<Vec<[f64; 2]>>,
    pub(crate) style: StrokeStyle,
    pub(crate) node_id: Option<String>,
}

/// One 2D filled triangle mesh (e.g., from Whip! `DrawPolytriangle32R`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlanarPolytriangle2 {
    pub(crate) positions: Vec<[f64; 2]>,
    pub(crate) triangles: Vec<[u32; 3]>,
    pub(crate) style: StrokeStyle,
    pub(crate) node_id: Option<String>,
}

/// One named presentation layer holding curves, closed loops, sheets, meshes, and text.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct PlanarLayer2 {
    pub(crate) name: Option<String>,
    pub(crate) is_explicit: bool,
    pub(crate) curves: Vec<PlanarCurve2>,
    pub(crate) styles: Vec<StrokeStyle>,
    pub(crate) loops: Vec<PlanarLoop2>,
    pub(crate) contour_sets: Vec<PlanarContourSet2>,
    pub(crate) polytriangles: Vec<PlanarPolytriangle2>,
    pub(crate) texts: Vec<PlanarText2>,
    pub(crate) node_id: Option<String>,
    pub(crate) node_ids: BTreeSet<String>,
}

impl PlanarLayer2 {
    pub(crate) fn push_curve(&mut self, curve: PlanarCurve2, style: StrokeStyle) -> usize {
        let index = self.curves.len();
        self.curves.push(curve);
        self.styles.push(style);
        index
    }

    pub(crate) fn record_node_id(&mut self, node_id: &str) {
        let trimmed = node_id.trim();
        if trimmed.is_empty() {
            return;
        }
        if self.node_id.is_none() {
            self.node_id = Some(trimmed.to_owned());
        }
        self.node_ids.insert(trimmed.to_owned());
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.curves.is_empty()
            && self.contour_sets.is_empty()
            && self.polytriangles.is_empty()
            && self.texts.is_empty()
    }
}

/// One decoded 2D sheet (from a W2D stream or an XPS `FixedPage`).
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct PlanarSheet {
    pub(crate) name: Option<String>,
    pub(crate) layers: Vec<PlanarLayer2>,
}

impl PlanarSheet {
    pub(crate) fn is_empty(&self) -> bool {
        self.layers.iter().all(PlanarLayer2::is_empty)
    }
}

/// Result of lowering one or more [`PlanarSheet`]s into [`CadIr`].
#[derive(Debug, Default)]
pub(crate) struct LoweredPlanarResult {
    pub(crate) body_ids: Vec<BodyId>,
    pub(crate) body_nodes: Vec<(BodyId, Option<String>)>,
    pub(crate) tess_nodes: Vec<(TessellationId, Option<String>)>,
    pub(crate) timeline_members: Vec<Member>,
}

struct PlanarLowerState<'a> {
    ctx: &'a DecodeContext<'a>,
    ir: &'a mut CadIr,
    emit_design: bool,
    body_ids: Vec<BodyId>,
    body_nodes: Vec<(BodyId, Option<String>)>,
    tess_nodes: Vec<(TessellationId, Option<String>)>,
    appearances: BTreeMap<Rgba, AppearanceId>,
    next_body: usize,
    next_surface: usize,
    next_face: usize,
    next_loop: usize,
    next_coedge: usize,
    next_curve: usize,
    next_vertex: usize,
    next_tess: usize,
    next_feature: usize,
    next_sketch: usize,
    next_entity: usize,
    next_binding: usize,
    next_layer: usize,
}

/// Lowers decoded 2D sheets into wire/sheet `Body`, `Tessellation`, `Sketch`,
/// `SketchLoop`, `SketchText`, `PresentationLayer`, and `Appearance` records in `ir`.
pub(crate) fn lower_planar_sheets(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    sheets: &[PlanarSheet],
    emit_design: bool,
    source_domain: &'static str,
    root_def_id: &ProductDefinitionId,
) -> Result<LoweredPlanarResult, CodecError> {
    let mut state = PlanarLowerState {
        ctx,
        ir,
        emit_design,
        body_ids: Vec::new(),
        body_nodes: Vec::new(),
        tess_nodes: Vec::new(),
        appearances: BTreeMap::new(),
        next_body: 0,
        next_surface: 0,
        next_face: 0,
        next_loop: 0,
        next_coedge: 0,
        next_curve: 0,
        next_vertex: 0,
        next_tess: 0,
        next_feature: 0,
        next_sketch: 0,
        next_entity: 0,
        next_binding: 0,
        next_layer: 0,
    };

    let mut timeline_members = Vec::new();
    for sheet in sheets {
        for layer in &sheet.layers {
            if layer.is_empty() && !layer.is_explicit {
                continue;
            }
            let mut layer_items: BTreeSet<InstanceTarget<PresentationItem>> = BTreeSet::new();
            if !layer.curves.is_empty() {
                if let Some(body_id) =
                    state.emit_wire_body(layer, sheet.name.as_deref(), source_domain)?
                {
                    state
                        .body_nodes
                        .push((body_id.clone(), layer.node_id.clone()));
                    layer_items.insert(InstanceTarget::new(PresentationItem::Body {
                        body: body_id,
                    }));
                }
            }
            for contour in &layer.contour_sets {
                if let Some(body_id) = state.emit_contour_sheet(
                    contour,
                    layer.name.as_deref().or(sheet.name.as_deref()),
                    source_domain,
                )? {
                    let node = contour.node_id.clone().or_else(|| layer.node_id.clone());
                    state.body_nodes.push((body_id.clone(), node));
                    layer_items.insert(InstanceTarget::new(PresentationItem::Body {
                        body: body_id,
                    }));
                }
            }
            for poly_tri in &layer.polytriangles {
                if let Some(tess_id) = state.emit_polytriangle_tessellation(
                    poly_tri,
                    root_def_id,
                    layer.name.as_deref().or(sheet.name.as_deref()),
                    source_domain,
                )? {
                    let node = poly_tri.node_id.clone().or_else(|| layer.node_id.clone());
                    state.tess_nodes.push((tess_id, node));
                }
            }
            if state.emit_design && (!layer.curves.is_empty() || !layer.texts.is_empty()) {
                let feature_id = state.emit_planar_sketch(layer, sheet.name.as_deref())?;
                timeline_members.push(Member::Feature(feature_id));
            }
            if layer.is_explicit {
                let layer_id = state.mint_layer_id()?;
                let name = layer
                    .name
                    .clone()
                    .unwrap_or_else(|| format!("layer-{}", state.next_layer));
                state.ctx.charge_entities(1, "DWF presentation layer")?;
                state.ir.model.presentation_layers.push(PresentationLayer {
                    visible: Some(true),
                    items: layer_items,
                    ..PresentationLayer::new(layer_id, name)
                });
            }
        }
    }

    Ok(LoweredPlanarResult {
        body_ids: state.body_ids,
        body_nodes: state.body_nodes,
        tess_nodes: state.tess_nodes,
        timeline_members,
    })
}

/// Attaches a root design timeline and scope for lowered planar sketches.
pub(crate) fn attach_design_timeline(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    root_def_id: &ProductDefinitionId,
    title: Option<String>,
    members: Vec<Member>,
    unproduced_bodies: &[BodyId],
) -> Result<(), CodecError> {
    if members.is_empty() {
        return Ok(());
    }
    let timeline_id = ContainerId::mint("dwf:design:container#root")
        .map_err(|e| CodecError::malformed(format!("invalid DWF container id: {e}")))?;
    ctx.charge_entities(2, "DWF root design scope and timeline")?;
    ir.design.containers.push(Container::Ordered {
        id: timeline_id.clone(),
        name: title,
        kind: OrderedKind::Timeline,
        members,
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    let mut scope = DesignScope {
        roots: vec![timeline_id],
        ..DesignScope::new(root_def_id.clone())
    };
    scope.unproduced = unproduced_bodies.iter().cloned().collect();
    ir.design.scopes.push(scope);
    Ok(())
}

impl PlanarLowerState<'_> {
    fn emit_contour_sheet(
        &mut self,
        contour: &PlanarContourSet2,
        name: Option<&str>,
        source_domain: &'static str,
    ) -> Result<Option<BodyId>, CodecError> {
        let outer_pts = dedupe_closed_ring(&contour.outer);
        if outer_pts.len() < 3 {
            return Ok(None);
        }
        let body_num = self.next_body;
        self.next_body = self
            .next_body
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("DWF body count overflow"))?;
        let surf_num = self.next_surface;
        self.next_surface = self
            .next_surface
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("DWF surface count overflow"))?;
        let face_num = self.next_face;
        self.next_face = self
            .next_face
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("DWF face count overflow"))?;

        let body_id = BodyId::mint(format!("dwf:geometry:body#{body_num}"))
            .map_err(|e| CodecError::malformed(format!("invalid DWF body id: {e}")))?;
        let region_id = RegionId::mint(format!("dwf:geometry:region#{body_num}"))
            .map_err(|e| CodecError::malformed(format!("invalid DWF region id: {e}")))?;
        let shell_id = ShellId::mint(format!("dwf:geometry:shell#{body_num}"))
            .map_err(|e| CodecError::malformed(format!("invalid DWF shell id: {e}")))?;
        let surface_id = SurfaceId::mint(format!("dwf:geometry:surface#{surf_num}"))
            .map_err(|e| CodecError::malformed(format!("invalid DWF surface id: {e}")))?;
        let face_id = FaceId::mint(format!("dwf:geometry:face#{face_num}"))
            .map_err(|e| CodecError::malformed(format!("invalid DWF face id: {e}")))?;

        let Ok(plane) = PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        ) else {
            return Ok(None);
        };

        let Some(outer_loop_id) = self.emit_planar_ring_loop(&outer_pts, &face_id, true)? else {
            return Ok(None);
        };
        let mut inner_loop_ids = Vec::new();
        for hole in &contour.holes {
            let hole_pts = dedupe_closed_ring(hole);
            if hole_pts.len() >= 3 {
                if let Some(loop_id) = self.emit_planar_ring_loop(&hole_pts, &face_id, false)? {
                    inner_loop_ids.push(loop_id);
                }
            }
        }

        self.ctx
            .charge_entities(5, "DWF planar contour sheet body")?;
        self.ir.geometry.surfaces.push(Surface::new(
            surface_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
        ));
        self.ir.geometry.faces.push(Face::new(
            face_id.clone(),
            shell_id.clone(),
            surface_id,
            Sense::Forward,
            FaceLoops::classified(outer_loop_id, inner_loop_ids),
        ));
        self.ir.geometry.bodies.push(Body {
            name: name.map(str::to_owned),
            ..Body::new(body_id.clone(), BodyKind::Sheet)
        });
        self.ir.geometry.regions.push(Region::new(
            region_id.clone(),
            body_id.clone(),
            vec![shell_id.clone()],
        ));
        self.ir
            .geometry
            .shells
            .push(Shell::new(shell_id, region_id));
        self.body_ids.push(body_id.clone());

        if let Some(rgba) = contour.style.color {
            let app_id = self.ensure_appearance(rgba, source_domain)?;
            self.emit_binding(AppearanceTarget::Body(body_id.clone()), app_id)?;
        }
        Ok(Some(body_id))
    }

    fn emit_planar_ring_loop(
        &mut self,
        points: &[[f64; 2]],
        face_id: &FaceId,
        want_ccw: bool,
    ) -> Result<Option<LoopId>, CodecError> {
        let mut ring = points.to_vec();
        let area2 = signed_polygon_area_2(&ring);
        if area2.abs() <= MIN_CURVE_EXTENT * MIN_CURVE_EXTENT {
            return Ok(None);
        }
        if (want_ccw && area2 < 0.0) || (!want_ccw && area2 > 0.0) {
            ring.reverse();
        }
        let loop_num = self.next_loop;
        self.next_loop = self
            .next_loop
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("DWF loop count overflow"))?;
        let loop_id = LoopId::mint(format!("dwf:geometry:loop#{loop_num}"))
            .map_err(|e| CodecError::malformed(format!("invalid DWF loop id: {e}")))?;

        let mut vert_ids = Vec::new();
        for &p in &ring {
            vert_ids.push(self.emit_vertex(p)?);
        }

        let mut coedge_ids = Vec::new();
        for i in 0..ring.len() {
            let next_i = i
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("DWF ring index overflow"))?
                .checked_rem(ring.len())
                .ok_or_else(|| CodecError::malformed("DWF ring modulo error"))?;
            let p0 = ring[i];
            let p1 = ring[next_i];
            let dx = p1[0] - p0[0];
            let dy = p1[1] - p0[1];
            let len = dx.portable_hypot(dy);
            if !len.is_finite() || len <= MIN_CURVE_EXTENT {
                return Ok(None);
            }
            let Ok(line) = LineCurve::try_new(
                Point3::new(p0[0], p0[1], 0.0),
                Vector3::new(dx / len, dy / len, 0.0),
            ) else {
                return Ok(None);
            };
            let Ok(interval) = ParameterInterval::new([0.0, len]) else {
                return Ok(None);
            };
            let curve_num = self.next_curve;
            self.next_curve = self
                .next_curve
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("DWF curve count overflow"))?;
            let coedge_num = self.next_coedge;
            self.next_coedge = self
                .next_coedge
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("DWF coedge count overflow"))?;

            let curve_id = CurveId::mint(format!("dwf:geometry:curve#{curve_num}"))
                .map_err(|e| CodecError::malformed(format!("invalid DWF curve id: {e}")))?;
            let edge_id = EdgeId::mint(format!("dwf:geometry:edge#{curve_num}"))
                .map_err(|e| CodecError::malformed(format!("invalid DWF edge id: {e}")))?;
            let coedge_id = CoedgeId::mint(format!("dwf:geometry:coedge#{coedge_num}"))
                .map_err(|e| CodecError::malformed(format!("invalid DWF coedge id: {e}")))?;

            self.ctx
                .charge_entities(3, "DWF sheet curve, edge, coedge")?;
            self.ir.geometry.curves.push(Curve::new(
                curve_id.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
            ));
            self.ir.geometry.edges.push(Edge {
                ends: Some(EdgeEnds::new(vert_ids[i].clone(), vert_ids[next_i].clone())),
                ..Edge::new(edge_id.clone(), EdgeCarrier::Bounded(curve_id, interval))
            });
            self.ir.geometry.coedges.push(Coedge::new(
                coedge_id.clone(),
                loop_id.clone(),
                edge_id,
                coedge_id.clone(),
                Sense::Forward,
            ));
            coedge_ids.push(coedge_id);
        }

        let Ok(ring_val) = LoopRing::new(coedge_ids, Vec::new()) else {
            return Ok(None);
        };
        self.ctx.charge_entities(1, "DWF sheet loop")?;
        self.ir.geometry.loops.push(Loop {
            id: loop_id.clone(),
            face: face_id.clone(),
            boundary: LoopBoundary::Ring(ring_val),
        });
        Ok(Some(loop_id))
    }

    fn emit_polytriangle_tessellation(
        &mut self,
        poly: &PlanarPolytriangle2,
        root_def_id: &ProductDefinitionId,
        name: Option<&str>,
        source_domain: &'static str,
    ) -> Result<Option<TessellationId>, CodecError> {
        if poly.positions.len() < 3 || poly.triangles.is_empty() {
            return Ok(None);
        }
        let normal = FiniteVector3::new(Vector3::new(0.0, 0.0, 1.0))
            .ok_or_else(|| CodecError::malformed("invalid +Z normal"))?;
        let vertices: Vec<ShadedVertex<FinitePoint3, FiniteVector3>> = poly
            .positions
            .iter()
            .map(|&[x, y]| {
                let pos = FinitePoint3::new(Point3::new(x, y, 0.0))
                    .ok_or_else(|| CodecError::malformed("non-finite polytriangle vertex"))?;
                Ok(ShadedVertex {
                    position: pos,
                    normal,
                })
            })
            .collect::<Result<Vec<_>, CodecError>>()?;
        let mesh = TessellationMesh::ShadedList {
            vertices,
            triangles: poly.triangles.clone(),
        };
        let num = self.next_tess;
        self.next_tess = self
            .next_tess
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("DWF tessellation count overflow"))?;
        let tess_id = TessellationId::mint(format!("dwf:model:tessellation#w2d-{num}"))
            .map_err(|e| CodecError::malformed(format!("invalid W2D tessellation id: {e}")))?;
        let tess = Tessellation::from_parts(tess_id.clone(), mesh, Vec::new())
            .map_err(|e| CodecError::malformed(format!("invalid W2D tessellation: {e}")))?
            .with_of(Meshed::Definition {
                definition: root_def_id.clone(),
                name: name.and_then(|n| NonBlankString::new(n.to_owned())),
                color: None,
                visible: None,
            });
        self.ctx
            .charge_entities(1, "W2D polytriangle tessellation")?;
        self.ir.model.tessellations.push(tess);

        if let Some(rgba) = poly.style.color {
            let app_id = self.ensure_appearance(rgba, source_domain)?;
            self.emit_binding(AppearanceTarget::Tessellation(tess_id.clone()), app_id)?;
        }
        Ok(Some(tess_id))
    }

    fn emit_wire_body(
        &mut self,
        layer: &PlanarLayer2,
        sheet_name: Option<&str>,
        source_domain: &'static str,
    ) -> Result<Option<BodyId>, CodecError> {
        let body_num = self.next_body;
        self.next_body = self
            .next_body
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("DWF body count overflow"))?;

        let mut wire_edges = Vec::new();
        let mut edge_styles = Vec::new();
        for (idx, curve) in layer.curves.iter().enumerate() {
            if let Some(edge_id) = self.emit_wire_edge(curve)? {
                let style = layer.styles.get(idx).copied().unwrap_or_default();
                wire_edges.push(edge_id);
                edge_styles.push(style);
            }
        }
        if wire_edges.is_empty() {
            return Ok(None);
        }

        let body_id = BodyId::mint(format!("dwf:geometry:body#{body_num}"))
            .map_err(|e| CodecError::malformed(format!("invalid DWF body id: {e}")))?;
        let region_id = RegionId::mint(format!("dwf:geometry:region#{body_num}"))
            .map_err(|e| CodecError::malformed(format!("invalid DWF region id: {e}")))?;
        let shell_id = ShellId::mint(format!("dwf:geometry:shell#{body_num}"))
            .map_err(|e| CodecError::malformed(format!("invalid DWF shell id: {e}")))?;

        self.ctx.charge_entities(3, "DWF wire body topology")?;
        self.ir.geometry.bodies.push(Body {
            name: layer.name.clone().or_else(|| sheet_name.map(str::to_owned)),
            ..Body::new(body_id.clone(), BodyKind::Wire)
        });
        self.ir.geometry.regions.push(Region::new(
            region_id.clone(),
            body_id.clone(),
            vec![shell_id.clone()],
        ));
        self.ir.geometry.shells.push(Shell::with_members(
            shell_id,
            region_id,
            wire_edges.clone(),
            Vec::new(),
        ));
        self.body_ids.push(body_id.clone());

        self.emit_appearances_for_body(&body_id, &wire_edges, &edge_styles, source_domain)?;
        Ok(Some(body_id))
    }

    fn emit_appearances_for_body(
        &mut self,
        body_id: &BodyId,
        edges: &[EdgeId],
        styles: &[StrokeStyle],
        source_domain: &'static str,
    ) -> Result<(), CodecError> {
        let Some(&first) = styles.first() else {
            return Ok(());
        };
        let all_same = styles.iter().all(|s| s.color == first.color);
        if all_same {
            if let Some(rgba) = first.color {
                let app_id = self.ensure_appearance(rgba, source_domain)?;
                self.emit_binding(AppearanceTarget::Body(body_id.clone()), app_id)?;
            }
        } else {
            for (edge_id, style) in edges.iter().zip(styles) {
                if let Some(rgba) = style.color {
                    let app_id = self.ensure_appearance(rgba, source_domain)?;
                    self.emit_binding(AppearanceTarget::Edge(edge_id.clone()), app_id)?;
                }
            }
        }
        Ok(())
    }

    fn ensure_appearance(
        &mut self,
        rgba: Rgba,
        source_domain: &'static str,
    ) -> Result<AppearanceId, CodecError> {
        if let Some(existing) = self.appearances.get(&rgba) {
            return Ok(existing.clone());
        }
        let id = AppearanceId::mint(format!(
            "dwf:model:appearance#rgba-{:02x}{:02x}{:02x}{:02x}",
            rgba.r, rgba.g, rgba.b, rgba.a
        ))
        .map_err(|e| CodecError::malformed(format!("invalid DWF appearance id: {e}")))?;
        let color = Color::from_rgba8(rgba.r, rgba.g, rgba.b, rgba.a);
        let mut app = Appearance::of_color(id.clone(), source_domain, color);
        app.name = if rgba.a == 255 {
            Some(format!("#{:02x}{:02x}{:02x}", rgba.r, rgba.g, rgba.b))
        } else {
            Some(format!(
                "#{:02x}{:02x}{:02x}{:02x}",
                rgba.r, rgba.g, rgba.b, rgba.a
            ))
        };
        self.ctx.charge_entities(1, "DWF appearance asset")?;
        self.ir.model.appearances.push(app);
        self.appearances.insert(rgba, id.clone());
        Ok(id)
    }

    fn emit_binding(
        &mut self,
        target: AppearanceTarget,
        appearance: AppearanceId,
    ) -> Result<(), CodecError> {
        let num = self.next_binding;
        self.next_binding = self
            .next_binding
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("DWF appearance binding count overflow"))?;
        let id = AppearanceBindingId::mint(format!("dwf:model:appearance-binding#{num}"))
            .map_err(|e| CodecError::malformed(format!("invalid DWF binding id: {e}")))?;
        self.ctx.charge_entities(1, "DWF appearance binding")?;
        self.ir
            .model
            .appearance_bindings
            .push(AppearanceBinding::new(id, target, appearance));
        Ok(())
    }

    fn emit_wire_edge(&mut self, curve: &PlanarCurve2) -> Result<Option<EdgeId>, CodecError> {
        let curve_num = self.next_curve;
        self.next_curve = self
            .next_curve
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("DWF curve count overflow"))?;

        let curve_id = CurveId::mint(format!("dwf:geometry:curve#{curve_num}"))
            .map_err(|e| CodecError::malformed(format!("invalid DWF curve id: {e}")))?;
        let edge_id = EdgeId::mint(format!("dwf:geometry:edge#{curve_num}"))
            .map_err(|e| CodecError::malformed(format!("invalid DWF edge id: {e}")))?;

        let (solved, range, endpoints) = match *curve {
            PlanarCurve2::Line { start, end } => {
                let dx = end[0] - start[0];
                let dy = end[1] - start[1];
                let len = dx.portable_hypot(dy);
                if !len.is_finite() || len <= MIN_CURVE_EXTENT {
                    return Ok(None);
                }
                let Ok(line) = LineCurve::try_new(
                    Point3::new(start[0], start[1], 0.0),
                    Vector3::new(dx / len, dy / len, 0.0),
                ) else {
                    return Ok(None);
                };
                (
                    SolvedCurveGeometry::Line(line),
                    Some([0.0, len]),
                    Some((start, end)),
                )
            }
            PlanarCurve2::Circle { center, radius } => {
                let Ok(circle) = CircleCurve::try_new(
                    Point3::new(center[0], center[1], 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    radius,
                ) else {
                    return Ok(None);
                };
                (SolvedCurveGeometry::Circle(circle), None, None)
            }
            PlanarCurve2::Arc {
                center,
                radius,
                start,
                end,
            } => {
                let Ok(circle) = CircleCurve::try_new(
                    Point3::new(center[0], center[1], 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    radius,
                ) else {
                    return Ok(None);
                };
                let t0 = f64::rem_euclid(start, TAU);
                let span = f64::rem_euclid(end - start, TAU);
                let t1 = t0 + if span > 0.0 { span } else { TAU };
                let (s0, c0) = t0.portable_sin_cos();
                let (s1, c1) = t1.portable_sin_cos();
                let p0 = [center[0] + radius * c0, center[1] + radius * s0];
                let p1 = [center[0] + radius * c1, center[1] + radius * s1];
                (
                    SolvedCurveGeometry::Circle(circle),
                    Some([t0, t1]),
                    Some((p0, p1)),
                )
            }
            PlanarCurve2::Ellipse {
                center,
                major,
                radii,
                range,
            } => {
                let Ok(ellipse) = EllipseCurve::try_new(
                    Point3::new(center[0], center[1], 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(major[0], major[1], 0.0),
                    radii[0],
                    radii[1],
                ) else {
                    return Ok(None);
                };
                match range {
                    None => (SolvedCurveGeometry::Ellipse(ellipse), None, None),
                    Some([a, b]) => {
                        let t0 = f64::rem_euclid(a, TAU);
                        let span = f64::rem_euclid(b - a, TAU);
                        let t1 = t0 + if span > 0.0 { span } else { TAU };
                        let minor = [-major[1], major[0]];
                        let (s0, c0) = t0.portable_sin_cos();
                        let (s1, c1) = t1.portable_sin_cos();
                        let p0 = [
                            center[0] + radii[0] * c0 * major[0] + radii[1] * s0 * minor[0],
                            center[1] + radii[0] * c0 * major[1] + radii[1] * s0 * minor[1],
                        ];
                        let p1 = [
                            center[0] + radii[0] * c1 * major[0] + radii[1] * s1 * minor[0],
                            center[1] + radii[0] * c1 * major[1] + radii[1] * s1 * minor[1],
                        ];
                        (
                            SolvedCurveGeometry::Ellipse(ellipse),
                            Some([t0, t1]),
                            Some((p0, p1)),
                        )
                    }
                }
            }
            PlanarCurve2::QuadraticBezier { poles } => {
                let pts3 = poles
                    .into_iter()
                    .map(|[u, v]| Point3::new(u, v, 0.0))
                    .collect();
                let Ok(nurbs) = NurbsCurve::from_lanes(
                    2,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    pts3,
                    None,
                    false,
                ) else {
                    return Ok(None);
                };
                (
                    SolvedCurveGeometry::Nurbs(nurbs),
                    Some([0.0, 1.0]),
                    Some((poles[0], poles[2])),
                )
            }
            PlanarCurve2::CubicBezier { poles } => {
                let pts3 = poles
                    .into_iter()
                    .map(|[u, v]| Point3::new(u, v, 0.0))
                    .collect();
                let Ok(nurbs) = NurbsCurve::from_lanes(
                    3,
                    vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                    pts3,
                    None,
                    false,
                ) else {
                    return Ok(None);
                };
                (
                    SolvedCurveGeometry::Nurbs(nurbs),
                    Some([0.0, 1.0]),
                    Some((poles[0], poles[3])),
                )
            }
        };

        let carrier = match range {
            Some(bounds) => {
                let Ok(interval) = ParameterInterval::new(bounds) else {
                    return Ok(None);
                };
                EdgeCarrier::Bounded(curve_id.clone(), interval)
            }
            None => EdgeCarrier::unbounded(Some(curve_id.clone())),
        };

        let ends = match endpoints {
            Some((p0, p1)) => {
                let v0 = self.emit_vertex(p0)?;
                let v1 = self.emit_vertex(p1)?;
                Some(EdgeEnds::new(v0, v1))
            }
            None => None,
        };

        self.ctx.charge_entities(2, "DWF wire curve and edge")?;
        self.ir
            .geometry
            .curves
            .push(Curve::new(curve_id, CurveGeometry::Solved(solved)));
        self.ir.geometry.edges.push(Edge {
            ends,
            ..Edge::new(edge_id.clone(), carrier)
        });
        Ok(Some(edge_id))
    }

    fn emit_vertex(&mut self, p: [f64; 2]) -> Result<VertexId, CodecError> {
        let num = self.next_vertex;
        self.next_vertex = self
            .next_vertex
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("DWF vertex count overflow"))?;
        let point_id = PointId::mint(format!("dwf:geometry:point#{num}"))
            .map_err(|e| CodecError::malformed(format!("invalid DWF point id: {e}")))?;
        let vertex_id = VertexId::mint(format!("dwf:geometry:vertex#{num}"))
            .map_err(|e| CodecError::malformed(format!("invalid DWF vertex id: {e}")))?;
        let finite = FinitePoint3::new(Point3::new(p[0], p[1], 0.0))
            .ok_or_else(|| CodecError::malformed("non-finite DWF vertex coordinate"))?;
        self.ctx.charge_entities(2, "DWF wire vertex and point")?;
        self.ir
            .geometry
            .points
            .push(Point::new(point_id.clone(), finite, None));
        self.ir
            .geometry
            .vertices
            .push(Vertex::new(vertex_id.clone(), point_id));
        Ok(vertex_id)
    }

    fn emit_planar_sketch(
        &mut self,
        layer: &PlanarLayer2,
        sheet_name: Option<&str>,
    ) -> Result<FeatureId, CodecError> {
        let sketch_num = self.next_sketch;
        self.next_sketch = self
            .next_sketch
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("DWF sketch count overflow"))?;
        let feature_num = self.next_feature;
        self.next_feature = self
            .next_feature
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("DWF feature count overflow"))?;

        let feature_id = FeatureId::mint(format!("dwf:design:feature#{feature_num}"))
            .map_err(|e| CodecError::malformed(format!("invalid DWF feature id: {e}")))?;
        let sketch_id = SketchId::mint(format!("dwf:design:sketch#{sketch_num}"))
            .map_err(|e| CodecError::malformed(format!("invalid DWF sketch id: {e}")))?;

        let mut entity_ids: Vec<Option<SketchEntityId>> = Vec::new();
        for curve in &layer.curves {
            let Some(planar) = to_planar_curve(curve) else {
                entity_ids.push(None);
                continue;
            };
            let entity_id = self.mint_entity_id()?;
            self.ctx.charge_entities(1, "DWF planar sketch entity")?;
            self.ir.design.sketch_entities.push(SketchEntity::new(
                entity_id.clone(),
                sketch_id.clone(),
                EntityDefinition::Free(planar),
            ));
            entity_ids.push(Some(entity_id));
        }

        for text in &layer.texts {
            let Some(content) = NonBlankString::new(text.content.clone()) else {
                continue;
            };
            let Some(anchor) = FinitePoint2::new(Point2::new(text.anchor[0], text.anchor[1]))
            else {
                continue;
            };
            let text_id = self.mint_entity_id()?;
            let anchor_id = self.mint_entity_id()?;
            let font = text.font.clone().and_then(NonBlankString::new);
            let height = text
                .height_mm
                .and_then(PositiveLength::new)
                .map(|h| Dimension::Literal(Length::from(h)));
            let angle = text.angle_rad.and_then(Angle::new).map(Dimension::Literal);
            let sketch_text = SketchText::<Planar>::new(TextContent {
                font,
                height,
                angle,
                horizontal: Some(TextAlign::Start),
                horizontal_box: Some(TextHorizontalBox::Pen),
                ..TextContent::new(content)
            });
            self.ctx.charge_entities(2, "DWF sketch text and anchor")?;
            self.ir.design.sketch_entities.push(SketchEntity::new(
                text_id.clone(),
                sketch_id.clone(),
                EntityDefinition::Defined {
                    form: Box::new(EntityForm::Text(Box::new(sketch_text))),
                    solved: None,
                },
            ));
            self.ir.design.sketch_entities.push(SketchEntity {
                construction: Some(true),
                roles: vec![EntityRole {
                    of: text_id,
                    role: DefiningRole::Anchor,
                }],
                ..SketchEntity::new(
                    anchor_id,
                    sketch_id.clone(),
                    EntityDefinition::Free(PlanarCurve::Point(anchor)),
                )
            });
        }

        let mut sketch_loops = Vec::new();
        for lp in &layer.loops {
            let mut uses = Vec::new();
            for &idx in &lp.curve_indices {
                if let Some(Some(entity_id)) = entity_ids.get(idx) {
                    uses.push(BoundaryUse::whole(entity_id.clone()));
                }
            }
            if !uses.is_empty() {
                sketch_loops.push(SketchLoop::Boundary(uses));
            }
        }

        let xy_origin = FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
            .ok_or_else(|| CodecError::malformed("XY sketch origin must be finite"))?;
        let xy_frame = FrameValue {
            origin: xy_origin,
            x_axis: UnitVector3::X_AXIS,
            y_axis: UnitVector3::Y_AXIS,
            z_axis: UnitVector3::Z_AXIS,
        };

        self.ctx
            .charge_entities(2, "DWF planar sketch and feature")?;
        self.ir.design.sketches.push(Sketch {
            origin: Some(SketchOrigin::Stored),
            loops: sketch_loops,
            ..Sketch::new(
                sketch_id.clone(),
                feature_id.clone(),
                SketchPlane::Placed(Box::new(Construction::new(Vec::new(), Some(xy_frame)))),
                SketchSolve::new(EvaluationStatus::Current),
            )
        });
        self.ir.design.features.push(Feature {
            name: layer.name.clone().or_else(|| sheet_name.map(str::to_owned)),
            ..Feature::new(
                feature_id.clone(),
                FeatureDefinition::new(FeatureOperation::Sketch(sketch_id)),
            )
        });
        Ok(feature_id)
    }

    fn mint_entity_id(&mut self) -> Result<SketchEntityId, CodecError> {
        let num = self.next_entity;
        self.next_entity = self
            .next_entity
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("DWF sketch entity count overflow"))?;
        SketchEntityId::mint(format!("dwf:design:sketch-entity#{num}"))
            .map_err(|e| CodecError::malformed(format!("invalid DWF sketch entity id: {e}")))
    }

    fn mint_layer_id(&mut self) -> Result<LayerId, CodecError> {
        let num = self.next_layer;
        self.next_layer = self
            .next_layer
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("DWF presentation layer count overflow"))?;
        LayerId::mint(format!("dwf:model:layer#{num}"))
            .map_err(|e| CodecError::malformed(format!("invalid DWF layer id: {e}")))
    }
}

fn dedupe_closed_ring(points: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = Vec::new();
    for &p in points {
        if let Some(&last) = out.last() {
            if (p[0] - last[0]).portable_hypot(p[1] - last[1]) <= MIN_CURVE_EXTENT {
                continue;
            }
        }
        out.push(p);
    }
    if out.len() >= 2 {
        if let (Some(&first), Some(&last)) = (out.first(), out.last()) {
            if (first[0] - last[0]).portable_hypot(first[1] - last[1]) <= MIN_CURVE_EXTENT {
                out.pop();
            }
        }
    }
    out
}

fn signed_polygon_area_2(points: &[[f64; 2]]) -> f64 {
    let mut sum = 0.0_f64;
    let Some(&last) = points.last() else {
        return 0.0;
    };
    let mut prev = last;
    for &cur in points {
        sum += prev[0] * cur[1] - cur[0] * prev[1];
        prev = cur;
    }
    sum
}

fn to_planar_curve(curve: &PlanarCurve2) -> Option<PlanarCurve> {
    match *curve {
        PlanarCurve2::Line { start, end } => Some(PlanarCurve::Line {
            start: FinitePoint2::new(Point2::new(start[0], start[1]))?,
            end: FinitePoint2::new(Point2::new(end[0], end[1]))?,
        }),
        PlanarCurve2::Circle { center, radius } => Some(PlanarCurve::Circle {
            center: FinitePoint2::new(Point2::new(center[0], center[1]))?,
            radius: PositiveLength::new(radius)?,
        }),
        PlanarCurve2::Arc {
            center,
            radius,
            start,
            end,
        } => Some(PlanarCurve::Arc {
            center: FinitePoint2::new(Point2::new(center[0], center[1]))?,
            radius: PositiveLength::new(radius)?,
            start: Angle::new(start)?,
            end: Angle::new(end)?,
        }),
        PlanarCurve2::Ellipse {
            center,
            major,
            radii,
            range,
        } => {
            let range = match range {
                Some([a, b]) => Some([Angle::new(a)?, Angle::new(b)?]),
                None => None,
            };
            Some(PlanarCurve::Ellipse {
                center: FinitePoint2::new(Point2::new(center[0], center[1]))?,
                major: UnitVector2::new(major)?,
                radii: [
                    PositiveLength::new(radii[0])?,
                    PositiveLength::new(radii[1])?,
                ],
                range,
            })
        }
        PlanarCurve2::QuadraticBezier { poles } => {
            let pts = poles.into_iter().map(|[u, v]| Point2::new(u, v)).collect();
            let nurbs =
                PcurveNurbs::from_lanes(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], pts, None, false)
                    .ok()?;
            Some(PlanarCurve::Nurbs(nurbs))
        }
        PlanarCurve2::CubicBezier { poles } => {
            let pts = poles.into_iter().map(|[u, v]| Point2::new(u, v)).collect();
            let nurbs = PcurveNurbs::from_lanes(
                3,
                vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                pts,
                None,
                false,
            )
            .ok()?;
            Some(PlanarCurve::Nurbs(nurbs))
        }
    }
}
