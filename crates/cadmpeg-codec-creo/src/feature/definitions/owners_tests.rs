// SPDX-License-Identifier: Apache-2.0

use crate::feature::definitions::bind_replay_definition_owners;
use crate::feature::definitions::bind_section_owners;
use crate::feature::definitions::bind_trimmed_definition_owners;
use crate::feature::definitions::name_definitions_by_owner;
use crate::feature::definitions::DefinitionIdentity;
use crate::feature::definitions::FeatureDefinition;
use crate::feature::definitions::FeatureOrderRow;
use crate::feature::definitions::FeatureOrderTable;
use crate::feature::definitions::FeatureSection3d;
use crate::feature::definitions::FeatureTrimEntity;
use crate::feature::definitions::FeatureTrimEntityTable;
use crate::feature::definitions::TrimEntityKind;
use crate::feature::entity::FeatureEntityTable;
use crate::feature::entity::FeatureEntityTableEntry;
use crate::feature::operations::FeatureOperation;
use crate::feature::operations::FeatureRecipe;
use crate::feature::operations::OperationKind;
use crate::feature::operations::OperationName;
use crate::test_support::feature_entity_table;
use std::collections::BTreeSet;

fn pending_replay(external_ids: &[u32]) -> FeatureDefinition {
    FeatureDefinition {
        identity: crate::feature::definitions::DefinitionIdentity::Parsed {
            schema_id: None,
            owner_feature_id: None,
        },
        body: Vec::new(),
        parameter_frames: Vec::new(),
        outlines: Vec::new(),
        variables: None,
        segments: None,
        trim_entities: None,
        trim_vertices: None,
        order_table: Some(FeatureOrderTable {
            declared_count: u32::try_from(external_ids.len()).expect("fixture value fits u32"),
            has_prototype: false,
            entity_ref: Some(1),
            rows: external_ids
                .iter()
                .enumerate()
                .map(|(index, external_id)| FeatureOrderRow {
                    external_id: *external_id,
                    internal_id: u32::try_from(index).expect("fixture value fits u32") + 1,
                    bitmask: 0,
                    offset: index,
                })
                .collect(),
            offset: 0,
        }),
        section_3d: None,
        dimensions: None,
        relations: None,
        saved_section: None,
        offset: 0,
    }
}

fn pending_trimmed_definition(external_ids: &[u32]) -> FeatureDefinition {
    let mut definition = pending_replay(&[]);
    definition.identity = DefinitionIdentity::Parsed {
        schema_id: std::num::NonZeroU32::new(917),
        owner_feature_id: None,
    };
    definition.trim_entities = Some(FeatureTrimEntityTable {
        declared_count: Some(u32::try_from(external_ids.len()).expect("fixture value fits u32")),
        entity_ref: Some(1),
        entry_ref: None,
        buckets: Vec::new(),
        rows: external_ids
            .iter()
            .enumerate()
            .map(|(index, external_id)| FeatureTrimEntity {
                external_id: *external_id,
                kind: TrimEntityKind::Line,
                mode: Some(0),
                vertices: [
                    u32::try_from(index).expect("fixture value fits u32"),
                    u32::try_from(index).expect("fixture value fits u32") + 1,
                ],
                offset: index,
            })
            .collect(),
        solved_external_ids: external_ids.to_vec(),
        offset: 0,
    });
    definition
}

fn generated_entity_table(owner: u32, source_ids: &[u32]) -> FeatureEntityTable {
    feature_entity_table(
        owner,
        80,
        source_ids
            .iter()
            .enumerate()
            .map(|(index, source_id)| FeatureEntityTableEntry {
                entity_id: u32::try_from(index).expect("fixture value fits u32") + 1,
                payload: crate::feature::entity::entry_payload(200, Some(*source_id), None, None),
                prefixed: true,
                offset: index,
                end_offset: index + 1,
            })
            .collect(),
    )
    .with_surface_ids([])
}

