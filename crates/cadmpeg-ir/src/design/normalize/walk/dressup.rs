// SPDX-License-Identifier: Apache-2.0
//! The walk over dress-up features and holes (§6.4).

use cadmpeg_core::CodecError;

use crate::design::ops::dressup::{
    Along, BlendControls, BlendLimit, Chamfer, ChamferSet, ChamferSize, Corner, Decal,
    DecalPlacement, Dome, Draft, DraftAngle, DraftSet, EdgeSetback, Emboss, FaceSide,
    FaceThickness, Fillet, FilletSection, FilletSet, FilletSize, Hole, HolePositions, HoleShape,
    LimitAt, Offset, OffsetResult, OffsetSet, RoundSide, SeriesStage, Setbacks, ShellFeature,
    StageHole, StationAt, Stations, Thicken, Thread, ThreadLength, ThreadSpec, Transition,
    TransitionKind, ValueStation,
};

use super::{Visit, Walk};

normalize_fields! {
    enum Along {
        Edge(f0),
        Chain {  },
    }
    struct BlendControls {
        corner_style: _,
        corners,
        limits,
        keep,
        transitions,
        overflow: _,
        keep_features: _,
        round_corners: _,
    }
    struct BlendLimit { at, reversed: _ }
    struct Chamfer { sets, controls, native_options, source_settings }
    struct ChamferSet { edges, size, reference, flip: _, measure: _ }
    enum ChamferSize {
        Vertex(f0),
        Distance(_),
        Distances { first: _, second: _ },
        DistanceAngle { distance: _, angle: _ },
        WidthAngle { width: _, angle: _ },
        HeightAngle { height: _, angle: _ },
        Native(_),
    }
    struct Corner { vertex, setbacks }
    struct Decal {
        image: _,
        faces,
        chain_faces: _,
        opacity: _,
        placement,
        native_options,
        source_settings,
    }
    struct DecalPlacement { frame, width: _, height: _, mirrored: _ }
    struct Dome {
        faces,
        height: _,
        concave: _,
        shape: _,
        direction,
        points,
        native_options,
        source_settings,
    }
    struct Draft { sets, pull, neutral, parting, steps: _, native_options, source_settings }
    enum DraftAngle {
        Variable(f0),
        One(_),
        Two { first: _, second: _ },
        Symmetric(_),
        Native(_),
    }
    struct DraftSet { faces, fixed, angle }
    struct EdgeSetback { edge, distance: _ }
    struct Emboss {
        profile,
        effect: _,
        face,
        mapping: _,
        direction,
        targets,
        native_options,
        source_settings,
    }
    struct FaceSide { faces, hold }
    struct FaceThickness { faces, thickness: _ }
    struct Fillet { sets, controls, native_options, source_settings }
    struct FilletSection { size, profile: _, weight: _ }
    enum FilletSet {
        Edges { edges, section, spine, hold },
        Faces { first, second, section, spine, near, trim: _ },
        FullRound { first, center, second },
    }
    enum FilletSize {
        Variable(f0),
        Radius(_),
        Chord(_),
        Offsets { first: _, second: _ },
        Held,
        ByProfile,
        Native(_),
    }
    struct Hole {
        positions,
        start,
        direction,
        shape,
        extent,
        standard: _,
        thread,
        targets,
        series,
        native_options,
        source_settings,
    }
    enum HolePositions {
        Points { points, centers: _ },
        Placed(f0),
        PointsAndPlaced { points, centers: _, placed },
    }
    enum HoleShape { Revolved(f0), Slot { bore: _, length: _, measure: _, direction }, Bore(_) }
    enum LimitAt {
        Element(f0),
        Point(f0),
    }
    struct Offset { sets, result, join: _, face_meeting: _, native_options, source_settings }
    enum OffsetResult {
        Copy(f0),
        Move {  },
    }
    struct OffsetSet { faces, distance: _ }
    enum RoundSide {
        Faces(f0),
        Automatic {  },
    }
    struct SeriesStage { parts, hole }
    enum Setbacks { PerEdge(f0), Uniform(_) }
    struct ShellFeature {
        bodies,
        removed,
        thickness: _,
        faces,
        join: _,
        face_meeting: _,
        native_options,
        source_settings,
    }
    enum StageHole { Stated { shape, extent, standard: _, thread }, PartFeature(_) }
    enum StationAt {
        Parameter { along, fraction: _ },
        Point(f0),
        Native(_),
    }
    struct Stations<Q> where Q { points, law: _, chain_start }
    struct Thicken { faces, thickness: _, join: _, boolean, native_options, source_settings }
    struct Thread { face, start, spec, native_options, source_settings }
    enum ThreadLength { ToElement { element, offset: _ }, Full, Blind(_), Standard, Native(_) }
    struct ThreadSpec {
        standard: _,
        major_diameter: _,
        minor_diameter: _,
        pitch_diameter: _,
        pitch: _,
        hand: _,
        length,
        modeled: _,
    }
    struct Transition { between: _, at, kind, native_options }
    enum TransitionKind {
        StopAt(f0),
        RollingBall { radius: _, against },
        SweptAround { radius: _, against },
        Continue,
        Intersect,
        Stop,
        CornerSphere { radius: _, lengths: _ },
        Blend,
        Native(_),
    }
    struct ValueStation<Q> where Q { at, value: _ }
}
