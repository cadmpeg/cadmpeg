// SPDX-License-Identifier: Apache-2.0
//! Operands in another component of features that state no context for them.

use super::*;
use crate::design_v11::extrude::tests::profile_place::{component, place, raised};
use crate::records::feature::extrude::profile_places::DesignProfilePlaces;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::path_features::{DesignLoftConstruction, DesignSweepConstruction};
use crate::records::feature::scope::DesignSweepScope;

const HOLDER: &str = "the component that holds a selection of the feature";

/// The feature `held` in the component `n`, whose occurrence 1 was 10 mm above
/// the root at the pick and is `z` above it now, with an operand in the root.
fn of_root_operand(held: DesignParameterScope, z: f64) -> Stated {
    let mut document = Document::new([held])
        .groups([
            group(0, 100, &[101], DesignOperandRole::PROFILE),
            group(1, 110, &[111], DesignOperandRole::PROFILE),
        ])
        .occurrences(&["1"]);
    document.occurrences[0].prototype = component("n");
    document.occurrences[0].transform = raised(z);
    document.component = Some(component("n"));
    document.records.design_parameter_scopes[0].operand_places = vec![DesignProfilePlaces {
        group_record_index: 100,
        own: place(&["1"], 1.0),
        source: place(&[], 0.0),
    }];
    document.stated()
}

fn sweep() -> DesignScopePayload {
    DesignScopePayload::Sweep(Some(DesignSweepScope {
        construction: Some(DesignSweepConstruction {
            operation: DesignExtrudeOperation::Join,
            operation_offset: 0,
            values: crate::test_support::reals([1.0, 0.0]).to_vec(),
            record_indexes: vec![30, 31],
            value_offsets: Vec::new(),
            orientation: None,
            profile_scaling: None,
            chain_selection: None,
            solid_flag: None,
        }),
        sweep_profile: None,
    }))
}

fn loft() -> DesignScopePayload {
    DesignScopePayload::Loft(Some(DesignLoftConstruction {
        operation: DesignExtrudeOperation::NewBody,
        operation_offset: 29,
        reference_target: None,
        section_records: vec![99, 109],
        rail_groups: Vec::new(),
        closed_flag: None,
        solid_flag: None,
        merge_flag: None,
        first_condition: None,
        last_condition: None,
    }))
}

#[test]
fn an_operand_whose_component_moved_since_the_pick_is_charged() {
    let held: [fn() -> DesignParameterScope; 4] = [
        || scope(sweep()),
        || scope(loft()),
        || scope(DesignFeatureKind::BaseFlange),
        || scope(DesignFeatureKind::ContourFlange),
    ];
    for held in held {
        for (z, charged) in [(10.0, false), (30.0, true)] {
            let stated = of_root_operand(held(), z);
            assert_eq!(stated.lost(HOLDER), charged, "{z}: {:?}", stated.losses);
        }
    }
}
