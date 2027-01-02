// SPDX-License-Identifier: Apache-2.0
//! The walk over swept solids and the loft (§6.3).

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::{Visit, VisitMut, Walk, WalkMut};
use crate::design::ops::swept::{
    AreaStation, CenterlineAt, Connector, Correspondence, Extrude, ExtrudeDirection, ExtrudeDraft,
    ExtrudeOrigin, Guide, HelicalSection, HelicalSweep, Helix, HelixLaw, HelixShape, HelixStart,
    HelixTaper, HoleDraft, Loft, LoftShape, LoftSmoothing, PathExtent, PointCondition,
    PointSection, Primitive, PrimitiveShape, ProfileFit, ProfilePlacement, ProfilePosition,
    Revolve, Rib, RibGrowth, ScalingLaw, Seam, Section, SectionForm, SectionShape, Spine,
    SpineLimits, SpiralLaw, Sweep, SweepControls, SweepGuide, SweepOrientation, SweepSection,
    Twist,
};

walk_fields! {
    struct AreaStation {
        driving => "AreaStation.driving",
        at => "AreaStation.at",
        area => "AreaStation.area",
    }
    enum CenterlineAt { Fraction(f0), Distance(f0) }
    struct Connector { points }
    struct Correspondence { mode: _, connectors }
    struct Extrude {
        draft,
        fit,
        outside,
        profile,
        direction,
        origin,
        span,
        output,
        native_options,
        source_settings,
        loops: _,
        sheet_cut: _,
    }
    enum ExtrudeDirection { Along { lengths_along_normal, direction }, ProfileNormal { reversed } }
    struct ExtrudeDraft { end, start, neutral: _, holes }
    enum ExtrudeOrigin {
        Plane(f0),
        Point(f0),
        Faces { offset, faces },
        Offset(f0),
        ProfilePlane,
    }
    struct Guide { path, tangency, influence: _ }
    enum HelicalSection {
        Profile(f0),
        Generated { shape, placement: _ },
    }
    struct HelicalSweep { section, helix, output, native_options, source_settings }
    struct Helix { hand, placement, start, shape }
    enum HelixLaw {
        PitchHeight {
            pitch => "HelixLaw::PitchHeight.pitch",
            height => "HelixLaw::PitchHeight.height",
        },
        PitchTurns { pitch => "HelixLaw::PitchTurns.pitch", turns => "HelixLaw::PitchTurns.turns" },
        HeightTurns {
            height => "HelixLaw::HeightTurns.height",
            turns => "HelixLaw::HeightTurns.turns",
        },
        Native(_),
    }
    enum HelixShape {
        Helix { law, taper },
        Spiral { law },
        Native(_),
    }
    enum HelixStart {
        Point(f0),
        Circle(f0),
        Radius { radius => "HelixStart::Radius.radius", angle },
    }
    enum HelixTaper {
        Radius(f0),
        Angle(f0),
        Growth(f0),
    }
    enum HoleDraft { Angles { end => "HoleDraft::Angles.end", start }, WithRegion, WithOuter }
    struct Loft {
        shape,
        start,
        sections,
        end,
        cross,
        spine,
        guides,
        correspondence,
        output,
        native_options,
        source_settings,
    }
    struct LoftShape {
        style: _,
        max_degree,
        rebuild: _,
        ruled,
        closed,
        relimit,
        merge_tangent_faces,
        smoothing,
        section_law: _,
    }
    struct LoftSmoothing { angle, deviation }
    enum PointCondition { TangentToPlane { weight, plane }, Tangent { weight }, Sharp }
    struct PointSection { point, condition }
    struct Primitive { shape, placement, output, native_options, source_settings }
    enum PrimitiveShape {
        Box { size => ["PrimitiveShape::Box.size"] },
        Cylinder {
            radius => "PrimitiveShape::Cylinder.radius",
            height => "PrimitiveShape::Cylinder.height",
            angle,
        },
        Cone {
            radii => ["PrimitiveShape::Cone.radii"],
            height => "PrimitiveShape::Cone.height",
            angle,
        },
        Sphere {
            radius => "PrimitiveShape::Sphere.radius",
            latitudes => ["PrimitiveShape::Sphere.latitudes"],
            longitude,
        },
        Torus {
            radii => ["PrimitiveShape::Torus.radii"],
            latitudes => ["PrimitiveShape::Torus.latitudes"],
            longitude,
        },
        Ellipsoid {
            radii => ["PrimitiveShape::Ellipsoid.radii"],
            latitudes => ["PrimitiveShape::Ellipsoid.latitudes"],
            longitude,
        },
        Prism {
            sides => "PrimitiveShape::Prism.sides",
            circumradius => "PrimitiveShape::Prism.circumradius",
            height => "PrimitiveShape::Prism.height",
        },
        Wedge {
            y => ["PrimitiveShape::Wedge.y"],
            base => ["PrimitiveShape::Wedge.base"],
            top => ["PrimitiveShape::Wedge.top"],
        },
        Plane { size => ["PrimitiveShape::Plane.size"] },
        Native(_),
    }
    struct ProfileFit { outer, inner, outer_join: _, inner_join: _ }
    enum ProfilePlacement { Positioned(f0), InPlace }
    struct ProfilePosition { angle, swap_axes, origin, direction }
    struct Revolve { fit, profile, axis, span, output, native_options, source_settings, loops: _ }
    struct Rib {
        thickness,
        flipped,
        draft,
        root_fillet,
        extend_profile,
        profile,
        growth,
        extent,
        boolean,
        native_options,
        source_settings,
        thickness_at: _,
    }
    enum RibGrowth { Along(f0), InPlane, Normal, Native(_) }
    enum ScalingLaw { Law(f0), Point(f0), Curve(f0), Taper(f0), Area, Perimeter, Native(_) }
    enum Seam { Vertex(f0), Parameter(_) }
    struct Section { flip, trim_support, form, seam, condition, spine_point }
    enum SectionForm { Profile(f0), Placed { profile, placement } }
    enum SectionShape {
        Circle { diameter => "SectionShape::Circle.diameter", inner_diameter },
        Square { size => "SectionShape::Square.size" },
        Triangle { size => "SectionShape::Triangle.size", apex: _ },
        Native(_),
    }
    enum Spine {
        Path { path, controls },
        Centerline { sections, stations, path },
        Computed,
    }
    struct SpineLimits { start, end }
    enum SpiralLaw {
        PitchTurns {
            pitch => "SpiralLaw::PitchTurns.pitch",
            turns => "SpiralLaw::PitchTurns.turns",
        },
        EndRadiusTurns {
            end => "SpiralLaw::EndRadiusTurns.end",
            turns => "SpiralLaw::EndRadiusTurns.turns",
        },
        EndRadiusPitch {
            end => "SpiralLaw::EndRadiusPitch.end",
            pitch => "SpiralLaw::EndRadiusPitch.pitch",
        },
    }
    struct Sweep {
        extent,
        section,
        path,
        controls,
        guides,
        placement,
        limits,
        output,
        native_options,
        source_settings,
        transition: _,
    }
    struct SweepControls { orientation, twist, scaling }
    struct SweepGuide { extent, path }
    enum SweepOrientation {
        Direction(f0),
        Surface(f0),
        Point(f0),
        Curve { tangent, curvilinear, path },
        FollowPath,
        MinimumTwist,
        Frenet,
        Fixed,
        Guides(_),
        Native(_),
    }
    enum SweepSection {
        Profile(f0),
        Generated { shape, turn: _ },
    }
    enum Twist { Law(f0), Angle(f0) }
}

impl Walk for PathExtent {
    fn walk<'a, V: Visit<'a>>(
        &'a self,
        _: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError> {
        let Self { along, against } = self;
        for fraction in [along, against].into_iter().flatten() {
            visit.path_fraction(fraction)?;
        }
        Ok(())
    }
}

impl WalkMut for PathExtent {
    fn walk_mut<V: VisitMut>(
        &mut self,
        _: &DecodeContext<'_>,
        _: &mut V,
    ) -> Result<(), CodecError> {
        Ok(())
    }
}
