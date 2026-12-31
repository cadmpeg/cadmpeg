// SPDX-License-Identifier: Apache-2.0
//! Update-pending (`0x04`) staleness and inactive-bypass suppression tests
//! through the public `.CATPart` decode path (`catia.md` §7.3.2, §7.3.3).

use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_test_support::EditableDecodeResult;

use super::{decode, design_findings, entity, operation};
use crate::loss::CatiaLossCode;
use crate::test_support::test_container::{splice_outer_body, tetrahedron_topology_catpart};
use crate::test_support::test_feature_tree::{named_stream, NamedEntity, Stored};

fn solid_part_with_outer_body(body: impl IntoIterator<Item = u8>) -> Vec<u8> {
    let mut file = tetrahedron_topology_catpart();
    splice_outer_body(&mut file, body);
    file
}

fn pad_part_records(
    part_flags: u8,
    body_flags: u8,
    pad_flags: u8,
    sketch_flags: u8,
    length: f64,
    length_flags: u8,
    extra: Vec<NamedEntity>,
) -> Vec<NamedEntity> {
    let mut records = vec![
        NamedEntity::new(2, "MechanicalPart")
            .named("Part1")
            .flags(part_flags)
            .list("_FtrList", &[4, 3])
            .one("CurrentFeature", 3)
            .one("MainTool", 3)
            .list("_ReferencePlanes", &[4]),
        NamedEntity::new(3, "HybridBody")
            .flags(body_flags)
            .list("_FtrList", &[6, 5]),
        NamedEntity::new(4, "GSMPlane").named("zx-plane"),
        NamedEntity::new(5, "Pad")
            .flags(pad_flags)
            .one("EndLimit", 7),
        NamedEntity::new(6, "PRTSketch")
            .named("Sketch")
            .flags(sketch_flags),
        NamedEntity::new(7, "Limit").owned_by(5).one("Length", 8),
        NamedEntity::new(8, "LENGTH")
            .named("Length")
            .owned_by(7)
            .flags(length_flags)
            .stores(Stored::Real(length)),
    ];
    records.extend(extra);
    records
}

fn state_stale_losses(result: &EditableDecodeResult) -> Vec<&str> {
    let code = CatiaLossCode::DesignStateStale.note("").code;
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .map(|loss| loss.message.as_str())
        .collect()
}

fn suppression_losses(result: &EditableDecodeResult) -> Vec<&str> {
    let code = CatiaLossCode::DesignSuppressionAssumed.note("").code;
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .map(|loss| loss.message.as_str())
        .collect()
}

#[test]
fn a_current_part_reports_current_status_and_no_stale_loss() {
    let records = pad_part_records(0x00, 0x08, 0x08, 0x08, 25.0, 0x00, Vec::new());
    let result = decode(
        solid_part_with_outer_body(named_stream(&records)),
        &DecodeOptions::default(),
    );
    let ir = result.ir();
    assert!(!ir.geometry.bodies.is_empty());
    assert!(!ir.design.scopes[0].current.is_empty());
    assert!(ir.design.scopes[0]
        .current
        .iter()
        .all(|state| state.status == EvaluationStatus::Current));
    assert_eq!(ir.design.sketches.len(), 1);
    assert_eq!(
        ir.design.sketches[0].solve.status,
        EvaluationStatus::Current
    );
    assert!(state_stale_losses(&result).is_empty());
    assert!(suppression_losses(&result).is_empty());
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

#[test]
fn a_part_with_one_edited_length_marks_body_and_sketch_stale_with_one_loss() {
    let records = pad_part_records(0x04, 0x0c, 0x0c, 0x0c, 27.0, 0x00, Vec::new());
    let result = decode(
        solid_part_with_outer_body(named_stream(&records)),
        &DecodeOptions::default(),
    );
    let ir = result.ir();
    assert!(!ir.geometry.bodies.is_empty());
    let current = &ir.design.scopes[0].current;
    assert!(!current.is_empty());
    assert!(current
        .iter()
        .all(|state| state.status == EvaluationStatus::Stale));
    let sketch = &ir.design.sketches[0];
    assert_eq!(sketch.solve.status, EvaluationStatus::Stale);
    let pad = ir
        .design
        .features
        .iter()
        .find(|feature| entity(feature.id.as_str()) == 5)
        .expect("pad feature");
    let losses = state_stale_losses(&result);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].contains(pad.id.as_str()), "{}", losses[0]);
    assert!(losses[0].contains(sketch.id.as_str()), "{}", losses[0]);
    assert_eq!(design_findings(&result), Vec::<String>::new());

    // A stale sketch alone does not mark an otherwise clean solid body stale.
    let sketch_only = pad_part_records(0x00, 0x08, 0x08, 0x0c, 25.0, 0x00, Vec::new());
    let result = decode(
        solid_part_with_outer_body(named_stream(&sketch_only)),
        &DecodeOptions::default(),
    );
    assert!(!result.ir().design.scopes[0].current.is_empty());
    assert!(result.ir().design.scopes[0]
        .current
        .iter()
        .all(|state| state.status == EvaluationStatus::Current));
    assert_eq!(
        result.ir().design.sketches[0].solve.status,
        EvaluationStatus::Stale
    );
    let losses = state_stale_losses(&result);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(
        losses[0].contains(result.ir().design.sketches[0].id.as_str()),
        "{}",
        losses[0]
    );
}

