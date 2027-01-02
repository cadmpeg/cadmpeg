// SPDX-License-Identifier: Apache-2.0
//! Integration tests for `cadmpeg-codec-idx`.

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Confidence, DecodeFailure};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::products::ProductDefinitionKind;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::ContainerKind;

use crate::loss::IdxLossCode;
use crate::test_support::{
    baseline_board_assembly_idx, decode_bytes, decode_container_only, detect_bytes,
    detect_whole_bytes, inspect_bytes,
};

fn assert_neutral_valid(ir: &cadmpeg_ir::CadIr) {
    let report = validate_neutral(ir).expect("neutral validation");
    assert!(
        report.findings.is_empty(),
        "expected zero CADIR validation findings, got: {:#?}",
        report.findings
    );
}

#[test]
fn detects_idx_documents_and_rejects_foreign_xml_and_binary_inputs() {
    let baseline = baseline_board_assembly_idx();
    assert_eq!(detect_bytes(baseline.as_bytes()).unwrap(), Confidence::High);
    assert_eq!(
        detect_whole_bytes(baseline.as_bytes()).unwrap(),
        Confidence::High
    );

    let bom_default_ns = "\u{feff}<?xml version=\"1.0\"?><EDMDDataSet xmlns=\"http://www.prostep.org/EDMD\"><Header><Version>3.0</Version></Header></EDMDDataSet>";
    assert_eq!(
        detect_bytes(bom_default_ns.as_bytes()).unwrap(),
        Confidence::High
    );

    let bare = b"<EDMDDataSet><Header><Version>4.0</Version></Header></EDMDDataSet>";
    assert_eq!(detect_bytes(bare).unwrap(), Confidence::Medium);
    assert_eq!(detect_whole_bytes(bare).unwrap(), Confidence::High);

    for foreign in [
        b"<?xml version=\"1.0\"?><Model_3dxml xmlns=\"http://www.3ds.com/xsd/3DXML\"/>".as_slice(),
        b"<?xml version=\"1.0\"?><QIFDocument xmlns=\"http://qifstandards.org/xsd/qif3\"/>",
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        b"<uos xmlns=\"http://standards.iso.org/iso/ts/10303/-3001/-ed-2/tech/xml-schema/bo_model\"/>",
        b"<ifcXML/>",
        b"PK\x03\x04\x14\x00",
        b"{\"ir_version\": 11}",
        b"",
    ] {
        assert_eq!(detect_bytes(foreign).unwrap(), Confidence::No);
        assert_eq!(detect_whole_bytes(foreign).unwrap(), Confidence::No);
        assert!(matches!(
            decode_bytes(foreign),
            Err(DecodeFailure::Codec(CodecError::WrongFormat(_)))
        ));
    }
}

