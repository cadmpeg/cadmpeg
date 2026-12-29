// SPDX-License-Identifier: Apache-2.0
//! Occurrence copies that a `DerivedInstance` scope lists without a placement.

use super::{
    derived_construction, nested_fixture, BTreeSet, DesignDerivedInstanceConstruction,
    DesignParameterScope, STREAM,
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
