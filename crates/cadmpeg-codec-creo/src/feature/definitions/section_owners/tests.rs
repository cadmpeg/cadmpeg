// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::feature::definitions::{
    bind_definition_owners, definitions, section_claims, FeatureSection3d, ReferencePlanes,
};
use crate::feature::rows::{section_owner_rows, FeatureGeometryTableKind};

fn definition(owner: u8, plane: u32, offset: usize) -> FeatureDefinition {
    let mut bytes = b"feat_defs_917\0\xe0\x01feat_id\0".to_vec();
    bytes.push(owner);
    bytes.extend_from_slice(b"\xe0\x00ref_model_info\0\xe1");
    let mut definition = definitions(&bytes)
        .expect("definition fields")
        .pop()
        .expect("record");
    definition.body = bytes
        .get(b"feat_defs_917\0".len()..)
        .expect("fields")
        .to_vec();
    definition.section_3d = Some(FeatureSection3d {
        sketch_plane_entity_id: Some(plane),
        reference_planes: ReferencePlanes::Named(Vec::new()),
        ..crate::test_support::blank_section()
    });
    definition.offset = offset;
    definition
}

#[test]
fn datum_references_correct_crossed_labels_but_conflicting_tables_do_not_choose() {
    let definitions = vec![definition(40, 51, 100), definition(50, 41, 200)];
    let rows = section_owner_rows(
        b"\x28\x00\x00\xe3\xf6\x83\x95\xe1\x01\xe3\x32\x00\x00\xe3\xf6\x83\x95\xe1\x01",
        0,
    );
    let mut tables = vec![(40, 41), (50, 51)]
        .into_iter()
        .map(|(feature_id, plane)| FeatureGeometryTable {
            feature_id,
            kind: FeatureGeometryTableKind::DatumIds(Some(vec![plane])),
            count: 1,
            entity_class: 79,
            offset: 0,
        })
        .collect::<Vec<_>>();
    let mut losses = Vec::new();
    let corrected = reconcile(definitions.clone(), &[], &tables, &rows, &mut losses);
    assert_eq!(
        corrected
            .iter()
            .map(|record| record.identity.owner_feature_id())
            .collect::<Vec<_>>(),
        [Some(50), Some(40)]
    );
    assert_eq!(
        corrected
            .iter()
            .map(|record| record.identity.id())
            .collect::<Vec<_>>(),
        [50, 40]
    );
    assert_eq!(
        losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
        vec![&CreoLossCode::SectionOwnerInferred.kind(); 2]
    );
    assert_eq!(
        losses
            .iter()
            .map(|loss| loss.entity.as_deref())
            .collect::<Vec<_>>(),
        [Some("creo:model:feature#50"), Some("creo:model:feature#40")]
    );
    losses.clear();
    let confirmed = reconcile(corrected, &[], &tables, &rows, &mut losses);
    assert_eq!(
        confirmed
            .first()
            .expect("confirmed section")
            .identity
            .owner_feature_id(),
        Some(50)
    );
    assert!(losses.is_empty());
    tables.push(FeatureGeometryTable {
        feature_id: 60,
        ..tables.first().expect("table").clone()
    });
    losses.clear();
    let refused = reconcile(definitions, &[], &tables, &rows, &mut losses);
    assert_eq!(
        refused
            .get(1)
            .expect("second section")
            .identity
            .owner_feature_id(),
        Some(50)
    );
}

#[test]
fn schema_placement_owner_does_not_own_a_nested_sections_datum() {
    let mut sketch = definition(40, 51, 100);
    sketch.body = b"feat_defs_949\0\xf2\xf8\x02\xf7\x5c\xfb\xe3\xf7\x03\x32\xf6\x02\xe1".to_vec();
    let table = FeatureGeometryTable {
        feature_id: 50,
        kind: FeatureGeometryTableKind::DatumIds(Some(vec![51])),
        count: 1,
        entity_class: 79,
        offset: 0,
    };
    let mut losses = Vec::new();
    let corrected = reconcile(
        vec![sketch.clone()],
        &[],
        std::slice::from_ref(&table),
        &[],
        &mut losses,
    );
    assert_eq!(
        corrected
            .first()
            .expect("section")
            .identity
            .owner_feature_id(),
        Some(50)
    );
    assert_eq!(
        losses.first().map(|loss| &loss.code),
        Some(&CreoLossCode::SectionOwnerInferred.kind())
    );
    losses.clear();
    let repeated = reconcile(
        vec![definition(50, 51, 10), sketch.clone()],
        &[],
        std::slice::from_ref(&table),
        &[],
        &mut losses,
    );
    assert_eq!(
        repeated
            .iter()
            .map(|record| record.identity.owner_feature_id())
            .collect::<Vec<_>>(),
        [Some(50), None]
    );
    assert_eq!(losses.len(), 1);
    losses.clear();
    let unchanged = reconcile(vec![sketch], &[], &[], &[], &mut losses);
    assert_eq!(
        unchanged
            .first()
            .expect("section")
            .identity
            .owner_feature_id(),
        Some(40)
    );
    assert!(losses.is_empty());
}

#[test]
fn a_repeated_section_does_not_take_a_feature_that_has_its_own() {
    let table = FeatureGeometryTable {
        feature_id: 50,
        kind: FeatureGeometryTableKind::DatumIds(Some(vec![51])),
        count: 1,
        entity_class: 79,
        offset: 0,
    };
    let mut copy = definition(40, 51, 100);
    copy.identity = DefinitionIdentity::Parsed {
        schema_id: None,
        owner_feature_id: None,
    };
    let owners = |records| {
        bind_definition_owners(records, std::slice::from_ref(&table), &BTreeSet::new())
            .iter()
            .map(|record| record.identity.owner_feature_id())
            .collect::<Vec<_>>()
    };
    assert_eq!(owners(vec![copy.clone()]), [Some(50)]);
    assert_eq!(
        owners(vec![definition(50, 51, 10), copy.clone()]),
        [Some(50), None]
    );
    // Two sections that name one feature do not choose between themselves.
    assert_eq!(owners(vec![copy.clone(), copy.clone()]), [None, None]);
    // A section of another batch that owns the feature, or that points to it
    // without an owner, also keeps the copy from taking it.
    for other in [definition(50, 51, 10), copy.clone()] {
        let claims = section_claims(&[other], std::slice::from_ref(&table));
        assert_eq!(claims, BTreeSet::from([50]));
        let bound =
            bind_definition_owners(vec![copy.clone()], std::slice::from_ref(&table), &claims);
        assert_eq!(
            bound
                .first()
                .expect("repeated section")
                .identity
                .owner_feature_id(),
            None
        );
    }
}

#[test]
fn feature_array_requires_a_stored_feature_head() {
    let body = b"feat_defs_949\0\xf2\xf8\x02\xf7\x5c\xfb\xe3\xf7\x03\x32\xf6\x02";
    assert!(feature_array(body).is_some());
    for end in 0..body.len() {
        assert!(feature_array(body.get(..end).expect("prefix")).is_none());
    }
}
