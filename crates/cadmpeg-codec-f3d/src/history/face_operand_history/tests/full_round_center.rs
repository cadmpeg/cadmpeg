// SPDX-License-Identifier: Apache-2.0
//! The center face of a listed full round that its stored point gives, in a
//! state that the history replays.

use super::deleted_group::{bind_member, operation_scope};
use super::prior_feature::without_face;
use crate::loss::F3dLossCode;
use crate::test_support::history::{changed_boundary_operand, tetrahedron_topology};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalEnvelope, AsmHistoricalPlane, AsmHistoricalTopology,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossKind;

/// A Fillet scope whose prefix lists one full round of the member 21 of group
/// 20, with the center point `center` in centimetres.
fn full_round_scope(center: [f64; 3]) -> DesignParameterScope {
    full_rounds_scope(&[center])
}

/// [`full_round_scope`] with one full round for each of `centers`.
fn full_rounds_scope(centers: &[[f64; 3]]) -> DesignParameterScope {
    let face = |record_index: u32, point: [f64; 3]| {
        cadmpeg_core::json!({
            "record_index": record_index,
            "byte_offset": 0,
            "recipe_record_index": record_index - 1,
            "parameters": [0.0, 0.0],
            "point": point
        })
    };
    let round = |(first, center): (u32, &[f64; 3])| {
        cadmpeg_core::json!({
            "record_index": first,
            "byte_offset": 0,
            "group_record_index": first + 1,
            "selection": {
                "record_index": first + 2,
                "byte_offset": 0,
                "asset_id": "00000000-0000-0000-0000-00000000000a",
                "context_id": "00000000-0000-0000-0000-00000000000b",
                "identity_record_indices": [],
                "tail_record_index": 1,
                "tail_word": 0,
                "tail_scalar": 0.0,
                "center": face(first + 6, *center),
                "sides": [face(first + 8, [0.0; 3]), face(first + 10, [0.0; 3])]
            }
        })
    };
    let rounds = (19..).step_by(20).zip(centers).map(round);
    let list = cadmpeg_core::json!({"rounds": rounds.collect::<Vec<_>>()});
    let mut scope = operation_scope(DesignFeatureKind::Fillet);
    let DesignScopePayloadMut::Fillet(slot) = scope.payload_mut() else {
        panic!("fillet scope")
    };
    slot.full_rounds = Some(json::from_value(list).unwrap());
    scope
}

/// A body whose faces 100 to 102 lie side by side in the plane z = 20, and
/// whose face 103 lies in the plane z = 30, in millimetres.
fn body() -> AsmHistoricalTopology {
    let mut topology = tetrahedron_topology();
    for (surface, height) in [(900, 20.0), (903, 30.0)] {
        topology.surfaces.push(surface);
        topology.surface_planes.push(AsmHistoricalPlane {
            surface,
            origin: Point3::new(0.0, 0.0, height),
            normal: Vector3::new(0.0, 0.0, 1.0),
        });
    }
    for (face, carrier, low, height) in [
        (100, 900, 0.0, 20.0),
        (101, 900, 10.0, 20.0),
        (102, 900, 20.0, 20.0),
        (103, 903, 0.0, 30.0),
    ] {
        topology.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: face,
            carrier,
        });
        topology.face_envelopes.push(AsmHistoricalEnvelope {
            entity: face,
            boundary: Vec::new(),
            low: Point3::new(low, 0.0, height),
            high: Point3::new(low + 8.0, 8.0, height),
        });
    }
    topology
}

#[test]
fn the_stored_point_of_a_full_round_selects_its_deleted_center_face() {
    // The Fillet deletes the faces 100, 101, and 103.
    let previous = body();
    let mut result = previous.clone();
    for face in [100, 101, 103] {
        result = without_face(&result, face);
        result.face_surfaces.retain(|row| row.entity != face);
        result.face_envelopes.retain(|row| row.entity != face);
    }
    let at = |centers: &[[f64; 3]]| -> (Vec<i64>, Vec<LossKind>) {
        let mut operand = changed_boundary_operand();
        for reference in &mut operand.recipe_references {
            reference.token = "gone".into();
        }
        let states = (previous.clone(), result.clone());
        bind_member(&full_rounds_scope(centers), &[21], operand, states, &[])
    };
    let center_point = vec![F3dLossCode::FeatureFilletFullRoundCenterPointAssumed.kind()];
    for (center, face) in [
        ([0.4, 0.4, 2.0], 100),
        ([1.4, 0.4, 2.0], 101),
        // Single precision moves the point off the plane.
        ([0.4, 0.4, f64::from(3.000_000_2_f32)], 103),
        // The pick is older than the present ends of the face.
        ([0.4, 2.4, 3.0], 103),
    ] {
        assert_eq!(
            at(&[center]),
            (vec![face], center_point.clone()),
            "{center:?}"
        );
    }
    for center in [[2.4, 0.4, 2.0], [0.4, 2.4, 2.0], [0.4, 0.4, 2.5]] {
        assert_eq!(at(&[center]), (vec![], vec![]), "{center:?}");
    }
    // The face 103 is the center face of one of two rounds on its plane.
    let past = [0.4, 2.4, 3.0];
    assert_eq!(at(&[past, [0.4, 0.4, 3.0]]), (vec![], vec![]));
    assert_eq!(at(&[past, [0.4, 0.4, 2.0]]), (vec![103], center_point));
}
