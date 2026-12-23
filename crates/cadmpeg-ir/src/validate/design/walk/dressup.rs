// SPDX-License-Identifier: Apache-2.0
//! The walk over dress-up features and holes (§6.4).

use cadmpeg_core::CodecError;

use crate::design::ops::dressup::{
    Along, BlendControls, BlendLimit, Bore, Chamfer, ChamferSet, ChamferSize, Cone, ConicShape,
    Corner, Decal, DecalPlacement, Dome, Draft, DraftAngle, DraftSet, EdgeSetback, Emboss,
    EmbossEffect, FaceSide, FaceThickness, Fillet, FilletProfile, FilletSection, FilletSet,
    FilletSize, Hole, HoleBottom, HoleHead, HolePositions, HoleShape, LimitAt, Offset,
    OffsetResult, OffsetSet, RoundSide, SeriesStage, Setbacks, ShellFeature, StageHole,
    StandardSize, StationAt, Stations, Thicken, Thread, ThreadLength, ThreadSpec, Transition,
    TransitionKind, ValueStation,
};

use super::super::dimensions::Bound;
use super::{Collect, Walk};

collect_fields! {
    enum Along { Edge(f0), Chain {} }
    struct BlendControls {
        keep_features,
        round_corners,
        corners,
        limits,
        keep,
        transitions,
        corner_style: _,
        overflow: _,
    }
    struct BlendLimit { reversed, at }
    struct Bore { diameter, head, taper, bottom, near_chamfer, neck_chamfer, far_chamfer }
    struct Chamfer { sets, controls, native_options, source_settings }
    struct ChamferSet { flip, edges, size, reference, measure: _ }
    enum ChamferSize {
        Vertex(f0),
        Distance(f0),
        Distances {
            first => "ChamferSize::Distances.first",
            second => "ChamferSize::Distances.second",
        },
        DistanceAngle {
            distance => "ChamferSize::DistanceAngle.distance",
            angle => "ChamferSize::DistanceAngle.angle",
        },
        WidthAngle {
            width => "ChamferSize::WidthAngle.width",
            angle => "ChamferSize::WidthAngle.angle",
        },
        HeightAngle {
            height => "ChamferSize::HeightAngle.height",
            angle => "ChamferSize::HeightAngle.angle",
        },
        Native(_),
    }
    struct Cone { diameter, depth, angle }
    enum ConicShape {
        Rho { rho },
        BoundaryAndCenter { center => "ConicShape::BoundaryAndCenter.center" },
        CenterAndRho {
            center => "ConicShape::CenterAndRho.center",
            rho => "ConicShape::CenterAndRho.rho",
        },
        ShoulderRadius(f0),
        Native(_),
    }
    struct Corner { vertex, setbacks }
    struct Decal { image, chain_faces, opacity, faces, placement, native_options, source_settings }
    struct DecalPlacement {
        mirrored => "DecalPlacement.mirrored",
        width => "DecalPlacement.width",
        height => "DecalPlacement.height",
        frame,
    }
    struct Dome {
        height,
        concave,
        faces,
        direction,
        points,
        native_options,
        source_settings,
        shape: _,
    }
    struct Draft { sets, pull, neutral, parting, steps: _, native_options, source_settings }
    enum DraftAngle {
        Variable(f0),
        One(f0),
        Two { first => "DraftAngle::Two.first", second => "DraftAngle::Two.second" },
        Symmetric(f0),
        Native(_),
    }
    struct DraftSet { faces, fixed, angle }
    struct EdgeSetback { distance => "EdgeSetback.distance", edge }
    struct Emboss {
        effect,
        profile,
        face,
        direction,
        targets,
        native_options,
        source_settings,
        mapping: _,
    }
    enum EmbossEffect { Emboss { depth }, Engrave { depth }, Scribe, Native(_) }
    struct FaceSide { faces, hold }
    struct FaceThickness { thickness => "FaceThickness.thickness", faces }
    struct Fillet { sets, controls, native_options, source_settings }
    enum FilletProfile { Conic(f0), CurvatureContinuous { shape }, Circular, Native(_) }
    struct FilletSection { profile, weight, size }
    enum FilletSet {
        Edges { edges, section, spine, hold },
        Faces { trim, first, second, section, spine, near },
        FullRound { first, center, second },
    }
    enum FilletSize {
        Variable(f0),
        Radius(f0),
        Chord(f0),
        Offsets { first => "FilletSize::Offsets.first", second => "FilletSize::Offsets.second" },
        Held,
        ByProfile,
        Native(_),
    }
    struct Hole {
        standard,
        positions,
        start,
        direction,
        shape,
        extent,
        thread,
        targets,
        series,
        native_options,
        source_settings,
    }
    enum HoleBottom { DrillPoint { angle, depth_to: _ }, Flat, Trimmed, Native(_) }
    enum HoleHead {
        Counterbore { diameter, depth },
        Countersink(f0),
        Counterdrill { diameter, depth, angle },
        Spotface { diameter, depth },
        Plain,
        Native(_),
    }
    enum HolePositions {
        Points { points, centers: _ },
        Placed(f0),
        PointsAndPlaced { points, centers: _, placed },
    }
    enum HoleShape {
        Revolved(f0),
        Slot { bore, length => "HoleShape::Slot.length", measure: _, direction },
        Bore(f0),
    }
    enum LimitAt { Element(f0), Point(f0) }
    struct Offset { sets, result, join: _, face_meeting: _, native_options, source_settings }
    enum OffsetResult { Copy(f0), Move {} }
    struct OffsetSet { distance, faces }
    enum RoundSide { Faces(f0), Automatic {} }
    struct SeriesStage { parts, hole }
    enum Setbacks { PerEdge(f0), Uniform(f0) }
    struct ShellFeature {
        thickness,
        bodies,
        removed,
        faces,
        native_options,
        source_settings,
        join: _,
        face_meeting: _,
    }
    enum StageHole { Stated { standard, shape, extent, thread }, PartFeature(f0) }
    struct StandardSize { standard: _, kind: _, size, class: _ }
    enum StationAt {
        Parameter { fraction => "StationAt::Parameter.fraction", along },
        Point(f0),
        Native(_),
    }
    struct Stations<Q> where Q: Bound { points, law: _, chain_start }
    struct Thicken { thickness, faces, join: _, boolean, native_options, source_settings }
    struct Thread { face, start, spec, native_options, source_settings }
    enum ThreadLength { ToElement { offset, element }, Blind(f0), Full, Standard, Native(_) }
    struct ThreadSpec {
        standard,
        major_diameter,
        minor_diameter,
        pitch_diameter,
        pitch,
        modeled,
        length,
        hand: _,
    }
    struct Transition { between: _, at, kind, native_options }
}

impl Walk for TransitionKind {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::StopAt(f0) => f0.walk(into),
            Self::RollingBall { radius, against } => {
                radius.walk(into)?;
                against.walk(into)
            }
            Self::SweptAround { radius, against } => {
                radius.walk(into)?;
                against.walk(into)
            }
            Self::CornerSphere { radius, lengths } => {
                radius.walk(into)?;
                lengths.iter().try_for_each(|entry| {
                    into.operand(entry.as_ref(), "TransitionKind::CornerSphere.lengths")
                })?;
                Ok(())
            }
            Self::Continue | Self::Intersect | Self::Stop | Self::Blend | Self::Native(_) => Ok(()),
        }
    }
}

collect_fields! {
    struct ValueStation<Q> where Q: Bound { value => "ValueStation.value", at }
}