#[test]
fn binds_saved_section_owner_from_exact_trimmed_entity_set() {
    let definitions = [pending_trimmed_definition(&[9, 10, 11, 14, 21])];
    let definitions = {
        bind_trimmed_definition_owners(
            definitions.into(),
            &[generated_entity_table(667, &[14, 21, 11, 10, 9])],
        )
    };

    assert_eq!(definitions[0].identity.id(), 917);
    assert_eq!(definitions[0].identity.owner_feature_id(), Some(667));
}

#[test]
fn withholds_saved_section_owner_for_partial_reused_or_duplicate_entity_sets() {
    let partial = [pending_trimmed_definition(&[9, 10, 11])];
    let partial = {
        bind_trimmed_definition_owners(partial.into(), &[generated_entity_table(667, &[9, 10])])
    };
    assert_eq!(partial[0].identity.owner_feature_id(), None);

    let reused = [
        pending_trimmed_definition(&[9, 10]),
        pending_trimmed_definition(&[9, 10]),
    ];
    let reused =
        { bind_trimmed_definition_owners(reused.into(), &[generated_entity_table(667, &[9, 10])]) };
    assert!(reused
        .iter()
        .all(|definition| definition.identity.owner_feature_id().is_none()));

    let duplicate = [pending_trimmed_definition(&[9, 9])];
    let duplicate =
        { bind_trimmed_definition_owners(duplicate.into(), &[generated_entity_table(667, &[9])]) };
    assert_eq!(duplicate[0].identity.owner_feature_id(), None);
}

#[test]
fn replay_owner_binding_binds_exact_and_subset_owners() {
    let exact_candidate = pending_trimmed_definition(&[9]);
    let exact_table = generated_entity_table(42, &[9]);
    let subset_candidate = pending_replay(&[10]);
    let subset_table = generated_entity_table(43, &[10]);
    let exact = {
        super::bind_replay_definition_owners(
            vec![exact_candidate],
            &[exact_table],
            &BTreeSet::new(),
        )
    };
    let subset = {
        super::bind_replay_definition_owners(
            vec![subset_candidate],
            &[subset_table],
            &BTreeSet::new(),
        )
    };
    assert_eq!(exact[0].identity.owner_feature_id(), Some(42));
    assert_eq!(subset[0].identity.owner_feature_id(), Some(43));
}

#[test]
fn withholds_replay_owner_for_empty_or_ambiguous_source_joins() {
    let empty = [pending_replay(&[10])];
    let empty = {
        bind_replay_definition_owners(
            empty.into(),
            &[generated_entity_table(42, &[])],
            &BTreeSet::new(),
        )
    };
    assert_eq!(empty[0].identity.owner_feature_id(), None);

    let ambiguous = [pending_replay(&[10, 11])];
    let ambiguous = {
        bind_replay_definition_owners(
            ambiguous.into(),
            &[
                generated_entity_table(42, &[10]),
                generated_entity_table(43, &[11]),
            ],
            &BTreeSet::new(),
        )
    };
    assert_eq!(ambiguous[0].identity.owner_feature_id(), None);

    let repeated_owner = [pending_replay(&[10]), pending_replay(&[10, 11])];
    let repeated_owner = {
        bind_replay_definition_owners(
            repeated_owner.into(),
            &[generated_entity_table(42, &[10])],
            &BTreeSet::new(),
        )
    };
    assert!(repeated_owner
        .iter()
        .all(|definition| definition.identity.owner_feature_id().is_none()));

    let claimed = [pending_replay(&[10])];
    let claimed = {
        bind_replay_definition_owners(
            claimed.into(),
            &[generated_entity_table(42, &[10])],
            &BTreeSet::from([42]),
        )
    };
    assert_eq!(claimed[0].identity.owner_feature_id(), None);

    let mut exact_ambiguous = pending_trimmed_definition(&[9, 10]);
    exact_ambiguous.identity = DefinitionIdentity::Parsed {
        schema_id: None,
        owner_feature_id: None,
    };
    exact_ambiguous.order_table = pending_replay(&[9]).order_table;
    let exact_ambiguous = [exact_ambiguous];
    let exact_ambiguous = {
        bind_replay_definition_owners(
            exact_ambiguous.into(),
            &[
                generated_entity_table(42, &[9, 10]),
                generated_entity_table(43, &[10, 9]),
            ],
            &BTreeSet::new(),
        )
    };
    assert_eq!(exact_ambiguous[0].identity.owner_feature_id(), None);
}

