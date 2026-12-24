// SPDX-License-Identifier: Apache-2.0
//! The reading of an extrusion whose limit face has lost its witness.

use cadmpeg_ir::design::feature::{Feature, FeatureDefinition};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::selection::Members;

use super::*;
use crate::design_v11::take_absent_limits;
use crate::test_support::history::recipe_operand_reference;

const ASSUMED: F3dLossCode = F3dLossCode::FeatureExtrudeTargetDirectionAssumed;
const OFFSET: F3dLossCode = F3dLossCode::FeatureExtrudeTargetOffsetAssumed;
const UNRESOLVED: F3dLossCode = F3dLossCode::FeatureExtrudeLimitFaceUnresolved;

/// `document`, where the recipe of the face operand 121 has two references and
/// its face carries the first one, and the second one where `named` holds.
fn with_names(mut document: Document, named: bool) -> Document {
    let second: &[i64] = if named { &[7] } else { &[] };
    document.records.design_face_operands[0].recipe_references = vec![
        recipe_operand_reference(0, "12", 301, &[7]),
        recipe_operand_reference(0, "12", 310, second),
    ];
    document
}

/// Drop the witness of each pick that a limit of `operation` names.
fn withdraw(operation: &mut FeatureOperation) {
    let FeatureOperation::Extrude(extrude) = operation else {
        panic!("expected an extrusion")
    };
    let Some(Span::Between { start, end }) = &mut extrude.span else {
        panic!("expected two limits")
    };
    for limit in [start, end] {
        let Limit::ToGeometry { target, .. } = &mut **limit else {
            continue;
        };
        let mut withdrawn = picks(target).to_vec();
        for pick in &mut withdrawn {
            assert!(pick.witness.take().is_some());
        }
        target.picks = Picks::Named(Members::new(withdrawn).unwrap());
    }
}

/// `stated` after the pick resolution, which withdraws the witness of the
/// limit face where `absent` holds.
fn resolved(id: FeatureId, mut stated: Stated, absent: bool) -> Stated {
    if absent {
        withdraw(&mut stated.operation);
    }
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.design.features.push(Feature {
        unstated: None,
        id,
        name: None,
        suppressed: None,
        definition: FeatureDefinition {
            operation: stated.operation,
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        native_ref: None,
    });
    take_absent_limits(
        &mut ir.design,
        &mut stated.absent_limits,
        &mut stated.marks,
        &mut stated.losses,
    );
    stated.operation = ir.design.features.remove(0).definition.operation;
    stated
}

fn distance(limit: &Limit<Length>) -> Option<&Dimension<Length>> {
    match target(limit).1 {
        Some(LimitOffset::Distance(distance)) => Some(distance),
        _ => None,
    }
}

/// A limit face that the input state lacks gives no direction: the stored
/// reversal gives it under a loss, and the offset keeps its side of the face
/// under another one.
#[test]
fn an_absent_limit_face_gives_no_direction() {
    for (z, stored) in [(-8.0, false), (8.0, true), (8.0, false)] {
        for absent in [false, true] {
            let form = Form {
                reversed: stored,
                ..to(DesignExtrudeExtent::OneSidedToFace)
            };
            let document = over_face_at(z, form, UP, false).groups([end(1, 120, 121)]);
            let document = length(with_names(document, false), "Side1Offset", 2.0);
            let stated = document.stated();
            let case = format!("{z} {stored} {absent}");
            assert_eq!(reversed(&stated), Some(z < 0.0), "{case}");
            assert!(!stated.noted(ASSUMED), "{case}");
            assert!(!stated.noted(OFFSET), "{case}");

            let stated = resolved(document.id(), stated, absent);
            let back = if absent { stored } else { z < 0.0 };
            assert_eq!(reversed(&stated), Some(back), "{case}");
            assert_eq!(stated.noted(ASSUMED), absent, "{case}");
            assert_eq!(stated.noted(OFFSET), absent, "{case}");
            assert_eq!(stated.absent_limits.is_empty(), absent, "{case}");
            let offset = if back { negated(0) } else { parameter(0) };
            assert_eq!(distance(limits(&stated).1), Some(&offset), "{case}");
        }
    }
}

/// The two targets of an extrusion with an absent limit face take the places
/// that the stored reversal gives them, and so do the losses of their picks.
#[test]
fn an_absent_limit_face_gives_no_order_of_two_targets() {
    let form = to(DesignExtrudeExtent::TwoSidedToFaces);
    let mut plane = work_plane(40);
    plane.with_work_plane_transform(
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, -1.2],
            [0.0, 0.0, 0.0, 1.0],
        ]
        .try_into()
        .unwrap(),
    );
    let mut document = over_face_at(-5.0, form, UP, false)
        .entities([entity(131, 39, None)])
        .groups([end(1, 120, 121), end(2, 130, 131)]);
    document.records.design_parameter_scopes.push(plane);
    let document = with_names(document, false);
    let mut stated = document.stated();
    assert_eq!(reversed(&stated), Some(true));
    assert_eq!(names(target(limits(&stated).0).0), [121]);

    let note = |side: &str| {
        UNRESOLVED.note(format!(
            "feature {}: its span {side} pick 121 keeps its native identity.",
            document.id()
        ))
    };
    stated.losses.push(note("start"));
    let stated = resolved(document.id(), stated, true);
    assert_eq!(reversed(&stated), Some(false));
    assert!(stated.noted(ASSUMED));
    let (start, end) = limits(&stated);
    assert_eq!(names(target(end).0), [121]);
    assert!(matches!(start, Limit::ToPlane(_)));
    assert!(stated.losses.contains(&note("end")));
    assert!(!stated.losses.contains(&note("start")));
}

/// A face that carries every name of its recipe has one reading.
#[test]
fn a_fully_named_limit_face_keeps_its_direction() {
    let form = to(DesignExtrudeExtent::OneSidedToFace);
    let document = over_face_at(-8.0, form, UP, false).groups([end(1, 120, 121)]);
    let document = with_names(document, true);
    let stated = document.stated();
    assert!(stated.absent_limits.is_empty());
    let stated = resolved(document.id(), stated, true);
    assert_eq!(reversed(&stated), Some(true));
    assert!(!stated.noted(ASSUMED));
}
