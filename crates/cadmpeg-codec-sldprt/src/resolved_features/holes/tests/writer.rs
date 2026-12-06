// SPDX-License-Identifier: Apache-2.0
//! Hole construction and placement semantic-writer round-trips.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::dressup::{Hole, HoleHead, HolePositions, HoleShape};
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::parameter::{ParameterOwner, ParameterValue};

use crate::test_support::container::make_block;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::native::sldprt_native;
use crate::test_support::parasolid::triangle_body;
use crate::SldprtCodec;

const EPS_VALUE: f64 = 1.0e-12;

fn feature<'a>(ir: &'a cadmpeg_ir::CadIr, name: &str) -> &'a Feature {
    ir.design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap()
}

fn hole<'a>(ir: &'a cadmpeg_ir::CadIr, name: &str) -> &'a Hole {
    let FeatureOperation::Hole(hole) = &feature(ir, name).definition.operation else {
        panic!("hole")
    };
    hole
}

fn parameter(
    ir: &cadmpeg_ir::CadIr,
    owner: &str,
    name: &str,
    value: f64,
) -> cadmpeg_ir::design::ids::ParameterId {
    let owner = &feature(ir, owner).id;
    let parameter = ir
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter.owner.as_ref() == Some(&ParameterOwner::Feature(owner.clone()))
                && parameter
                    .name
                    .as_ref()
                    .is_some_and(|actual| actual.as_str() == name)
        })
        .unwrap();
    assert!(
        matches!(parameter.value, Some(ParameterValue::Number(actual)) if (actual.get() - value).abs() < EPS_VALUE),
        "{parameter:?}"
    );
    parameter.id.clone()
}

#[test]
fn decode_reads_typed_simple_blind_hole() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Hole Name="Drill" Type="Hole" id="15"><Dimension Name="Diameter">0.25in</Dimension><Dimension Name="Depth">12mm</Dimension></Hole></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let drill = hole(ir, "Drill");
    let HoleShape::Bore(bore) = &drill.shape else {
        panic!("bore")
    };
    assert_eq!(
        bore.diameter,
        Some(Dimension::Parameter(parameter(
            ir, "Drill", "Diameter", 6.35
        )))
    );
    assert_eq!(
        drill.extent,
        Some(Limit::Amount(Dimension::Parameter(parameter(
            ir, "Drill", "Depth", 12.0
        ))))
    );
    assert!(drill.start.is_none());
    assert!(
        matches!(&drill.positions, HolePositions::Points { points, .. } if matches!(points.picks, cadmpeg_ir::design::selection::Picks::Unread))
    );
}

#[test]
fn semantic_writer_retains_partial_native_hole_construction() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <Hole Name="Unknown diameter" Type="Hole" id="61" EndCondition="ThroughAll"><Dimension Name="Diameter">NaNmm</Dimension></Hole>
            <Hole Name="Partial counterbore" Type="Hole" id="62" EndCondition="ThroughAll"><Dimension Name="Diameter">6mm</Dimension><Dimension Name="CounterboreDiameter">10mm</Dimension><Dimension Name="CounterboreDepth">NaNmm</Dimension></Hole>
            <Hole Name="Conflicting entry" Type="Hole" id="63" EndCondition="Future" Position="invalid" Direction="0,0,0"><Dimension Name="Diameter">5mm</Dimension><Dimension Name="CounterboreDiameter">11mm</Dimension><Dimension Name="CounterboreDepth">3mm</Dimension><Dimension Name="CountersinkDiameter">9mm</Dimension><Dimension Name="CountersinkAngle">82deg</Dimension></Hole>
        </Keywords>"#,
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
    let unknown = hole(decoded.ir(), "Unknown diameter");
    assert_eq!(unknown.extent, Some(Limit::ThroughAll));
    assert!(matches!(&unknown.shape, HoleShape::Bore(bore) if bore.diameter.is_none()));
    let partial = hole(decoded.ir(), "Partial counterbore");
    assert_eq!(partial.extent, Some(Limit::ThroughAll));
    let HoleShape::Bore(bore) = &partial.shape else {
        panic!("bore")
    };
    assert_eq!(
        bore.diameter,
        Some(Dimension::Parameter(parameter(
            decoded.ir(),
            "Partial counterbore",
            "Diameter",
            6.0
        )))
    );
    assert!(
        matches!(&bore.head, Some(HoleHead::Counterbore { diameter: Some(Dimension::Parameter(id)), depth: None }) if *id == parameter(decoded.ir(), "Partial counterbore", "CounterboreDiameter", 10.0))
    );
    let conflict = hole(decoded.ir(), "Conflicting entry");
    assert_eq!(conflict.extent, None);
    assert!(
        matches!(&conflict.shape, HoleShape::Bore(bore) if bore.head.is_none() && bore.diameter == Some(Dimension::Parameter(parameter(decoded.ir(), "Conflicting entry", "Diameter", 5.0))))
    );

    for (index, feature) in decoded.ir_mut().design.features.iter_mut().enumerate() {
        feature.name = Some(format!("Renamed hole {}", index + 1));
    }
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features;
    assert_eq!(native[0].parameters["Diameter"], "NaNmm");
    assert_eq!(native[1].parameters["CounterboreDepth"], "NaNmm");
    assert_eq!(native[2].properties["EndCondition"], "Future");
    assert_eq!(native[2].properties["Position"], "invalid");
    assert_eq!(native[2].properties["Direction"], "0,0,0");
    assert_eq!(native[2].parameters["CounterboreDiameter"], "11mm");
    assert_eq!(native[2].parameters["CountersinkDiameter"], "9mm");
}

