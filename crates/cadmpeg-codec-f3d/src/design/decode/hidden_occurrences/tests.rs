// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeSet;

use super::{apply_hidden_occurrences, decode_stream, record_contained};
use crate::test_support::occurrence_tree::{
    carrier, guid, occurrence, parents, xref_reference, STREAM,
};
use cadmpeg_f3d_native::records::hidden_occurrences::{DesignHiddenOccurrence, HiddenPart};

fn header(out: &mut Vec<u8>, record_index: u32) {
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(b"412");
    out.extend_from_slice(&record_index.to_le_bytes());
}

fn reference(out: &mut Vec<u8>, target: u32) {
    out.push(1);
    out.extend_from_slice(&target.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
}

fn hidden_record(out: &mut Vec<u8>, record_index: u32, references: &[u32]) {
    header(out, record_index);
    out.extend_from_slice(&[0; 8]);
    out.push(1);
    out.extend_from_slice(&u32::try_from(references.len()).unwrap().to_le_bytes());
    for &target in references {
        reference(out, target);
        out.extend_from_slice(&[0, 0, 2, 0, 0, 0]);
    }
    out.extend_from_slice(&[0; 9]);
}

fn filler_record(out: &mut Vec<u8>, record_index: u32) {
    header(out, record_index);
    out.extend_from_slice(&[0; 20]);
}

fn set(values: &[u32]) -> BTreeSet<u32> {
    values.iter().copied().collect()
}

#[test]
fn earlier_occurrences_of_a_path_are_its_ancestors() {
    let mut bytes = Vec::new();
    hidden_record(&mut bytes, 11, &[40, 30, 40, 30]);
    let (decoded, unread) = decode_stream(&bytes, STREAM, &set(&[11]), &set(&[30, 40]), &set(&[]));
    assert!(unread.is_empty());
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].target, 30);
    assert_eq!(decoded[0].ancestors, vec![40]);
}

#[test]
fn a_path_with_an_unknown_member_hides_nothing_and_is_reported() {
    let mut bytes = Vec::new();
    hidden_record(&mut bytes, 11, &[20, 50]);
    hidden_record(&mut bytes, 12, &[20, 21]);
    hidden_record(&mut bytes, 13, &[50]);
    let named = |entity: u32| format!("{STREAM}:design-hidden-occurrence#{entity}");
    let (decoded, unread) = decode_stream(
        &bytes,
        STREAM,
        &set(&[11, 12, 13, 14]),
        &set(&[50]),
        &set(&[]),
    );
    assert_eq!(decoded.len(), 1);
    assert_eq!((decoded[0].record_index, decoded[0].target), (13, 50));
    assert_eq!(unread, [named(11), named(12), named(14)]);
}

fn hidden(target: u32, ancestors: &[u32]) -> DesignHiddenOccurrence {
    DesignHiddenOccurrence {
        id: format!("{STREAM}:design-hidden-occurrence#1"),
        stream: STREAM.to_owned(),
        record_index: 1,
        target,
        ancestors: ancestors.to_vec(),
        part: HiddenPart::Target,
    }
}

#[test]
fn a_named_ancestor_limits_the_hidden_instances_to_its_descendants() {
    let carriers = [carrier(30), carrier(40)];
    let mut occurrences = vec![
        occurrence("outer", &carriers[1]),
        occurrence("inside", &carriers[0]),
        occurrence("beside", &carriers[0]),
    ];
    let binding = apply_hidden_occurrences(
        &mut occurrences,
        &parents(&[("inside", "outer")]),
        &carriers,
        &[],
        &[hidden(30, &[40])],
        &std::collections::BTreeMap::new(),
    );
    assert_eq!(occurrences[0].visible, None);
    assert_eq!(occurrences[1].visible, Some(false));
    assert_eq!(occurrences[2].visible, None);
    assert!(binding.losses().is_empty());
}

#[test]
fn a_path_in_any_order_hides_the_occurrence_inside_all_the_others() {
    let carriers = [carrier(30), carrier(40), carrier(50)];
    for (target, ancestors) in [
        (50, [30, 40]),
        (50, [40, 30]),
        (40, [30, 50]),
        (40, [50, 30]),
        (30, [40, 50]),
        (30, [50, 40]),
    ] {
        let mut occurrences = vec![
            occurrence("outer", &carriers[2]),
            occurrence("middle", &carriers[1]),
            occurrence("inside", &carriers[0]),
            occurrence("beside", &carriers[0]),
        ];
        let entry = hidden(target, &ancestors);
        let binding = apply_hidden_occurrences(
            &mut occurrences,
            &parents(&[("inside", "middle"), ("middle", "outer")]),
            &carriers,
            &[],
            std::slice::from_ref(&entry),
            &std::collections::BTreeMap::new(),
        );
        assert_eq!(
            occurrences
                .iter()
                .map(|occurrence| occurrence.visible)
                .collect::<Vec<_>>(),
            [None, None, Some(false), None],
            "{target} {ancestors:?}"
        );
        let codes = binding
            .losses()
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>();
        if target == 30 {
            assert!(codes.is_empty(), "{ancestors:?}");
        } else {
            assert_eq!(
                codes,
                [crate::loss::F3dLossCode::OccurrenceVisibilityOrderAssumed.kind()]
            );
            assert_eq!(
                binding.order_assumed,
                crate::loss::named_records::NamedRecords::from_iter([entry.id.as_str()])
            );
        }
    }
}

