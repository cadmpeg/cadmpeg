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
    /// Sheet shells whose selected roster states the side of each face.
    pub(crate) selected_sheets: HashSet<cadmpeg_ir::ids::ShellId>,
    /// Faces whose surface is a class-`3d` copy.
    copied: HashSet<FaceId>,
    /// The population that states each standard body.
    bodies: HashMap<BodyId, u32>,
    /// The `cgm_allocation_end` linking each E5 body to its `3DRep` span.
    e5_allocations: HashMap<BodyId, u32>,
    pub(crate) population_starts: Vec<usize>,
}

fn face_ordinal(value: usize, family: &'static str) -> Result<u32, CodecError> {
    u32::try_from(value).map_err(|_| {
        CodecError::malformed(format_args!("{family} face ordinal does not fit in u32"))
    })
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

    pub(crate) fn record_e5_allocation(&mut self, id: BodyId, allocation_end: u32) {
        self.e5_allocations.insert(id, allocation_end);
    }

    pub(crate) fn e5_allocation(&self, id: &BodyId) -> Option<u32> {
        self.e5_allocations.get(id).copied()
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
        self.selected_sheets.clear();
    }

    pub(crate) fn record_standard(&mut self, id: FaceId, ordinal: usize) -> Result<(), CodecError> {
        let ordinal = face_ordinal(ordinal, "standard")?;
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
        let ordinal = face_ordinal(ordinal, "point-run")?;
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
        let ordinal = face_ordinal(ordinal, "mesh-bound")?;
        let row = face_ordinal(row, "mesh-bound")?;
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
        self.copied = self
            .copied
            .iter()
            .map(|id| match self.families.get(id) {
                Some(FaceFamily::Standard { .. }) => face(id),
                _ => Ok(id.clone()),
            })
            .collect::<Result<_, CodecError>>()?;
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
        self.selected_sheets.extend(other.selected_sheets);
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

    #[test]
    fn an_ordinal_past_u32_names_the_family_that_recorded_it() {
        let face = |id: &str| FaceId::mint(id.to_owned()).expect("a face id");
        let past = usize::try_from(u64::from(u32::MAX) + 1).expect("a face ordinal past u32");
        let mut families = FaceFamilies::default();
        let mesh = families.record_mesh_bound(face("catia:mesh:face#0"), 0, past, 0);
        let point = families.record_point_run(face("catia:point-run:face#0"), past);
        let message = |result: Result<(), CodecError>| match result {
            Err(CodecError::Malformed(message)) => message,
            other => panic!("expected a malformed ordinal, got {other:?}"),
        };
        assert_eq!(message(mesh), "mesh-bound face ordinal does not fit in u32");
        assert_eq!(message(point), "point-run face ordinal does not fit in u32");
    }

    #[test]
    fn rescope_keeps_a_copied_mark_on_a_face_outside_the_standard_population() {
        let face = |id: &str| FaceId::mint(id.to_owned()).expect("a face id");
        let mut families = FaceFamilies::default();
        let point_run = face("catia:point-run:face#1");
        families.record(point_run.clone(), FaceFamily::PointRun { ordinal: 1 });
        families.record_copied(point_run.clone());
        let standard = face("catia:standard:face#3");
        families
            .record_standard(standard.clone(), 3)
            .expect("a row");
        families.record_copied(standard.clone());
        families
            .rescope_standard_population(2, |id| id.replacen(':', ":population-2/", 1))
            .expect("the ids hold");
        assert!(
            families.has_copied_surface(&point_run),
            "a face that is not standard keeps its copied mark"
        );
        assert!(
            !families.has_copied_surface(&face("catia:population-2/point-run:face#1")),
            "the mark does not move onto a new id"
        );
        assert!(families.has_copied_surface(&face("catia:population-2/standard:face#3")));
        assert!(!families.has_copied_surface(&standard));
        assert_eq!(
            families.get(&point_run),
            Some(FaceFamily::PointRun { ordinal: 1 })
        );
    }
}
