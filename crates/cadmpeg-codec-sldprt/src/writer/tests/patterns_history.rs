// SPDX-License-Identifier: Apache-2.0
//! Semantic writer tests.

use cadmpeg_core::serde_erase::json;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::container::make_block;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::history::resolved_feature_classes_with_ids;
use crate::test_support::history::resolved_features_payload;
use crate::test_support::history::resolved_features_payload_with_names;
use crate::test_support::history::sldprt_with_body_and_history;
use crate::test_support::history::sldprt_with_body_and_resolved_features;
use crate::test_support::native::sldprt_native;
use crate::test_support::native::update_sldprt_native;
use crate::test_support::parasolid::triangle_body;
use crate::test_support::pmi::pmi_semantic_payload_record;
use crate::SldprtCodec;

const EPS_VALUE: f64 = 1.0e-12;

fn feature<'a>(ir: &'a cadmpeg_ir::CadIr, name: &str) -> &'a cadmpeg_ir::design::feature::Feature {
    ir.design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap()
}

fn parameter<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    name: &str,
) -> &'a cadmpeg_ir::design::parameter::DesignParameter {
    ir.design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|stored| stored.as_str() == name)
        })
        .unwrap()
}

fn assert_native(
    ir: &cadmpeg_ir::CadIr,
    name: &str,
    properties: &[(&str, &str)],
    dimensions: &[(&str, &str)],
) {
    let native = sldprt_native(ir);
    let record = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features)
        .find(|record| record.name == name)
        .unwrap();
    assert_eq!(
        feature(ir, name)
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(record.id.as_str())
    );
    for &(key, value) in properties {
        assert_eq!(record.properties.get(key).map(String::as_str), Some(value));
    }
    for &(key, value) in dimensions {
        assert_eq!(record.parameters.get(key).map(String::as_str), Some(value));
    }
}

fn decoded_object_names(payload: &[u8], parent: &str) -> Vec<crate::records::FeatureInputName> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(payload, &arena, &policy)
        .expect("test context");
    crate::resolved_features::names::object_names(&ctx, payload, parent)
        .expect("compute the object names")
}

#[test]
fn decode_reads_all_pattern_forms() {
    use cadmpeg_ir::design::{
        dimension::Dimension,
        feature::FeatureOperation,
        ops::{
            body::PatternSeeds,
            shared::{PatternLayout, Spacing},
        },
        selection::{PickTarget, Picks},
    };

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <Feature Name="Seed" Type="NativeSeed" id="7"/>
            <Pattern Name="Rows" Type="LinearPattern" id="18" Seeds="7" Direction="1,0,0"><Dimension Name="Count">3</Dimension><Dimension Name="Spacing">10mm</Dimension></Pattern>
            <Pattern Name="Ring" Type="CircularPattern" id="19" Seeds="7" AxisOrigin="0mm,0mm,0mm" AxisDirection="0,0,1"><Dimension Name="Count">4</Dimension><Dimension Name="Angle">360deg</Dimension></Pattern>
            <Mirror Name="Reflect" Type="Mirror" id="20" Seeds="7" PlaneOrigin="5mm,0mm,0mm" PlaneNormal="1,0,0"/>
        </Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let seed = &feature(ir, "Seed").id;
    for name in ["Rows", "Ring", "Reflect"] {
        let FeatureOperation::Pattern(pattern) = &feature(ir, name).definition.operation else {
            panic!("pattern")
        };
        let PatternSeeds::Features { features, .. } = &pattern.seeds else {
            panic!("seeds")
        };
        assert!(
            matches!(&features.picks, Picks::Named(picks) if matches!(picks.as_slice(), [pick] if matches!(&pick.target, PickTarget::FeatureResult(id) if id == seed)))
        );
    }
    let FeatureOperation::Pattern(rows) = &feature(ir, "Rows").definition.operation else {
        panic!("rows")
    };
    assert!(
        matches!(&rows.layout, PatternLayout::Linear(layout) if matches!(&layout.first.run.spacing, Spacing::Pitch { count: Some(Dimension::Parameter(_)), pitch: Some(Dimension::Parameter(_)) }))
    );
    let FeatureOperation::Pattern(ring) = &feature(ir, "Ring").definition.operation else {
        panic!("ring")
    };
    assert!(
        matches!(&ring.layout, PatternLayout::Circular(layout) if matches!(&layout.angular.spacing, Spacing::Fit { count: Some(Dimension::Parameter(_)) }))
    );
    assert!(
        matches!(&feature(ir, "Reflect").definition.operation, FeatureOperation::Pattern(pattern) if matches!(pattern.layout, PatternLayout::Mirror(_)))
    );
    assert_native(
        ir,
        "Rows",
        &[("Seeds", "7"), ("Direction", "1,0,0")],
        &[("Count", "3"), ("Spacing", "10mm")],
    );
    assert_native(
        ir,
        "Ring",
        &[
            ("Seeds", "7"),
            ("AxisOrigin", "0mm,0mm,0mm"),
            ("AxisDirection", "0,0,1"),
        ],
        &[("Count", "4"), ("Angle", "360deg")],
    );
    assert_native(
        ir,
        "Reflect",
        &[
            ("Seeds", "7"),
            ("PlaneOrigin", "5mm,0mm,0mm"),
            ("PlaneNormal", "1,0,0"),
        ],
        &[],
    );
}