fn operation(feature_id: u32, recipe: Option<FeatureRecipe>, offset: usize) -> FeatureOperation {
    FeatureOperation {
        feature_id,
        kind: OperationKind::Stored(String::new()),
        name: OperationName::Derived,
        recipe: crate::feature::operations::RecipeResolution::from(recipe),
        display_state_conflict: false,
        depdb: None,
        offset,
    }
}

#[test]
fn withholds_depdb_owner_for_repeated_plane_or_nonconsecutive_datum() {
    let section = FeatureSection3d {
        sketch_plane_entity_id: Some(249),
        ..crate::test_support::blank_section()
    };
    let mut repeated = [pending_replay(&[]), pending_replay(&[])];
    for definition in &mut repeated {
        definition.section_3d = Some(section.clone());
    }
    let consecutive = [
        operation(247, Some(FeatureRecipe::ProtrudeRevolve), 10),
        operation(248, None, 20),
    ];
    let repeated = { bind_section_owners(repeated.into(), &consecutive, &[(0, usize::MAX)]) };
    assert!(repeated
        .iter()
        .all(|definition| definition.identity.owner_feature_id().is_none()));

    let mut separated = pending_replay(&[]);
    separated.section_3d = Some(section);
    let operations = [
        operation(247, Some(FeatureRecipe::ProtrudeRevolve), 10),
        operation(900, None, 15),
        operation(248, None, 20),
    ];
    let separated = { bind_section_owners(vec![separated], &operations, &[(0, usize::MAX)]) }
        .pop()
        .expect("definition");
    assert_eq!(separated.identity.owner_feature_id(), None);

    let mut claimed = pending_replay(&[]);
    claimed.identity = DefinitionIdentity::Parsed {
        schema_id: std::num::NonZeroU32::new(247),
        owner_feature_id: Some(247),
    };
    let mut candidate = pending_replay(&[]);
    candidate.section_3d = Some(FeatureSection3d {
        sketch_plane_entity_id: Some(249),
        ..crate::test_support::blank_section()
    });
    let definitions = [claimed, candidate];
    let definitions = { bind_section_owners(definitions.into(), &consecutive, &[(0, usize::MAX)]) };
    assert_eq!(definitions[1].identity.owner_feature_id(), None);
}

#[test]
fn an_owner_names_a_definition_without_an_identifier_only_when_no_other_definition_has_it() {
    let with = |schema_id: Option<u32>, owner_feature_id: Option<u32>| FeatureDefinition {
        identity: DefinitionIdentity::Parsed {
            schema_id: schema_id.and_then(std::num::NonZeroU32::new),
            owner_feature_id,
        },
        ..pending_replay(&[])
    };
    let ids = |definitions: Vec<FeatureDefinition>| {
        name_definitions_by_owner(definitions)
            .iter()
            .map(|definition| definition.identity.id())
            .collect::<Vec<_>>()
    };
    let named = name_definitions_by_owner(vec![with(None, Some(247))]);
    assert_eq!(
        named[0].identity,
        DefinitionIdentity::BoundOwner {
            schema_id: None,
            owner_feature_id: 247,
        }
    );
    assert_eq!(named[0].identity.owner_feature_id(), Some(247));
    assert_eq!(
        ids(vec![with(Some(917), Some(247)), with(None, None)]),
        [917, 0]
    );
    assert_eq!(
        ids(vec![with(None, Some(247)), with(Some(247), None)]),
        [0, 247]
    );
    assert_eq!(
        ids(vec![with(None, Some(247)), with(Some(917), Some(247))]),
        [0, 917]
    );
    assert_eq!(
        ids(vec![with(None, Some(247)), with(None, Some(247))]),
        [0, 0]
    );
    let bound = FeatureDefinition {
        identity: DefinitionIdentity::BoundOwner {
            schema_id: None,
            owner_feature_id: 247,
        },
        ..pending_replay(&[])
    };
    assert_eq!(ids(vec![with(None, Some(247)), bound]), [0, 247]);
}