#[test]
fn occurrences_that_do_not_contain_each_other_hide_nothing() {
    let carriers = [carrier(30), carrier(40)];
    let mut occurrences = vec![
        occurrence("one", &carriers[0]),
        occurrence("two", &carriers[1]),
    ];
    let binding = apply_hidden_occurrences(
        &mut occurrences,
        &parents(&[]),
        &carriers,
        &[],
        &[hidden(30, &[40])],
        &std::collections::BTreeMap::new(),
    );
    assert!(occurrences
        .iter()
        .all(|occurrence| occurrence.visible.is_none()));
    assert_eq!(binding.native.count(), 1);
    assert!(binding.order_assumed.is_empty());
}

#[test]
fn an_equal_ancestor_index_in_another_stream_keeps_the_path_native() {
    let mut other = carrier(40);
    other.id = "f3d:Other/BulkStream.dat:design-component-occurrence#40".to_owned();
    let carriers = [carrier(30), carrier(40), other];
    let mut occurrences = vec![
        occurrence("outer", &carriers[2]),
        occurrence("inside", &carriers[0]),
        occurrence("beside", &carriers[1]),
    ];
    assert_eq!(
        apply_hidden_occurrences(
            &mut occurrences,
            &parents(&[("inside", "outer")]),
            &carriers,
            &[],
            &[hidden(30, &[40])],
            &std::collections::BTreeMap::new(),
        )
        .native
        .count(),
        1
    );
    assert_eq!(occurrences[1].visible, None);
}

const ROOT_COMPONENT: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";
const OCCURRENCE_PLACEMENT: &str = "CE2913AA-CFE0-4F04-9102-24424ED3BCFA";

fn legacy_element(out: &mut Vec<u8>, entity: u64, identity: u64, type_guid: &str) {
    out.push(1);
    out.extend_from_slice(&entity.to_le_bytes());
    out.push(1);
    out.extend_from_slice(&identity.to_le_bytes());
    out.push(0);
    out.extend_from_slice(&u32::try_from(type_guid.len()).unwrap().to_le_bytes());
    out.extend_from_slice(type_guid.as_bytes());
    out.push(0);
    out.extend_from_slice(&2u32.to_le_bytes());
}

fn local_element(out: &mut Vec<u8>, target: u64) {
    out.push(1);
    out.extend_from_slice(&target.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&2u32.to_le_bytes());
}

fn contained_hidden_record(
    out: &mut Vec<u8>,
    record_index: u32,
    identities: [u64; 2],
    locals: &[u64],
) {
    header(out, record_index);
    out.extend_from_slice(&[0; 8]);
    out.push(1);
    out.extend_from_slice(&u32::try_from(2 + locals.len()).unwrap().to_le_bytes());
    legacy_element(out, 612, identities[0], ROOT_COMPONENT);
    legacy_element(out, 663, identities[1], OCCURRENCE_PLACEMENT);
    for &local in locals {
        local_element(out, local);
    }
    out.extend_from_slice(&[0; 9]);
    out.push(3);
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&[0; 20]);
}

const IDENTITY: u64 = 0x5ace_11a6_ee49_5a08;

#[test]
fn a_path_into_the_linked_design_hides_a_part_there_not_the_linked_occurrence() {
    let mut bytes = Vec::new();
    contained_hidden_record(&mut bytes, 11, [IDENTITY, IDENTITY], &[50]);
    filler_record(&mut bytes, 12);
    let (decoded, _) = decode_stream(&bytes, STREAM, &set(&[11]), &set(&[50]), &set(&[]));
    assert_eq!(
        decoded,
        vec![DesignHiddenOccurrence {
            id: format!("{STREAM}:design-hidden-occurrence#11"),
            stream: STREAM.to_owned(),
            record_index: 11,
            target: 50,
            ancestors: Vec::new(),
            part: HiddenPart::Contained(663),
        }]
    );
    let carriers = [carrier(30)];
    let mut references = [xref_reference(50), xref_reference(60)];
    let mut external = occurrence("external", &carriers[0]);
    external.native_ref = cadmpeg_ir::native::native_record_id(references[0].id.clone());
    let mut occurrences = vec![external];
    apply_hidden_occurrences(
        &mut occurrences,
        &parents(&[]),
        &carriers,
        &references,
        &decoded,
        &std::collections::BTreeMap::new(),
    );
    assert_eq!(occurrences[0].visible, None);
    record_contained(&mut references, &decoded);
    assert_eq!(references[0].hidden_contained, vec![663]);
    assert!(references[1].hidden_contained.is_empty());
}

