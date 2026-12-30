// SPDX-License-Identifier: Apache-2.0
//! Nonfinite and invalid feature-dimension decode degradation tests.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::container::make_block;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::parasolid::triangle_body;
use crate::SldprtCodec;

fn assert_native_dimensions(ir: &cadmpeg_ir::CadIr, expected: &[(&str, &str, &str)]) {
    let native = crate::test_support::native::sldprt_native(ir);
    for &(name, dimension, expression) in expected {
        let record = native
            .feature_histories
            .iter()
            .flat_map(|history| &history.features)
            .find(|feature| feature.name == name)
            .unwrap();
        assert_eq!(
            record.parameters.get(dimension).map(String::as_str),
            Some(expression)
        );
        assert!(
            ir.design.features.iter().any(|feature| feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(record.id.as_str())),
            "missing design feature for {name}"
        );
    }
}

fn decode_keywords_part(keywords: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x42, "swXmlContents/KeyWords", keywords));
    SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap()
}

#[test]
fn decode_degrades_nonfinite_feature_dimensions() {
    let decoded = decode_keywords_part(
        br#"<Keywords>
            <Extrusion Name="Extrude" Type="BossExtrude" id="1"><Dimension Name="Depth">NaNmm</Dimension></Extrusion>
            <Fillet Name="Fillet" Type="Fillet" id="2"><Dimension Name="Radius">infmm</Dimension></Fillet>
            <Shell Name="Shell" Type="Shell" id="3" Outward="false"><Dimension Name="Thickness">NaNmm</Dimension></Shell>
            <Dome Name="Dome" Type="Dome" id="4" Faces="face:1" Elliptical="false" Reverse="false"><Dimension Name="Height">infmm</Dimension></Dome>
            <Revolve Name="Revolve" Type="Revolve" id="5" AxisOrigin="0mm,0mm,0mm" AxisDirection="0,0,1" Operation="Join"><Dimension Name="Angle">NaNrad</Dimension></Revolve>
        </Keywords>"#,
    );
    assert_native_dimensions(
        decoded.ir(),
        &[
            ("Extrude", "Depth", "NaNmm"),
            ("Fillet", "Radius", "infmm"),
            ("Shell", "Thickness", "NaNmm"),
            ("Dome", "Height", "infmm"),
            ("Revolve", "Angle", "NaNrad"),
        ],
    );
}

#[test]
fn decode_degrades_nonpositive_feature_dimensions() {
    let decoded = decode_keywords_part(
        br#"<Keywords>
            <Extrusion Name="Extrude" Type="BossExtrude" id="1"><Dimension Name="Depth">0mm</Dimension></Extrusion>
            <Fillet Name="Fillet" Type="Fillet" id="2"><Dimension Name="Radius">-1mm</Dimension></Fillet>
            <Shell Name="Shell" Type="Shell" id="3" Outward="false"><Dimension Name="Thickness">0mm</Dimension></Shell>
            <Dome Name="Dome" Type="Dome" id="4" Faces="face:1" Elliptical="false" Reverse="false"><Dimension Name="Height">-2mm</Dimension></Dome>
            <Hole Name="Hole" Type="Hole" id="5"><Dimension Name="Diameter">0mm</Dimension><Dimension Name="Depth">5mm</Dimension></Hole>
            <Chamfer Name="Chamfer" Type="Chamfer" id="6"><Dimension Name="Distance">-3mm</Dimension></Chamfer>
        </Keywords>"#,
    );
    assert_native_dimensions(
        decoded.ir(),
        &[
            ("Extrude", "Depth", "0mm"),
            ("Fillet", "Radius", "-1mm"),
            ("Shell", "Thickness", "0mm"),
            ("Dome", "Height", "-2mm"),
            ("Hole", "Diameter", "0mm"),
            ("Chamfer", "Distance", "-3mm"),
        ],
    );
}

#[test]
fn decode_retains_invalid_feature_directions_and_angles_as_native() {
    let decoded = decode_keywords_part(
        br#"<Keywords>
            <Feature Name="Seed" Type="NativeSeed" id="1"/>
            <Pattern Name="Pattern" Type="LinearPattern" id="2" Seeds="1" Direction="0,0,0"><Dimension Name="Spacing">2mm</Dimension><Dimension Name="Count">2</Dimension></Pattern>
            <MoveFace Name="Move" Type="MoveFace" id="3" Faces="face:1" Mode="Translate" Direction="0,0,0"><Dimension Name="Distance">2mm</Dimension></MoveFace>
            <Chamfer Name="Chamfer" Type="Chamfer" id="4"><Dimension Name="Distance">2mm</Dimension><Dimension Name="Angle">180deg</Dimension></Chamfer>
            <Revolve Name="Revolve" Type="Revolve" id="5" AxisOrigin="0mm,0mm,0mm" AxisDirection="0,0,1" Operation="Join"><Dimension Name="Angle">-1deg</Dimension></Revolve>
            <Sweep Name="Sweep" Type="Sweep" id="6" Profile="1" Path="1" Operation="Join"><Dimension Name="Scale">inf</Dimension></Sweep>
            <Rib Name="Rib" Type="Rib" id="7" Profile="1" Direction="0,0,0" BothSides="false" Operation="Join"><Dimension Name="Thickness">2mm</Dimension></Rib>
        </Keywords>"#,
    );
    assert_native_dimensions(
        decoded.ir(),
        &[
            ("Chamfer", "Angle", "180deg"),
            ("Revolve", "Angle", "-1deg"),
            ("Sweep", "Scale", "inf"),
            ("Rib", "Thickness", "2mm"),
        ],
    );
    let native = crate::test_support::native::sldprt_native(decoded.ir());
    for name in ["Pattern", "Move", "Rib"] {
        let feature = native
            .feature_histories
            .iter()
            .flat_map(|history| &history.features)
            .find(|feature| feature.name == name)
            .unwrap();
        assert_eq!(
            feature.properties.get("Direction").map(String::as_str),
            Some("0,0,0")
        );
    }
}

fn assumed_class_notes(source: Vec<u8>) -> Vec<String> {
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let notes = decoded.report().losses.iter();
    notes
        .filter(|note| note.code.local_code() == "feature.class-assumed")
        .map(|note| note.message.clone())
        .collect()
}

#[test]
fn a_class_that_only_the_kind_or_the_dimensions_suggest_charges_a_loss() {
    use crate::test_support::history::{sldprt_with_keyword_classes, sldprt_with_keywords};

    let keywords = br#"<Keywords>
        <Feature Name="First" Type="Rib" id="1"/>
        <Feature Name="Second" Type="Rib" id="2"/>
    </Keywords>"#;
    let class = "moRib_c";
    let one = sldprt_with_keyword_classes(keywords, &[(class, "First", 1)]);
    let both = sldprt_with_keyword_classes(keywords, &[(class, "First", 1), (class, "Second", 2)]);
    let [note] = assumed_class_notes(one).try_into().unwrap();
    assert!(note.contains("Second"));
    assert!(assumed_class_notes(both).is_empty());

    let shaped = sldprt_with_keywords(
        br#"<Keywords>
        <Feature Name="Edge" Type="Local" id="1"><Dimension Name="D1">2mm</Dimension><Dimension Name="D2">45deg</Dimension></Feature>
    </Keywords>"#,
    );
    assert_eq!(assumed_class_notes(shaped).len(), 1);
}