#[test]
fn bind_definition_owners_rejects_already_claimed_owner() {
    use crate::feature::definitions::bind_definition_owners;
    use crate::feature::rows::{FeatureGeometryTable, FeatureGeometryTableKind};

    let mut owned = pending_replay(&[]);
    owned.identity = DefinitionIdentity::Parsed {
        schema_id: std::num::NonZeroU32::new(1),
        owner_feature_id: Some(42),
    };
    let mut candidate = pending_replay(&[]);
    candidate.section_3d = Some(FeatureSection3d {
        sketch_plane_entity_id: Some(77),
        ..crate::test_support::blank_section()
    });
    let geometry = [FeatureGeometryTable {
        feature_id: 42,
        kind: FeatureGeometryTableKind::DatumIds(Some(vec![77])),
        count: 1,
        entity_class: 1,
        offset: 0,
    }];

    let bound = bind_definition_owners(vec![owned, candidate], &geometry, &BTreeSet::new());
    assert_eq!(bound[0].identity.owner_feature_id(), Some(42));
    assert_eq!(bound[1].identity.owner_feature_id(), None);

    let mut external_candidate = pending_replay(&[]);
    external_candidate.section_3d = Some(FeatureSection3d {
        sketch_plane_entity_id: Some(77),
        ..crate::test_support::blank_section()
    });
    let external =
        bind_definition_owners(vec![external_candidate], &geometry, &BTreeSet::from([42]));
    assert_eq!(external[0].identity.owner_feature_id(), None);
}

#[test]
fn a_feature_owns_the_copy_of_its_sketch_that_lies_on_its_own_datum() {
    use crate::feature::definitions::bind_replay_sections;
    use crate::feature::rows::{FeatureGeometryTable, FeatureGeometryTableKind};

    let on_plane = |plane, external_ids: &[u32]| FeatureDefinition {
        section_3d: Some(FeatureSection3d {
            sketch_plane_entity_id: Some(plane),
            ..crate::test_support::blank_section()
        }),
        ..pending_replay(external_ids)
    };
    let lists = |feature_id, plane| FeatureGeometryTable {
        feature_id,
        kind: FeatureGeometryTableKind::DatumIds(Some(vec![plane])),
        count: 1,
        entity_class: 1,
        offset: 0,
    };
    // The extrusion 42 uses the curves of sketch 30.
    let owners_of =
        |own_copy: &[u32], bound: &[FeatureDefinition], geometry: &[FeatureGeometryTable]| {
            bind_replay_sections(
                vec![on_plane(32, &[9, 10]), on_plane(44, own_copy)],
                bound,
                &[generated_entity_table(42, &[9, 10])],
                geometry,
            )
            .iter()
            .map(|definition| {
                (
                    definition.identity.owner_feature_id(),
                    definition.identity.id(),
                )
            })
            .collect::<Vec<_>>()
        };

    // The extrusion still names its section, whether its own copy has an
    // order table or not.
    for own_copy in [&[9, 10], [].as_slice()] {
        assert_eq!(
            owners_of(own_copy, &[], &[lists(30, 32), lists(42, 44)]),
            [(Some(30), 0), (Some(42), 42)]
        );
    }
    let owners = |bound: &[FeatureDefinition], geometry: &[FeatureGeometryTable]| {
        owners_of(&[], bound, geometry)
    };
    // Without a table of the extrusion, the equal curves decide.
    assert_eq!(owners(&[], &[lists(30, 32)]), [(Some(42), 42), (None, 0)]);
    // A section that is already bound keeps the extrusion.
    let bound = FeatureDefinition {
        identity: DefinitionIdentity::Parsed {
            schema_id: None,
            owner_feature_id: Some(42),
        },
        ..on_plane(44, &[])
    };
    assert_eq!(
        owners(&[bound], &[lists(30, 32), lists(42, 44)]),
        [(Some(30), 0), (None, 0)]
    );
}