#[test]
fn decodes_baseline_board_assembly_into_valid_cadir() {
    let xml = baseline_board_assembly_idx();
    let summary = inspect_bytes(xml.as_bytes()).expect("inspect succeeds");
    assert_eq!(summary.container_kind, ContainerKind::Flat);
    assert_eq!(
        summary
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "idx:v4.5"
    );

    let decoded = decode_bytes(xml.as_bytes()).expect("decode succeeds");
    let ir = decoded.ir();
    let report = decoded.report();
    assert_neutral_valid(ir);
    assert!(report.geometry_transferred());

    let source = ir.source.as_ref().expect("source meta");
    assert_eq!(
        source
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "idx:v4.5"
    );
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!("idx.creator_system"))
            .map(String::as_str),
        Some("SyntheticECAD")
    );
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!("idx.transaction_type"))
            .map(String::as_str),
        Some("SendInformation")
    );
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!("idx.solid_body_count"))
            .map(String::as_str),
        Some("3")
    );
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!(
                "idx.subtracted_cutout_count"
            ))
            .map(String::as_str),
        Some("1")
    );

    // 3 product definitions: root assembly + board + IC
    assert_eq!(ir.model.product_definitions.len(), 3);
    let root_def = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.is_root())
        .expect("root definition");
    assert_eq!(root_def.kind, Some(ProductDefinitionKind::Assembly));
    assert_eq!(root_def.occurrences.len(), 2);
    assert_eq!(
        root_def.units.as_ref().map(|u| u.length),
        Some(UnitSymbol::Mm)
    );

    // Check U1 3D occurrence transform (90 deg Z rotation + (50, 30, 1.6))
    let u1_occ = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("U1"))
        .expect("U1 occurrence");
    let rows = u1_occ.transform.expect("transform").affine_rows();
    assert_eq!(rows[0], [0.0, -1.0, 0.0, 50.0]);
    assert_eq!(rows[1], [1.0, 0.0, 0.0, 30.0]);
    assert_eq!(rows[2], [0.0, 0.0, 1.0, 1.6]);

    // 3 solid bodies: board prism with subtracted cylindrical bore (7 faces),
    // keepout prism (6 faces), IC prism (6 faces).
    assert_eq!(ir.geometry.bodies.len(), 3);
    assert!(ir.geometry.bodies.iter().all(|b| b.kind == BodyKind::Solid));
    assert_eq!(ir.geometry.faces.len(), 7 + 6 + 6);

    // The full-depth mounting hole subtracts cleanly into the host board solid,
    // clearing CutoutBooleanPending. Keepout DRC semantics remain unmodeled,
    // and NO incremental transaction loss is emitted for SendInformation.
    assert!(!report
        .losses
        .iter()
        .any(|l| IdxLossCode::CutoutBooleanPending.matches(l)));
    assert!(report
        .losses
        .iter()
        .any(|l| IdxLossCode::KeepoutSemanticsNotModeled.matches(l)));
    assert!(!report
        .losses
        .iter()
        .any(|l| IdxLossCode::IncrementalTransaction.matches(l)));
}

#[test]
fn container_only_decode_skips_body_lowering() {
    let xml = baseline_board_assembly_idx();
    let decoded = decode_container_only(xml.as_bytes()).expect("container decode");
    assert!(decoded.report().container_only());
    assert!(decoded.ir().geometry.bodies.is_empty());
    assert!(decoded.ir().model.product_definitions.is_empty());
    assert_eq!(
        decoded
            .ir()
            .source
            .as_ref()
            .expect("source")
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "idx:v4.5"
    );
}

