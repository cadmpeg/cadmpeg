// SPDX-License-Identifier: Apache-2.0
//! Planar curve members of a sketch.

use super::closed_square_inventory;
use super::projection;
use super::text_member::list_member;
use crate::record_identity::{Located, RecordTypeId};
use crate::sketch::member_curve::referent::tests::attach_arch;
use crate::sketch::member_curve::tests::{
    clamped_polynomial_fixture, curve_fixture, record_at, reference_fixture, reference_fixture_at,
    Auxiliary,
};
use crate::sketch::{PmDcSketchEntity, SketchInventory};

fn member_entity_at(ordinal: u32, bytes: &[u8], version: u8) -> PmDcSketchEntity {
    Located::new(
        record_at(bytes, version).expect("synthetic member curve"),
        RecordTypeId::from_bytes(crate::sketch::member_curve::TYPE),
        cadmpeg_ir::identity_key!("segment"),
        ordinal,
    )
}

fn square_with_member(member: Option<Vec<u8>>) -> SketchInventory {
    square_with_member_at(member, 23)
}

fn square_with_member_at(member: Option<Vec<u8>>, version: u8) -> SketchInventory {
    let (mut inventory, _) = closed_square_inventory();
    list_member(&mut inventory, 11);
    if let Some(bytes) = member {
        inventory
            .entities
            .push(member_entity_at(11, &bytes, version));
    }
    inventory
}

fn members() -> Vec<Vec<u8>> {
    vec![
        reference_fixture(4, 5, Auxiliary::List),
        reference_fixture(4, 5, Auxiliary::None),
        curve_fixture(4, 5, &[]),
        curve_fixture(4, 5, &[1., 2., 1.]),
    ]
}

#[test]
fn a_parsed_member_stays_native_and_the_sketch_closes() {
    for bytes in members() {
        let inventory = square_with_member(Some(bytes));
        let projection = projection(&inventory);
        assert_eq!(projection.reads.sketches.len(), 1);
        assert_eq!(projection.reads.sketches[0].profiles.len(), 1);
        assert_eq!(projection.reads.entities.len(), 9);
        let native = projection
            .reads
            .entities
            .iter()
            .filter(|entity| entity.curve.planar.is_none())
            .count();
        assert_eq!(native, 1);
    }
}

#[test]
fn unequal_weight_counts_keep_the_member_and_report_the_association_gap() {
    let inventory = square_with_member(Some(curve_fixture(4, 5, &[0.5, 1.5])));
    let losses = crate::sketch::curve::native_losses(&inventory.entities);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "sketch.member-curve-weights-native"
    );
    let projection = projection(&inventory);
    assert_eq!(projection.reads.sketches.len(), 1);
    assert_eq!(projection.reads.sketches[0].profiles.len(), 1);
    assert_eq!(projection.reads.entities.len(), 9);
}

#[test]
fn a_clamped_polynomial_member_curve_projects_open_and_closed_nurbs() {
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;

    let open = clamped_polynomial_fixture(
        4,
        5,
        &[[0.0, 0.0], [1.0, 0.5], [2.0, 0.0]],
        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        2,
        0,
    );
    let inventory = square_with_member_at(Some(open), 22);
    assert!(crate::sketch::curve::native_losses(&inventory.entities).is_empty());
    let projected = projection(&inventory);
    let member = projected
        .reads
        .entities
        .iter()
        .find(|entity| {
            entity
                .native_ref
                .as_deref()
                .is_some_and(|native| native.ends_with("-11"))
        })
        .expect("member curve");
    let Some(PlanarCurve::Nurbs(curve)) = &member.curve.planar else {
        panic!("expected NURBS curve");
    };
    assert!(!curve.periodic());
    assert_eq!(member.endpoint_refs.len(), 2);

    let closed = clamped_polynomial_fixture(
        4,
        4,
        &[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]],
        &[0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
        3,
        0,
    );
    let closed_inventory = square_with_member_at(Some(closed), 22);
    assert!(crate::sketch::curve::native_losses(&closed_inventory.entities).is_empty());
    let closed_projected = projection(&closed_inventory);
    let closed_member = closed_projected
        .reads
        .entities
        .iter()
        .find(|entity| {
            entity
                .native_ref
                .as_deref()
                .is_some_and(|native| native.ends_with("-11"))
        })
        .expect("closed member curve");
    let Some(PlanarCurve::Nurbs(curve)) = &closed_member.curve.planar else {
        panic!("expected periodic NURBS curve");
    };
    assert!(curve.periodic());
    assert_eq!(closed_projected.reads.sketches[0].profiles.len(), 2);

    let bad_state = clamped_polynomial_fixture(
        4,
        5,
        &[[0.0, 0.0], [0.5, 0.5], [1.0, 0.0]],
        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        2,
        1,
    );
    let bad_inventory = square_with_member_at(Some(bad_state), 22);
    assert_eq!(
        crate::sketch::curve::native_losses(&bad_inventory.entities).len(),
        1
    );
}

