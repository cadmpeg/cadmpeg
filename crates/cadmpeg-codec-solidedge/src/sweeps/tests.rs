// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{SectionForm, Spine, Sweep, SweepControls, SweepSection};
use cadmpeg_ir::design::options::{BodyForm, Boolean};
use cadmpeg_ir::design::selection::PickTarget;

use crate::feature_list::feature_id;
use crate::sketches::sketch_id;
use crate::test_support::decode;
use crate::test_support::picked_sketch;
use crate::test_support::square;
use crate::test_support::sweep::{sweep_document, sweep_section_set, sweep_trace_set};
use crate::test_support::{Member2d, ProfileFrame};

const PATH_FRAME: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [0.0, 0.0, 1.0],
    x_axis: [1.0, 0.0, 0.0],
};

const SECTION_FRAME: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [1.0, 0.0, 0.0],
    x_axis: [0.0, 1.0, 0.0],
};

fn codes(result: &DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect()
}

fn operation(result: &DecodeResult) -> &FeatureOperation {
    &result.ir().design.features[0].definition.operation
}

fn path() -> Vec<Member2d> {
    vec![Member2d::Line([0.0, 0.0, 0.050, 0.0])]
}

fn guide() -> Vec<Member2d> {
    vec![Member2d::Line([0.0, 0.005, 0.050, 0.005])]
}

fn sweep_of(result: &DecodeResult) -> &Sweep {
    let FeatureOperation::Sweep(sweep) = operation(result) else {
        panic!("expected a sweep, found {:?}", operation(result));
    };
    sweep
}

/// The path controls of a sweep, or of a loft along a spine.
fn controls_of(result: &DecodeResult) -> &SweepControls {
    match operation(result) {
        FeatureOperation::Sweep(sweep) => &sweep.controls,
        FeatureOperation::Loft(loft) => match &loft.spine {
            Some(Spine::Path { controls, .. }) => controls,
            other => panic!("expected a path spine, found {other:?}"),
        },
        other => panic!("expected a sweep or a loft, found {other:?}"),
    }
}

/// `docs/cadir-v11.md` §6.3: several sections along a path are a loft with a
/// spine.
#[test]
fn several_sections_along_a_path_are_a_loft_with_a_spine() {
    let (path, guide, square) = (path(), guide(), square());
    let far = ProfileFrame {
        origin: [0.050, 0.0, 0.0],
        ..SECTION_FRAME
    };
    let result = decode(sweep_document(
        &[(&PATH_FRAME, &path), (&PATH_FRAME, &guide)],
        &[(&SECTION_FRAME, &square), (&far, &square)],
    ));
    let FeatureOperation::Loft(loft) = operation(&result) else {
        panic!("expected a loft, found {:?}", operation(&result));
    };
    let sections = loft.sections.iter().map(|section| match &section.form {
        SectionForm::Profile(profile) => picked_sketch(profile),
        SectionForm::Placed { .. } => panic!("expected a profile section"),
    });
    assert_eq!(
        sections.collect::<Vec<_>>(),
        [0, 1].map(|index| PickTarget::Sketch(sketch_id(sweep_section_set(index) + 1)))
    );
    let Some(Spine::Path { path, .. }) = &loft.spine else {
        panic!("expected a path spine, found {:?}", loft.spine);
    };
    assert_eq!(
        picked_sketch(path),
        PickTarget::Sketch(sketch_id(sweep_trace_set(0) + 1))
    );
    let [guide] = loft.guides.as_slice() else {
        panic!("expected one guide");
    };
    assert_eq!(
        picked_sketch(&guide.path),
        PickTarget::Sketch(sketch_id(sweep_trace_set(1) + 1))
    );
    assert_eq!(loft.output.body, Some(BodyForm::Solid));
    assert!(!codes(&result).contains(&"feature.extent-unread".to_owned()));
    assert_eq!(marks(&result), [None]);
    assert_eq!(
        crate::test_support::design_errors(&result),
        Vec::<String>::new()
    );
}

