// SPDX-License-Identifier: Apache-2.0
//! An axis selection whose identity names no line.

use cadmpeg_f3d_native::bytes::reference_fields::ReadField;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use cadmpeg_f3d_native::records::feature::work_axes::{
    DesignWorkAxisCandidate, DesignWorkAxisConstruction,
};
use cadmpeg_ir::scalar::FiniteReal;

use super::*;
use crate::test_support::origin_types::axis_row;

fn work_axis(x: f64) -> DesignParameterScope {
    let real = |value| ReadField::Value(FiniteReal::new(value).unwrap());
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#459",
        DesignFeatureKind::WorkAxis,
        459,
    )
    .unwrap();
    let DesignScopePayloadMut::WorkAxis(slot) = scope.payload_mut() else {
        panic!("a work axis scope")
    };
    *slot = Some(DesignWorkAxisConstruction {
        candidates: vec![DesignWorkAxisCandidate {
            origin: [x, 0.0, 0.0].map(real),
            displacement: [0.0, 2.0, 0.0].map(real),
            ..DesignWorkAxisCandidate::default()
        }],
        ..DesignWorkAxisConstruction::default()
    });
    scope
}

/// The selection 106 of the identity 458.
fn selection() -> DesignEntitySelectionOperand {
    let mut draft = crate::design::test_support::entity_selection_draft(
        "f3d:Design/BulkStream.dat:entity-selection#106".to_owned(),
        12,
        106,
        458,
    );
    draft.group_record_index = 105;
    draft.class_tag = "277".to_owned().try_into().unwrap();
    draft.identity_record_index = 109;
    draft.identity_record_offset = 0;
    draft.primary_identity_offset = 21;
    draft.next_record_index = 110;
    draft.next_byte_offset = 29;
    DesignEntitySelectionOperand::try_new(draft).unwrap()
}

fn stated(datum: Option<f64>, edges: &[DesignEdgeOperand]) -> (Option<AxisValue>, bool) {
    let role = DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X21);
    let groups = [profile_group(12, 100), group(12, 105, &[106], role)];
    let scopes: Vec<_> = std::iter::once(quarter())
        .chain(datum.map(work_axis))
        .collect();
    let sources = Sources {
        groups: &groups,
        faces: &[],
        axes: AxisSources {
            edges,
            entities: &[],
            placements: &[],
            curves: &[],
            foot_origin: &BTreeSet::default(),
            types: &[],
        },
        body: (&[], &[]),
        places: &[],
    };
    let mut read = read(&scopes, &sources);
    state_stored_lines(
        &mut read,
        &scopes,
        &groups,
        (
            &[selection()],
            &[axis_row("f3d:Design/MetaStream.dat", 458)],
        ),
        &HashMap::from([(groups[1].id.clone(), axis_value(-1.0))]),
    );
    let [revolution] = read.as_slice() else {
        panic!("one revolution")
    };
    (revolution.axis.clone(), revolution.axis_stored)
}

#[test]
fn an_axis_without_a_named_line_is_the_stored_line() {
    assert_eq!(stated(None, &[]), (Some(axis_value(-1.0)), true));
    assert_eq!(stated(None, &[edge()]), (Some(axis_value(1.0)), false));
}

#[test]
fn a_stored_line_on_the_selected_work_axis_is_no_assumption() {
    assert_eq!(stated(Some(0.0), &[]), (Some(axis_value(-1.0)), false));
    assert_eq!(stated(Some(1.0), &[]), (Some(axis_value(-1.0)), true));
}
