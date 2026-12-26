// SPDX-License-Identifier: Apache-2.0
//! A sweep whose path child is a declared `moCompReferenceCurve_c` keeps its circular section.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::{
    dimension::Dimension,
    feature::FeatureOperation,
    ops::swept::{SectionShape, SweepSection},
    selection::{PickTarget, Picks},
};

use crate::test_support::container::{make_block, native_envelope_fixture, sldprt_with_body};
use crate::test_support::history::resolved_feature_classes_with_ids;
use crate::test_support::parasolid::triangle_body;
use crate::test_support::sweeps::sweep_operand;
use crate::SldprtCodec;

#[test]
fn declared_reference_curve_path_keeps_the_circular_section() {
    check_circular_section("moSweep_c");
}

#[test]
fn cut_reference_curve_path_keeps_the_circular_section() {
    check_circular_section("moSweepCut_c");
}

fn check_circular_section(sweep_class: &str) {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
        <Feature Name="Curve1" Type="ProfileFeature" id="11"/>
        <Feature Name="Sweep1" Type="Sweep" id="31"/>
    </Keywords>"#,
    ));
    let mut resolved = resolved_feature_classes_with_ids(&[
        ("moProfileFeature_c", "Curve1", 11),
        (sweep_class, "Sweep1", 31),
    ]);
    sweep_operand(&mut resolved, Some("moCompReferenceCurve_c"), Some(0.008));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved,
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::SldprtLossCode::FeatureSweepOptionsRetained.kind()));
    let sweep = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Sweep1"))
        .expect("sweep feature");
    let FeatureOperation::Sweep(sweep) = &sweep.definition.operation else {
        panic!("sweep definition")
    };
    assert!(
        matches!(&sweep.section, SweepSection::Generated { shape: SectionShape::Circle { diameter: Some(Dimension::Literal(diameter)), .. }, .. } if diameter.get() == 8.0)
    );
    let Picks::Named(picks) = &sweep.path.picks else {
        panic!("declared path");
    };
    assert!(matches!(picks.as_slice(), [pick] if matches!(pick.target, PickTarget::Sketch(_))));
    assert!(!decoded.report().losses.iter().any(|loss| loss.code
        == crate::loss::SldprtLossCode::DesignOperandUnread.kind()
        && loss.message.contains("the path of a sweep")));
}
