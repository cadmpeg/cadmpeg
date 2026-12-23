// SPDX-License-Identifier: Apache-2.0
//! Solver hints in the constraint maps of perpendicular relations.

use super::native_fallback::project_square_with;
use super::{hinted_relation, solver_hint};
use crate::sketch::SketchProjection as Projected;
use crate::sketch::{PmDcSketchConstraint, PERPENDICULAR_TYPE};
use crate::test_support::sketch_relations::rewired;

/// The same record read as a perpendicular relation whose second operand is
/// the reference `second`.
fn as_perpendicular(relation: &PmDcSketchConstraint, second: u32) -> PmDcSketchConstraint {
    rewired(relation, "perpendicular wire", |wire| {
        wire["kind"] = cadmpeg_core::json!({
            "form": "perpendicular",
            "first": wire["kind"]["first"].clone(),
            "second": {"index": second, "qualified": true},
            "orientation": 0,
        });
    })
}

/// The same record read as a horizontal alignment.
fn as_horizontal_alignment(relation: &PmDcSketchConstraint) -> PmDcSketchConstraint {
    rewired(relation, "alignment wire", |wire| {
        wire["kind"] = cadmpeg_core::json!({
            "form": "horizontal_alignment",
            "first": wire["kind"]["first"].clone(),
            "second": wire["kind"]["second"].clone(),
        });
    })
}

#[test]
fn a_perpendicular_hint_can_name_a_curve_end() {
    for code in [0, 1, 2] {
        assert!(solver_hint(&as_perpendicular(&hinted_relation(code), 4)));
    }
    assert!(!solver_hint(&as_perpendicular(&hinted_relation(3), 4)));
    // The relation kinds that state no hint keep their maps native.
    assert!(!solver_hint(&as_horizontal_alignment(&hinted_relation(0))));
}

/// Projects the closed square with the hinted relation, read as a
/// perpendicular relation between lines 8 and 9, listed by the sketch.
fn project_square_with_hinted_perpendicular(code: u32) -> Projected {
    let mut relation = as_perpendicular(&hinted_relation(code), 9);
    relation.identity.type_id =
        crate::record_identity::RecordTypeId::from_bytes(PERPENDICULAR_TYPE);
    project_square_with(relation)
}

#[test]
fn a_perpendicular_relation_with_a_solver_hint_projects() {
    let projected = project_square_with_hinted_perpendicular(2);
    assert_eq!(projected.unresolved_sketches, 0);
    assert_eq!(projected.unresolved_constraints, 0);
    assert_eq!(projected.reads.constraints.len(), 1);
}

#[test]
fn a_perpendicular_relation_with_an_unknown_hint_code_transfers_as_a_native_relation() {
    let projected = project_square_with_hinted_perpendicular(3);
    assert_eq!(projected.unresolved_sketches, 0);
    assert_eq!(projected.unresolved_constraints, 0);
    assert_eq!(projected.relation_map_native, 1);
    assert_eq!(projected.reads.constraints.len(), 1);
    let relation = &projected.reads.constraints[0].design.relation;
    let cadmpeg_ir::design::ops::sketch::SketchRelation::Native { kind, .. } = relation else {
        panic!("native relation")
    };
    assert_eq!(kind.as_str(), "inventor:perpendicular");
}

/// The same record read as a perpendicular relation with the same operands.
fn with_perpendicular_kind(relation: &PmDcSketchConstraint) -> PmDcSketchConstraint {
    rewired(relation, "perpendicular wire", |wire| {
        wire["kind"] = cadmpeg_core::json!({
            "form": "perpendicular",
            "first": wire["kind"]["first"].clone(),
            "second": wire["kind"]["second"].clone(),
            "orientation": 0,
        });
    })
}

#[test]
fn a_perpendicular_hint_code_is_not_validated_as_a_reference() {
    let coincident = hinted_relation(2);
    let perpendicular = with_perpendicular_kind(&coincident);
    let references = crate::validate::sketch_constraint_references;
    assert_eq!(
        references(&coincident).len(),
        references(&perpendicular).len() + 1
    );
    assert_eq!(
        references(&coincident).last(),
        references(&perpendicular).last()
    );
}