#[test]
fn decode_reads_sparse_curve_driven_pattern() {
    use cadmpeg_ir::design::{
        dimension::Dimension,
        feature::FeatureOperation,
        ops::shared::{PatternLayout, Spacing},
        parameter::ParameterValue,
    };

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Curve Pattern1" Type="CrvPattern" id="169"><Dimension Name="D3">397.6</Dimension><Dimension Name="D1">16</Dimension></Feature></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let FeatureOperation::Pattern(pattern) = &feature(ir, "Curve Pattern1").definition.operation
    else {
        panic!("pattern")
    };
    let PatternLayout::Path { run, .. } = &pattern.layout else {
        panic!("path")
    };
    let spacing = &run.spacing;
    assert!(
        matches!(spacing, Spacing::Pitch { count: Some(Dimension::Parameter(count)), pitch: Some(Dimension::Parameter(pitch)) } if count == &parameter(ir, "D1").id && pitch == &parameter(ir, "D3").id)
    );
    assert!(matches!(
        parameter(ir, "D1").value,
        Some(ParameterValue::Integer(_))
    ));
    assert_eq!(parameter(ir, "D3").value, None);
    assert_native(ir, "Curve Pattern1", &[], &[("D3", "397.6"), ("D1", "16")]);
}

#[test]
fn decode_reads_sparse_localized_linear_pattern() {
    use cadmpeg_ir::design::{
        dimension::Dimension,
        feature::FeatureOperation,
        ops::shared::{PatternLayout, Spacing},
        parameter::ParameterValue,
    };

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="MatrizL1" Type="MatrizL" id="132"><Dimension Name="D1">15</Dimension><Dimension Name="D3">2.54</Dimension></Feature></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[("moLPattern_c", "MatrizL1", 132)]),
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let FeatureOperation::Pattern(pattern) = &feature(ir, "MatrizL1").definition.operation else {
        panic!("pattern")
    };
    let PatternLayout::Linear(layout) = &pattern.layout else {
        panic!("linear")
    };
    let spacing = &layout.first.run.spacing;
    assert!(
        matches!(spacing, Spacing::Pitch { count: Some(Dimension::Parameter(count)), pitch: Some(Dimension::Parameter(pitch)) } if count == &parameter(ir, "D1").id && pitch == &parameter(ir, "D3").id)
    );
    assert!(matches!(
        parameter(ir, "D1").value,
        Some(ParameterValue::Integer(_))
    ));
    assert_eq!(parameter(ir, "D3").value, None);
    assert_native(ir, "MatrizL1", &[], &[("D1", "15"), ("D3", "2.54")]);
}

