// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::feature::definitions::{
    FeatureOrderRow, FeatureOrderTable, FeatureRelation, FeatureRelationTable,
};
use crate::test_support::{blank_definition, build_prt, dim_array, dimension_table, DimSlot};

fn section() -> FeatureDefinition {
    let mut section = blank_definition(911, None);
    section.dimensions = Some(dimension_table(&[
        (1, 3.0, 0),
        (2, 1.0, 1),
        (2, 2.0, 2),
        (2, 12.0, 3),
    ]));
    section.body = b"\xe3S2D0042\0".to_vec();
    let at = section.body.len();
    section
        .body
        .extend_from_slice(&[5, 4, 0, 0xf3, 0xf7, 0x5b, 0xf8, 4, 2, 3, 4, 5, 0xeb]);
    section.order_table = Some(FeatureOrderTable {
        declared_count: 2,
        entity_ref: Some(0x58),
        rows: vec![
            FeatureOrderRow {
                external_id: 1,
                internal_id: 3,
                bitmask: 0,
                offset: 0,
            },
            FeatureOrderRow {
                external_id: 5,
                internal_id: 4,
                bitmask: 0,
                offset: at,
            },
        ],
        offset: 0,
    });
    let relation = |dimension_id, first, second| FeatureRelation {
        relation_id: dimension_id,
        used: 1,
        operands: Vec::new(),
        operand_vectors: Some([
            [Some(first), Some(second), None, None],
            [None; 4],
            [None; 4],
        ]),
        sign: 1,
        dimension_id: Some(dimension_id),
        relation_type: 0,
        body: Vec::new(),
        offset: 0,
    };
    section.relations = Some(FeatureRelationTable {
        declared_count: 2,
        entity_ref: None,
        rows: vec![relation(0, 5, 7), relation(3, 1, 7)],
        skamps: None,
        triples: None,
        rows_end: None,
        offset: 0,
    });
    section
}

fn model_data() -> Vec<u8> {
    let first = b"\xe3\xe0\x01type\0\x08\xe0\x01dim_type\0\x01\xe0\x01feat_id\0\x2a\
        \xe0\x01attr_arr\0\xf8\x00\xe0\x00dim_dat_ptr\0\xe3\xe0\x02value\0\x2f\x08\x00";
    let second = b"\xe3\x08\x02\x2a\xe3\x2f\x00\x00";
    let third = b"\xe3\x08\x02\x2a\xe3\x2f\x10\x00";
    let fourth = b"\xe3\x08\x02\x2a\xe3\x2f\x28\x00";
    dim_array(
        b"",
        &[
            DimSlot::Null,
            DimSlot::Null,
            DimSlot::Prototype(first),
            DimSlot::Later(second),
            DimSlot::Later(third),
            DimSlot::Later(fourth),
        ],
    )
    .0
}

#[test]
fn section_dimension_list_joins_model_slots_and_rejects_conflicting_values_or_owners() {
    let bytes = build_prt(
        "c",
        &[("FullMData", model_data()), ("FeatDefs", Vec::new())],
    );
    let mut scan = crate::container::scan_bytes_ok(bytes);
    scan.features.definitions = vec![section()];
    assert_eq!(
        dimension_ids(scan.features.definitions.first().expect("section")),
        Some(vec![2, 3, 4, 5])
    );
    assert_eq!(owned_section(&scan, 42).map(|value| value.offset), Some(0));
    assert!(owned_section(&scan, 43).is_none());
    assert!(dimension_sections(&scan, 43).proving.is_empty());
    {
        let rows = &mut scan
            .features
            .definitions
            .first_mut()
            .expect("section")
            .dimensions
            .as_mut()
            .expect("dimensions")
            .rows;
        rows.get_mut(2).expect("row").external_id = 3;
        rows.get_mut(3).expect("row").external_id = 4;
    }
    assert_eq!(owned_section(&scan, 42).map(|value| value.offset), Some(0));
    scan.features.definitions = vec![section()];
    scan.features.definitions.push(section());
    assert!(owned_section(&scan, 42).is_none());
    assert!(dimension_sections(&scan, 42).proving.is_empty());
    scan.features.definitions = vec![section()];
    scan.features
        .definitions
        .first_mut()
        .expect("section")
        .dimensions
        .as_mut()
        .expect("dimensions")
        .rows
        .get_mut(3)
        .expect("row")
        .value = crate::feature::definitions::DimensionValue::Resolved(11.0);
    assert!(owned_section(&scan, 42).is_none());
}

#[test]
fn positively_owned_section_excludes_other_hole_sizes() {
    let mut scan = crate::test_support::empty_container_scan();
    let mut own = section();
    own.identity = crate::feature::definitions::DefinitionIdentity::BoundOwner {
        schema_id: std::num::NonZeroU32::new(911),
        owner_feature_id: 42,
    };
    let mut other = section();
    other.identity = crate::feature::definitions::DefinitionIdentity::BoundOwner {
        schema_id: std::num::NonZeroU32::new(911),
        owner_feature_id: 43,
    };
    other.dimensions = Some(dimension_table(&[
        (1, 8.0, 0),
        (2, 4.0, 1),
        (2, 9.0, 2),
        (2, 20.0, 3),
    ]));
    scan.features.definitions = vec![other, own];
    let sections = dimension_sections(&scan, 42);
    assert_eq!(
        super::super::counterbore_unenveloped_dimension_values(
            sections
                .own
                .iter()
                .filter_map(|section| section.dimensions.as_ref())
        ),
        Some((2.0, 4.0, 3.0))
    );
    scan.features
        .definitions
        .get_mut(1)
        .expect("section")
        .dimensions = None;
    let sections = dimension_sections(&scan, 42);
    assert_eq!(
        super::super::counterbore_unenveloped_dimension_values(
            sections
                .own
                .iter()
                .filter_map(|section| section.dimensions.as_ref())
        ),
        None
    );
}

