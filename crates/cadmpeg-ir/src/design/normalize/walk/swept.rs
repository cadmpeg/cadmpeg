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

normalize_fields! {
    struct Connector { points }
    struct Correspondence { mode: _, connectors }
    struct Extrude {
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
    }
    enum ExtrudeDirection {
        Along { direction, lengths_along_normal: _ },
        ProfileNormal { reversed: _ },
    }
    enum ExtrudeOrigin {
        Plane(f0),
        Point(f0),
        Faces { faces, offset: _ },
        ProfilePlane,
        Offset(_),
    }
    struct Guide { path, tangency, influence: _ }
    enum HelicalSection {
        Profile(f0),
        Generated { shape: _, placement: _ },
    }
    struct HelicalSweep { section, helix, output, native_options, source_settings }
    struct Helix { placement, start, shape, hand: _ }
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
    enum PointCondition { TangentToPlane { plane, weight: _ }, Sharp, Tangent { weight: _ } }
    struct PointSection { point, condition }
    struct Primitive { shape: _, placement, output, native_options, source_settings }
    enum ProfilePlacement { Positioned(f0), InPlace }
    struct ProfilePosition { origin, direction, angle: _, swap_axes: _ }
    struct Revolve {
        profile,
        loops: _,
        axis,
        span,
        fit: _,
        output,
        native_options,
        source_settings,
    }
    struct Rib {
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
    }
    enum RibGrowth { Along(f0), InPlane, Normal, Native(_) }
    enum ScalingLaw {
        Law(f0),
        Point(f0),
        Curve(f0),
        Taper(_),
        Area,
        Perimeter,
        Native(_),
    }
    enum Seam { Vertex(f0), Parameter(_) }
    struct Section { form, flip: _, seam, condition, trim_support: _, spine_point }
    enum SectionForm {
        Profile(f0),
        Placed { profile, placement },
    }
    enum Spine {
        Path { path, controls },
        Centerline { path, sections: _, stations: _ },
        Computed,
    }
    struct SpineLimits { start, end }
    struct Sweep {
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
    }
    struct SweepControls { orientation, twist, scaling }
    struct SweepGuide { path, extent: _ }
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
    enum Twist { Law(f0), Angle(_) }
}
