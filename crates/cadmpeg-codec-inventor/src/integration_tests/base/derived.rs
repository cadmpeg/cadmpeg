// SPDX-License-Identifier: Apache-2.0
use super::header;
use crate::loss::InventorLossCode;
use crate::test_support::base_envelope::{decoded, derived, derived_at_version};
use crate::test_support::native_findings;
use crate::test_support::test_fixtures::{content, push_u16, push_u32};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::report::decode::DecodeReport;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::unknown::part::record_undecoded_kind;
use cadmpeg_ir::CadIr;

fn derived_feature(ir: &CadIr) -> &Feature {
    ir.design
        .features
        .iter()
        .find(|feature| {
            feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some("inventor:pmdc:feature#dc-1")
        })
        .expect("derived feature")
}

#[test]
fn derived_identity_and_reflection_retain_exact_native_source_and_stored_result() {
    for (version, mirror) in [
        (19, false),
        (19, true),
        (23, false),
        (23, true),
        (25, false),
        (25, true),
    ] {
        let (design, base) = derived_at_version(mirror, version);
        let (ir, report, fidelity) = decoded(&design, &base).into_parts();
        assert!(!report.losses.iter().any(|loss| loss.code
            == InventorLossCode::FeatureDerivedResultNative
                .note("resolved result")
                .code));
        assert!(report.losses.iter().any(|loss| loss.code
            == InventorLossCode::FeatureDerivedSourceNative
                .note("source retention")
                .code));
        assert!(report.losses.iter().any(|loss| loss.code
            == InventorLossCode::FeatureDerivedTaggingNative
                .note("tagging retention")
                .code));
        let tagging = ir
            .design
            .features
            .iter()
            .find(|f| {
                f.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str)
                    == Some("inventor:pmdc:feature#dc-6")
            })
            .expect("native tagging");
        assert!(matches!(
            &tagging.definition.operation,
            FeatureOperation::Native { .. }
        ));
        let feature = derived_feature(&ir);
        let FeatureOperation::Stored { native_options, .. } = &feature.definition.operation else {
            panic!("derived body is stored")
        };
        for key in [
            "inventor:base_result_body_link",
            "inventor:base_derived_source",
            "inventor:base_derived_transform",
        ] {
            assert!(native_options.contains_key(key), "missing {key}");
        }
        let namespace = ir.native.namespace_any("inventor").expect("namespace");
        let features: Vec<crate::feature::PmDcFeature> = namespace
            .arena_as("pm_dc_features")
            .expect("native features");
        let properties: Vec<crate::feature::PmDcFeatureProperty> = namespace
            .arena_as("pm_dc_feature_properties")
            .expect("native properties");
        let source_feature = features
            .iter()
            .find(|record| record.id() == "inventor:pmdc:feature#dc-1")
            .expect("derived feature record");
        let source = properties
            .iter()
            .find(|record| {
                record.identity.record_ordinal
                    == source_feature.properties.references()[2]
                        .record_ordinal()
                        .expect("source reference")
            })
            .expect("source property");
        let crate::feature::PmDcFeaturePropertyKind::Derived {
            definition: crate::feature::derived::Property::Source { component },
        } = &source.kind
        else {
            panic!("derived source")
        };
        let component = properties
            .iter()
            .find(|record| Some(record.identity.record_ordinal) == component.record_ordinal())
            .expect("component property");
        assert_eq!(component.id(), "inventor:pmdc:feature-property#dc-9");
        let encoded_options =
            cadmpeg_core::serde_erase::json::to_value(native_options).expect("options");
        assert_eq!(
            encoded_options["inventor:base_derived_source"]["value"]["value"],
            component.id()
        );
        let crate::feature::PmDcFeaturePropertyKind::Derived {
            definition: crate::feature::derived::Property::Component { references, .. },
        } = &component.kind
        else {
            panic!("derived component")
        };
        assert!(references
            .iter()
            .any(|reference| reference.record_ordinal() == Some(12)));
        let transforms: Vec<serde_json::Value> = ir
            .native
            .namespace_any("inventor")
            .expect("namespace")
            .arena_as("pm_dc_transforms")
            .expect("transforms");
        assert_eq!(
            encoded_options["inventor:base_derived_transform"]["value"]["value"],
            transforms[0]["id"]
        );
        assert_eq!(
            transforms[0]["matrix"][0][0],
            if mirror { -1.0 } else { 1.0 }
        );
        let neutral =
            cadmpeg_check::validate::validate_neutral_with_source_fidelity(&ir, &fidelity)
                .expect("neutral validation");
        assert!(
            !neutral
                .findings
                .iter()
                .any(|f| f.severity >= Severity::Error),
            "{:?}",
            neutral.findings
        );
        let findings = native_findings(&[], &ir);
        assert!(
            !findings.iter().any(|f| f.severity >= Severity::Error),
            "{findings:?}"
        );
    }
}

#[test]
fn derived_refuses_each_changed_operand_and_pins_native_source_loss() {
    use crate::layout::pm_dc_derived_component_fields as fields;
    for change in 0..10 {
        let (mut design, base) = derived(false);
        match change {
            0 => design[8].1[header::LEN..header::LEN + 4].copy_from_slice(&0_u32.to_le_bytes()),
            1 => design[9].1[header::LEN + fields::STATE..header::LEN + fields::STATE + 4]
                .copy_from_slice(&0_u32.to_le_bytes()),
            2..=6 => design[10 + change - 2].0 = [0x77; 16],
            7 => design[9].1
                [header::LEN + fields::REFERENCES..header::LEN + fields::REFERENCES + 4]
                .copy_from_slice(&11_u32.to_le_bytes()),
            8 => design[8].1.push(0),
            _ => design[9].1[header::LEN + fields::COUNT..header::LEN + fields::COUNT + 4]
                .copy_from_slice(&1_u32.to_le_bytes()),
        }
        let (ir, report, _) = decoded(&design, &base).into_parts();
        let feature = derived_feature(&ir);
        assert!(
            matches!(
                &feature.definition.operation,
                FeatureOperation::Native { .. }
            ),
            "mutation {change}"
        );
        assert!(report.losses.iter().any(|loss| loss.code
            == InventorLossCode::FeatureDerivedSourceNative
                .note("source retention")
                .code));
    }
}