#[test]
fn common_point_length_requires_complete_owned_relations_and_encloses_the_measured_span() {
    let mut scan = crate::test_support::empty_container_scan();
    let mut own = section();
    own.identity = crate::feature::definitions::DefinitionIdentity::BoundOwner {
        schema_id: std::num::NonZeroU32::new(911),
        owner_feature_id: 42,
    };
    scan.features.definitions.push(own);
    let span = NonZeroLength::new(10.0).expect("span");
    assert_eq!(
        length(&scan, 42, span).map(cadmpeg_ir::scalar::NonZeroLength::get),
        Some(12.0)
    );
    assert_eq!(length(&scan, 43, span), None);
    {
        let rows = &mut scan
            .features
            .definitions
            .first_mut()
            .expect("section")
            .dimensions
            .as_mut()
            .expect("dimensions")
            .rows;
        rows.get_mut(2).expect("row").external_id = 3;
        rows.get_mut(3).expect("row").external_id = 4;
    }
    assert_eq!(length(&scan, 42, span), None);
    {
        let rows = &mut scan
            .features
            .definitions
            .first_mut()
            .expect("section")
            .dimensions
            .as_mut()
            .expect("dimensions")
            .rows;
        rows.get_mut(2).expect("row").external_id = 2;
        rows.get_mut(3).expect("row").external_id = 3;
    }
    assert_eq!(
        length(&scan, 42, NonZeroLength::new(13.0).expect("span")),
        None
    );
    scan.features
        .definitions
        .first_mut()
        .expect("section")
        .relations
        .as_mut()
        .expect("relations")
        .rows
        .get_mut(1)
        .expect("row")
        .sign = 0;
    assert_eq!(length(&scan, 42, span), None);
    scan.features
        .definitions
        .first_mut()
        .expect("section")
        .relations
        .as_mut()
        .expect("relations")
        .rows
        .get_mut(1)
        .expect("row")
        .sign = 1;
    scan.features
        .definitions
        .first_mut()
        .expect("section")
        .relations
        .as_mut()
        .expect("relations")
        .declared_count = 3;
    assert_eq!(length(&scan, 42, span), None);
}

#[test]
fn an_unread_current_entry_cannot_take_an_unbound_section_from_another_entry() {
    let mut scan = crate::test_support::empty_container_scan();
    let mut unbound = section();
    unbound.order_table = None;
    scan.features.definitions.push(unbound);
    let sections = dimension_sections(&scan, 42);
    assert!(sections.own.is_empty());
    assert_eq!(sections.proving.len(), 1);
    let bytes = build_prt("c", &[("FeatDefs", Vec::new())]);
    let bounded = crate::container::scan_bytes_ok(bytes);
    scan.framing = bounded.framing;
    assert!(dimension_sections(&scan, 42).proving.is_empty());
}

#[test]
fn common_point_length_refuses_a_second_relation_for_the_same_dimension() {
    let mut scan = crate::test_support::empty_container_scan();
    let mut own = section();
    own.identity = crate::feature::definitions::DefinitionIdentity::BoundOwner {
        schema_id: std::num::NonZeroU32::new(911),
        owner_feature_id: 42,
    };
    scan.features.definitions.push(own);
    let span = NonZeroLength::new(10.0).expect("span");
    assert_eq!(length(&scan, 42, span).map(NonZeroLength::get), Some(12.0));
    let table = scan
        .features
        .definitions
        .first_mut()
        .expect("section")
        .relations
        .as_mut()
        .expect("relations");
    let conflicting = table.rows.first().expect("relation").clone();
    table.rows.push(conflicting);
    table.declared_count = 3;
    assert_eq!(length(&scan, 42, span), None);
    // An equality with the same stored selector has no dimension.
    scan.features
        .definitions
        .first_mut()
        .expect("section")
        .relations
        .as_mut()
        .expect("relations")
        .rows
        .last_mut()
        .expect("row")
        .sign = 0;
    assert_eq!(length(&scan, 42, span).map(NonZeroLength::get), Some(12.0));
}

#[test]
fn common_point_length_requires_valid_counterbore_radii() {
    let mut scan = crate::test_support::empty_container_scan();
    let mut own = section();
    own.identity = crate::feature::definitions::DefinitionIdentity::BoundOwner {
        schema_id: std::num::NonZeroU32::new(911),
        owner_feature_id: 42,
    };
    scan.features.definitions.push(own);
    let span = NonZeroLength::new(10.0).expect("span");
    assert_eq!(length(&scan, 42, span).map(NonZeroLength::get), Some(12.0));
    scan.features
        .definitions
        .first_mut()
        .expect("section")
        .dimensions
        .as_mut()
        .expect("dimensions")
        .rows
        .get_mut(2)
        .expect("radius")
        .value = crate::feature::definitions::DimensionValue::Resolved(0.5);
    assert_eq!(length(&scan, 42, span), None);
}
