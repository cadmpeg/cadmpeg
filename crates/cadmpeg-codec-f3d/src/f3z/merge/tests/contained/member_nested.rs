// SPDX-License-Identifier: Apache-2.0
//! An insertion of an archive member whose carriers all name the design that
//! the inserted design places.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{ProductDefinition, Storage};

use super::super::super::{pose_passes::PosePasses, InstanceScopes};
use super::{local_carrier, nested_retained, occurrence, reference, translation};
use crate::loss::F3dLossCode;
use crate::xref::XrefTable;
use cadmpeg_f3d_native::records::xref::XrefCurrentPose;

const REFERENCE: &str = "f3d:holder-0@xref:reference#0-occurrence-0";
/// The parts of the nested member: carrier, record and x in millimetres.
const PARTS: [(&str, u32, f64); 2] = [
    (
        "f3d:holder-0/xref/part@Design/BulkStream.dat:design-component-occurrence#496",
        496,
        0.0,
    ),
    (
        "f3d:holder-0/xref/part@Design/BulkStream.dat:design-component-occurrence#497",
        497,
        7.0,
    ),
];

/// A holder member stands at x = 0 and x = 100 mm. Its insertion of a nested
/// member is stored at x = 2 mm; where `present` is set, the insertion's own
/// record of the placement alone puts it at that x, in millimetres. The
/// ownerless nested carriers put both parts of the nested member at x = 30 and
/// 37 mm, y = 40 mm, z = 50 mm in the frame of each holder placement. Each
/// insertion must then stand at `insertion_at` in its holder and the first part
/// at `part_at` in it.
fn assert_placed_in_each_holder(present: Option<f64>, insertion_at: [f64; 3], part_at: [f64; 3]) {
    let definition = |id: &str| {
        ProductDefinition::new(ProductDefinitionId::mint(id).unwrap(), Storage::Embedded)
    };
    let stored = translation(0.2, 0.0, 0.0);
    let mut inner = reference(vec![
        nested_retained(12, 496, translation(3.0, 4.0, 5.0)),
        nested_retained(13, 497, translation(3.7, 4.0, 5.0)),
    ]);
    inner.id = REFERENCE.to_owned();
    inner.transform = Some(stored.try_into().unwrap());
    inner.current_pose = present.map(|present| XrefCurrentPose {
        carrier_record_index: 11,
        frame_bytes: Vec::new().into(),
        transform: Some(translation(present / 10.0, 0.0, 0.0).try_into().unwrap()),
        last_operation_record_index: None,
        superseded: false,
    });

    let mut root = definition("f3d:model:component#root");
    let mut holder = definition("f3d:holder-0@model:component#root");
    let mut nested = definition("f3d:holder-0/xref/part@model:component#root");
    let part = definition("f3d:holder-0/xref/part@model:component#leaf");
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut scopes = InstanceScopes::new();
    let mut members = Vec::new();
    let mut add = |id: String, native: &str, x, prototype: &ProductDefinition| {
        let mut placed = occurrence(&id, Some(native), x);
        placed.prototype = prototype.id.clone();
        ir.model.occurrences.push(placed);
        OccurrenceId::mint(id).unwrap()
    };
    for (instance, x) in [0.0, 100.0].into_iter().enumerate() {
        let scope = format!("f3d:holder-{instance}");
        let boundary = add(
            format!("f3d:model:occurrence#xref-0-{instance}"),
            &format!("f3d:xref:reference#0-occurrence-{instance}"),
            x,
            &holder,
        );
        scopes.insert(boundary.clone(), scope.clone());
        root.occurrences.push(boundary.clone());
        let insertion = add(
            format!("{scope}@model:occurrence#insertion"),
            REFERENCE,
            present.unwrap_or(2.0),
            &nested,
        );
        scopes.insert(insertion.clone(), format!("{scope}/xref/part"));
        holder.occurrences.push(insertion);
        for (native, record, x) in PARTS {
            nested.occurrences.push(add(
                format!("{scope}/xref/part@model:occurrence#{record}"),
                native,
                x,
                &part,
            ));
        }
        members.push((
            boundary,
            XrefTable {
                references: vec![inner.clone()],
                ..Default::default()
            },
        ));
    }
    ir.model.product_definitions = vec![root, holder, nested, part];
    crate::test_support::native_fixture::update_f3d_native(&mut ir, |native| {
        native.design_component_occurrences = PARTS
            .iter()
            .map(|(native, record, _)| local_carrier(native, *record))
            .collect();
        native.xref_references = vec![inner];
    });

    let mut losses = Vec::new();
    PosePasses {
        token: cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        table: &XrefTable::default(),
        member_tables: &members,
        operation_poses: &BTreeMap::new(),
        superseded: &BTreeSet::new(),
        instance_scopes: &scopes,
        joints: &mut [],
    }
    .place(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &mut ir,
        &mut BTreeSet::new(),
        &mut losses,
    )
    .unwrap();

    let assert_at = |id: String, expected: [f64; 3]| {
        let transform = ir
            .model
            .occurrences
            .iter()
            .find(|occurrence| occurrence.id.as_str() == id)
            .unwrap()
            .transform
            .unwrap();
        let found = [0, 1, 2].map(|row| transform.rows()[row][3]);
        for (found, expected) in found.iter().zip(expected) {
            assert!((found - expected).abs() < 1e-9, "{id}: {found}, {expected}");
        }
    };
    for instance in 0..2 {
        assert_at(
            format!("f3d:holder-{instance}@model:occurrence#insertion"),
            insertion_at,
        );
        for (_, record, x) in PARTS {
            assert_at(
                format!("f3d:holder-{instance}/xref/part@model:occurrence#{record}"),
                [part_at[0] + x, part_at[1], part_at[2]],
            );
        }
    }
    assert_eq!(
        losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
        [&F3dLossCode::XrefContainedPose.kind(); 2]
    );
}

/// The insertion keeps the place that its own record gives, and the parts move
/// inside it.
#[test]
fn nested_carriers_of_a_member_place_its_parts_in_each_placement() {
    assert_placed_in_each_holder(Some(2.0), [2.0, 0.0, 0.0], [28.0, 40.0, 50.0]);
}

#[test]
fn an_insertion_that_moved_keeps_its_place_and_its_parts_move_inside() {
    assert_placed_in_each_holder(Some(5.0), [5.0, 0.0, 0.0], [25.0, 40.0, 50.0]);
}

/// The insertion takes the pose that the carriers imply, and the parts keep
/// their places inside it.
#[test]
fn nested_carriers_of_a_member_move_its_insertion_without_an_own_pose() {
    assert_placed_in_each_holder(None, [30.0, 40.0, 50.0], [0.0, 0.0, 0.0]);
}