#[test]
fn a_square_section_along_a_straight_path_is_a_sweep() {
    let path = path();
    let square = square();
    let result = decode(sweep_document(
        &[(&PATH_FRAME, &path)],
        &[(&SECTION_FRAME, &square)],
    ));
    let sweep = sweep_of(&result);
    let SweepSection::Profile(section) = &sweep.section else {
        panic!("expected a profile section");
    };
    assert_eq!(
        picked_sketch(section),
        PickTarget::Sketch(sketch_id(sweep_section_set(0) + 1))
    );
    assert_eq!(
        picked_sketch(&sweep.path),
        PickTarget::Sketch(sketch_id(sweep_trace_set(0) + 1))
    );
    assert!(sweep.guides.is_empty());
    assert_eq!(sweep.output.body, Some(BodyForm::Solid));
    assert!(matches!(sweep.output.boolean, Some(Boolean::NewBody)));
    let design = &result.ir().design;
    let owner = feature_id(10);
    assert_eq!(
        design
            .sketches
            .iter()
            .filter(|sketch| sketch.owner == owner)
            .count(),
        2
    );
    assert_eq!(design.sketch_entities.len(), 5);
    assert!(!codes(&result).contains(&"feature.extent-unread".to_owned()));
    assert!(!codes(&result).contains(&"sketch.unread".to_owned()));
}

#[test]
fn a_second_trace_curve_is_a_guide_and_the_section_follows_both() {
    let path = path();
    let guide = guide();
    let square = square();
    let result = decode(sweep_document(
        &[(&PATH_FRAME, &path), (&PATH_FRAME, &guide)],
        &[(&SECTION_FRAME, &square)],
    ));
    let sweep = sweep_of(&result);
    let SweepSection::Profile(section) = &sweep.section else {
        panic!("expected a profile section");
    };
    assert_eq!(
        picked_sketch(section),
        PickTarget::Sketch(sketch_id(sweep_section_set(0) + 1))
    );
    assert_eq!(
        picked_sketch(&sweep.path),
        PickTarget::Sketch(sketch_id(sweep_trace_set(0) + 1))
    );
    let [stated] = sweep.guides.as_slice() else {
        panic!("expected one guide");
    };
    assert_eq!(
        picked_sketch(&stated.path),
        PickTarget::Sketch(sketch_id(sweep_trace_set(1) + 1))
    );
    let design = &result.ir().design;
    assert_eq!(design.sketches.len(), 3);
    assert_eq!(design.sketch_entities.len(), 6);
    let codes = codes(&result);
    assert!(!codes.contains(&"feature.extent-unread".to_owned()));
    assert!(!codes.contains(&"sketch.unread".to_owned()));
}

#[test]
fn scale_law_follows_both_variable_profile_lists() {
    use crate::test_support::sweep::scaled_sweep_document;
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::shared::Law;
    use cadmpeg_ir::design::ops::swept::ScalingLaw;
    let path = path();
    let section = square();
    for count in [1, 2, 3] {
        for finish in [2.0, 3.0] {
            let result = decode(scaled_sweep_document(
                &vec![(&PATH_FRAME, path.as_slice()); count],
                &vec![(&SECTION_FRAME, section.as_slice()); count],
                Some([1.0, finish]),
            ));
            let Some(ScalingLaw::Law(Law::Linear {
                start: Some(Dimension::Literal(start)),
                end: Some(Dimension::Literal(end)),
            })) = &controls_of(&result).scaling
            else {
                panic!("expected linear scaling");
            };
            assert_eq!(start.get(), 1.0);
            assert_eq!(end.get(), finish);
            assert!(!codes(&result).contains(&"feature.sweep-scale-unread".to_owned()));
        }
    }
}