#[test]
fn decode_reads_pattern_count_pmi() {
    use cadmpeg_ir::design::parameter::ParameterValue;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="MatrizL1" Type="MatrizL" id="132"><Dimension Name="D1">15</Dimension><Dimension Name="D3">2.54</Dimension></Feature></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[("moLPattern_c", "MatrizL1", 132)]),
    ));
    source.extend(make_block(
        0x0021_0049,
        "Contents/PMISemanticDataDB",
        &pmi_semantic_payload_record(
            "D1@MatrizL1",
            "01234567-89ab-cdef-0123-456789abcdef",
            "",
            15.0,
            "<DIM>",
        ),
    ));
    source.extend(make_block(
        0x0021_004a,
        "Contents/PMISemanticDataDB",
        &pmi_semantic_payload_record(
            "D2@MatrizL1",
            "fedcba98-7654-3210-fedc-ba9876543210",
            "",
            1.0,
            "<DIM>",
        ),
    ));

    let pmi_dates: Vec<_> = crate::test_support::container::scan(&source)
        .blocks
        .iter()
        .filter(|block| block.section.name() == Some("Contents/PMISemanticDataDB"))
        .map(|block| block.type_id)
        .collect();
    assert_eq!(pmi_dates, [0x0021_0049, 0x0021_004a]);

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &(source),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = decoded.ir();
    assert_eq!(parameter(ir, "D1").value, Some(ParameterValue::Integer(15)));
    assert_eq!(parameter(ir, "D2").value, Some(ParameterValue::Integer(1)));
    let native = sldprt_native(ir);
    for (name, value) in [("D1@MatrizL1", 15.0), ("D2@MatrizL1", 1.0)] {
        assert!(native
            .pmi_dimensions
            .iter()
            .any(|record| record.cad_text == name && record.value.get() == value));
    }
}

#[test]
fn semantic_writer_retains_unresolved_native_pattern_construction() {
    use cadmpeg_ir::design::{
        feature::FeatureOperation,
        ops::body::PatternSeeds,
        ops::shared::{PatternLayout, Spacing},
        selection::Picks,
    };

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Unknown pattern" Type="Custom" id="132"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[("moLPattern_c", "Unknown pattern", 132)]),
    ));

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &(source),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let FeatureOperation::Pattern(pattern) = &feature(decoded.ir(), "Unknown pattern")
        .definition
        .operation
    else {
        panic!("pattern")
    };
    assert!(
        matches!(&pattern.layout, PatternLayout::Linear(layout) if matches!(&layout.first.run.spacing, Spacing::Pitch { count: None, pitch: None }))
    );
    assert!(
        matches!(&pattern.seeds, PatternSeeds::Features { features, .. } if matches!(features.picks, Picks::Unread))
    );
    decoded.ir_mut().design.features[0].name = Some("Renamed pattern".into());

    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features[0];
    assert_eq!(native.name, "Renamed pattern");
    assert!(!native.properties.contains_key("Seeds"));
    assert!(!native.properties.contains_key("Direction"));
    assert!(!native.parameters.contains_key("Count"));
    assert!(!native.parameters.contains_key("Spacing"));
    assert!(
        matches!(&feature(regenerated.ir(), "Renamed pattern").definition.operation, FeatureOperation::Pattern(pattern) if matches!(&pattern.layout, PatternLayout::Linear(_)))
    );
}

#[test]
fn decode_reads_generic_pattern_type() {
    use cadmpeg_ir::design::{
        dimension::Dimension,
        feature::FeatureOperation,
        ops::shared::{PatternLayout, Spacing},
    };

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Seed" Type="NativeSeed" id="61"/><Pattern Name="Rows" Type="CustomPattern" id="62" PatternType="Linear" Seeds="61" Direction="1,0,0"><Dimension Name="Count">2</Dimension><Dimension Name="Spacing">4mm</Dimension></Pattern></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let FeatureOperation::Pattern(pattern) = &feature(ir, "Rows").definition.operation else {
        panic!("pattern")
    };
    assert!(
        matches!(&pattern.layout, PatternLayout::Linear(layout) if matches!(&layout.first.run.spacing, Spacing::Pitch { count: Some(Dimension::Parameter(count)), pitch: Some(Dimension::Parameter(pitch)) } if count == &parameter(ir, "Count").id && pitch == &parameter(ir, "Spacing").id))
    );
    assert_native(
        ir,
        "Rows",
        &[
            ("PatternType", "Linear"),
            ("Seeds", "61"),
            ("Direction", "1,0,0"),
        ],
        &[("Count", "2"), ("Spacing", "4mm")],
    );
}

