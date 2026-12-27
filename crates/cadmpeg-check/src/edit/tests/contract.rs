// SPDX-License-Identifier: Apache-2.0
//! Contract tests for the edit helpers.

use super::*;
use crate::edit::Editor;
use cadmpeg_ir::design::selection::{PickResolution, UnresolvedPick, UnresolvedPickReason};
use cadmpeg_ir::report::Severity;

#[test]
fn removal_clears_only_pick_caches_that_name_deleted_geometry() {
    let mut document = grouped();
    document.model.product_definitions[0].storage = cadmpeg_ir::products::Storage::File {
        document: cadmpeg_ir::products::ExternalDocument::default(),
        source: None,
    };
    let body = |key| EntityRef::Body(id("body", key));
    let pick = |name, resolved, resolution| Picked {
        target: PickTarget::Native { within: None },
        context: None,
        native: native_name(name).native,
        domain: None,
        witness: None,
        resolved,
        resolution,
    };
    let unresolved = |candidates| {
        Some(PickResolution::Unresolved(UnresolvedPick {
            reason: UnresolvedPickReason::MultipleCandidates,
            candidates,
        }))
    };
    let volume = |deleted: bool| {
        let removed = (!deleted).then(|| vec![body(2)]);
        let picks = vec![
            pick("original", removed.clone(), None),
            pick(
                "alias",
                removed,
                (!deleted).then_some(PickResolution::Alias),
            ),
            pick(
                "ambiguous",
                None,
                unresolved((!deleted).then(|| vec![body(1), body(2)])),
            ),
            pick("kept", Some(vec![body(1)]), None),
            pick(
                "kept alias",
                Some(vec![body(1)]),
                Some(PickResolution::Alias),
            ),
            pick(
                "kept candidates",
                None,
                unresolved(Some(vec![body(1), body(3)])),
            ),
        ];
        let measure = Measure {
            kind: MeasureKind::Volume,
            of: MeasureTarget::Selection(Selection {
                at: Anchor::Current,
                picks: Picks::Named(Members::new(picks).unwrap()),
                native: None,
            }),
            cached: None,
        };
        ParameterDefinition::Expression(neutral("@0", &[], &[measure]))
    };
    document.design.parameters.push(parameter(
        3,
        ValueKind::Quantity(Quantity::of(3, 0, 0, 0)),
        volume(false),
        None,
    ));
    let validate = |document: &CadIr| {
        let report = crate::validate::validate_neutral(document).unwrap();
        assert!(
            report
                .findings
                .iter()
                .all(|finding| finding.severity < Severity::Error),
            "{:?}",
            report.findings
        );
    };
    validate(&document);
    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .remove_member(&Member::Feature(feature(2)))
    .unwrap();
    assert_eq!(document.design.parameters[0].definition, volume(true));
    validate(&document);
}
