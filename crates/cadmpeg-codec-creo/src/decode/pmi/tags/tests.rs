// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::pmi::PmiTarget;

use crate::feature::pmi_datums::{DatumAttachment, DatumTagIdentity};

use super::super::targets::tests::{cylinder_surface, visible_face};
use super::super::targets::TargetIndex;
use super::{datum_join, datum_target, DatumIndex, DatumJoin, DatumTarget, TargetCounts};

#[test]
fn incomplete_label_roster_does_not_merge_a_unique_existing_datum() {
    let datum_indices = BTreeMap::from([("A".to_owned(), DatumIndex::Unique(0))]);
    assert_eq!(
        datum_join(false, 1, &datum_indices, "A"),
        DatumJoin::Separate
    );
}

#[test]
fn complete_unique_label_roster_can_join_one_existing_datum() {
    let datum_indices = BTreeMap::from([("A".to_owned(), DatumIndex::Unique(0))]);
    assert_eq!(
        datum_join(true, 1, &datum_indices, "A"),
        DatumJoin::Existing(0)
    );
}

#[test]
fn repeated_tag_labels_stay_separate_from_a_unique_existing_datum() {
    let datum_indices = BTreeMap::from([("A".to_owned(), DatumIndex::Unique(0))]);
    assert_eq!(
        datum_join(true, 2, &datum_indices, "A"),
        DatumJoin::Separate
    );
}

fn face(id: &str) -> PmiTarget {
    PmiTarget::Face {
        face: FaceId::try_from(format!("creo:visibgeom:face#{id}")).expect("face id"),
    }
}

fn tag_with_leader(reference_type: u32, id: u32) -> DatumTagIdentity {
    DatumTagIdentity {
        source_offset: 0,
        definition_id: Some(14),
        definition_slot: Some(14),
        identification: "B".to_owned(),
        attachment: Some(DatumAttachment { reference_type, id }),
    }
}

#[test]
fn a_type_5_leader_uses_the_targets_of_its_dimension_slot() {
    let ir = cadmpeg_ir::document::CadIr::empty();
    let dimension_targets = BTreeMap::from([(417, vec![face("506"), face("507")])]);
    let target = datum_target(
        &tag_with_leader(5, 417),
        &TargetIndex::new(&ir.geometry),
        &dimension_targets,
        &mut Vec::new(),
    );
    assert_eq!(
        target,
        DatumTarget::Dimension(vec![face("506"), face("507")])
    );

    let mut counts = TargetCounts::default();
    counts.record(&target);
    let notes = counts.notes();
    assert_eq!(notes.len(), 1);
    assert_eq!(
        notes[0].code,
        crate::loss::CreoLossCode::PmiDatumTargetInferred.kind()
    );
}

#[test]
fn a_type_5_leader_without_dimension_targets_stays_unresolved() {
    let ir = cadmpeg_ir::document::CadIr::empty();
    let dimension_targets = BTreeMap::from([(418, vec![face("506")])]);
    let target = datum_target(
        &tag_with_leader(5, 417),
        &TargetIndex::new(&ir.geometry),
        &dimension_targets,
        &mut Vec::new(),
    );
    assert_eq!(target, DatumTarget::Unresolved);

    let mut counts = TargetCounts::default();
    counts.record(&target);
    assert_eq!(
        counts.notes()[0].code,
        crate::loss::CreoLossCode::PmiDatumTargetUnresolved.kind()
    );
}

#[test]
fn a_surface_leader_charges_its_inferred_target() {
    let mut counts = TargetCounts::default();
    counts.record(&DatumTarget::Surface(face("506")));
    let notes = counts.notes();
    assert_eq!(notes.len(), 1);
    assert_eq!(
        notes[0].code,
        crate::loss::CreoLossCode::PmiDatumTargetInferred.kind()
    );
    assert!(notes[0].message.contains("uniquely bounded surfaces"));
}

#[test]
fn a_surface_leader_that_names_both_sections_keeps_the_visible_face_and_charges_the_loss() {
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry
        .surfaces
        .push(cylinder_surface("creo:actdatums:surface#7", 0.0));
    ir.geometry
        .surfaces
        .push(cylinder_surface("creo:visibgeom:surface#7", 50.0));
    visible_face(&mut ir, "7", "creo:visibgeom:surface#7");
    let mut losses = Vec::new();
    let target = datum_target(
        &tag_with_leader(0x25, 7),
        &TargetIndex::new(&ir.geometry),
        &BTreeMap::new(),
        &mut losses,
    );
    assert_eq!(target, DatumTarget::Surface(face("7")));
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::PmiTargetNamespaceAmbiguous.kind()
    );
}

#[test]
fn a_surface_leader_on_a_datum_cylinder_selects_the_visible_face_on_its_carrier() {
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry
        .surfaces
        .push(cylinder_surface("creo:actdatums:surface#7", 0.0));
    ir.geometry
        .surfaces
        .push(cylinder_surface("creo:visibgeom:surface#9", 0.0));
    visible_face(&mut ir, "9", "creo:visibgeom:surface#9");
    let target = datum_target(
        &tag_with_leader(0x25, 7),
        &TargetIndex::new(&ir.geometry),
        &BTreeMap::new(),
        &mut Vec::new(),
    );
    assert_eq!(target, DatumTarget::Surface(face("9")));
}