#[test]
fn lowers_composite_curve_with_arcs_and_3pt_circle_in_inches() {
    // 2 in x 1 in board with 0.25 in rounded corner + 3-point circle hole,
    // declared in UNIT_INCH (1 in = 25.4 mm).
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<EDMDDataSet xmlns="http://www.prostep.org/EDMD/Foundation"
             xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <Header>
    <Version>3.0</Version>
    <GlobalUnitLength>UNIT_INCH</GlobalUnitLength>
    <CreatorSystem>InchECAD</CreatorSystem>
  </Header>
  <Body>
    <!-- Rounded rectangle (0,0)-(2,0)-(2,1)-(0,1) with 0.25 in fillet at (2,1) -->
    <CartesianPoint id="A"><X>0.0</X><Y>0.0</Y></CartesianPoint>
    <CartesianPoint id="B"><X>2.0</X><Y>0.0</Y></CartesianPoint>
    <CartesianPoint id="C1"><X>2.0</X><Y>0.75</Y></CartesianPoint>
    <CartesianPoint id="C2"><X>1.75</X><Y>1.0</Y></CartesianPoint>
    <CartesianPoint id="D"><X>0.0</X><Y>1.0</Y></CartesianPoint>

    <Curve id="L1" xsi:type="EDMDPolyLine">
      <Point>A</Point><Point>B</Point><Point>C1</Point>
    </Curve>
    <Curve id="ARC1" xsi:type="EDMDArc">
      <StartPoint>C1</StartPoint>
      <EndPoint>C2</EndPoint>
      <Radius><PropertyValue>0.25</PropertyValue></Radius>
      <IsCCW>true</IsCCW>
    </Curve>
    <Curve id="L2" xsi:type="EDMDPolyLine">
      <Point>C2</Point><Point>D</Point><Point>A</Point>
    </Curve>
    <Curve id="COMP" xsi:type="EDMDCompositeCurve">
      <Curve>L1</Curve>
      <Curve>ARC1</Curve>
      <Curve>L2</Curve>
    </Curve>

    <!-- 3-point circle centered at (0.5, 0.5) in with radius 0.1 in -->
    <Curve id="CIR3" xsi:type="EDMDCircle3Point">
      <Point><X>0.6</X><Y>0.5</Y></Point>
      <Point><X>0.5</X><Y>0.6</Y></Point>
      <Point><X>0.4</X><Y>0.5</Y></Point>
    </Curve>

    <CurveSet2d id="CS_ROUNDED" xsi:type="EDMDCurveSet2d">
      <LowerBound>0.0</LowerBound>
      <UpperBound>0.062</UpperBound>
      <DetailedGeometricModelElement>COMP</DetailedGeometricModelElement>
      <DetailedGeometricModelElement>CIR3</DetailedGeometricModelElement>
    </CurveSet2d>
    <ShapeElement id="SE1">
      <ShapeElementType>BoardOutline</ShapeElementType>
      <Inverted>false</Inverted>
      <DefiningShape>CS_ROUNDED</DefiningShape>
    </ShapeElement>
    <Item id="BOARD" ItemType="single" geometryType="BOARD_OUTLINE">
      <Name>RoundedInchBoard</Name>
      <Shape>SE1</Shape>
    </Item>
  </Body>
  <ProcessInstruction xsi:type="SendInformation"/>
</EDMDDataSet>"#;

    let decoded = decode_bytes(xml.as_bytes()).expect("decode inch IDX");
    let ir = decoded.ir();
    assert_neutral_valid(ir);
    assert_eq!(
        ir.source
            .as_ref()
            .expect("source")
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "idx:v3"
    );
    assert_eq!(ir.geometry.bodies.len(), 2);
    assert!(ir.geometry.bodies.iter().all(|b| b.kind == BodyKind::Solid));

    // Verify inch -> mm scaling: max X coordinate should be 2.0 * 25.4 = 50.8 mm
    let max_x = ir
        .geometry
        .points
        .iter()
        .map(|p| p.position().get().x)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!((max_x - 50.8).abs() < 1e-9, "expected 50.8 mm, got {max_x}");

    let max_z = ir
        .geometry
        .points
        .iter()
        .map(|p| p.position().get().z)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(
        (max_z - 0.062 * 25.4).abs() < 1e-9,
        "expected {} mm, got {max_z}",
        0.062 * 25.4
    );

    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.is_root())
        .expect("root");
    assert_eq!(root.units.as_ref().map(|u| u.length), Some(UnitSymbol::In));
}

#[test]
fn records_incremental_send_changes_and_request_for_information_losses() {
    let send_changes = r#"<?xml version="1.0" encoding="UTF-8"?>
<EDMDDataSet xmlns="http://www.prostep.org/EDMD/Foundation"
             xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <Header>
    <Version>4.0</Version>
    <GlobalUnitLength>UNIT_MM</GlobalUnitLength>
  </Header>
  <Body/>
  <ProcessInstruction xsi:type="SendChanges">
    <Actor><Name>MCAD Reviewer</Name></Actor>
    <Changes>
      <ModifiedItem>ITEM_U1</ModifiedItem>
      <Accept>CHG_1</Accept>
      <Reject>CHG_2</Reject>
    </Changes>
  </ProcessInstruction>
</EDMDDataSet>"#;

    let decoded = decode_bytes(send_changes.as_bytes()).expect("decode incremental");
    assert_neutral_valid(decoded.ir());
    let source = decoded.ir().source.as_ref().expect("source");
    assert_eq!(
        source
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "idx:v4"
    );
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!("idx.transaction_type"))
            .map(String::as_str),
        Some("SendChanges")
    );
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!(
                "idx.transaction_accept_count"
            ))
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!(
                "idx.transaction_reject_count"
            ))
            .map(String::as_str),
        Some("1")
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| IdxLossCode::IncrementalTransaction.matches(l)));

    let rfi = r#"<EDMDDataSet xmlns="http://www.prostep.org/EDMD/Foundation"
             xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <Header><Version>2.0</Version><GlobalUnitLength>UNIT_MM</GlobalUnitLength></Header>
  <Body/>
  <ProcessInstruction xsi:type="RequestForInformation"/>