#[test]
fn decode_reads_typed_sweep() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <Sketch Name="ProfileA" Type="Sketch" id="21"/>
            <Sketch Name="Path" Type="Sketch" id="22"/>
            <Sketch Name="ProfileB" Type="Sketch" id="23"/>
            <Sweep Name="Pipe" Type="Sweep" id="24" Profile="21" Path="22" Operation="NewBody"><Dimension Name="Scale">1.5</Dimension><Dimension Name="Twist">90deg</Dimension></Sweep>
        </Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let ir = decoded.ir();
    assert!(matches!(
        feature(ir, "Pipe").definition.operation,
        cadmpeg_ir::design::feature::FeatureOperation::Sweep(_)
    ));
    assert_native(
        ir,
        "Pipe",
        &[("Profile", "21"), ("Path", "22"), ("Operation", "NewBody")],
        &[("Scale", "1.5"), ("Twist", "90deg")],
    );
}

#[test]
fn decode_reads_sparse_surface_sweep() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Surface-Sweep1" Type="Surface-Sweep" id="137"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[("moSweep_c", "Surface-Sweep1", 137)]),
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    assert!(matches!(
        feature(decoded.ir(), "Surface-Sweep1").definition.operation,
        cadmpeg_ir::design::feature::FeatureOperation::Sweep(_)
    ));
    assert_native(decoded.ir(), "Surface-Sweep1", &[], &[]);
}

#[test]
fn semantic_writer_retains_native_solid_sweep_with_unresolved_operation() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Operacion1" Type="Personalizado" id="137"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[("moSweep_c", "Operacion1", 137)]),
    ));

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &(source),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    feature(decoded.ir(), "Operacion1");
    decoded.ir_mut().design.features[0].name = Some("Renamed sweep".into());
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    assert!(matches!(
        feature(regenerated.ir(), "Renamed sweep")
            .definition
            .operation,
        cadmpeg_ir::design::feature::FeatureOperation::Sweep(_)
    ));
    assert_native(regenerated.ir(), "Renamed sweep", &[], &[]);
}

#[test]
fn decode_reads_typed_loft() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <Sketch Name="SectionA" Type="Sketch" id="31"/>
            <Sketch Name="SectionB" Type="Sketch" id="32"/>
            <Sketch Name="SectionC" Type="Sketch" id="33"/>
            <Sketch Name="GuideA" Type="Sketch" id="34"/>
            <Sketch Name="GuideB" Type="Sketch" id="36"/>
            <Loft Name="Transition" Type="Loft" id="35" Profiles="31,32,33" Guides="34" Operation="NewBody" Closed="false"/>
        </Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let ir = decoded.ir();
    assert!(matches!(
        feature(ir, "Transition").definition.operation,
        cadmpeg_ir::design::feature::FeatureOperation::Loft(_)
    ));
    assert_native(
        ir,
        "Transition",
        &[
            ("Profiles", "31,32,33"),
            ("Guides", "34"),
            ("Operation", "NewBody"),
            ("Closed", "false"),
        ],
        &[],
    );
}

#[test]
fn semantic_writer_retains_unresolved_native_loft_construction() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Loft Name="Unknown loft" Type="Custom" id="151"/></Keywords>"#,
    ));

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &(source),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    feature(decoded.ir(), "Unknown loft");
    decoded.ir_mut().design.features[0].name = Some("Renamed loft".into());
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    assert!(matches!(
        feature(regenerated.ir(), "Renamed loft")
            .definition
            .operation,
        cadmpeg_ir::design::feature::FeatureOperation::Loft(_)
    ));
}

#[test]
fn decode_reads_boundary_boss_as_loft() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <Sketch Name="SectionA" Type="Sketch" id="41"/>
            <Sketch Name="SectionB" Type="Sketch" id="42"/>
            <Boundary Name="Blend" Type="BoundaryBoss" id="43" Profiles="41,42"/>
            <Boundary Name="Pocket" Type="BoundaryCut" id="44" Profiles="41,42"/>
        </Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let ir = decoded.ir();
    for name in ["Blend", "Pocket"] {
        assert!(matches!(
            feature(ir, name).definition.operation,
            cadmpeg_ir::design::feature::FeatureOperation::Loft(_)
        ));
        assert_native(ir, name, &[("Profiles", "41,42")], &[]);
    }
}

