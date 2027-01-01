// SPDX-License-Identifier: Apache-2.0
//! A sweep whose path child is a declared `moCompReferenceCurve_c` keeps its circular section.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::{
    dimension::Dimension,
    feature::FeatureOperation,
    ops::swept::{SectionShape, SweepSection, Twist},
    selection::{PickTarget, Picks},
};

use crate::test_support::container::{make_block, native_envelope_fixture, sldprt_with_body};
use crate::test_support::history::resolved_feature_classes_with_ids;
use crate::test_support::parasolid::triangle_body;
use crate::test_support::sweeps::{put_sweep_twist, sweep_operand};
use crate::SldprtCodec;

#[test]
fn declared_reference_curve_path_keeps_the_circular_section() {
    check_circular_section("moSweep_c");
}

#[test]
fn cut_reference_curve_path_keeps_the_circular_section() {
    check_circular_section("moSweepCut_c");
}

/// The twist that the design states of a sweep, and whether its path is read, where each
/// configuration of the part stores one of `turns`.
fn twist_of(turns: &[f64]) -> (Option<Twist>, bool) {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
        <Feature Name="Curve1" Type="ProfileFeature" id="11"/>
        <Feature Name="Sweep1" Type="Sweep" id="31"/>
    </Keywords>"#,
    ));
    for (slot, turns) in turns.iter().enumerate() {
        let mut resolved = resolved_feature_classes_with_ids(&[
            ("moProfileFeature_c", "Curve1", 11),
            ("moSweep_c", "Sweep1", 31),
        ]);
        let (_, _, options) =
            sweep_operand(&mut resolved, Some("moCompReferenceCurve_c"), Some(0.008));
        let twist = turns * std::f64::consts::TAU;
        put_sweep_twist(&mut resolved[options..], twist, *turns);
        let name = format!("Contents/Config-{slot}-ResolvedFeatures");
        source.extend(make_block(0x42, &name, &resolved));
    }
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut features = decoded.ir().design.features.iter();
    let sweep = features.find(|feature| feature.name.as_deref() == Some("Sweep1"));
    let FeatureOperation::Sweep(sweep) = &sweep.expect("sweep feature").definition.operation else {
        panic!("sweep definition")
    };
    let path = matches!(sweep.path.picks, Picks::Named(_));
    (sweep.controls.twist.clone(), path)
}

#[test]
fn the_options_of_a_sweep_state_its_twist() {
    use cadmpeg_ir::scalar::Angle;
    for turns in [0.25, 2.5] {
        let angle = Angle::new(turns * std::f64::consts::TAU).unwrap();
        let twist = Some(Twist::Angle(Dimension::Literal(angle)));
        assert_eq!(twist_of(&[turns]), (twist.clone(), true));
        assert_eq!(twist_of(&[turns, turns]), (twist, true));
    }
    assert_eq!(twist_of(&[0.25, 2.5]), (None, true));
    assert_eq!(twist_of(&[-1.5]), (None, true));
}

#[test]
fn a_sweep_that_each_configuration_stores_states_its_assumption_once() {
    use crate::loss::SldprtLossCode;
    const PREFIX: usize = 81;
    const CHILD_PREFIX: usize = 10;
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
        <Configuration Name="First" SourceIndex="0"/>
        <Configuration Name="Second" SourceIndex="1"/>
        <Feature Name="Curve1" Type="ProfileFeature" id="11"/>
        <Feature Name="Sweep1" Type="Sweep" id="31"/>
    </Keywords>"#,
    ));
    let mut resolved = resolved_feature_classes_with_ids(&[
        ("moProfileFeature_c", "Curve1", 11),
        ("moSweep_c", "Sweep1", 31),
    ]);
    let (_, record, _) = sweep_operand(&mut resolved, Some("moCompProfile_c"), Some(0.008));
    let mut extended = vec![0xff; 16];
    extended.extend(3u32.to_le_bytes());
    resolved.splice(record - PREFIX + CHILD_PREFIX..record, extended);
    for slot in 0..2 {
        let name = format!("Contents/Config-{slot}-ResolvedFeatures");
        source.extend(make_block(0x42, &name, &resolved));
    }
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = decoded.ir();
    assert_eq!(crate::test_support::native::configuration_read(ir).len(), 2);
    let mut features = ir.design.features.iter();
    let sweep = features
        .find(|feature| feature.name.as_deref() == Some("Sweep1"))
        .expect("sweep feature");
    let assumed = SldprtLossCode::FeatureSweepPathHeaderAssumed.kind();
    let named = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == assumed)
        .map(|loss| loss.entity.as_deref())
        .collect::<Vec<_>>();
    assert_eq!(named, [Some(sweep.id.as_str())]);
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