</EDMDDataSet>"#;
    let decoded_rfi = decode_bytes(rfi.as_bytes()).expect("decode RFI");
    assert_eq!(
        decoded_rfi
            .ir()
            .source
            .as_ref()
            .expect("source")
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "idx:v2"
    );
    assert!(decoded_rfi
        .report()
        .losses
        .iter()
        .any(|l| IdxLossCode::IncrementalTransaction.matches(l)));
}

#[test]
fn handles_edge_cases_and_emits_explicit_losses() {
    // Unknown version, missing unit, inverted bounds, zero-thickness wire,
    // open contour, unsupported ellipse, external 3D model, singular transform,
    // unresolved reference, and cyclic assembly instance.
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<EDMDDataSet xmlns="http://www.prostep.org/EDMD/Foundation"
             xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <Header>
    <Version>9.9</Version>
  </Header>
  <Body>
    <!-- Inverted bounds 5.0 -> 1.0 on triangle -->
    <CurveSet2d id="CS_INV" xsi:type="EDMDCurveSet2d">
      <LowerBound>5.0</LowerBound>
      <UpperBound>1.0</UpperBound>
      <DetailedGeometricModelElement xsi:type="EDMDPolyLine" Closed="true">
        <Point><X>0</X><Y>0</Y></Point>
        <Point><X>10</X><Y>0</Y></Point>
        <Point><X>5</X><Y>10</Y></Point>
      </DetailedGeometricModelElement>
    </CurveSet2d>
    <!-- Zero thickness circle -> wire body -->
    <CurveSet2d id="CS_WIRE" xsi:type="EDMDCurveSet2d">
      <LowerBound>2.0</LowerBound>
      <UpperBound>2.0</UpperBound>
      <DetailedGeometricModelElement xsi:type="EDMDCircleCenter">
        <CenterPoint><X>0</X><Y>0</Y></CenterPoint>
        <Diameter>6.0</Diameter>
      </DetailedGeometricModelElement>
    </CurveSet2d>
    <!-- Open contour with thickness -> wire body + OpenContour loss -->
    <CurveSet2d id="CS_OPEN" xsi:type="EDMDCurveSet2d">
      <LowerBound>0.0</LowerBound>
      <UpperBound>3.0</UpperBound>
      <DetailedGeometricModelElement xsi:type="EDMDPolyLine">
        <Point><X>0</X><Y>0</Y></Point>
        <Point><X>15</X><Y>0</Y></Point>
      </DetailedGeometricModelElement>
      <DetailedGeometricModelElement xsi:type="EDMDEllipse"/>
    </CurveSet2d>
    <!-- External 3D model -->
    <GeometricModel id="M_EXT" xsi:type="EDMD3DModel">
      <FileName>connector.stp</FileName>
    </GeometricModel>

    <ShapeElement id="SE_INV"><DefiningShape>CS_INV</DefiningShape></ShapeElement>
    <ShapeElement id="SE_WIRE"><DefiningShape>CS_WIRE</DefiningShape></ShapeElement>
    <ShapeElement id="SE_OPEN"><DefiningShape>CS_OPEN</DefiningShape></ShapeElement>
    <ShapeElement id="SE_EXT"><DefiningShape>M_EXT</DefiningShape></ShapeElement>

    <Item id="A" ItemType="assembly">
      <Shape>SE_INV</Shape>
      <Shape>SE_WIRE</Shape>
      <Shape>SE_OPEN</Shape>
      <Shape>SE_EXT</Shape>
      <Shape>MISSING_SHAPE</Shape>
      <ItemInstance id="I_AB">
        <Item>B</Item>
        <Transformation TransformationType="d2">
          <xx>0.0</xx><xy>0.0</xy>
          <yx>0.0</yx><yy>0.0</yy>
          <tx>1.0</tx><ty>2.0</ty>
        </Transformation>
      </ItemInstance>
    </Item>
    <Item id="B" ItemType="assembly">
      <ItemInstance id="I_BA">
        <Item>A</Item>
      </ItemInstance>
    </Item>
  </Body>
</EDMDDataSet>"#;

    let decoded = decode_bytes(xml.as_bytes()).expect("edge-case decode succeeds");
    assert_neutral_valid(decoded.ir());

    let source = decoded.ir().source.as_ref().expect("source");
    assert_eq!(
        source
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "idx:unknown"
    );

    for expected in [
        IdxLossCode::UnknownVersion,
        IdxLossCode::UnitAssumed,
        IdxLossCode::InvertedBounds,
        IdxLossCode::ZeroThicknessProfile,
        IdxLossCode::OpenContour,
        IdxLossCode::UnsupportedGeometry,
        IdxLossCode::ExternalModelUnresolved,
        IdxLossCode::UnresolvedReference,
        IdxLossCode::InvalidTransform,
        IdxLossCode::CyclicHierarchy,
    ] {
        assert!(
            decoded.report().losses.iter().any(|l| expected.matches(l)),
            "expected loss {:?} in {:#?}",
            expected,
            decoded.report().losses
        );
    }

    let solids = decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .filter(|b| b.kind == BodyKind::Solid)
        .count();
    let wires = decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .filter(|b| b.kind == BodyKind::Wire)
        .count();
    assert_eq!(solids, 1);
    assert_eq!(wires, 2);
}