#[test]
fn an_unbound_root_carrier_retains_its_hidden_path_as_native_data() {
    let mut bytes = Vec::new();
    hidden_record(&mut bytes, 11, &[20, 50, 20, 50]);
    let (decoded, _) = decode_stream(&bytes, STREAM, &set(&[11]), &set(&[50]), &set(&[20]));
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].target, 50);
    assert!(decoded[0].ancestors.is_empty());
    let json = cadmpeg_core::serde_erase::json::to_value(&decoded).unwrap();
    let restored: Vec<DesignHiddenOccurrence> =
        cadmpeg_core::serde_erase::json::from_value(json).unwrap();
    assert_eq!(restored, decoded);
    let carriers = [carrier(30)];
    let mut occurrences = vec![occurrence("local", &carriers[0])];
    assert_eq!(
        apply_hidden_occurrences(
            &mut occurrences,
            &parents(&[]),
            &carriers,
            &[],
            &restored,
            &std::collections::BTreeMap::new(),
        )
        .native
        .count(),
        1
    );
    assert_eq!(occurrences[0].visible, None);
}

#[test]
fn a_root_instance_hides_its_existing_neutral_root_occurrence() {
    use super::super::components::{ComponentDefinition, StreamComponents};
    let context = guid("2ad641b3-9ea3-4e5f-a4da-926c3faeccae");
    let components = std::collections::BTreeMap::from([(
        STREAM.to_owned(),
        StreamComponents {
            root_component: Some(20),
            root_instances: std::collections::BTreeSet::from([50, 60]),
            roots: std::collections::BTreeMap::from([(
                20,
                ComponentDefinition {
                    root_entity: 6,
                    context_uuid: context.clone(),
                    name: None,
                },
            )]),
            ..Default::default()
        },
    )]);
    let carriers = [carrier(30)];
    let mut root = occurrence("root", &carriers[0]);
    root.id = crate::record_ids::neutral_root_occurrence_id(&context);
    root.native_ref = None;
    let mut occurrences = vec![root, occurrence("child", &carriers[0])];
    assert_eq!(
        apply_hidden_occurrences(
            &mut occurrences,
            &parents(&[]),
            &carriers,
            &[],
            &[hidden(60, &[])],
            &components,
        )
        .native
        .count(),
        0
    );
    assert_eq!(occurrences[0].visible, Some(false));
    assert_eq!(occurrences[1].visible, None);

    for (target, ancestor) in [(30, 60), (60, 30)] {
        occurrences[0].visible = None;
        occurrences[1].visible = None;
        let parents = std::collections::BTreeMap::from([(
            occurrences[1].id.clone(),
            occurrences[0].id.clone(),
        )]);
        let binding = apply_hidden_occurrences(
            &mut occurrences,
            &parents,
            &carriers,
            &[],
            &[hidden(target, &[ancestor])],
            &components,
        );
        assert_eq!(occurrences[0].visible, None, "the root contains the child");
        assert_eq!(occurrences[1].visible, Some(false));
        assert_eq!(binding.order_assumed.is_empty(), target == 30);
    }

    occurrences[1].visible = None;
    let binding = apply_hidden_occurrences(
        &mut occurrences,
        &parents(&[]),
        &carriers,
        &[],
        &[hidden(60, &[50])],
        &components,
    );
    assert!(occurrences
        .iter()
        .all(|occurrence| occurrence.visible.is_none()));
    assert_eq!(binding.native.count(), 1, "a root is not inside itself");
}

#[test]
fn a_hidden_record_without_an_occurrence_reports_its_id() {
    let carriers = [carrier(30)];
    let mut occurrences = vec![occurrence("local", &carriers[0])];
    let bound = hidden(30, &[]);
    let mut unbound = hidden(99, &[]);
    unbound.id = format!("{STREAM}:design-hidden-occurrence#2");
    let binding = apply_hidden_occurrences(
        &mut occurrences,
        &parents(&[]),
        &carriers,
        &[],
        &[bound, unbound.clone()],
        &std::collections::BTreeMap::new(),
    );
    assert_eq!(occurrences[0].visible, Some(false));
    assert_eq!(
        binding.native,
        crate::loss::named_records::NamedRecords::from_iter([unbound.id.as_str()])
    );
    assert_eq!(
        binding
            .losses()
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>(),
        [crate::loss::F3dLossCode::OccurrenceVisibilityNative.kind()]
    );
    assert!(super::HiddenBinding::default().losses().is_empty());
}

#[test]
fn a_repeated_hidden_record_hides_nothing_and_is_reported() {
    let mut bytes = Vec::new();
    hidden_record(&mut bytes, 11, &[40]);
    hidden_record(&mut bytes, 11, &[30]);
    let (decoded, unread) = decode_stream(&bytes, STREAM, &set(&[11]), &set(&[30, 40]), &set(&[]));
    assert!(decoded.is_empty(), "{decoded:#?}");
    assert_eq!(unread.len(), 1);
}
