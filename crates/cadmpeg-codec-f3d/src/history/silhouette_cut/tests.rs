// SPDX-License-Identifier: Apache-2.0
//! Planar cuts between two states.

use super::is_planar_cut;
use crate::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalPersistentSubentityTag, AsmHistoricalPlane,
    AsmHistoricalTopology,
};
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use cadmpeg_ir::math::{Point3, Vector3};

/// A state of `bodies` bodies whose faces are given by the slot, the token and
/// Design reference of the name, and the height of a plane normal to z.
fn state(bodies: i64, faces: &[(i64, &str, i64, Option<f64>)]) -> AsmHistoricalTopology {
    let mut topology = AsmHistoricalTopology {
        bodies: (1..=bodies).collect(),
        ..AsmHistoricalTopology::default()
    };
    for &(face, token, reference, height) in faces {
        topology.faces.push(face);
        topology.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: face,
            carrier: 100 + face,
        });
        if let Some(height) = height {
            topology.surface_planes.push(AsmHistoricalPlane {
                surface: 100 + face,
                origin: Point3::new(0.0, 0.0, height),
                normal: Vector3::new(0.0, 0.0, 1.0),
            });
        }
        topology
            .persistent_subentity_tags
            .push(AsmHistoricalPersistentSubentityTag {
                entity_kind: AsmHistoricalEntityKind::Face,
                entity_ref: face,
                selector: 1,
                token: token.into(),
                token_integer: 0,
                design_references: vec![reference],
                ordinal: 0,
            });
    }
    topology
}

const SPHERE: (i64, &str, i64, Option<f64>) = (16, "3", 301, None);
const HALF: (i64, &str, i64, Option<f64>) = (20, "3", 301, None);

fn cap(face: i64, height: Option<f64>) -> (i64, &'static str, i64, Option<f64>) {
    (face, "1", 302, height)
}

#[test]
fn two_bodies_with_caps_in_one_plane_are_a_planar_cut() {
    let before = state(1, &[SPHERE]);
    let cut = |bodies, caps: &[(i64, Option<f64>)]| {
        let mut faces = vec![SPHERE, HALF];
        faces.extend(caps.iter().map(|&(face, height)| cap(face, height)));
        is_planar_cut(&before, &state(bodies, &faces))
    };
    assert!(cut(2, &[(13, Some(0.0)), (14, Some(0.0))]));
    assert!(!cut(1, &[(13, Some(0.0)), (14, Some(0.0))]));
    assert!(!cut(2, &[(13, Some(0.0)), (14, Some(1.0))]));
    assert!(!cut(2, &[(13, Some(0.0)), (14, None)]));
    assert!(!cut(2, &[]));
}
