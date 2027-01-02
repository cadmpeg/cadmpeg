// SPDX-License-Identifier: Apache-2.0
//! Occurrence copies that a `DerivedInstance` scope lists without a placement.

use super::{
    carrier, derived_construction, identity_matrix, nested_fixture, placed, BTreeSet,
    DesignDerivedInstanceConstruction, DesignParameterScope, DOCUMENT_ROOT, STREAM,
};

fn derived_scope(
    record: u32,
    construction: DesignDerivedInstanceConstruction,
) -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#{record}"),
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::DerivedInstance,
        record,
    )
    .unwrap();
    if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::DerivedInstance(
        slot,
    ) = scope.payload_mut()
    {
        *slot = Some(construction);
    }
    scope
}

#[test]
fn an_empty_source_placement_run_suppresses_the_nested_copy() {
    const UNPLACED: crate::loss::F3dLossCode =
        crate::loss::F3dLossCode::FeatureDerivedInstanceUnplacedSuppressed;
    let (carriers, components) = nested_fixture();
    let mut empty = derived_construction(&carriers[2], 601, 600, crate::xref::IDENTITY_ROWS);
    empty.placements.clear();
    let filled = derived_construction(&carriers[2], 611, 610, crate::xref::IDENTITY_ROWS);
    let own = crate::record_ids::neutral_component_occurrence_id(&carriers[2].occurrence_guid);
    let bodies = BTreeSet::new();
    for (scopes, suppressed) in [
        (vec![derived_scope(600, empty.clone())], true),
        (vec![derived_scope(610, filled.clone())], false),
        (
            vec![derived_scope(600, empty), derived_scope(610, filled)],
            false,
        ),
    ] {
        let projection =
            super::super::project_local_components(&super::super::LocalComponentSources {
                hidden_bodies: None,
                scopes: &scopes,
                occurrences: &carriers,
                paths: &[],
                components: &components,
                body_bindings: &[],
                bodies: Some(&bodies),
                limits: cadmpeg_core::decode::ResourceLimits::default(),
            })
            .unwrap();
        assert_eq!(
            projection
                .losses
                .iter()
                .any(|loss| loss.code == UNPLACED.kind()),
            suppressed
        );
        let stated = crate::tree::stated(projection.into(), None);
        assert!(stated.occurrences.iter().any(|copy| copy.id == own));
        for occurrence in &stated.occurrences {
            assert_eq!(
                occurrence.suppressed,
                (suppressed && occurrence.id == own).then_some(true)
            );
        }
    }
}

#[test]
fn a_step_in_a_component_that_is_placed_twice_names_its_one_occurrence() {
    use crate::design::components::{paths::LocalOccurrencePaths, placed::Sources};
    let (mut carriers, components) = nested_fixture();
    let mut second = carrier(
        400,
        "00000000-0000-4000-8000-000000000004",
        placed(2, identity_matrix()),
        DOCUMENT_ROOT,
    );
    second.component_record_index = 100;
    carriers.push(second);
    let bodies = BTreeSet::new();
    let projection = super::super::project_local_components(&super::super::LocalComponentSources {
        hidden_bodies: None,
        scopes: &[],
        occurrences: &carriers,
        paths: &[],
        components: &components,
        body_bindings: &[],
        bodies: Some(&bodies),
        limits: cadmpeg_core::decode::ResourceLimits::default(),
    })
    .unwrap();
    let copies = projection
        .occurrences
        .iter()
        .filter(|occurrence| {
            occurrence
                .native_ref
                .as_ref()
                .is_some_and(|id| id.as_str() == carriers[1].id)
        })
        .map(|occurrence| occurrence.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(copies.len(), 2);
    let mut scopes = [derived_scope(
        600,
        derived_construction(&carriers[1], 601, 600, crate::xref::IDENTITY_ROWS),
    )];
    let timeline = scopes.iter().map(|scope| scope.id.clone()).collect();
    let losses = crate::design::components::placed::read(
        &mut scopes,
        &timeline,
        &Sources {
            references: &[],
            paths: &LocalOccurrencePaths::new(
                &carriers,
                &[],
                &projection.definitions,
                &projection.occurrences,
                &[],
            ),
            carriers: &carriers,
            occurrences: &projection.occurrences,
        },
    );
    assert!(losses.is_empty());
    let placed = scopes[0].placed_occurrences.as_ref().unwrap();
    assert!(placed.complete());
    assert_eq!(placed.occurrences, copies[..1]);
}

#[test]
fn a_mirror_step_names_its_seed_unless_another_step_copies_its_container() {
    use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentMirrorStep;
    const UNRESOLVED: crate::loss::F3dLossCode =
        crate::loss::F3dLossCode::FeatureOccurrencePathUnresolved;
    let (carriers, _) = nested_fixture();
    let [_, result, child, ..] = carriers.as_slice() else {
        panic!("carriers")
    };
    let key = |digit: &str| {
        cadmpeg_f3d_native::records::mesh::DesignOccurrenceKey::try_from(format!(
            "{}-1111-4111-8111-{}",
            digit.repeat(8),
            digit.repeat(12)
        ))
        .unwrap()
    };
    let step = |record: u32, carrier, path: &[&str]| {
        let mut construction =
            derived_construction(carrier, record + 1, record, crate::xref::IDENTITY_ROWS);
        construction.reference.target = 400;
        construction.component_mirror = Some(DesignComponentMirrorStep {
            seed_path: path.iter().map(|digit| key(digit)).collect(),
            plane: None,
        });
        derived_scope(record, construction)
    };
    let id = |key: &cadmpeg_f3d_native::records::mesh::DesignOccurrenceKey| {
        crate::record_ids::neutral_component_occurrence_id(key)
    };
    let occurrences = [
        id(&key("2")),
        id(&key("3")),
        id(&result.occurrence_guid),
        id(&child.occurrence_guid),
    ]
    .map(|id| cadmpeg_ir::products::Occurrence::new(id, crate::tree::file_root_id(), None));
    let mut scopes = [step(600, result, &["2"]), step(610, child, &["2", "3"])];
    let paths = super::super::paths::LocalOccurrencePaths::default();
    let losses = super::super::placed::tests::placed(&mut scopes, &paths, &occurrences);
    let unresolved = |losses: &[cadmpeg_ir::report::loss::LossNote]| {
        losses.iter().any(|loss| loss.code == UNRESOLVED.kind())
    };
    assert!(!unresolved(&losses));
    let seed = |scope: &DesignParameterScope| {
        scope
            .placed_occurrences
            .as_ref()
            .and_then(|placed| placed.mirror_seed.clone())
    };
    assert_eq!(seed(&scopes[0]), Some(id(&key("2"))));
    assert_eq!(seed(&scopes[1]), None);
    let mut alone = [step(610, child, &["2", "3"])];
    super::super::placed::tests::placed(&mut alone, &paths, &occurrences);
    assert_eq!(seed(&alone[0]), Some(id(&key("3"))));
    for path in [&["4"][..], &[]] {
        let mut lost = [step(600, result, path)];
        let losses = super::super::placed::tests::placed(&mut lost, &paths, &occurrences);
        assert_eq!(seed(&lost[0]), None);
        assert!(unresolved(&losses));
    }
    let mut unplaced = [step(600, result, &[])];
    if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::DerivedInstance(
        Some(stored),
    ) = unplaced[0].payload_mut()
    {
        stored.placements.clear();
    }
    let losses = super::super::placed::tests::placed(&mut unplaced, &paths, &occurrences);
    assert!(!unresolved(&losses));
}
