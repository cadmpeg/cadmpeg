// SPDX-License-Identifier: Apache-2.0
//! Decode-local record of the family that produced each transferred face, and
//! of the standard population of each body.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{BodyId, FaceId};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum FaceFamily {
    Standard {
        population: Option<u32>,
        ordinal: u32,
    },
    PointRun {
        ordinal: u32,
    },
    MeshBound {
        face_start: usize,
        ordinal: u32,
        /// The place of the face among the faces of all solids.
        row: u32,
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

    /// The standard population, and the face row in it, that state the face.
    pub(crate) fn population_row(self) -> Option<(usize, usize)> {
        let (population, row) = match self {
            Self::Standard {
                population,
                ordinal,
            } => (population.unwrap_or(0), ordinal),
            Self::PointRun { ordinal: row } | Self::MeshBound { row, .. } => (0, row),
        };
        Some((
            usize::try_from(population).ok()?,
            usize::try_from(row).ok()?,
        ))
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
    /// The population that states each standard body.
    bodies: HashMap<BodyId, u32>,
    pub(crate) population_starts: Vec<usize>,
}

impl FaceFamilies {
    pub(crate) fn record(&mut self, id: FaceId, family: FaceFamily) {
        self.families.insert(id, family);
    }

    pub(crate) fn get(&self, id: &FaceId) -> Option<FaceFamily> {
        self.families.get(id).copied()
    }

    pub(crate) fn holds(&self, family: impl Fn(FaceFamily) -> bool) -> bool {
        self.families.values().any(|stored| family(*stored))
    }

    pub(crate) fn record_standard_body(&mut self, id: BodyId, population: u32) {
        self.bodies.insert(id, population);
    }

    pub(crate) fn body_population(&self, id: &BodyId) -> Option<usize> {
        usize::try_from(*self.bodies.get(id)?).ok()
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
        self.bodies.clear();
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
        row: usize,
    ) -> Result<(), CodecError> {
        let number = |value: usize| {
            u32::try_from(value)
                .map_err(|_| CodecError::malformed("point-run face ordinal does not fit in u32"))
        };
        let (ordinal, row) = (number(ordinal)?, number(row)?);
        self.record(
            id,
            FaceFamily::MeshBound {
                face_start,
                ordinal,
                row,
            },
        );
        Ok(())
    }

    pub(crate) fn rescope_standard_population(
        &mut self,
        population: u32,
        rewrite: impl Fn(&str) -> String,
    ) -> Result<(), CodecError> {
        let face = |id: &FaceId| FaceId::mint(rewrite(id.as_str())).map_err(CodecError::malformed);
        let mut rewritten = HashMap::with_capacity(self.families.len());
        for (id, family) in self.families.drain() {
            let FaceFamily::Standard { ordinal, .. } = family else {
                rewritten.insert(id, family);
                continue;
            };
            rewritten.insert(
                face(&id)?,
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
            .map(face)
            .collect::<Result<_, CodecError>>()?;
        self.bodies = self
            .bodies
            .keys()
            .map(|id| {
                let id = BodyId::mint(rewrite(id.as_str())).map_err(CodecError::malformed)?;
                Ok((id, population))
            })
            .collect::<Result<_, CodecError>>()?;
        Ok(())
    }

    pub(crate) fn extend(&mut self, other: Self) {
        self.families.extend(other.families);
        self.copied.extend(other.copied);
        self.bodies.extend(other.bodies);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rescoped_population_keeps_its_rows_and_its_body() {
        let face = |id: &str| FaceId::mint(id.to_owned()).expect("a face id");
        let body = |id: &str| BodyId::mint(id.to_owned()).expect("a body id");
        let mut first = FaceFamilies::default();
        first.record_standard_body(body("catia:standard:body#0"), 0);
        let mut second = first.clone();
        second
            .record_standard(face("catia:standard:face#4"), 4)
            .expect("a row");
        second
            .rescope_standard_population(2, |id| id.replace("standard:", "standard:population-2/"))
            .expect("the ids hold");
        first.extend(second);
        let scoped = first.get(&face("catia:standard:population-2/face#4"));
        assert_eq!(scoped.and_then(FaceFamily::population_row), Some((2, 4)));
        for (id, population) in [
            ("catia:standard:body#0", Some(0)),
            ("catia:standard:population-2/body#0", Some(2)),
            ("catia:standard:body#unbound-points", None),
        ] {
            assert_eq!(first.body_population(&body(id)), population, "{id}");
        }
    }
}