fn marks(result: &cadmpeg_ir::codec::DecodeResult) -> Vec<Option<cadmpeg_ir::topology::Unstated>> {
    let features = &result.ir().design.features;
    features.iter().map(|feature| feature.unstated).collect()
}

#[test]
fn unread_scale_retains_sweep_and_reports_loss() {
    use crate::test_support::sweep::scaled_sweep_document;
    let path = path();
    let section = square();
    for scales in [None, Some([f64::NAN, 2.0]), Some([1.0, f64::INFINITY])] {
        let result = decode(scaled_sweep_document(
            &[(&PATH_FRAME, &path)],
            &[(&SECTION_FRAME, &section)],
            scales,
        ));
        assert!(sweep_of(&result).controls.scaling.is_none());
        assert!(codes(&result).contains(&"feature.sweep-scale-unread".to_owned()));
        assert_eq!(
            marks(&result),
            [Some(cadmpeg_ir::topology::Unstated::Members)]
        );
    }
}

fn edge_seq_proxy(name: &[u8], with_edge: bool) -> Vec<u8> {
    let mut proxy = vec![0_u8; 64];
    proxy.extend_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
    proxy.extend_from_slice(name);
    proxy.extend_from_slice(&[0_u8; 16]);
    if with_edge {
        let count_at = proxy.len() - 9;
        proxy[count_at..count_at + 4].copy_from_slice(&1_u32.to_le_bytes());
        proxy.extend_from_slice(&[0x74, 0x0c, 0x54, 0x25, 0x15, 0x3a]);
        proxy.extend_from_slice(&[0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02]);
        proxy.push(3);
        for v in [0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0] {
            proxy.extend_from_slice(&v.to_le_bytes());
        }
        proxy.extend_from_slice(&0.0_f64.to_le_bytes());
        proxy.extend_from_slice(&0.05_f64.to_le_bytes());
    }
    proxy
}

fn sweep_with_function_and_proxy(function: &str, proxy_body: Option<Vec<u8>>) -> DecodeResult {
    use crate::test_support::{
        feature_with_groups, part_body, profile_group, Object, SKETCH_CLASSES,
    };
    let mut body = part_body(function);
    let mut extra = Vec::new();
    let mut classes = SKETCH_CLASSES.to_vec();
    let proxy_form = u16::try_from(classes.len()).unwrap();
    classes.push("CLSID_JMTopologyProxy");
    let double_form = u16::try_from(classes.len()).unwrap();
    classes.push("Double Value Object");
    body.resize(body.len() + 60, 0);
    body.extend_from_slice(&0x8000_0010_u32.to_le_bytes());
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
    if let Some(proxy) = proxy_body {
        body.extend_from_slice(&310_u32.to_le_bytes());
        body.extend_from_slice(&[0xab; 16]);
        extra.push(Object {
            id: 310,
            form: proxy_form,
            flags: 0,
            body: proxy,
        });
    } else {
        body.extend_from_slice(&101_u32.to_le_bytes());
        body.extend_from_slice(&[0xab; 16]);
        extra.extend(profile_group(100, &PATH_FRAME, 1, 105, &path()));
    }
    body.extend_from_slice(&0x8000_0010_u32.to_le_bytes());
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
    body.extend_from_slice(&201_u32.to_le_bytes());
    body.extend_from_slice(&[0xab; 16]);
    extra.extend(profile_group(200, &SECTION_FRAME, 1, 205, &square()));
    let end = body.len();
    body.resize(end + 632, 0);
    for (index, offset) in [600, 628].into_iter().enumerate() {
        let id = 4000 + u32::try_from(index).unwrap();
        body[end + offset..end + offset + 4].copy_from_slice(&id.to_le_bytes());
        extra.push(Object {
            id,
            form: double_form,
            flags: 0,
            body: 1.0_f64.to_le_bytes().to_vec(),
        });
    }
    decode(feature_with_groups(body, extra, &classes))
}

