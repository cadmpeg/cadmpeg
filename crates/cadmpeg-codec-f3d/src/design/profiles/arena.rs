// SPDX-License-Identifier: Apache-2.0
//! The profile types of the old model, as copies of the decoder's own.

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::features::profiles as legacy;

use crate::ids::{feature_input_prefix, feature_input_topology_id, history_input_face_id};

use super::{
    NonEmpty, PathCurves, PlanarProfileRef, ProfileRef, SketchProfileBoundaryUse,
    SketchProfileRegion,
};

fn ring(uses: &NonEmpty<SketchProfileBoundaryUse>) -> Vec<legacy::SketchProfileBoundaryUse> {
    uses.iter()
        .map(|usage| legacy::SketchProfileBoundaryUse {
            entity: usage.entity.clone(),
            parameter_range: usage.parameter_range,
            reversed: usage.reversed,
        })
        .collect()
}

fn region(region: &SketchProfileRegion) -> Result<legacy::SketchProfileRegion, CodecError> {
    match region {
        SketchProfileRegion::Loops { loops } => {
            legacy::SketchProfileRegion::loops(loops.outer, loops.holes.clone())
        }
        SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        } => legacy::SketchProfileRegion::trimmed(
            ring(outer_boundary),
            hole_boundaries.iter().map(ring).collect(),
        ),
    }
    .map_err(CodecError::malformed)
}

impl PlanarProfileRef {
    /// The profile that `feature` consumes.
    pub(crate) fn arena(
        &self,
        feature: &FeatureId,
    ) -> Result<legacy::PlanarProfileRef, CodecError> {
        match self {
            Self::Native(native) => Ok(legacy::PlanarProfileRef::Native(native.clone())),
            Self::Sketch(sketch) => Ok(legacy::PlanarProfileRef::Sketch(sketch.clone())),
            Self::SketchProfiles { sketch, profiles } => {
                legacy::PlanarProfileRef::sketch_profiles(sketch.clone(), profiles.to_vec())
                    .map_err(CodecError::malformed)
            }
            Self::SketchRegions { sketch, regions } => {
                let regions = regions.iter().map(region).collect::<Result<_, _>>()?;
                legacy::PlanarProfileRef::sketch_regions(sketch.clone(), regions)
                    .map_err(CodecError::malformed)
            }
            Self::SketchEntities { sketch, entities } => {
                legacy::PlanarProfileRef::sketch_entities(sketch.clone(), entities.to_vec())
                    .map_err(CodecError::malformed)
            }
            Self::SketchSelection { sketch, selections } => {
                legacy::PlanarProfileRef::sketch_selection(sketch.clone(), selections.to_vec())
                    .map_err(CodecError::malformed)
            }
            Self::HistoricalFaces {
                state_id,
                slots,
                native,
            } => {
                let prefix = feature_input_prefix(feature, *state_id);
                let faces = slots
                    .iter()
                    .map(|slot| history_input_face_id(&prefix, *slot));
                legacy::PlanarProfileRef::historical_faces(
                    feature_input_topology_id(feature, *state_id),
                    faces.collect(),
                    native.to_vec(),
                )
                .map_err(CodecError::malformed)
            }
            Self::Faces(faces) => Ok(legacy::PlanarProfileRef::Faces(faces.clone())),
        }
    }
}

impl ProfileRef {
    /// The profile that `feature` consumes.
    pub(crate) fn arena(&self, feature: &FeatureId) -> Result<legacy::ProfileRef, CodecError> {
        match self {
            Self::SpatialSketchProfiles { sketch, profiles } => {
                legacy::ProfileRef::spatial_sketch_profiles(sketch.clone(), profiles.to_vec())
                    .map_err(CodecError::malformed)
            }
            Self::SpatialSketchSelection { sketch, selections } => {
                legacy::ProfileRef::spatial_sketch_selection(sketch.clone(), selections.to_vec())
                    .map_err(CodecError::malformed)
            }
            Self::Planar(profile) => Ok(legacy::ProfileRef::Planar(profile.arena(feature)?)),
        }
    }
}

impl PathCurves {
    pub(crate) fn arena(&self) -> Result<legacy::PathRef, CodecError> {
        match self {
            Self::Sketch { sketch, curves } => {
                legacy::PathRef::sketch_curves(sketch.clone(), curves.to_vec())
            }
            Self::Spatial { sketch, curves } => {
                legacy::PathRef::spatial_sketch_curves(sketch.clone(), curves.to_vec())
            }
        }
        .map_err(CodecError::malformed)
    }
}
