// SPDX-License-Identifier: Apache-2.0
//! Sheet bodies of quilts that no feature has used.

use std::collections::{BTreeMap, BTreeSet};

use crate::curve::CurveTopologyRow;
use crate::topology::Loop;

use super::{BrepEligibleFaceIndexes, FaceRegionKey, NeutralShellSpec};

type FaceLoops<'a> = BTreeMap<u32, Vec<&'a Loop>>;
type FaceRegions<'a> = BTreeMap<u32, Vec<Vec<&'a Loop>>>;

fn loop_curves<'a>(loops: impl IntoIterator<Item = &'a Vec<&'a Loop>>) -> BTreeSet<u32> {
    loops
        .into_iter()
        .flatten()
        .flat_map(|lp| lp.half_edges())
        .map(|half_edge| half_edge.curve_id)
        .collect()
}

/// The admitted faces of each quilt that shares no loop edge with another face.
#[derive(Default)]
pub(super) struct QuiltBodies<'a> {
    faces: FaceLoops<'a>,
    regions: FaceRegions<'a>,
    groups: Vec<BTreeSet<u32>>,
}

pub(super) struct QuiltTopology<'a> {
    pub(super) bodies: Vec<NeutralShellSpec>,
    pub(super) regions: BTreeMap<FaceRegionKey, Vec<&'a Loop>>,
    pub(super) face_curves: BTreeSet<u32>,
    pub(super) closed_single_edge_curves: BTreeSet<u32>,
}

impl<'a> QuiltBodies<'a> {
    pub(super) fn from_faces(
        quilts: &[BTreeSet<u32>],
        eligible_faces: &FaceLoops<'a>,
        face_regions: &FaceRegions<'a>,
    ) -> Self {
        let mut bodies = Self::default();
        for quilt in quilts {
            let (own, other): (FaceLoops<'a>, FaceLoops<'a>) = eligible_faces
                .iter()
                .map(|(face, loops)| (*face, loops.clone()))
                .partition(|(face, _)| quilt.contains(face));
            if own.is_empty()
                || !loop_curves(own.values()).is_disjoint(&loop_curves(other.values()))
            {
                continue;
            }
            bodies.groups.push(own.keys().copied().collect());
            for (face, loops) in own {
                if let Some(regions) = face_regions.get(&face) {
                    bodies.regions.insert(face, regions.clone());
                }
                bodies.faces.insert(face, loops);
            }
        }
        bodies
    }

    pub(super) fn contains(&self, face: u32) -> bool {
        self.faces.contains_key(&face)
    }

    pub(super) fn face_ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.faces.keys().copied()
    }

    pub(super) fn topology(
        self,
        rows: &[CurveTopologyRow],
    ) -> Result<QuiltTopology<'a>, cadmpeg_core::CodecError> {
        let BrepEligibleFaceIndexes {
            face_curves,
            closed_single_edge_curves,
            ..
        } = BrepEligibleFaceIndexes::from_faces(&self.faces, rows);
        let regions = super::face_region_loops(&self.faces, self.regions)?;
        let bodies = self
            .groups
            .iter()
            .map(|group| NeutralShellSpec {
                faces: regions
                    .keys()
                    .filter(|key| group.contains(&key.source))
                    .copied()
                    .collect(),
                wire_curves: loop_curves(group.iter().filter_map(|face| self.faces.get(face))),
            })
            .collect();
        Ok(QuiltTopology {
            bodies,
            regions,
            face_curves,
            closed_single_edge_curves,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{FaceLoops, QuiltBodies};
    use crate::topology::{HalfEdgeId, Loop, Side};
    use std::collections::{BTreeMap, BTreeSet};

    fn face_loop(face: u32, curves: &[(u32, Side)]) -> Loop {
        crate::test_support::closed_loop(
            std::num::NonZeroU32::new(face),
            curves
                .iter()
                .map(|&(curve_id, side)| HalfEdgeId { curve_id, side })
                .collect(),
        )
    }

    fn faces(loops: &[Loop]) -> FaceLoops<'_> {
        loops
            .iter()
            .zip(1_u32..)
            .map(|(lp, face)| (face, vec![lp]))
            .collect()
    }

    #[test]
    fn a_quilt_apart_from_the_solid_is_one_body_of_its_faces_and_curves() {
        let loops = [
            face_loop(1, &[(10, Side::Zero)]),
            face_loop(2, &[(20, Side::Zero), (21, Side::Zero)]),
            face_loop(3, &[(20, Side::One), (22, Side::Zero)]),
        ];
        let quilts = QuiltBodies::from_faces(
            &[BTreeSet::from([2, 3, 4])],
            &faces(&loops),
            &BTreeMap::new(),
        );
        assert_eq!(
            [1, 2, 3, 4].map(|face| quilts.contains(face)),
            [false, true, true, false]
        );
        let topology = quilts.topology(&[]).expect("quilt topology");
        let [body] = topology.bodies.as_slice() else {
            panic!("one quilt states one body");
        };
        assert_eq!(
            body.faces.iter().map(|key| key.source).collect::<Vec<_>>(),
            [2, 3]
        );
        assert_eq!(body.wire_curves, BTreeSet::from([20, 21, 22]));
        assert_eq!(topology.regions.len(), 2);
    }

    #[test]
    fn a_quilt_that_shares_an_edge_with_another_face_states_no_body() {
        let loops = [
            face_loop(1, &[(10, Side::Zero)]),
            face_loop(2, &[(10, Side::One), (21, Side::Zero)]),
        ];
        let quilts =
            QuiltBodies::from_faces(&[BTreeSet::from([2])], &faces(&loops), &BTreeMap::new());
        assert!(!quilts.contains(2));
        assert!(quilts.topology(&[]).expect("no topology").bodies.is_empty());
    }
}
