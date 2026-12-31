// SPDX-License-Identifier: Apache-2.0
//! STEP control counts checked at the reader and writer boundaries.

use cadmpeg_ir::report::Severity;

use crate::loss::StepLossCode;
use crate::parse::Value;
use crate::test_support::exchange::{decode_patched, decode_source, written_step};
use crate::StepSchema;

const ASSEMBLY: &str = include_str!("../../tests/fixtures/ap242_assembly.p21");

fn assembly(count: &str, target: &str, extra: &str) -> cadmpeg_ir::codec::DecodeResult {
    decode_patched(
        ASSEMBLY,
        &[],
        &format!(
            "#100=PROPERTY_DEFINITION(' geometric validation property ','',{target});\n\
             #101=INTEGER_REPRESENTATION_ITEM(' Number of Children ',{count});\n\
             #102=REPRESENTATION('',(#101),#21);\n\
             #103=PROPERTY_DEFINITION_REPRESENTATION(#100,#102);\n\
             #14=NEXT_ASSEMBLY_USAGE_OCCURRENCE('occ-2','Second child','',#6,#10,$);\n\
             #15=PRODUCT_DEFINITION_SHAPE('','',#14);\n\
             #39=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#37,#15);\n{extra}"
        ),
    )
}

#[test]
fn assembly_child_count_compares_occurrences_in_its_definition() {
    for count in ["2", "2."] {
        let result = assembly(count, "#7", "");
        assert_eq!(result.ir().model.occurrences.len(), 2);
        assert!(!crate::test_support::retains_record_number(
            result.ir(),
            101
        ));
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| { loss.code == StepLossCode::AssemblyChildCountDiffers.kind() }));
    }
    let result = assembly("3", "#6", "");
    assert_eq!(result.ir().model.occurrences.len(), 2);
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::AssemblyChildCountDiffers.kind())
        .collect::<Vec<_>>();
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].severity, Severity::Error);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let ctx =
        cadmpeg_core::decode::DecodeContext::for_loaded_input(&arena, &policy, 0).expect("context");
    let findings = cadmpeg_measure::declared_findings(
        &ctx,
        result.ir(),
        cadmpeg_measure::MeasureOptions::default(),
    )
    .expect("declared findings");
    ctx.finish_session().expect("session");
    assert!(
        findings.iter().any(|finding| {
            finding.check == cadmpeg_ir::report::check::Check::DeclaredMeasure
                && finding.severity == Severity::Error
                && finding.message.contains("stated 3")
                && finding.message.contains("recovered 2")
        }),
        "{findings:#?}"
    );
}

#[test]
fn unreadable_or_unresolved_counts_stay_opaque() {
    for (count, target) in [("-1", "#7"), ("1.5", "#7"), ("'one'", "#7"), ("1", "#30")] {
        let result = assembly(count, target, "");
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| { loss.code == StepLossCode::AssemblyChildCountDiffers.kind() }));
        assert!(crate::test_support::retains_record_number(result.ir(), 101));
    }
}

#[test]
fn contradictory_counts_are_each_compared() {
    let result = assembly(
        "2",
        "#7",
        "#104=INTEGER_REPRESENTATION_ITEM('number of children',3);\n\
         #105=REPRESENTATION('',(#104),#21);\n\
         #106=PROPERTY_DEFINITION_REPRESENTATION(#100,#105);",
    );
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| { loss.code == StepLossCode::AssemblyChildCountDiffers.kind() })
            .count(),
        1
    );
}

