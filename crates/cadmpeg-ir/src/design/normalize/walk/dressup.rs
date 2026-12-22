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
}

impl Walk for BlendControls {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            corner_style: _,
            corners,
            limits,
            keep,
            transitions,
            overflow: _,
            keep_features: _,
            round_corners: _,
        } = self;
        corners.walk(into)?;
        limits.walk(into)?;
        keep.walk(into)?;
        transitions.walk(into)?;
        Ok(())
    }
}

impl Walk for BlendLimit {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self { at, reversed: _ } = self;
        at.walk(into)?;
        Ok(())
    }
}

normalize_fields! {
    struct Chamfer { sets, controls, native_options, source_settings }
}

impl Walk for ChamferSet {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            edges,
            size,
            reference,
            flip: _,
            measure: _,
        } = self;
        edges.walk(into)?;
        size.walk(into)?;
        reference.walk(into)?;
        Ok(())
    }
}

impl Walk for ChamferSize {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Vertex(f0) => f0.walk(into),
            Self::Distance(_)
            | Self::Distances {
                first: _,
                second: _,
            }
            | Self::DistanceAngle {
                distance: _,
                angle: _,
            }
            | Self::WidthAngle { width: _, angle: _ }
            | Self::HeightAngle {
                height: _,
                angle: _,
            }
            | Self::Native(_) => Ok(()),
        }
    }
}

impl Walk for Corner {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self { vertex, setbacks } = self;
        vertex.walk(into)?;
        setbacks.walk(into)?;
        Ok(())
    }
}

normalize_fields! {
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
}

impl Walk for Draft {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            sets,
            pull,
            neutral,
            parting,
            steps: _,
            native_options,
            source_settings,
        } = self;
        sets.walk(into)?;
        pull.walk(into)?;
        neutral.walk(into)?;
        parting.walk(into)?;
        native_options.walk(into)?;
        source_settings.walk(into)?;
        Ok(())
    }
}

normalize_fields! {
    enum DraftAngle {
        Variable(f0),
        One(_),
        Two { first: _, second: _ },
        Symmetric(_),
        Native(_),
    }
    struct DraftSet { faces, fixed, angle }
}

impl Walk for EdgeSetback {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self { edge, distance: _ } = self;
        edge.walk(into)?;
        Ok(())
    }
}

impl Walk for Emboss {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            profile,
            effect: _,
            face,
            mapping: _,
            direction,
            targets,
            native_options,
            source_settings,
        } = self;
        profile.walk(into)?;
        face.walk(into)?;
        direction.walk(into)?;
        targets.walk(into)?;
        native_options.walk(into)?;
        source_settings.walk(into)?;
        Ok(())
    }
}

normalize_fields! {
    struct FaceSide { faces, hold }
    struct FaceThickness { faces, thickness: _ }
    struct Fillet { sets, controls, native_options, source_settings }
}

impl Walk for FilletSection {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            size,
            profile: _,
            weight: _,
        } = self;
        size.walk(into)?;
        Ok(())
    }
}

impl Walk for FilletSet {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Edges {
                edges,
                section,
                spine,
                hold,
            } => {
                edges.walk(into)?;
                section.walk(into)?;
                spine.walk(into)?;
                hold.walk(into)?;
                Ok(())
            }
            Self::Faces {
                first,
                second,
                section,
                spine,
                near,
                trim: _,
            } => {
                first.walk(into)?;
                second.walk(into)?;
                section.walk(into)?;
                spine.walk(into)?;
                near.walk(into)?;
                Ok(())
            }
            Self::FullRound {
                first,
                center,
                second,
            } => {
                first.walk(into)?;
                center.walk(into)?;
                second.walk(into)?;
                Ok(())
            }
        }
    }
}

normalize_fields! {
    enum FilletSize {
        Variable(f0),
        Radius(_),
        Chord(_),
        Offsets { first: _, second: _ },
        Held,
        ByProfile,
        Native(_),
    }
}

impl Walk for Hole {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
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
        } = self;
        positions.walk(into)?;
        start.walk(into)?;
        direction.walk(into)?;
        shape.walk(into)?;
        extent.walk(into)?;
        thread.walk(into)?;
        targets.walk(into)?;
        series.walk(into)?;
        native_options.walk(into)?;
        source_settings.walk(into)?;
        Ok(())
    }
}

impl Walk for HolePositions {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Points { points, centers: _ } => points.walk(into),
            Self::Placed(f0) => f0.walk(into),
            Self::PointsAndPlaced {
                points,
                centers: _,
                placed,
            } => {
                points.walk(into)?;
                placed.walk(into)
            }
        }
    }
}

impl Walk for HoleShape {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Revolved(f0) => f0.walk(into),
            Self::Slot {
                bore: _,
                length: _,
                measure: _,
                direction,
            } => direction.walk(into),
            Self::Bore(_) => Ok(()),
        }
    }
}

normalize_fields! {
    enum LimitAt {
        Element(f0),
        Point(f0),
    }
    struct Offset { sets, result, join: _, face_meeting: _, native_options, source_settings }
    enum OffsetResult {
        Copy(f0),
        Move {  },
    }
}

impl Walk for OffsetSet {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self { faces, distance: _ } = self;
        faces.walk(into)?;
        Ok(())
    }
}

normalize_fields! {
    enum RoundSide {
        Faces(f0),
        Automatic {  },
    }
}

impl Walk for SeriesStage {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self { parts, hole } = self;
        parts.walk(into)?;
        hole.walk(into)?;
        Ok(())
    }
}

impl Walk for Setbacks {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::PerEdge(f0) => f0.walk(into),
            Self::Uniform(_) => Ok(()),
        }
    }
}

normalize_fields! {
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
}

impl Walk for StageHole {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Stated {
                shape,
                extent,
                standard: _,
                thread,
            } => {
                shape.walk(into)?;
                extent.walk(into)?;
                thread.walk(into)?;
                Ok(())
            }
            Self::PartFeature(_) => Ok(()),
        }
    }
}

normalize_fields! {
    enum StationAt {
        Parameter { along, fraction: _ },
        Point(f0),
        Native(_),
    }
}

impl<Q> Walk for Stations<Q> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            points,
            law: _,
            chain_start,
        } = self;
        points.walk(into)?;
        chain_start.walk(into)?;
        Ok(())
    }
}

normalize_fields! {
    struct Thicken { faces, thickness: _, boolean, native_options, source_settings }
    struct Thread { face, start, spec, native_options, source_settings }
}

impl Walk for ThreadLength {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::ToElement { element, offset: _ } => element.walk(into),
            Self::Full | Self::Blind(_) | Self::Standard | Self::Native(_) => Ok(()),
        }
    }
}

impl Walk for ThreadSpec {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            standard: _,
            major_diameter: _,
            minor_diameter: _,
            pitch_diameter: _,
            pitch: _,
            hand: _,
            length,
            modeled: _,
        } = self;
        length.walk(into)?;
        Ok(())
    }
}

normalize_fields! {
    struct Transition { between: _, at, kind, native_options }
}

impl Walk for TransitionKind {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::StopAt(f0) => f0.walk(into),
            Self::RollingBall { radius: _, against } => against.walk(into),
            Self::SweptAround { radius: _, against } => against.walk(into),
            Self::Continue
            | Self::Intersect
            | Self::Stop
            | Self::CornerSphere {
                radius: _,
                lengths: _,
            }
            | Self::Blend
            | Self::Native(_) => Ok(()),
        }
    }
}

impl<Q> Walk for ValueStation<Q> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self { at, value: _ } = self;
        at.walk(into)?;
        Ok(())
    }
}