#[test]
fn sweep_edge_seq_proxies_read_stored_edges_and_refuse_empty_proxy() {
    for name in [
        &b"SEGetSmoothEdgeSeq\0"[..],
        &b"JMConnectedEdgeSeqBindFunc\0"[..],
    ] {
        let result = sweep_with_function_and_proxy(
            "JMMultiSweepCutoutFunction",
            Some(edge_seq_proxy(name, true)),
        );
        let sweep = sweep_of(&result);
        assert!(matches!(
            sweep.path.picks,
            cadmpeg_ir::design::selection::Picks::Named(_)
        ));
        assert!(codes(&result).contains(
            &crate::loss::SolidEdgeLossCode::FeatureSweepCurvePathAssumed
                .note("")
                .code
                .local_code()
                .to_owned()
        ));
        let refused = sweep_with_function_and_proxy(
            "JMMultiSweepCutoutFunction",
            Some(edge_seq_proxy(name, false)),
        );
        assert!(matches!(
            operation(&refused),
            FeatureOperation::Unresolved { .. }
        ));
        assert!(codes(&refused).contains(&"feature.extent-unread".to_owned()));
    }
}

#[test]
fn malformed_sweep_feature_marks_unstated_members() {
    let refused = sweep_with_function_and_proxy(
        "JMMultiSweepCutoutFunction",
        Some(edge_seq_proxy(b"SEGetSmoothEdgeSeq\0", false)),
    );
    assert!(codes(&refused).contains(&"feature.extent-unread".to_owned()));
    assert_eq!(
        refused.ir().design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
}

#[test]
fn unreadable_guide_keeps_sweep_and_marks_unstated() {
    use crate::test_support::{
        feature_with_groups, part_body, profile_group, Object, SKETCH_CLASSES,
    };
    let mut body = part_body("JMMultiSweepProtrusionFunction");
    let mut extra = Vec::new();
    let mut classes = SKETCH_CLASSES.to_vec();
    let proxy_form = u16::try_from(classes.len()).unwrap();
    classes.push("CLSID_JMTopologyProxy");
    let double_form = u16::try_from(classes.len()).unwrap();
    classes.push("Double Value Object");
    body.resize(body.len() + 60, 0);
    body.extend_from_slice(&0x8000_0010_u32.to_le_bytes());
    body.extend_from_slice(&2_u32.to_le_bytes());
    body.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
    body.extend_from_slice(&101_u32.to_le_bytes());
    body.extend_from_slice(&[0xab; 16]);
    body.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
    body.extend_from_slice(&310_u32.to_le_bytes());
    body.extend_from_slice(&[0xab; 16]);
    extra.extend(profile_group(100, &PATH_FRAME, 1, 105, &path()));
    extra.push(Object {
        id: 310,
        form: proxy_form,
        flags: 0,
        body: edge_seq_proxy(b"SEGetSmoothEdgeSeq\0", false),
    });
    body.extend_from_slice(&0x8000_0010_u32.to_le_bytes());
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
    body.extend_from_slice(&201_u32.to_le_bytes());
    body.extend_from_slice(&[0xab; 16]);
    extra.extend(profile_group(200, &SECTION_FRAME, 1, 205, &square()));
    let end = body.len();
    body.resize(end + 632, 0);
    for (index, offset) in [600, 628].into_iter().enumerate() {
        let id = 4000 + u32::try_from(index).unwrap();
        body[end + offset..end + offset + 4].copy_from_slice(&id.to_le_bytes());
        extra.push(Object {
            id,
            form: double_form,
            flags: 0,
            body: 1.0_f64.to_le_bytes().to_vec(),
        });
    }
    let result = decode(feature_with_groups(body, extra, &classes));
    let sweep = sweep_of(&result);
    assert!(sweep.guides.is_empty());
    assert!(codes(&result).contains(&"feature.extent-unread".to_owned()));
    assert_eq!(
        marks(&result),
        [Some(cadmpeg_ir::topology::Unstated::Members)]
    );
}
