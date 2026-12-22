// SPDX-License-Identifier: Apache-2.0
//! The walk over surfacing, wireframe, forms, and meshes (§6.6).

use cadmpeg_core::CodecError;

use crate::design::ops::surface::{
    BoundaryFill, BridgeEnd, CircleMode, CombineOperand, CurveDefinition, CurveFeature,
    CurveOffset, EquationCoordinates, Extend, ExtendLimit, FaceReference, Form, Healing,
    ImplicitSection, ImplicitSweep, Knit, LineLength, LineMode, MeshFeature, MeshKind, Patch,
    PatchBounds, PatchEdge, SplineCurve, SplinePoint, TextCurve, TextPlacement, Unsew, UnsewFaces,
};

use super::{Visit, Walk};

impl Walk for BoundaryFill {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            tools,
            cells,
            regions: _,
            cap_planar: _,
            merge: _,
            tools_after: _,
            boolean,
            native_options,
            source_settings,
        } = self;
        tools.walk(into)?;
        cells.walk(into)?;
        boolean.walk(into)?;
        native_options.walk(into)?;
        source_settings.walk(into)?;
        Ok(())
    }
}

impl Walk for BridgeEnd {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            curve,
            at,
            continuity: _,
            tension: _,
            reversed: _,
        } = self;
        curve.walk(into)?;
        at.walk(into)?;
        Ok(())
    }
}

impl Walk for CircleMode {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::ThreeGuides { guides } => guides.walk(into),
            Self::TwoGuidesRadius { guides, radius } => {
                guides.walk(into)?;
                radius.walk(into)?;
                Ok(())
            }
            Self::CenterAngles {
                center,
                reference,
                from: _,
                angles,
            } => {
                center.walk(into)?;
                reference.walk(into)?;
                angles.walk(into)?;
                Ok(())
            }
            Self::CenterRadius { center, radius } => {
                center.walk(into)?;
                radius.walk(into)?;
                Ok(())
            }
            Self::TangentTwoGuides {
                passing,
                limit,
                surface,
            } => {
                passing.walk(into)?;
                limit.walk(into)?;
                surface.walk(into)?;
                Ok(())
            }
            Self::TangentGuideRadius {
                passing,
                surface,
                radius,
                trim: _,
            } => {
                passing.walk(into)?;
                surface.walk(into)?;
                radius.walk(into)?;
                Ok(())
            }
            Self::TangentLimitRadius {
                limit,
                surface,
                radius,
                angles,
            } => {
                limit.walk(into)?;
                surface.walk(into)?;
                radius.walk(into)?;
                angles.walk(into)?;
                Ok(())
            }
            Self::Native(_) => Ok(()),
        }
    }
}

impl Walk for CombineOperand {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self { curve, direction } = self;
        curve.walk(into)?;
        direction.walk(into)?;
        Ok(())
    }
}

normalize_fields! {
    enum CurveDefinition {
        Spline(f0),
        Helix(f0),
        Projection { source, onto, direction },
        Intersection { first, second },
        Bridge { ends },
        Text(f0),
        Constructed(f0),
        Corner { arc, trim: _ },
        Polygon { placement, sides: _, circumradius: _ },
        Point(f0),
        Equation { frame, coordinates },
        Combined { first, second, nearest: _ },
        Offset { curve, support, offset, measure: _, corner: _, smoothing: _ },
        Smoothed {
            curve,
            max_deviation: _,
            tangency_threshold: _,
            curvature_ratio: _,
            continuity: _,
        },
        Native(_),
    }
    struct CurveFeature { definition, native_options, source_settings }
    enum CurveOffset {
        Law(f0),
        Through(f0),
    }
}

impl Walk for EquationCoordinates {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Cartesian { x, y, z } => {
                x.walk(into)?;
                y.walk(into)?;
                z.walk(into)?;
                Ok(())
            }
            Self::Cylindrical { r, theta, z } => {
                r.walk(into)?;
                theta.walk(into)?;
                z.walk(into)?;
                Ok(())
            }
            Self::Spherical { rho, theta, phi } => {
                rho.walk(into)?;
                theta.walk(into)?;
                phi.walk(into)?;
                Ok(())
            }
            Self::Native(_) => Ok(()),
        }
    }
}

normalize_fields! {
    struct Extend { edges, limit, method: _, output, native_options, source_settings }
    enum ExtendLimit {
        UpTo(f0),
        Distance(_),
        Natural,
        Native(_),
    }
}

impl Walk for FaceReference {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Faces(f0) => f0.walk(into),
            Self::Adjacent { alternate: _ } => Ok(()),
        }
    }
}