#[test]
fn an_unknown_flag_on_a_closed_member_curve_stays_out_of_the_profile() {
    let closed = clamped_polynomial_fixture(
        4,
        4,
        &[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]],
        &[0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
        3,
        0,
    );
    let mut flagged = square_with_member_at(Some(closed), 22);
    let index = flagged
        .entities
        .iter()
        .position(|entity| {
            matches!(
                entity.kind,
                crate::sketch::PmDcSketchEntityKind::MemberCurve { .. }
            )
        })
        .expect("member curve");
    flagged.entities[index].edit(|payload| payload.entity_flags = 0x20);
    let flagged_projection = projection(&flagged);
    assert_eq!(flagged_projection.unresolved_construction, 1);
    assert_eq!(flagged_projection.reads.sketches[0].profiles.len(), 1);
}

#[test]
fn the_region_bit_on_a_closed_member_curve_resolves_its_construction_state() {
    let closed = clamped_polynomial_fixture(
        4,
        4,
        &[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]],
        &[0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
        3,
        0,
    );
    let mut flagged = square_with_member_at(Some(closed), 22);
    let index = flagged
        .entities
        .iter()
        .position(|entity| {
            matches!(
                entity.kind,
                crate::sketch::PmDcSketchEntityKind::MemberCurve { .. }
            )
        })
        .expect("member curve");
    flagged.entities[index].edit(|payload| payload.entity_flags = 0x100 | 0x40);
    let flagged_projection = projection(&flagged);
    assert_eq!(flagged_projection.unresolved_construction, 0);
    assert_eq!(flagged_projection.reads.sketches[0].profiles.len(), 2);
}

fn square_with_reference(first: u32, second: u32, shift: [f64; 3]) -> SketchInventory {
    let bytes = reference_fixture_at(first, second, Auxiliary::List, 22);
    let mut inventory = square_with_member_at(Some(bytes), 22);
    attach_arch(&mut inventory, 77, shift);
    inventory
}

fn member(inventory: &SketchInventory) -> crate::sketch::read::ReadEntity {
    projection(inventory)
        .reads
        .entities
        .iter()
        .find(|entity| {
            entity
                .native_ref
                .as_deref()
                .is_some_and(|native| native.ends_with("-11"))
        })
        .expect("member curve")
        .clone()
}

#[test]
fn a_reference_member_is_the_kernel_curve_of_its_key() {
    let inventory = square_with_reference(4, 5, [0.0; 3]);
    assert!(crate::sketch::curve::native_losses(&inventory.entities).is_empty());
    let member = member(&inventory);
    assert_eq!(member.curve.ends, Some([[0.0, 0.0], [20.0, 0.0]]));
    assert_eq!(member.endpoint_refs.len(), 2);
}

#[test]
fn a_referent_that_ends_at_the_first_point_is_reversed() {
    let inventory = square_with_reference(5, 4, [0.0; 3]);
    assert!(crate::sketch::curve::native_losses(&inventory.entities).is_empty());
    assert_eq!(
        member(&inventory).curve.ends,
        Some([[20.0, 0.0], [0.0, 0.0]])
    );
}

#[test]
fn a_referent_within_its_fit_tolerance_of_the_end_points_is_the_member_curve() {
    let inventory = square_with_reference(4, 5, [0.0, 0.0005, 0.0]);
    assert!(member(&inventory).curve.planar.is_some());
    let losses = crate::sketch::curve::native_losses(&inventory.entities);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::InventorLossCode::SketchMemberCurveFitted
            .note("")
            .code
    );
}

#[test]
fn a_referent_off_the_plane_or_the_end_points_leaves_the_member_native() {
    for (ends, shift) in [
        ([4, 5], [0.0, 0.01, 0.0]),
        ([4, 5], [0.0, 0.0, 0.01]),
        ([4, 4], [0.0; 3]),
    ] {
        let inventory = square_with_reference(ends[0], ends[1], shift);
        assert!(member(&inventory).curve.planar.is_none());
        let losses = crate::sketch::curve::native_losses(&inventory.entities);
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].code.local_code(), "sketch.member-curve-native");
    }
}
