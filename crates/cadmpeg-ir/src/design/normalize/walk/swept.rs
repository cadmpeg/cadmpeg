// SPDX-License-Identifier: Apache-2.0
//! The walk over swept solids and the loft (§6.3).

use cadmpeg_core::CodecError;

use crate::design::ops::swept::{
    Connector, Correspondence, Extrude, ExtrudeDirection, ExtrudeOrigin, Guide, HelicalSection,
    HelicalSweep, Helix, HelixShape, HelixStart, HelixTaper, Loft, PointCondition, PointSection,
    Primitive, ProfilePlacement, ProfilePosition, Revolve, Rib, RibGrowth, ScalingLaw, Seam,
    Section, SectionForm, Spine, SpineLimits, Sweep, SweepControls, SweepGuide, SweepOrientation,
    SweepSection, Twist,
};

use super::{Visit, Walk};

impl Walk for Connector {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self { points } = self;
        points.walk(into)?;
        Ok(())
    }
}

normalize_fields! {
    struct Correspondence { mode: _, connectors }
}

impl Walk for Extrude {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            profile,
            loops: _,
            direction,
            origin,
            span,
            draft: _,
            fit: _,
            outside: _,
            sheet_cut: _,
            output,
            native_options,
            source_settings,
        } = self;
        profile.walk(into)?;
        direction.walk(into)?;
        origin.walk(into)?;
        span.walk(into)?;
        output.walk(into)?;
        native_options.walk(into)?;
        source_settings.walk(into)?;
        Ok(())
    }
}

impl Walk for ExtrudeDirection {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Along {
                direction,
                lengths_along_normal: _,
            } => direction.walk(into),
            Self::ProfileNormal { reversed: _ } => Ok(()),
        }
    }
}

normalize_fields! {
    enum ExtrudeOrigin {
        Plane(f0),
        Point(f0),
        Faces { faces, offset: _ },
        ProfilePlane,
        Offset(_),
    }
}

impl Walk for Guide {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            path,
            tangency,
            influence: _,
        } = self;
        path.walk(into)?;
        tangency.walk(into)?;
        Ok(())
    }
}

normalize_fields! {
    enum HelicalSection {
        Profile(f0),
        Generated { shape: _, placement: _ },
    }
    struct HelicalSweep { section, helix, output, native_options, source_settings }
}

impl Walk for Helix {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            placement,
            start,
            shape,
            hand: _,
        } = self;
        placement.walk(into)?;
        start.walk(into)?;
        shape.walk(into)?;
        Ok(())
    }
}

normalize_fields! {
    enum HelixShape {
        Helix { law: _, taper },
        Spiral { law: _ },
        Native(_),
    }
    enum HelixStart {
        Point(f0),
        Circle(f0),
        Radius { radius: _, angle: _ },
    }
    enum HelixTaper {
        Radius(f0),
        Angle(_),
        Growth(_),
    }
    struct Loft {
        start,
        sections,
        end,
        cross,
        spine,
        guides,
        correspondence,
        shape: _,
        output,
        native_options,
        source_settings,
    }
}

impl Walk for PointCondition {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::TangentToPlane { plane, weight: _ } => plane.walk(into),
            Self::Sharp | Self::Tangent { weight: _ } => Ok(()),
        }
    }
}

normalize_fields! {
    struct PointSection { point, condition }
    struct Primitive { shape: _, placement, output, native_options, source_settings }
}

impl Walk for ProfilePlacement {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Positioned(f0) => f0.walk(into),
            Self::InPlace => Ok(()),
        }
    }
}

normalize_fields! {
    struct ProfilePosition { origin, direction, angle: _, swap_axes: _ }
}

impl Walk for Revolve {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            profile,
            loops: _,
            axis,
            span,
            fit: _,
            output,
            native_options,
            source_settings,
        } = self;
        profile.walk(into)?;
        axis.walk(into)?;
        span.walk(into)?;
        output.walk(into)?;
        native_options.walk(into)?;
        source_settings.walk(into)?;
        Ok(())
    }
}

impl Walk for Rib {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            profile,
            thickness: _,
            growth,
            flipped: _,
            extent,
            draft: _,
            thickness_at: _,
            root_fillet: _,
            extend_profile: _,
            boolean,
            native_options,
            source_settings,
        } = self;
        profile.walk(into)?;
        growth.walk(into)?;
        extent.walk(into)?;
        boolean.walk(into)?;
        native_options.walk(into)?;
        source_settings.walk(into)?;
        Ok(())
    }
}

impl Walk for RibGrowth {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Along(f0) => f0.walk(into),
            Self::InPlane | Self::Normal | Self::Native(_) => Ok(()),
        }
    }
}

normalize_fields! {
    enum ScalingLaw {
        Law(f0),
        Point(f0),
        Curve(f0),
        Taper(_),
        Area,
        Perimeter,
        Native(_),
    }
}

impl Walk for Seam {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Vertex(f0) => f0.walk(into),
            Self::Parameter(_) => Ok(()),
        }
    }
}

impl Walk for Section {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            form,
            flip: _,
            seam,
            condition,
            trim_support: _,
            spine_point,
        } = self;
        form.walk(into)?;
        seam.walk(into)?;
        condition.walk(into)?;
        spine_point.walk(into)?;
        Ok(())
    }
}

normalize_fields! {
    enum SectionForm {
        Profile(f0),
        Placed { profile, placement },
    }
    enum Spine {
        Path { path, controls },
        Centerline { path, sections: _, stations: _ },
        Computed,
    }
}

impl Walk for SpineLimits {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self { start, end } = self;
        start.walk(into)?;
        end.walk(into)?;
        Ok(())
    }
}

impl Walk for Sweep {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            section,
            path,
            controls,
            guides,
            extent: _,
            placement,
            limits,
            transition: _,
            output,
            native_options,
            source_settings,
        } = self;
        section.walk(into)?;
        path.walk(into)?;
        controls.walk(into)?;
        guides.walk(into)?;
        placement.walk(into)?;
        limits.walk(into)?;
        output.walk(into)?;
        native_options.walk(into)?;
        source_settings.walk(into)?;
        Ok(())
    }
}

normalize_fields! {
    struct SweepControls { orientation, twist, scaling }
}

impl Walk for SweepGuide {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self { path, extent: _ } = self;
        path.walk(into)?;
        Ok(())
    }
}

normalize_fields! {
    enum SweepOrientation {
        Direction(f0),
        Surface(f0),
        Point(f0),
        Curve { path, tangent: _, curvilinear: _ },
        FollowPath,
        MinimumTwist,
        Frenet,
        Fixed,
        Guides(_),
        Native(_),
    }
    enum SweepSection {
        Profile(f0),
        Generated { shape: _, turn: _ },
    }
}

impl Walk for Twist {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Law(f0) => f0.walk(into),
            Self::Angle(_) => Ok(()),
        }
    }
}