normalize_fields! {
    struct Form { cage: _, native_options, source_settings }
}

impl Walk for Healing {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            objective: _,
            tangency: _,
            tangency_objective: _,
            frozen,
        } = self;
        frozen.walk(into)?;
        Ok(())
    }
}

impl Walk for ImplicitSection {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Line { mode, lengths } => {
                mode.walk(into)?;
                lengths.walk(into)?;
                Ok(())
            }
            Self::Circle(f0) => f0.walk(into),
            Self::Conic {
                guides,
                supports,
                parameter,
            } => {
                guides.walk(into)?;
                supports.walk(into)?;
                parameter.walk(into)?;
                Ok(())
            }
            Self::Native(_) => Ok(()),
        }
    }
}

normalize_fields! {
    struct ImplicitSweep {
        section,
        spine,
        limits,
        solution: _,
        corner: _,
        output,
        native_options,
        source_settings,
    }
}

impl Walk for Knit {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            elements,
            tolerance: _,
            simplify: _,
            healing,
            federation,
            output,
            native_options,
            source_settings,
        } = self;
        elements.walk(into)?;
        healing.walk(into)?;
        federation.walk(into)?;
        output.walk(into)?;
        native_options.walk(into)?;
        source_settings.walk(into)?;
        Ok(())
    }
}

normalize_fields! {
    enum LineLength {
        Law(f0),
        UpTo(f0),
        Native(_),
    }
}

impl Walk for LineMode {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::TwoGuides { first, second } => {
                first.walk(into)?;
                second.walk(into)?;
                Ok(())
            }
            Self::Middle { guide, middle } => {
                guide.walk(into)?;
                middle.walk(into)?;
                Ok(())
            }
            Self::Surface {
                guide,
                reference,
                from: _,
                angle,
            } => {
                guide.walk(into)?;
                reference.walk(into)?;
                angle.walk(into)?;
                Ok(())
            }
            Self::Curve {
                guide,
                curve,
                from: _,
                angle,
            } => {
                guide.walk(into)?;
                curve.walk(into)?;
                angle.walk(into)?;
                Ok(())
            }
            Self::Direction {
                guide,
                direction,
                from: _,
                angle,
            } => {
                guide.walk(into)?;
                direction.walk(into)?;
                angle.walk(into)?;
                Ok(())
            }
            Self::TangentTo { guide, surface } => {
                guide.walk(into)?;
                surface.walk(into)?;
                Ok(())
            }
            Self::TwoTangents { first, second } => {
                first.walk(into)?;
                second.walk(into)?;
                Ok(())
            }
            Self::Native(_) => Ok(()),
        }
    }
}

normalize_fields! {
    struct MeshFeature { source, kind, native_options, source_settings }
}

impl Walk for MeshKind {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::PlaneCut {
                plane,
                cut: _,
                fill: _,
            } => plane.walk(into),
            Self::Combine { tools, op: _ } => tools.walk(into),
            Self::Section { sketch: _ }
            | Self::Reduce { target: _ }
            | Self::Repair
            | Self::Remesh {
                edge_length: _,
                shape: _,
            }
            | Self::Smooth { smoothness: _ }
            | Self::Remove
            | Self::ReverseNormals
            | Self::Convert { method: _ }
            | Self::Native(_) => Ok(()),
        }
    }
}

normalize_fields! {
    struct Patch {
        bounds,
        passing,
        planar: _,
        simplified: _,
        output,
        native_options,
        source_settings,
    }
    enum PatchBounds {
        Profile(f0),
        Loops { outer, inner },
    }
    struct PatchEdge { curve, condition }
}

impl Walk for SplineCurve {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            points,
            closed: _,
            support,
        } = self;
        points.walk(into)?;
        support.walk(into)?;
        Ok(())
    }
}

impl Walk for SplinePoint {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            point,
            tangent,
            tension: _,
        } = self;
        point.walk(into)?;
        tangent.walk(into)?;
        Ok(())
    }
}

impl Walk for TextCurve {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self { text: _, placement } = self;
        placement.walk(into)?;
        Ok(())
    }
}

impl Walk for TextPlacement {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Plane(f0) => f0.walk(into),
            Self::OnCurve { path } => path.walk(into),
            Self::OnFace { faces, path } => {
                faces.walk(into)?;
                path.walk(into)?;
                Ok(())
            }
        }
    }
}

normalize_fields! {
    struct Unsew { edges, native_options, source_settings }
    struct UnsewFaces { faces, native_options, source_settings }
}
