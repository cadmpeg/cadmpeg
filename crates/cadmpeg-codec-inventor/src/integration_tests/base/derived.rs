// SPDX-License-Identifier: Apache-2.0
use super::{header, link_layout};
use crate::loss::InventorLossCode;
use crate::test_support::base_envelope::{decoded, derived, derived_at_version};
use crate::test_support::test_fixtures::{content, push_u16, push_u32};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::Codec;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::report::Severity;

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
        let feature = ir
            .design
            .features
            .iter()
            .find(|f| {
                f.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str)
                    == Some("inventor:pmdc:feature#dc-1")
            })
            .expect("projected derived body");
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
        let neutral = cadmpeg_ir::validate::validate_neutral_with_source_fidelity(&ir, &fidelity)
            .expect("neutral validation");
        assert!(
            !neutral
                .findings
                .iter()
                .any(|f| f.severity >= Severity::Error),
            "{:?}",
            neutral.findings
        );
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
        let findings = crate::InventorCodec
            .validate_native(&ctx, &ir, None)
            .expect("native validation");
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
        let feature = ir
            .design
            .features
            .iter()
            .find(|f| {
                f.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str)
                    == Some("inventor:pmdc:feature#dc-1")
            })
            .expect("derived feature");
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
        let feature = ir
            .design
            .features
            .iter()
            .find(|f| {
                f.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str)
                    == Some("inventor:pmdc:feature#dc-1")
            })
            .expect("derived stored body");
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
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
        let findings = crate::InventorCodec
            .validate_native(&ctx, &ir, None)
            .expect("native validation");
        assert!(
            !findings.iter().any(|f| f.severity >= Severity::Error),
            "{findings:?}"
        );
    }
}

#[test]
fn unsupported_derived_forms_keep_native_features_and_valid_native_links() {
    use crate::layout::pm_dc_derived_component_fields as fields;
    for change in 0..4 {
        let (mut design, mut base) = derived(false);
        match change {
            0 => base.design_version = 18,
            1 => design[8].1.push(0),
            2 => design[9].1.push(0),
            _ => design[9].1[header::LEN + fields::COUNT..header::LEN + fields::COUNT + 4]
                .copy_from_slice(&1_u32.to_le_bytes()),
        }
        let (ir, report, _) = decoded(&design, &base).into_parts();
        let feature = ir
            .design
            .features
            .iter()
            .find(|f| {
                f.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str)
                    == Some("inventor:pmdc:feature#dc-1")
            })
            .expect("derived feature");
        // Version 18 uses the same source and component body as version 19.
        let stored = change == 0;
        assert_eq!(
            matches!(
                &feature.definition.operation,
                FeatureOperation::Stored { .. }
            ),
            stored,
            "mutation {change}"
        );
        assert!(report.losses.iter().any(|loss| loss.code
            == InventorLossCode::FeatureDerivedSourceNative
                .note("source retention")
                .code));
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
        let findings = crate::InventorCodec
            .validate_native(&ctx, &ir, None)
            .expect("native validation");
        assert!(
            !findings.iter().any(|f| f.severity >= Severity::Error),
            "mutation {change}: {findings:?}"
        );
    }
}

#[test]
fn derived_without_a_current_body_key_stays_native_with_source_loss() {
    for version in [19, 23] {
        let (design, mut base) = derived_at_version(false, version);
        base.brep[0].1[link_layout::ENTITY_ID..link_layout::ENTITY_ID + 4]
            .copy_from_slice(&99_u32.to_le_bytes());
        let (ir, report, _) = decoded(&design, &base).into_parts();
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| {
                feature
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    == Some("inventor:pmdc:feature#dc-1")
            })
            .expect("derived feature");
        assert!(matches!(
            &feature.definition.operation,
            FeatureOperation::Native { .. }
        ));
        let result_losses: Vec<_> = report
            .losses
            .iter()
            .filter(|loss| {
                loss.code
                    == InventorLossCode::FeatureDerivedResultNative
                        .note("result operand")
                        .code
            })
            .collect();
        assert_eq!(result_losses.len(), 1);
        assert_eq!(result_losses[0].message,
        "Derived result-body operand (slot 1) has an unresolved current-model body join; the feature remains native.");
        assert!(report.losses.iter().any(|loss| loss.code
            == InventorLossCode::FeatureDerivedSourceNative
                .note("unresolved derived source")
                .code));
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
        let findings = crate::InventorCodec
            .validate_native(&ctx, &ir, None)
            .expect("native validation");
        assert!(
            !findings
                .iter()
                .any(|finding| finding.severity >= Severity::Error),
            "{findings:?}"
        );
    }
}

#[test]
fn derived_version_23_refuses_suffix_polarity_missing_suffix_and_extra_stamps() {
    for change in 0..5 {
        let (mut design, base) = derived_at_version(false, 23);
        match change {
            0 => {
                let terminal =
                    design[9].1.len() - crate::layout::pm_dc_derived_component_suffix::LEN;
                design[9].1[terminal..].copy_from_slice(&1_u32.to_le_bytes());
            }
            1 => {
                design[9]
                    .1
                    .truncate(header::LEN + crate::layout::pm_dc_derived_component_fields::LEN);
            }
            2 => {
                push_u32(&mut design[9].1, 0);
            }
            3 => {
                design[8].1.drain(
                    header::LEN..header::LEN + crate::layout::pm_dc_derived_source_stamp::LEN,
                );
            }
            _ => {
                design[9]
                    .1
                    .splice(header::LEN..header::LEN, (-1_i32).to_le_bytes());
            }
        }
        let (ir, report, _) = decoded(&design, &base).into_parts();
        let feature = ir
            .design
            .features
            .iter()
            .find(|f| {
                f.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str)
                    == Some("inventor:pmdc:feature#dc-1")
            })
            .expect("derived feature");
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
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
        let findings = crate::InventorCodec
            .validate_native(&ctx, &ir, None)
            .expect("native validation");
        assert!(
            !findings.iter().any(|f| f.severity >= Severity::Error),
            "mutation {change}: {findings:?}"
        );
    }
}

#[test]
fn derived_version_25_refuses_one_or_three_source_stamps() {
    for change in 0..2 {
        let (mut design, base) = derived_at_version(false, 25);
        let stamp = crate::layout::pm_dc_derived_source_stamp::LEN;
        if change == 0 {
            design[8].1.drain(header::LEN..header::LEN + stamp);
        } else {
            design[8]
                .1
                .splice(header::LEN..header::LEN, (-1_i32).to_le_bytes());
        }
        let (ir, _, _) = decoded(&design, &base).into_parts();
        let feature = ir
            .design
            .features
            .iter()
            .find(|f| {
                f.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str)
                    == Some("inventor:pmdc:feature#dc-1")
            })
            .expect("derived feature");
        assert!(
            matches!(
                &feature.definition.operation,
                FeatureOperation::Native { .. }
            ),
            "mutation {change}"
        );
    }
}