#[test]
fn writer_computes_child_counts_instead_of_copying_the_source() {
    let decoded = assembly("3", "#7", "");
    let mut ir = decoded.ir().clone();
    let cube = cadmpeg_ir::examples::unit_cube().expect("cube");
    let body = cube.geometry.bodies[0].id.clone();
    ir.geometry = cube.geometry;
    ir.model
        .product_definitions
        .iter_mut()
        .find(|product| product.part_number.as_deref() == Some("CHILD"))
        .expect("child definition")
        .bodies
        .push(body);
    for (suppressed, expected) in [(false, 2), (true, 1)] {
        ir.model.occurrences[0].suppressed = Some(suppressed);
        let (text, _) = written_step(&ir, StepSchema::Ap242Edition3);
        let (exchange, _) =
            crate::test_support::with_service_context(text.as_bytes(), crate::parse::parse_inner)
                .expect("written STEP");
        let counts = exchange
            .entities("INTEGER_REPRESENTATION_ITEM")
            .filter_map(
                |(id, record)| match record.partials.first().parameters.as_slice() {
                    [Value::String(name), Value::Integer(count)]
                        if name.as_ref() == b"number of children" =>
                    {
                        Some((id, *count))
                    }
                    _ => None,
                },
            )
            .collect::<Vec<_>>();
        assert_eq!(
            counts.iter().map(|(_, count)| *count).collect::<Vec<_>>(),
            [expected]
        );
        let reread = decode_source(&text);
        assert_eq!(
            reread.ir().model.occurrences.len(),
            usize::try_from(expected).expect("small count")
        );
        for (id, _) in counts {
            assert!(!crate::test_support::retains_record_number(reread.ir(), id));
        }
        assert!(!reread
            .report()
            .losses
            .iter()
            .any(|loss| { loss.code == StepLossCode::AssemblyChildCountDiffers.kind() }));
    }
    // Empty assembly (all occurrences suppressed) also emits `number of children = 0`.
    for occurrence in &mut ir.model.occurrences {
        occurrence.suppressed = Some(true);
    }
    let (text, _) = written_step(&ir, StepSchema::Ap242Edition3);
    let (exchange, _) =
        crate::test_support::with_service_context(text.as_bytes(), crate::parse::parse_inner)
            .expect("written empty assembly STEP");
    let counts = exchange
        .entities("INTEGER_REPRESENTATION_ITEM")
        .filter_map(
            |(_, record)| match record.partials.first().parameters.as_slice() {
                [Value::String(name), Value::Integer(count)]
                    if name.as_ref() == b"number of children" =>
                {
                    Some(*count)
                }
                _ => None,
            },
        )
        .collect::<Vec<_>>();
    assert_eq!(counts, [0]);
    let reread = decode_source(&text);
    assert_eq!(reread.ir().model.occurrences.len(), 0);
    assert!(!reread
        .report()
        .losses
        .iter()
        .any(|loss| { loss.code == StepLossCode::AssemblyChildCountDiffers.kind() }));
}

#[test]
fn nist_part_annotation_counts_match_the_read_presentations() {
    for (name, annotations) in [
        ("nist_ctc_01_asme1_ap242-e1.stp", 23),
        ("nist_ctc_02_asme1_ap242-e2.stp", 46),
        ("nist_ctc_03_asme1_ap242-e2.stp", 29),
        ("nist_ctc_04_asme1_ap242-e1.stp", 27),
        ("nist_ftc_07_asme1_ap242-e2.stp", 53),
    ] {
        let result = super::nist_pmi_conformance::decode_specimen(name);
        assert_eq!(
            result
                .ir()
                .model
                .pmi
                .iter()
                .filter(|annotation| {
                    matches!(
                        annotation.definition,
                        cadmpeg_ir::pmi::PmiDefinition::Presentation(_)
                    )
                })
                .count(),
            annotations,
            "{name}"
        );
        assert!(
            !result
                .report()
                .losses
                .iter()
                .any(|loss| { loss.code == StepLossCode::PmiCountDiffers.kind() }),
            "{name}: {:?}",
            result.report().losses
        );
    }
}

