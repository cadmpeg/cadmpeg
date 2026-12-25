// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::report::export::WritePath;

use crate::test_support::act_links::{f3d_with_act_component_links, f3d_with_damaged_act_record};
use crate::test_support::native_fixture::{f3d_native, update_f3d_native};
use crate::F3dCodec;

#[test]
fn component_link_root_counts_are_findings_after_a_complete_decode() {
    for links in [vec![(4, 0)], vec![(3, 0), (3, 1)], vec![(3, 1), (4, 0)]] {
        let source = f3d_with_act_component_links(&links);
        let decoded = crate::test_support::native_fixture::decode_full(&source);
        assert!(!decoded.ir().geometry.bodies.is_empty());
        let native = f3d_native(decoded.ir());
        assert_eq!(native.act_component_links.len(), links.len());
        for (link, &(tracked, _)) in native.act_component_links.iter().zip(&links) {
            assert_eq!(link.references.tracked_entity, tracked);
            assert_eq!(link.layout().entity_id(), format!("0_{tracked}"));
            assert_eq!(link.layout().display_name(), "Component");
        }
        let findings = crate::test_support::with_decode_context(|ctx| {
            crate::validate::validate_native(ctx, decoded.ir()).unwrap()
        });
        let root_findings = findings
            .iter()
            .filter(|finding| {
                finding.message
                    == "Fusion ACT stream does not have exactly one document-root component link"
            })
            .count();
        let roots = links.iter().filter(|&&(tracked, _)| tracked == 3).count();
        assert_eq!(root_findings, usize::from(roots != 1));
        let (ir, _, fidelity) = decoded.into_parts();
        let plan = F3dCodec
            .plan(EncodeInput::new(&ir, Some(&fidelity)))
            .unwrap();
        let mut replay = Vec::new();
        plan.write_to(&mut replay).unwrap();
        assert_eq!(replay, source);
        let mut step = Vec::new();
        cadmpeg_codec_step::StepCodec::default()
            .plan(EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit("step:ap242-e3")))
            .unwrap()
            .write_to(&mut step)
            .unwrap();
        assert!(step.starts_with(b"ISO-10303-21;"));
    }
}

#[test]
fn a_damaged_act_segment_is_given_up_and_the_geometry_decodes() {
    let decoded = crate::test_support::native_fixture::decode_full(&f3d_with_damaged_act_record());
    crate::test_support::charged_part(
        decoded.ir(),
        &decoded.report().losses,
        (
            cadmpeg_ir::unknown::part::Cause::Unreadable,
            "part archive-entry \"FusionAssetName[Active]/FusionACTSegmentType1/BulkStream.dat\" ",
        ),
        "",
    );
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert!(f3d_native(decoded.ir()).act_entities.is_empty());
}

#[test]
fn non_root_component_link_references_patch_and_decode_without_coercion() {
    let decoded = crate::test_support::native_fixture::decode_full_with_options(
        &f3d_with_act_component_links(&[(4, 0)]),
        &DecodeOptions::default(),
    )
    .unwrap();
    let (mut ir, _, fidelity) = decoded.into_parts();
    update_f3d_native(&mut ir, |native| {
        let link = &mut native.act_component_links[0];
        link.references.tracked_entity = 5;
        link.references.instance_root = 71;
        link.references.components_root = 72;
        link.try_set_strings("0_5".into(), "Renamed!!".into())
            .unwrap();
    });
    let mut bytes = Vec::new();
    let report = F3dCodec
        .plan(EncodeInput::new(&ir, Some(&fidelity)))
        .unwrap()
        .write_to(&mut bytes)
        .unwrap();
    assert!(matches!(report.write_path(), WritePath::Patched { .. }));
    let decoded = crate::test_support::native_fixture::decode_full(&bytes);
    let native = f3d_native(decoded.ir());
    let link = &native.act_component_links[0];
    assert_eq!(link.references.tracked_entity, 5);
    assert_eq!(link.references.instance_root, 71);
    assert_eq!(link.references.components_root, 72);
    assert_eq!(link.layout().display_name(), "Renamed!!");
}

#[test]
fn single_body_component_link_has_no_unresolved_placement_loss() {
    let decoded = crate::test_support::native_fixture::decode_full_with_options(
        &f3d_with_act_component_links(&[(4, 0)]),
        &DecodeOptions::default(),
    )
    .unwrap();
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| { loss.code != crate::loss::F3dLossCode::ActComponentLinkUnresolved.kind() }));
    assert_eq!(f3d_native(decoded.ir()).act_component_links.len(), 1);
}

#[test]
fn multiple_component_links_keep_unread_product_roles_as_a_loss() {
    let decoded = crate::test_support::native_fixture::decode_full_with_options(
        &f3d_with_act_component_links(&[(3, 0), (4, 0)]),
        &DecodeOptions::default(),
    )
    .unwrap();
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| { loss.code == crate::loss::F3dLossCode::ActComponentLinkUnresolved.kind() }));
    assert_eq!(f3d_native(decoded.ir()).act_component_links.len(), 2);
}
