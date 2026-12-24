// SPDX-License-Identifier: Apache-2.0
//! Decode-local record of the family that produced each transferred face.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::FaceId;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum FaceFamily {
    Standard {
        population: Option<u32>,
        ordinal: u32,
    },
    PointRun {
        ordinal: u32,
    },
    /// Face `ordinal` of the face rows at `face_start`, whose loops come from
    /// the display triangles of those rows.
    MeshBound {
        face_start: usize,
        ordinal: u32,
    },
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum FaceGroup {
    Standard,
    StandardPopulation(u32),
    PointRun,
    MeshBound(usize),
}

impl FaceFamily {
    pub(crate) fn group(self) -> FaceGroup {
        match self {
            Self::Standard {
                population: None, ..
            } => FaceGroup::Standard,
            Self::Standard {
                population: Some(population),
                ..
            } => FaceGroup::StandardPopulation(population),
            Self::PointRun { .. } => FaceGroup::PointRun,
            Self::MeshBound { face_start, .. } => FaceGroup::MeshBound(face_start),
        }
    }

    pub(crate) fn ordinal(self) -> u32 {
        match self {
            Self::Standard { ordinal, .. }
            | Self::PointRun { ordinal }
            | Self::MeshBound { ordinal, .. } => ordinal,
        }
    }

    pub(crate) fn is_point_run(self) -> bool {
        matches!(self, Self::PointRun { .. })
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct FaceFamilies {
    families: HashMap<FaceId, FaceFamily>,
    /// Faces whose surface is a class-`3d` copy.
    copied: HashSet<FaceId>,
    /// Start of the face rows of each standard population in
    /// `MainDataStream`, by population.
    pub(crate) population_starts: Vec<usize>,
}

impl FaceFamilies {
    pub(crate) fn record(&mut self, id: FaceId, family: FaceFamily) {
        self.families.insert(id, family);
    }

    pub(crate) fn get(&self, id: &FaceId) -> Option<FaceFamily> {
        self.families.get(id).copied()
    }

    pub(crate) fn record_copied(&mut self, id: FaceId) {
        self.copied.insert(id);
    }

    pub(crate) fn has_copied_surface(&self, id: &FaceId) -> bool {
        self.copied.contains(id)
    }

    pub(crate) fn clear(&mut self) {
        self.families.clear();
        self.copied.clear();
    }

    pub(crate) fn record_standard(&mut self, id: FaceId, ordinal: usize) -> Result<(), CodecError> {
        let ordinal = u32::try_from(ordinal)
            .map_err(|_| CodecError::malformed("standard face ordinal does not fit in u32"))?;
        self.record(
            id,
            FaceFamily::Standard {
                population: None,
                ordinal,
            },
        );
        Ok(())
    }

    pub(crate) fn record_point_run(
        &mut self,
        id: FaceId,
        ordinal: usize,
    ) -> Result<(), CodecError> {
        let ordinal = u32::try_from(ordinal)
            .map_err(|_| CodecError::malformed("point-run face ordinal does not fit in u32"))?;
        self.record(id, FaceFamily::PointRun { ordinal });
        Ok(())
    }

    pub(crate) fn record_mesh_bound(
        &mut self,
        id: FaceId,
        face_start: usize,
        ordinal: usize,
    ) -> Result<(), CodecError> {
        let ordinal = u32::try_from(ordinal)
            .map_err(|_| CodecError::malformed("point-run face ordinal does not fit in u32"))?;
        self.record(
            id,
            FaceFamily::MeshBound {
                face_start,
                ordinal,
            },
        );
        Ok(())
    }

    pub(crate) fn rescope_standard_population(
        &mut self,
        population: u32,
        rewrite: impl Fn(&FaceId) -> Result<FaceId, CodecError>,
    ) -> Result<(), CodecError> {
        let mut rewritten = HashMap::with_capacity(self.families.len());
        for (id, family) in self.families.drain() {
            let FaceFamily::Standard { ordinal, .. } = family else {
                rewritten.insert(id, family);
                continue;
            };
            rewritten.insert(
                rewrite(&id)?,
                FaceFamily::Standard {
                    population: Some(population),
                    ordinal,
                },
            );
        }
        self.families = rewritten;
        self.copied = self
            .copied
            .iter()
            .map(rewrite)
            .collect::<Result<_, CodecError>>()?;
        Ok(())
    }

    pub(crate) fn extend(&mut self, other: Self) {
        self.families.extend(other.families);
        self.copied.extend(other.copied);
    }
}