#[test]
fn stale_properties_and_bookkeeping_records_do_not_warn_or_mark_stale() {
    let extra = vec![
        NamedEntity::new(9, "MechanicalPartProperties").flags(0x04),
        NamedEntity::new(10, "DefaultValuesBag").flags(0x0c),
        NamedEntity::new(11, "Solid").flags(0x0c),
    ];
    let records = pad_part_records(0x04, 0x08, 0x08, 0x08, 25.0, 0x04, extra);
    let result = decode(
        solid_part_with_outer_body(named_stream(&records)),
        &DecodeOptions::default(),
    );
    let ir = result.ir();
    assert!(!ir.design.scopes[0].current.is_empty());
    assert!(ir.design.scopes[0]
        .current
        .iter()
        .all(|state| state.status == EvaluationStatus::Current));
    assert_eq!(
        ir.design.sketches[0].solve.status,
        EvaluationStatus::Current
    );
    assert!(state_stale_losses(&result).is_empty());
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

#[test]
fn an_inactive_bypass_feature_is_suppressed_and_excluded_from_staleness() {
    let records = vec![
        NamedEntity::new(2, "MechanicalPart")
            .named("Part1")
            .flags(0x00)
            .list("_FtrList", &[4, 3])
            .one("CurrentFeature", 3)
            .one("MainTool", 3)
            .list("_ReferencePlanes", &[4]),
        NamedEntity::new(3, "HybridBody")
            .flags(0x08)
            .list("_FtrList", &[5, 7, 9]),
        NamedEntity::new(4, "GSMPlane").named("zx-plane"),
        // Inactive bypass with stale flag: suppressed and excluded from staleness.
        NamedEntity::new(5, "Pad")
            .flags(0x0c)
            .one("Activity", 6)
            .field_of("ResultOUT", 5, "ResultIN"),
        NamedEntity::new(6, "Boolean")
            .named("Activity")
            .owned_by(5)
            .flags(0x00)
            .stores(Stored::Boolean(false)),
        // False Activity without ResultOUT pass-through: not suppressed.
        NamedEntity::new(7, "Pad").flags(0x08).one("Activity", 8),
        NamedEntity::new(8, "Boolean")
            .named("Activity")
            .owned_by(7)
            .flags(0x00)
            .stores(Stored::Boolean(false)),
        // ResultOUT pass-through without false Activity: not suppressed.
        NamedEntity::new(9, "Pad")
            .flags(0x08)
            .field_of("ResultOUT", 9, "ResultIN"),
    ];
    let result = decode(
        solid_part_with_outer_body(named_stream(&records)),
        &DecodeOptions::default(),
    );
    let ir = result.ir();
    let pad = |id: u32| {
        ir.design
            .features
            .iter()
            .find(|feature| entity(feature.id.as_str()) == id)
            .expect("pad feature")
    };
    assert_eq!(pad(5).suppressed, Some(Dimension::Literal(true)));
    assert_eq!(pad(7).suppressed, None);
    assert_eq!(pad(9).suppressed, None);
    let suppressed = suppression_losses(&result);
    assert_eq!(suppressed.len(), 1, "{suppressed:?}");
    assert!(
        suppressed[0].contains(pad(5).id.as_str()),
        "{}",
        suppressed[0]
    );
    assert!(
        !suppressed[0].contains(pad(7).id.as_str()),
        "{}",
        suppressed[0]
    );
    assert!(
        !suppressed[0].contains(pad(9).id.as_str()),
        "{}",
        suppressed[0]
    );
    assert!(!ir.design.scopes[0].current.is_empty());
    assert!(ir.design.scopes[0]
        .current
        .iter()
        .all(|state| state.status == EvaluationStatus::Current));
    assert!(state_stale_losses(&result).is_empty());
    assert_eq!(design_findings(&result), Vec::<String>::new());
}

#[test]
fn an_active_pad_after_a_leading_inactive_bypass_pad_creates_a_new_body() {
    use cadmpeg_ir::design::options::Boolean;
    use cadmpeg_ir::Exactness;

    let records = vec![
        NamedEntity::new(2, "MechanicalPart")
            .named("Part1")
            .flags(0x00)
            .list("_FtrList", &[4, 3])
            .one("CurrentFeature", 3)
            .one("MainTool", 3)
            .list("_ReferencePlanes", &[4]),
        NamedEntity::new(3, "MechanicalTool")
            .flags(0x08)
            .list("_FtrList", &[5, 7]),
        NamedEntity::new(4, "GSMPlane").named("zx-plane"),
        NamedEntity::new(5, "Pad")
            .flags(0x08)
            .one("Activity", 6)
            .field_of("ResultOUT", 5, "ResultIN"),
        NamedEntity::new(6, "Boolean")
            .named("Activity")
            .owned_by(5)
            .flags(0x00)
            .stores(Stored::Boolean(false)),
        NamedEntity::new(7, "Pad").flags(0x08),
    ];
    let result = decode(
        solid_part_with_outer_body(named_stream(&records)),
        &DecodeOptions::default(),
    );
    let ir = result.ir();
    let pad = ir
        .design
        .features
        .iter()
        .find(|feature| entity(feature.id.as_str()) == 7)
        .expect("active pad feature");
    assert_eq!(
        pad.definition
            .operation
            .solid_output()
            .and_then(|output| output.boolean.as_ref()),
        Some(&Boolean::NewBody)
    );
    assert_eq!(
        result
            .source_fidelity()
            .annotations
            .exactness()
            .get(pad.id.as_str())
            .and_then(|exactness| exactness
                .fields()
                .get("definition.operation.value.output.boolean")),
        Some(&Exactness::Inferred)
    );
}

#[test]
fn a_pad_after_a_suppressed_pad_makes_the_body() {
    let records = vec![
        NamedEntity::new(2, "MechanicalPart")
            .named("Part1")
            .list("_FtrList", &[4, 3])
            .one("CurrentFeature", 3)
            .one("MainTool", 3)
            .list("_ReferencePlanes", &[4]),
        NamedEntity::new(3, "HybridBody")
            .flags(0x08)
            .list("_FtrList", &[5, 7, 8]),
        NamedEntity::new(4, "GSMPlane").named("zx-plane"),
        NamedEntity::new(5, "Pad")
            .flags(0x08)
            .one("Activity", 6)
            .field_of("ResultOUT", 5, "ResultIN"),
        NamedEntity::new(6, "Boolean")
            .named("Activity")
            .owned_by(5)
            .stores(Stored::Boolean(false)),
        NamedEntity::new(7, "Pad").flags(0x08),
        NamedEntity::new(8, "Pad").flags(0x08),
    ];
    let result = decode(
        solid_part_with_outer_body(named_stream(&records)),
        &DecodeOptions::default(),
    );
    let pads = result
        .ir()
        .design
        .features
        .iter()
        .filter(|feature| entity(feature.id.as_str()) > 4)
        .map(|feature| {
            (
                entity(feature.id.as_str()),
                operation(&feature.definition.operation),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        pads[1..],
        [
            (7, "Extrude NewBody".to_owned()),
            (8, "Extrude Join".to_owned()),
        ]
    );
    assert_eq!(design_findings(&result), Vec::<String>::new());
}