#[test]
fn nist_datums_established_only_by_targets_do_not_inflate_the_datum_count() {
    for name in [
        "nist_ctc_02_asme1_ap242-e2.stp",
        "nist_ftc_06_asme1_ap242-e2.stp",
    ] {
        let result = super::nist_pmi_conformance::decode_specimen(name);
        assert!(
            !result
                .report()
                .losses
                .iter()
                .any(|loss| { loss.code == StepLossCode::PmiCountDiffers.kind() }),
            "{name}: {:?}",
            result.report().losses
        );
    }
}

#[test]
fn nist_ctc_05_view_count_warns_without_failing_check() {
    let result = super::nist_pmi_conformance::decode_specimen("nist_ctc_05_asme1_ap242-e1.stp");
    let view_losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::ViewCountDiffers.kind())
        .collect::<Vec<_>>();
    assert_eq!(view_losses.len(), 1);
    assert_eq!(view_losses[0].severity, Severity::Warning);

    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let ctx =
        cadmpeg_core::decode::DecodeContext::for_loaded_input(&arena, &policy, 0).expect("context");
    let findings = cadmpeg_measure::declared_findings(
        &ctx,
        result.ir(),
        cadmpeg_measure::MeasureOptions::default(),
    )
    .expect("declared findings");
    ctx.finish_session().expect("session");
    let view_findings = findings
        .iter()
        .filter(|finding| finding.message.contains("number of views"))
        .collect::<Vec<_>>();
    assert!(!view_findings.is_empty(), "{findings:#?}");
    assert!(
        view_findings
            .iter()
            .all(|finding| finding.severity == Severity::Warning),
        "{view_findings:#?}"
    );
}

#[test]
fn pmi_counts_are_warnings_scoped_to_the_part() {
    let result = decode_patched(
        ASSEMBLY,
        &[],
        "#100=PROPERTY_DEFINITION('pmi validation property','',#11);\n\
         #101=INTEGER_REPRESENTATION_ITEM('number of dimensional sizes',0);\n\
         #102=INTEGER_REPRESENTATION_ITEM('number of datum targets',2);\n\
         #103=INTEGER_REPRESENTATION_ITEM('number of views',5);\n\
         #104=REPRESENTATION('',(#101,#102,#103),#21);\n\
         #105=PROPERTY_DEFINITION_REPRESENTATION(#100,#104);\n\
         #110=SHAPE_ASPECT('','',#7,.T.);\n\
         #111=DIMENSIONAL_SIZE(#110,'diameter');",
    );
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::PmiCountDiffers.kind())
        .collect::<Vec<_>>();
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].severity, Severity::Warning);
    assert!(crate::test_support::retains_record_number(result.ir(), 103));
}

#[test]
fn writer_emits_computed_pmi_counts_and_second_decode_agrees() {
    let source = super::nist_pmi_conformance::decode_specimen("nist_ctc_02_asme1_ap242-e2.stp");
    let (text, report) = written_step(source.ir(), StepSchema::Ap242Edition2);
    assert!(
        !report
            .losses
            .iter()
            .any(|loss| loss.code == StepLossCode::PmiCountDiffers.kind()),
        "{:?}",
        report.losses
    );
    let (exchange, _) =
        crate::test_support::with_service_context(text.as_bytes(), crate::parse::parse_inner)
            .expect("written STEP");
    let has_pmi_vp = exchange.entities("PROPERTY_DEFINITION").any(|(_, record)| {
        record
            .partials
            .iter()
            .find(|p| p.name == "PROPERTY_DEFINITION")
            .and_then(|p| p.parameters.first())
            .is_some_and(|v| matches!(v, Value::String(bytes) if bytes.as_ref().eq_ignore_ascii_case(b"pmi validation property")))
    });
    assert!(
        has_pmi_vp,
        "exported AP242 file with PMI must emit computed pmi validation property counts"
    );
    let reread = decode_source(&text);
    assert!(
        !reread
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == StepLossCode::PmiCountDiffers.kind()),
        "{:?}",
        reread.report().losses
    );
}