#[test]
fn rejects_malformed_utf8_and_broken_xml() {
    assert!(matches!(
        decode_bytes(b"<EDMDDataSet>\xff\xfe</EDMDDataSet>"),
        Err(DecodeFailure::Codec(CodecError::Malformed(_)))
    ));
    assert!(matches!(
        decode_bytes(b"<EDMDDataSet><Header><Version>4.5</Header></EDMDDataSet>"),
        Err(DecodeFailure::Codec(CodecError::Malformed(_)))
    ));
}

#[test]
fn survives_truncation_missing_header_and_propagates_session_limit() {
    use std::io::Cursor;

    use cadmpeg_core::decode::{InspectOptions, LimitScope};
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    use crate::IdxCodec;

    let minimal =
        b"<EDMDDataSet><Body><EDMDItem id=\"i1\" ItemType=\"single\"/></Body></EDMDDataSet>";
    let decoded = decode_bytes(minimal).expect("missing Header must still decode");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| IdxLossCode::UnitAssumed.matches(l)));

    let len = minimal.len();
    for cut in [0, 1, 16, len / 2, len - 1] {
        // discarded-value: panic-freedom sweep over truncated prefixes
        let _ = IdxCodec.inspect(
            &mut Cursor::new(&minimal[..cut]),
            &InspectOptions::default(),
        );
        // discarded-value: panic-freedom sweep over truncated prefixes
        let _ = IdxCodec.decode(&mut Cursor::new(&minimal[..cut]), &DecodeOptions::default());
    }

    let mut session_opts = DecodeOptions::default();
    session_opts.policy.limits.max_input_bytes = 0;
    let err = IdxCodec
        .decode(&mut Cursor::new(&minimal[..]), &session_opts)
        .expect_err("max_input_bytes=0 must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.scope == LimitScope::Session
    ));
}