#[test]
fn semantic_writer_retains_partial_native_rib_construction() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Rib Name="Unknown web" Type="Rib" id="42" Direction="0,1,0"><Dimension Name="Thickness">NaNmm</Dimension><Dimension Name="Draft">NaNrad</Dimension></Rib></Keywords>"#,
    ));

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &(source),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    assert!(matches!(
        feature(decoded.ir(), "Unknown web").definition.operation,
        cadmpeg_ir::design::feature::FeatureOperation::Rib(_)
    ));
    decoded.ir_mut().design.features[0].name = Some("Renamed web".into());
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features[0];
    assert_eq!(native.name, "Renamed web");
    assert_eq!(native.properties["Direction"], "0,1,0");
    assert!(!native.properties.contains_key("Profile"));
    assert!(!native.properties.contains_key("BothSides"));
    assert!(!native.properties.contains_key("Operation"));
    assert_eq!(native.parameters["Thickness"], "NaNmm");
    assert_eq!(native.parameters["Draft"], "NaNrad");
}

#[test]
fn decode_reads_typed_rib() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Sketch Name="RibProfile" Type="Sketch" id="41"/><Rib Name="Web" Type="Rib" id="42" Profile="41" Direction="0,1,0" BothSides="false" Operation="Join"><Dimension Name="Thickness">2mm</Dimension><Dimension Name="Draft">5deg</Dimension></Rib></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let ir = decoded.ir();
    assert!(matches!(
        feature(ir, "Web").definition.operation,
        cadmpeg_ir::design::feature::FeatureOperation::Rib(_)
    ));
    assert_native(
        ir,
        "Web",
        &[
            ("Profile", "41"),
            ("Direction", "0,1,0"),
            ("BothSides", "false"),
            ("Operation", "Join"),
        ],
        &[("Thickness", "2mm"), ("Draft", "5deg")],
    );
}

#[test]
fn semantic_writer_preserves_parametric_history() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body_and_history(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let moved = decoded.ir_mut().geometry.points[0].position().get();
    decoded.ir_mut().geometry.points[0].set_position(
        cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x,
            moved.y,
            moved.z + 1.0,
        ))
        .expect("a finite position is a point"),
    );
    update_sldprt_native(&mut decoded.ir_mut(), |native| {
        native.feature_histories[0].features[0]
            .parameters
            .insert(cadmpeg_core::nonblank_literal!("Depth"), "15mm".into());
    });

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();

    let native = sldprt_native(regenerated.ir());
    let history = &native.feature_histories[0];
    assert_eq!(history.part_name.as_deref(), Some("Bracket"));
    assert_eq!(history.configurations[0].name, "Default");
    assert_eq!(history.configurations[0].material.as_deref(), Some("Steel"));
    assert_eq!(history.features.len(), 2);
    assert_eq!(history.features[0].kind, "BossExtrude");
    assert_eq!(history.features[0].parameters["Depth"], "15mm");
    assert_eq!(
        history.features[1].parent_source_id(),
        crate::records::FeatureSource::from_value(7)
    );
}

#[test]
fn semantic_writer_applies_design_edits_beside_geometry_edits() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &sldprt_with_body_and_history(&triangle_body()),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    {
        let mut ir_edit = decoded.ir_mut();
        let moved = ir_edit.geometry.points[0].position().get();
        ir_edit.geometry.points[0].set_position(
            cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
                moved.x,
                moved.y,
                moved.z + 1.0,
            ))
            .expect("a finite position is a point"),
        );
    }

    crate::test_support::set_dimension(
        &mut decoded.ir_mut(),
        "Depth",
        18.0,
        cadmpeg_ir::design::units::UnitSymbol::Mm,
    );
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());

    assert_eq!(
        sldprt_native(regenerated.ir()).feature_histories[0].features[0].parameters["Depth"],
        "18mm"
    );
    assert!(
        matches!(parameter(regenerated.ir(), "Depth").value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - 18.0).abs() < EPS_VALUE)
    );
}