#[test]
fn a_null_derived_reference_keeps_the_record_and_leaves_the_feature_native() {
    use crate::layout::pm_dc_derived_component_fields as fields;
    for version in [19, 23, 27] {
        let stamps = usize::from(version >= 23) + usize::from(version >= 25);
        let source = (8, header::LEN + stamps * 4);
        let component = |offset: usize| (9, header::LEN + offset);
        let position = |index: usize| component(fields::REFERENCES + index * 4);
        let (second, terminal) = (position(1), component(fields::COUNT + 4));
        let (_, ordinary, _) = {
            let (design, base) = derived_at_version(false, version);
            decoded(&design, &base).into_parts()
        };
        let codes = |report: &DecodeReport| {
            let mut codes = report
                .losses
                .iter()
                .map(|loss| loss.code.clone())
                .collect::<Vec<_>>();
            codes.sort_by_key(|code| format!("{code:?}"));
            codes
        };
        for (edits, accepted) in [
            (vec![(source, 0)], true),
            (vec![(second, 0), (terminal, 0)], true),
            (vec![(source, 0x8000_0000)], false),
            (vec![(source, 10)], false),
            (vec![(second, 0)], false),
            (vec![(terminal, 0)], false),
            (vec![(second, 0), (terminal, 0x8000_0000)], false),
            (vec![(second, 0x8000_0000), (terminal, 0)], false),
            (vec![(second, 12)], false),
            (vec![(terminal, 15)], false),
            (vec![(position(0), 0)], false),
            (vec![(position(2), 0)], false),
            (vec![(position(3), 0)], false),
        ] {
            let case = format!("version {version}, (record, offset), value: {edits:?}");
            let (mut design, base) = derived_at_version(false, version);
            for ((record, offset), value) in &edits {
                design[*record].1[*offset..*offset + 4].copy_from_slice(&u32::to_le_bytes(*value));
            }
            let (ir, report, _) = decoded(&design, &base).into_parts();
            assert!(
                matches!(
                    &derived_feature(&ir).definition.operation,
                    FeatureOperation::Native { .. }
                ),
                "{case}"
            );
            let mut expected = codes(&ordinary);
            expected.push(InventorLossCode::FeatureDerivedResultNative.kind());
            if !accepted {
                expected.push(record_undecoded_kind());
            }
            expected.sort_by_key(|code| format!("{code:?}"));
            assert_eq!(codes(&report), expected, "{case}");

            let properties: Vec<crate::feature::PmDcFeatureProperty> = ir
                .native
                .namespace_any("inventor")
                .expect("namespace")
                .arena_as("pm_dc_feature_properties")
                .expect("native properties");
            let record = u32::try_from(edits[0].0 .0).expect("record ordinal");
            let held = properties
                .iter()
                .find(|property| property.identity.record_ordinal == record)
                .map(|property| match &property.kind {
                    crate::feature::PmDcFeaturePropertyKind::Derived { definition } => definition
                        .references()
                        .iter()
                        .map(|reference| reference.index())
                        .collect::<Vec<_>>(),
                    kind => panic!("{case}: {kind:?}"),
                });
            let stated = accepted.then(|| match record {
                8 => vec![0],
                _ => vec![11, 0, 13, 14, 0],
            });
            assert_eq!(held, stated, "{case}");

            let refused = native_findings(&[], &ir)
                .iter()
                .any(|finding| finding.severity >= Severity::Error);
            assert_eq!(refused, !accepted, "{case}");
        }
    }
}

#[test]
fn derived_keeps_translated_source_placement_without_changing_stored_result_geometry() {
    for version in [19, 23, 25] {
        let (mut design, base) = derived_at_version(false, version);
        let mut transform = content(112);
        for _ in 0..usize::from(version >= 23) + usize::from(version >= 25) {
            push_u32(&mut transform, u32::MAX);
        }
        push_u16(&mut transform, 0x8421);
        push_u16(&mut transform, 0x7356);
        for value in [2.0_f64, 3.0, 4.0] {
            transform.extend_from_slice(&value.to_le_bytes());
        }
        design[12].1 = transform;
        let (ir, _, _) = decoded(&design, &base).into_parts();
        let transforms: Vec<serde_json::Value> = ir
            .native
            .namespace_any("inventor")
            .expect("namespace")
            .arena_as("pm_dc_transforms")
            .expect("source transforms");
        for (row, expected) in [2.0, 3.0, 4.0].into_iter().enumerate() {
            assert_eq!(transforms[0]["matrix"][row][3], expected);
        }
        let feature = derived_feature(&ir);
        assert!(matches!(
            &feature.definition.operation,
            FeatureOperation::Stored { .. }
        ));
        let ordinary = decoded(&derived_at_version(false, version).0, &base)
            .into_parts()
            .0;
        assert_eq!(ir.geometry.bodies, ordinary.geometry.bodies);
        assert_eq!(ir.geometry.points, ordinary.geometry.points);
        assert_eq!(ir.geometry.surfaces, ordinary.geometry.surfaces);
        let findings = native_findings(&[], &ir);
        assert!(
            !findings.iter().any(|f| f.severity >= Severity::Error),
            "{findings:?}"
        );
    }
}