#[test]
fn decode_reads_hole_placement() {
    use cadmpeg_ir::math::{Point3, Vector3};

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Hole Name="Placed" Type="Hole" id="28" Face="face:12" Position="1mm,2mm,3mm" Direction="0,0,-1" EndCondition="Blind"><Dimension Name="Diameter">6mm</Dimension><Dimension Name="Depth">10mm</Dimension></Hole></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let placed = hole(ir, "Placed");
    let cadmpeg_ir::design::selection::Picks::Named(faces) = &placed.start.as_ref().unwrap().picks
    else {
        panic!("start face")
    };
    assert!(
        matches!(&faces.as_slice()[0].native.as_ref().unwrap().value, cadmpeg_ir::design::names::NativeNameValue::Text(name) if name.as_str() == "face:12")
    );
    let HolePositions::Placed(positions) = &placed.positions else {
        panic!("placed")
    };
    assert_eq!(
        positions[0].resolved.unwrap().get(),
        Point3::new(1.0, 2.0, 3.0)
    );
    assert_eq!(
        Vector3::from(placed.direction.as_ref().unwrap().resolved.unwrap()),
        Vector3::new(0.0, 0.0, -1.0)
    );
    assert_eq!(
        placed.extent,
        Some(Limit::Amount(Dimension::Parameter(parameter(
            ir, "Placed", "Depth", 10.0
        ))))
    );
}

#[test]
fn decode_reads_counterbore_and_countersink_holes() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <Hole Name="Counterbore" Type="Hole" id="51" EndCondition="Blind"><Dimension Name="Diameter">6mm</Dimension><Dimension Name="Depth">20mm</Dimension><Dimension Name="CounterboreDiameter">10mm</Dimension><Dimension Name="CounterboreDepth">4mm</Dimension></Hole>
            <Hole Name="Countersink" Type="Hole" id="52" EndCondition="ThroughAll"><Dimension Name="Diameter">5mm</Dimension><Dimension Name="CountersinkDiameter">9mm</Dimension><Dimension Name="CountersinkAngle">82deg</Dimension></Hole>
        </Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let counterbore = hole(ir, "Counterbore");
    assert_eq!(
        counterbore.extent,
        Some(Limit::Amount(Dimension::Parameter(parameter(
            ir,
            "Counterbore",
            "Depth",
            20.0
        ))))
    );
    let HoleShape::Bore(bore) = &counterbore.shape else {
        panic!("bore")
    };
    assert!(
        matches!(&bore.head, Some(HoleHead::Counterbore { diameter: Some(Dimension::Parameter(diameter)), depth: Some(Dimension::Parameter(depth)) })
        if *diameter == parameter(ir, "Counterbore", "CounterboreDiameter", 10.0) && *depth == parameter(ir, "Counterbore", "CounterboreDepth", 4.0))
    );
    let countersink = hole(ir, "Countersink");
    assert_eq!(countersink.extent, Some(Limit::ThroughAll));
    let HoleShape::Bore(bore) = &countersink.shape else {
        panic!("bore")
    };
    assert!(
        matches!(&bore.head, Some(HoleHead::Countersink(cone)) if cone.diameter == Some(Dimension::Parameter(parameter(ir, "Countersink", "CountersinkDiameter", 9.0))) && cone.angle == Some(Dimension::Parameter(parameter(ir, "Countersink", "CountersinkAngle", 82f64.to_radians()))))
    );
}