#[test]
fn semantic_writer_accepts_matching_resolved_feature_edits() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Extrusion Name="Boss-Extrude1" Type="BossExtrude"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_features_payload(&[0]),
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &source,
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    {
        let mut ir_edit = decoded.ir_mut();
        update_sldprt_native(&mut ir_edit, |native| {
            native.feature_histories[0].part_name = Some("Edited".into());
            let scalar = &mut native.feature_input_lanes[0].scalars[0];
            scalar.value =
                Some(cadmpeg_ir::scalar::FiniteReal::new(0.05).expect("finite test scalar"));
            let offset = usize::try_from(scalar.offset).unwrap();
            native.feature_input_lanes[0].native_payload[offset..offset + 8]
                .copy_from_slice(&0.05f64.to_le_bytes());
        });
    }

    crate::test_support::set_dimension(
        &mut decoded.ir_mut(),
        "D1",
        50.0,
        cadmpeg_ir::design::units::UnitSymbol::Mm,
    );
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    assert!(
        matches!(parameter(regenerated.ir(), "D1").value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - 50.0).abs() < EPS_VALUE)
    );
}

#[test]
fn semantic_writer_patches_resolved_feature_sketch_types() {
    use crate::records::{FeatureInputClassRole, SketchInputKind};

    assert_eq!(
        serde_json::from_str::<SketchInputKind>(r#""curve""#).unwrap(),
        SketchInputKind::LineOrCircle
    );
    assert_eq!(
        json::to_string(&SketchInputKind::LineOrCircle).unwrap(),
        r#""line_or_circle""#
    );

    let source = sldprt_with_body_and_resolved_features(&triangle_body(), &[0, 1, 2, 3, 9]);
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let native = sldprt_native(decoded.ir());
    assert_eq!(native.feature_input_lanes.len(), 1);
    let lane = &native.feature_input_lanes[0];
    assert_eq!(lane.configuration.as_deref(), Some("0"));
    assert_eq!(
        lane.classes
            .iter()
            .map(|class| class.name.as_str())
            .collect::<Vec<_>>(),
        [
            "sgPointHandle",
            "sgLineHandle",
            "sgArcHandle",
            "sgPntPntDist"
        ]
    );
    assert!(lane.classes[..3]
        .iter()
        .all(|class| class.role() == FeatureInputClassRole::SketchEntity));
    assert_eq!(
        lane.classes[3].role(),
        FeatureInputClassRole::SketchConstraint
    );
    assert_eq!(
        lane.names
            .iter()
            .map(|name| name.value.as_str())
            .collect::<Vec<_>>(),
        ["Sketch1", "Boss-Extrude1", "D1"]
    );
    assert_eq!(lane.scalars.len(), 1);
    assert_eq!(lane.scalars[0].name, lane.names[2].id);
    assert_eq!(lane.scalars[0].value.unwrap().get(), 0.025);
    assert_eq!(lane.scalars[0].object_id, Some(1));
    assert_eq!(lane.scalars[0].entity_indices(), [0, 2]);
    assert_eq!(lane.references.len(), 2);
    assert_eq!(lane.references[0].object_index, 0);
    assert_eq!(lane.references[1].object_index, 2);
    assert!(lane
        .references
        .iter()
        .all(|reference| reference.kind == crate::records::FeatureInputOperandKind::D6));
    assert_eq!(lane.scalars[0].operands.len(), 2);
    assert_eq!(lane.scalars[0].operands[0].entity_index, 0);
    assert_eq!(lane.scalars[0].operands[1].entity_index, 2);
    assert_eq!(
        lane.scalars[0].operands[0].reference_ref,
        lane.references[0].id
    );
    assert_eq!(
        lane.scalars[0].operands[1].reference_ref,
        lane.references[1].id
    );
    assert!(lane.scalars[0]
        .operands
        .iter()
        .all(|operand| operand.kind == crate::records::FeatureInputOperandKind::D6));
    assert_eq!(lane.relation_bindings.len(), 1);
    assert_eq!(
        lane.relation_bindings[0].family,
        crate::records::FeatureInputRelationFamily::PointPointDistance
    );
    assert_eq!(lane.relation_bindings[0].class_ref, lane.classes[3].id);
    assert_eq!(lane.relation_bindings[0].scalar_ref, lane.scalars[0].id);
    assert_eq!(lane.relation_bindings[0].feature_ref, None);
    assert_eq!(
        lane.scalars[0].role,
        crate::records::FeatureInputScalarRole::Driving
    );
    assert!(
        lane.classes
            .iter()
            .enumerate()
            .all(|(ordinal, class)| class.ordinal
                == u32::try_from(ordinal).expect("ordinal fits u32"))
    );
    assert!(lane
        .sketch_entities
        .windows(2)
        .all(|entities| entities[0].offset() < entities[1].offset()));
    assert!(lane
        .sketch_entities
        .iter()
        .enumerate()
        .all(|(ordinal, entity)| entity.ordinal()
            == u32::try_from(ordinal).expect("ordinal fits u32")));
    assert!(lane
        .sketch_entities
        .iter()
        .enumerate()
        .all(|(ordinal, entity)| entity.local_id()
            == Some(u32::try_from(ordinal).expect("ordinal fits u32") + 1)));
    assert!(lane
        .sketch_entities
        .iter()
        .enumerate()
        .all(
            |(ordinal, entity)| entity.state_value.map(cadmpeg_ir::scalar::FiniteReal::get)
                == Some(
                    cadmpeg_core::convert::f64_from_index(ordinal).expect("ordinal is exact") + 1.0
                )
        ));
    let by_ordinal = |ordinal| {
        lane.sketch_entities
            .iter()
            .find(|entity| entity.ordinal() == ordinal)
            .unwrap()
    };
    assert_eq!(by_ordinal(0).kind(), SketchInputKind::Point);
    assert_eq!(
        by_ordinal(1).kind(),
        SketchInputKind::Relation(crate::records::SketchRelationKind::Distance)
    );
    assert_eq!(
        by_ordinal(2).kind(),
        SketchInputKind::Relation(crate::records::SketchRelationKind::Angle)
    );
    assert_eq!(
        by_ordinal(3).kind(),
        SketchInputKind::Relation(crate::records::SketchRelationKind::Radius)
    );
    assert_eq!(
        by_ordinal(4).kind(),
        SketchInputKind::Relation(crate::records::SketchRelationKind::Coincident)
    );
    update_sldprt_native(&mut decoded.ir_mut(), |native| {
        let entity = native.feature_input_lanes[0]
            .sketch_entities
            .iter_mut()
            .find(|entity| entity.ordinal() == 1)
            .unwrap();
        entity.reclassify(SketchInputKind::from_native_code(5));
        entity.state_value = cadmpeg_ir::scalar::FiniteReal::new(12.5);
    });

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let scan = crate::test_support::container::scan(&encoded);
    assert_eq!(
        scan.blocks
            .iter()
            .filter(|block| block.section.name() == Some("Contents/Config-0-ResolvedFeatures"))
            .count(),
        1
    );
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let entity = &sldprt_native(regenerated.ir()).feature_input_lanes[0].sketch_entities[1];
    assert_eq!(
        entity.kind(),
        SketchInputKind::Relation(crate::records::SketchRelationKind::Vertical)
    );
    assert_eq!(
        entity.state_value.map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(12.5)
    );
    assert_eq!(
        sldprt_native(regenerated.ir()).feature_input_lanes[0]
            .sketch_entities
            .iter()
            .find(|entity| entity.ordinal() == 1)
            .unwrap()
            .kind(),
        SketchInputKind::Relation(crate::records::SketchRelationKind::Vertical)
    );
}

#[test]
fn semantic_writer_patch_declines_edited_feature_input_class_index() {
    let source = sldprt_with_body_and_resolved_features(&triangle_body(), &[0]);
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    update_sldprt_native(&mut decoded.ir_mut(), |native| {
        native.feature_input_lanes[0].classes[0].name = "sgOtherHandle".into();
    });
    assert!(crate::resolved_features::validate::validate_native(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::codec::Codec::native_token(&crate::SldprtCodec),
        decoded.ir()
    )
    .unwrap()
    .iter()
    .any(|finding| finding.message.contains("class index does not match")));

    let error =
        crate::test_support::plan_inherited_write_declined(decoded.ir(), decoded.source_fidelity());
    assert!(error.contains("class index does not match"));
}

#[test]
fn semantic_writer_rewrites_feature_input_name_values() {
    let source = sldprt_with_body_and_resolved_features(&triangle_body(), &[0]);
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let native = sldprt_native(decoded.ir());
    let lane = &native.feature_input_lanes[0];
    let scalars = lane.scalars.len();
    let rename = crate::writer::patch::FeatureInputRename {
        lane: lane.id.clone(),
        name_index: 1,
        value: cadmpeg_core::nonblank_literal!("Depth"),
    };

    let payload = crate::writer::resolved_feature_payload(
        lane,
        &native.feature_histories,
        &[],
        std::slice::from_ref(&rename),
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::units::Tolerances::default().linear,
    )
    .unwrap();

    let written = decoded_object_names(&payload, &lane.id);
    assert_eq!(written[1].value, "Depth");
    assert_eq!(written[0].value, lane.names[0].value);
    assert_eq!(written[2].value, lane.names[2].value);
    assert_eq!(
        crate::resolved_features::scalars::named_scalars(&payload, &lane.id, &written)
            .unwrap()
            .len(),
        scalars
    );
}

#[test]
fn semantic_writer_refuses_a_feature_input_name_value_that_disagrees_with_its_payload() {
    let source = sldprt_with_body_and_resolved_features(&triangle_body(), &[0]);
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let native = sldprt_native(decoded.ir());
    let mut lane = native.feature_input_lanes[0].clone();
    lane.names[1].value = "Depth".into();

    let error = crate::writer::resolved_feature_payload(
        &lane,
        &native.feature_histories,
        &[],
        &[],
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::units::Tolerances::default().linear,
    )
    .unwrap_err();

    assert!(
        error
            .to_string()
            .contains("name value does not match its native payload"),
        "{error}"
    );
}

#[test]
fn semantic_writer_patch_declines_edited_feature_input_scalar_index() {
    let source = sldprt_with_body_and_resolved_features(&triangle_body(), &[0]);
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    update_sldprt_native(&mut decoded.ir_mut(), |native| {
        native.feature_input_lanes[0].scalars[0].value =
            Some(cadmpeg_ir::scalar::FiniteReal::new(0.050).expect("finite test scalar"));
    });
    assert!(crate::resolved_features::validate::validate_native(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::codec::Codec::native_token(&crate::SldprtCodec),
        decoded.ir()
    )
    .unwrap()
    .iter()
    .any(|finding| finding.message.contains("scalar index does not match")));

    let error =
        crate::test_support::plan_inherited_write_declined(decoded.ir(), decoded.source_fidelity());
    assert!(error.contains("scalar index does not match"));
}

#[test]
fn semantic_writer_updates_linked_resolved_feature_scalar() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Extrusion Name="Boss-Extrude1" Type="BossExtrude"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_features_payload(&[0]),
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &source,
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    crate::test_support::set_dimension(
        &mut decoded.ir_mut(),
        "D1",
        50.0,
        cadmpeg_ir::design::units::UnitSymbol::Mm,
    );
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let parameter = parameter(regenerated.ir(), "D1");
    assert!(
        matches!(parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - 50.0).abs() < EPS_VALUE)
    );
    let native = sldprt_native(regenerated.ir());
    assert!(native
        .feature_input_lanes
        .iter()
        .flat_map(|lane| &lane.scalars)
        .any(|scalar| scalar.value.unwrap().get() == 0.05));
}

#[test]
fn semantic_writer_types_resolved_relation_scalar() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Sketch Name="Sketch1" Type="ProfileFeature"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_features_payload_with_names(&[0], &["Sketch1", "D1"]),
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &source,
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    crate::test_support::set_dimension(
        &mut decoded.ir_mut(),
        "D1",
        500.0,
        cadmpeg_ir::design::units::UnitSymbol::Mm,
    );
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let parameter = parameter(regenerated.ir(), "D1");
    assert!(
        matches!(parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - 500.0).abs() < EPS_VALUE)
    );
    let native = sldprt_native(regenerated.ir());
    assert!(native
        .feature_input_lanes
        .iter()
        .flat_map(|lane| &lane.scalars)
        .any(|scalar| scalar.value.unwrap().get() == 0.5));
}

mod renames;
