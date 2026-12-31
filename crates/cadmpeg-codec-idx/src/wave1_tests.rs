// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests for Wave 302 IDX features:
//! exact B-rep through-cutout/hole subtraction, major negative-radius arcs,
//! bottom-side `d2` reflection transforms, `EDMDEllipse` / `EDMDBSplineCurve`,
//! `LAYER_STACKUP` / `BEND_AREA` metadata, structured `SendChanges` metadata,
//! and honest fallback losses.

use std::f64::consts::{FRAC_PI_2, PI};

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::topology::{BodyKind, FaceLoops};

use crate::cutouts::{resolve_arc, signed_loop_area, ResolvedArc, Seg2d};
use crate::loss::IdxLossCode;
use crate::test_support::decode_bytes;
use crate::xml::Point2Mm;

fn assert_valid(ir: &cadmpeg_ir::CadIr) {
    let report = validate_neutral(ir).expect("neutral validation");
    assert!(
        report.findings.is_empty(),
        "expected zero CADIR validation findings, got: {:#?}",
        report.findings
    );
}

fn body_attr_str<'a>(ir: &'a cadmpeg_ir::CadIr, body_idx: usize, key: &str) -> Option<&'a str> {
    let target = AttributeTarget::Body(ir.geometry.bodies[body_idx].id.clone());
    ir.model.attributes.iter().find_map(|attr| {
        if attr.name == key && attr.target.entity == target {
            match attr.values.first()?.as_ref()? {
                AttributeValue::String(s) => Some(s.as_str()),
                _ => None,
            }
        } else {
            None
        }
    })
}

fn def_attr_str<'a>(ir: &'a cadmpeg_ir::CadIr, def_idx: usize, key: &str) -> Option<&'a str> {
    let target =
        AttributeTarget::ProductDefinition(ir.model.product_definitions[def_idx].id.clone());
    ir.model.attributes.iter().find_map(|attr| {
        if attr.name == key && attr.target.entity == target {
            match attr.values.first()?.as_ref()? {
                AttributeValue::String(s) => Some(s.as_str()),
                _ => None,
            }
        } else {
            None
        }
    })
}

fn def_attr_float(ir: &cadmpeg_ir::CadIr, def_idx: usize, key: &str) -> Option<f64> {
    let target =
        AttributeTarget::ProductDefinition(ir.model.product_definitions[def_idx].id.clone());
    ir.model.attributes.iter().find_map(|attr| {
        if attr.name == key && attr.target.entity == target {
            match attr.values.first()?.as_ref()? {
                AttributeValue::Float(v) => Some(v.get()),
                _ => None,
            }
        } else {
            None
        }
    })
}

#[test]
fn subtracts_rect_major_arc_and_multiple_through_holes_with_exact_volume() {
    // Board: 100 x 60 mm, thickness 2.0 mm -> gross area 6000 mm^2.
    // Subtracted features (all full depth 0.0..2.0 mm, strictly disjoint & inside):
    // 1. Rectangular cutout: (10, 10)-(25, 20) -> 15 x 10 = 150 mm^2.
    // 2. Keyhole cutout using negative-radius (>180 deg) major EDMDArc:
    //    Start (50, 25), End (45, 30), Radius -5.0, IsCCW=true ->
    //    center (50, 30), r=5, CCW sweep 270 deg (3*PI/2).
    //    Closed with L1: (45, 30)->(50, 30) and L2: (50, 30)->(50, 25).
    //    Exact area = 3/4 * PI * 25.
    // 3. Plated through-hole circle at (80, 15), d=6.0 -> area = PI * 9.
    // 4. Non-plated through-hole circle at (80, 45), d=4.0 -> area = PI * 4.
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<foundation:EDMDDataSet
    xmlns:foundation="http://www.prostep.org/EDMD/Foundation"
    xmlns:pdm="http://www.prostep.org/EDMD/PDM"
    xmlns:d2="http://www.prostep.org/EDMD/D2"
    xmlns:property="http://www.prostep.org/EDMD/Property"
    xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <foundation:Header>
    <foundation:Version>4.5</foundation:Version>
    <foundation:GlobalUnitLength>UNIT_MM</foundation:GlobalUnitLength>
  </foundation:Header>
  <foundation:Body>
    <d2:CurveSet2d id="CS_BOARD" xsi:type="d2:EDMDCurveSet2d">
      <d2:LowerBound>0.0</d2:LowerBound>
      <d2:UpperBound>2.0</d2:UpperBound>
      <d2:DetailedGeometricModelElement xsi:type="d2:EDMDPolyLine" Closed="true">
        <d2:Point><d2:X>0.0</d2:X><d2:Y>0.0</d2:Y></d2:Point>
        <d2:Point><d2:X>100.0</d2:X><d2:Y>0.0</d2:Y></d2:Point>
        <d2:Point><d2:X>100.0</d2:X><d2:Y>60.0</d2:Y></d2:Point>
        <d2:Point><d2:X>0.0</d2:X><d2:Y>60.0</d2:Y></d2:Point>
      </d2:DetailedGeometricModelElement>
    </d2:CurveSet2d>
    <pdm:ShapeElement id="SE_BOARD">
      <pdm:ShapeElementType>BoardOutline</pdm:ShapeElementType>
      <pdm:Inverted>false</pdm:Inverted>
      <pdm:DefiningShape>CS_BOARD</pdm:DefiningShape>
    </pdm:ShapeElement>

    <!-- 1. Rectangular cutout 15 x 10 -->
    <d2:CurveSet2d id="CS_RECT_CUT" xsi:type="d2:EDMDCurveSet2d">
      <d2:LowerBound>0.0</d2:LowerBound>
      <d2:UpperBound>2.0</d2:UpperBound>
      <d2:DetailedGeometricModelElement xsi:type="d2:EDMDPolyLine" Closed="true">
        <d2:Point><d2:X>10.0</d2:X><d2:Y>10.0</d2:Y></d2:Point>
        <d2:Point><d2:X>25.0</d2:X><d2:Y>10.0</d2:Y></d2:Point>
        <d2:Point><d2:X>25.0</d2:X><d2:Y>20.0</d2:Y></d2:Point>
        <d2:Point><d2:X>10.0</d2:X><d2:Y>20.0</d2:Y></d2:Point>
      </d2:DetailedGeometricModelElement>
    </d2:CurveSet2d>
    <pdm:ShapeElement id="SE_RECT_CUT">
      <pdm:ShapeElementType>Cutout</pdm:ShapeElementType>
      <pdm:Inverted>true</pdm:Inverted>
      <pdm:DefiningShape>CS_RECT_CUT</pdm:DefiningShape>
    </pdm:ShapeElement>

    <!-- 2. 270-degree major arc sector cutout via negative radius -->
    <d2:CurveSet2d id="CS_ARC_CUT" xsi:type="d2:EDMDCurveSet2d">
      <d2:LowerBound>-0.1</d2:LowerBound>
      <d2:UpperBound>2.1</d2:UpperBound>
      <d2:DetailedGeometricModelElement xsi:type="d2:EDMDCompositeCurve">
        <d2:Curve xsi:type="d2:EDMDArc">
          <d2:StartPoint><d2:X>50.0</d2:X><d2:Y>25.0</d2:Y></d2:StartPoint>
          <d2:EndPoint><d2:X>45.0</d2:X><d2:Y>30.0</d2:Y></d2:EndPoint>
          <d2:Radius><property:PropertyValue>-5.0</property:PropertyValue></d2:Radius>
          <d2:IsCCW>true</d2:IsCCW>
        </d2:Curve>
        <d2:Curve xsi:type="d2:EDMDLine">
          <d2:StartPoint><d2:X>45.0</d2:X><d2:Y>30.0</d2:Y></d2:StartPoint>
          <d2:EndPoint><d2:X>50.0</d2:X><d2:Y>30.0</d2:Y></d2:EndPoint>
        </d2:Curve>
        <d2:Curve xsi:type="d2:EDMDLine">
          <d2:StartPoint><d2:X>50.0</d2:X><d2:Y>30.0</d2:Y></d2:StartPoint>
          <d2:EndPoint><d2:X>50.0</d2:X><d2:Y>25.0</d2:Y></d2:EndPoint>
        </d2:Curve>
      </d2:DetailedGeometricModelElement>
    </d2:CurveSet2d>
    <pdm:ShapeElement id="SE_ARC_CUT">
      <pdm:ShapeElementType>BOARD_CUTOUT</pdm:ShapeElementType>
      <pdm:Inverted>true</pdm:Inverted>
      <pdm:DefiningShape>CS_ARC_CUT</pdm:DefiningShape>
    </pdm:ShapeElement>

    <!-- 3. Plated through-hole d=6 -->
    <d2:CurveSet2d id="CS_PTH" xsi:type="d2:EDMDCurveSet2d">
      <d2:LowerBound>0.0</d2:LowerBound>
      <d2:UpperBound>2.0</d2:UpperBound>
      <d2:DetailedGeometricModelElement xsi:type="d2:EDMDCircleCenter">
        <d2:CenterPoint><d2:X>80.0</d2:X><d2:Y>15.0</d2:Y></d2:CenterPoint>
        <d2:Diameter>6.0</d2:Diameter>
      </d2:DetailedGeometricModelElement>
    </d2:CurveSet2d>
    <pdm:ShapeElement id="SE_PTH">
      <pdm:ShapeElementType>HOLE_PLATED</pdm:ShapeElementType>
      <pdm:Inverted>true</pdm:Inverted>
      <pdm:DefiningShape>CS_PTH</pdm:DefiningShape>
    </pdm:ShapeElement>

    <!-- 4. Non-plated through-hole d=4 -->
    <d2:CurveSet2d id="CS_NPTH" xsi:type="d2:EDMDCurveSet2d">
      <d2:LowerBound>0.0</d2:LowerBound>
      <d2:UpperBound>2.0</d2:UpperBound>
      <d2:DetailedGeometricModelElement xsi:type="d2:EDMDCircleCenter">
        <d2:CenterPoint><d2:X>80.0</d2:X><d2:Y>45.0</d2:Y></d2:CenterPoint>
        <d2:Diameter>4.0</d2:Diameter>
      </d2:DetailedGeometricModelElement>
    </d2:CurveSet2d>
    <pdm:ShapeElement id="SE_NPTH">
      <pdm:ShapeElementType>HOLE_NON_PLATED</pdm:ShapeElementType>
      <pdm:Inverted>true</pdm:Inverted>
      <pdm:DefiningShape>CS_NPTH</pdm:DefiningShape>
    </pdm:ShapeElement>

    <pdm:Item id="ITEM_BOARD" ItemType="single" geometryType="BOARD_OUTLINE">
      <foundation:Name>PerforatedBoard</foundation:Name>
      <pdm:Shape>SE_BOARD</pdm:Shape>
      <pdm:Shape>SE_RECT_CUT</pdm:Shape>
      <pdm:Shape>SE_ARC_CUT</pdm:Shape>
      <pdm:Shape>SE_PTH</pdm:Shape>
      <pdm:Shape>SE_NPTH</pdm:Shape>
    </pdm:Item>
  </foundation:Body>
  <foundation:ProcessInstruction xsi:type="foundation:SendInformation"/>
</foundation:EDMDDataSet>"#;

    let decoded = decode_bytes(xml.as_bytes()).expect("decode perforated board");
    let ir = decoded.ir();
    assert_valid(ir);
    assert!(
        !decoded
            .report()
            .losses
            .iter()
            .any(|l| IdxLossCode::CutoutBooleanPending.matches(l)),
        "expected zero CutoutBooleanPending losses, got: {:#?}",
        decoded.report().losses
    );

    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(body_attr_str(ir, 0, "idx.subtracted_hole_count"), Some("4"));

    // Expected face count:
    // outer rect sides (4) + rect cutout sides (4) + arc sector cutout sides (3)
    // + 2 cylindrical bores with seams (2) + top cap (1) + bottom cap (1) = 15 faces.
    assert_eq!(ir.geometry.faces.len(), 15);
    assert!(ir.geometry.faces.iter().any(|f| matches!(
        &f.loops,
        FaceLoops::Classified { inner, .. } if inner.len() == 4
    )));

    // Verify exact negative-radius major arc math (center (50, 30), sweep 3*PI/2).
    let Some(ResolvedArc::Segment(Seg2d::Arc {
        center,
        radius,
        ccw,
        sweep,
        ..
    })) = resolve_arc(
        Some(Point2Mm { x: 50.0, y: 25.0 }),
        Some(Point2Mm { x: 45.0, y: 30.0 }),
        None,
        Some(-5.0),
        true,
    )
    else {
        panic!("expected major CCW arc");
    };
    assert!(ccw);
    assert!((center.x - 50.0).abs() < 1e-9);
    assert!((center.y - 30.0).abs() < 1e-9);
    assert!((radius - 5.0).abs() < 1e-9);
    assert!((sweep - 3.0 * FRAC_PI_2).abs() < 1e-9);

    let sector_area = signed_loop_area(&[
        Seg2d::Arc {
            center,
            radius,
            start: Point2Mm { x: 50.0, y: 25.0 },
            end: Point2Mm { x: 45.0, y: 30.0 },
            ccw: true,
            sweep,
        },
        Seg2d::Line {
            start: Point2Mm { x: 45.0, y: 30.0 },
            end: Point2Mm { x: 50.0, y: 30.0 },
        },
        Seg2d::Line {
            start: Point2Mm { x: 50.0, y: 30.0 },
            end: Point2Mm { x: 50.0, y: 25.0 },
        },
    ]);
    let expected_sector_area = 0.75 * PI * 25.0;
    assert!((sector_area - expected_sector_area).abs() < 1e-9);

    // Analytic net solid volume computed directly from the decoded CADIR top
    // planar face's outer and inner 2D pcurve loops * extrusion height:
    // (6000 - 150 - 0.75*PI*25 - PI*9 - PI*4) * 2.0
    let top_face = ir
        .geometry
        .faces
        .iter()
        .find(|f| {
            matches!(&f.loops, FaceLoops::Classified { inner, .. } if inner.len() == 4)
                && f.sense == cadmpeg_ir::topology::Sense::Forward
        })
        .expect("top face with 4 inner loops");
    let FaceLoops::Classified { outer, inner } = &top_face.loops else {
        panic!("expected classified loops");
    };
    let loop_area = |lid: &cadmpeg_ir::ids::LoopId| -> f64 {
        let lp = ir
            .geometry
            .loops
            .iter()
            .find(|l| &l.id == lid)
            .expect("loop exists");
        let cadmpeg_ir::topology::LoopBoundary::Ring(ring) = &lp.boundary else {
            panic!("expected ring loop");
        };
        let mut area = 0.0;
        for ce_id in ring.coedges() {
            let ce = ir
                .geometry
                .coedges
                .iter()
                .find(|c| &c.id == ce_id)
                .expect("coedge exists");
            let puse = ce.pcurves.first().expect("coedge pcurve");
            let pc = ir
                .geometry
                .pcurves
                .iter()
                .find(|p| p.id == puse.pcurve)
                .expect("pcurve exists");
            let [t0, t1] = puse
                .parameter_range
                .expect("pcurve parameter range")
                .endpoints();
            match &pc.geometry {
                cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(line) => {
                    let o = line.origin().get();
                    let d = line.direction().as_raw();
                    let x0 = o.u + t0 * d.u;
                    let y0 = o.v + t0 * d.v;
                    let x1 = o.u + t1 * d.u;
                    let y1 = o.v + t1 * d.v;
                    area += 0.5 * (x0 * y1 - x1 * y0);
                }
                cadmpeg_ir::geometry::pcurve::PcurveGeometry::Circle(circ) => {
                    let c = circ.center().get();
                    let u = circ.x_axis().get();
                    let v = circ.y_axis().get();
                    let r = circ.radius().get();
                    let (s0, c0) = t0.sin_cos();
                    let (s1, c1) = t1.sin_cos();
                    let x0 = c.u + r * (c0 * u.u + s0 * v.u);
                    let y0 = c.v + r * (c0 * u.v + s0 * v.v);
                    let x1 = c.u + r * (c1 * u.u + s1 * v.u);
                    let y1 = c.v + r * (c1 * u.v + s1 * v.v);
                    let sweep = (t1 - t0).abs();
                    let seg = 0.5 * r * r * (sweep - sweep.sin());
                    area += 0.5 * (x0 * y1 - x1 * y0);
                    area += if t1 >= t0 { seg } else { -seg };
                }
                other => panic!("unexpected pcurve geometry: {other:?}"),
            }
        }
        area
    };
    let net_area: f64 = loop_area(outer) + inner.iter().map(loop_area).sum::<f64>();
    let decoded_volume = net_area * 2.0;
    let expected_volume = (6000.0 - 150.0 - expected_sector_area - PI * 9.0 - PI * 4.0) * 2.0;
    assert!(
        (decoded_volume - expected_volume).abs() < 1e-6,
        "decoded volume {decoded_volume} != expected {expected_volume}"
    );
    let source = ir.source.as_ref().expect("source meta");
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!(
                "idx.subtracted_cutout_count"
            ))
            .map(String::as_str),
        Some("4")
    );
}

#[test]
fn promotes_bottom_side_d2_reflection_and_rejects_sheared_d2_matrix() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<EDMDDataSet xmlns="http://www.prostep.org/EDMD/Foundation"
             xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <Header>
    <Version>3.0</Version>
    <GlobalUnitLength>UNIT_MM</GlobalUnitLength>
  </Header>
  <Body>
    <Item id="COMP" ItemType="single" geometryType="COMPONENT">
      <Name>R1</Name>
    </Item>
    <Item id="ASM" ItemType="assembly">
      <Name>TwoSided</Name>
      <ItemInstance id="I_BOT">
        <Item>COMP</Item>
        <InstanceName>R_BOT</InstanceName>
        <ZOffset>1.6</ZOffset>
        <Transformation TransformationType="d2">
          <xx>-1.0</xx><xy>0.0</xy>
          <yx>0.0</yx><yy>1.0</yy>
          <tx>20.0</tx><ty>10.0</ty>
        </Transformation>
      </ItemInstance>
    </Item>
  </Body>
  <ProcessInstruction xsi:type="SendInformation"/>
</EDMDDataSet>"#;

    let decoded = decode_bytes(xml.as_bytes()).expect("decode reflected d2");
    assert_valid(decoded.ir());
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| IdxLossCode::InvalidTransform.matches(l)));

    let occ = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("R_BOT"))
        .expect("R_BOT occurrence");
    let rows = occ.transform.expect("transform").affine_rows();
    assert_eq!(rows[0], [-1.0, 0.0, 0.0, 20.0]);
    assert_eq!(rows[1], [0.0, 1.0, 0.0, 10.0]);
    assert_eq!(rows[2], [0.0, 0.0, -1.0, 1.6]);

    // Determinant of 3x3 linear part must be +1 (proper right-handed 3D flip).
    let det3 = rows[0][0] * (rows[1][1] * rows[2][2] - rows[1][2] * rows[2][1])
        - rows[0][1] * (rows[1][0] * rows[2][2] - rows[1][2] * rows[2][0])
        + rows[0][2] * (rows[1][0] * rows[2][1] - rows[1][1] * rows[2][0]);
    assert!((det3 - 1.0).abs() < 1e-12);

    // Sheared d2 matrix must still be rejected with InvalidTransform.
    let sheared = r#"<?xml version="1.0" encoding="UTF-8"?>
<EDMDDataSet xmlns="http://www.prostep.org/EDMD/Foundation"
             xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <Header><Version>3.0</Version><GlobalUnitLength>UNIT_MM</GlobalUnitLength></Header>
  <Body>
    <Item id="COMP" ItemType="single"/>
    <Item id="ASM" ItemType="assembly">
      <ItemInstance id="I_BAD">
        <Item>COMP</Item>
        <Transformation TransformationType="d2">
          <xx>1.0</xx><xy>0.5</xy>
          <yx>0.0</yx><yy>1.0</yy>
          <tx>0.0</tx><ty>0.0</ty>
        </Transformation>
      </ItemInstance>
    </Item>
  </Body>
</EDMDDataSet>"#;
    let decoded_sheared = decode_bytes(sheared.as_bytes()).expect("decode sheared d2");
    assert_valid(decoded_sheared.ir());
    assert!(decoded_sheared
        .report()
        .losses
        .iter()
        .any(|l| IdxLossCode::InvalidTransform.matches(l)));
}

#[test]
fn lowers_ellipse_and_bspline_curves_inside_curve_set() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<EDMDDataSet xmlns="http://www.prostep.org/EDMD/Foundation"
             xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <Header>
    <Version>4.5</Version>
    <GlobalUnitLength>UNIT_MM</GlobalUnitLength>
  </Header>
  <Body>
    <CurveSet2d id="CS_WIRE" xsi:type="EDMDCurveSet2d">
      <LowerBound>0.0</LowerBound>
      <UpperBound>0.0</UpperBound>
      <DetailedGeometricModelElement xsi:type="EDMDEllipse">
        <CenterPoint><X>10.0</X><Y>10.0</Y></CenterPoint>
        <SemiMajorAxis>8.0</SemiMajorAxis>
        <SemiMinorAxis>4.0</SemiMinorAxis>
      </DetailedGeometricModelElement>
      <DetailedGeometricModelElement xsi:type="EDMDBSplineCurve" Degree="2">
        <ControlPoint><X>0.0</X><Y>0.0</Y></ControlPoint>
        <ControlPoint><X>5.0</X><Y>10.0</Y></ControlPoint>
        <ControlPoint><X>10.0</X><Y>0.0</Y></ControlPoint>
      </DetailedGeometricModelElement>
    </CurveSet2d>
    <Item id="ITEM_W" ItemType="single">
      <Shape><DefiningShape>CS_WIRE</DefiningShape></Shape>
    </Item>
  </Body>
  <ProcessInstruction xsi:type="SendInformation"/>
</EDMDDataSet>"#;

    let decoded = decode_bytes(xml.as_bytes()).expect("decode ellipse and bspline");
    let ir = decoded.ir();
    assert_valid(ir);
    assert_eq!(ir.geometry.bodies.len(), 2);
    assert!(ir.geometry.bodies.iter().all(|b| b.kind == BodyKind::Wire));
    assert!(ir.geometry.curves.iter().any(|c| matches!(
        &c.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(_))
    )));
    assert!(ir.geometry.curves.iter().any(|c| matches!(
        &c.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
    )));
}

#[test]
fn parses_layer_stackup_bend_area_and_send_changes_metadata() {
    let xml = r##"<?xml version="1.0" encoding="UTF-8"?>
<foundation:EDMDDataSet
    xmlns:foundation="http://www.prostep.org/EDMD/Foundation"
    xmlns:pdm="http://www.prostep.org/EDMD/PDM"
    xmlns:d2="http://www.prostep.org/EDMD/D2"
    xmlns:property="http://www.prostep.org/EDMD/Property"
    xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <foundation:Header>
    <foundation:Version>4.5</foundation:Version>
    <foundation:GlobalUnitLength>UNIT_MM</foundation:GlobalUnitLength>
  </foundation:Header>
  <foundation:Body>
    <pdm:Item id="ITEM_STACKUP" ItemType="single" geometryType="LAYER_STACKUP">
      <foundation:Name>RigidFlexStackup</foundation:Name>
      <property:UserProperty xsi:type="property:EDMDLengthProperty">
        <property:Key><foundation:ObjectName>DielectricThickness</foundation:ObjectName></property:Key>
        <property:Value unit="UNIT_MIL">10.0</property:Value>
      </property:UserProperty>
      <property:UserProperty xsi:type="property:EDMDLengthProperty">
        <property:Key><foundation:ObjectName>CopperThickness</foundation:ObjectName></property:Key>
        <property:Value>0.035</property:Value>
      </property:UserProperty>
      <property:UserProperty xsi:type="property:EDMDUserSimpleProperty">
        <property:Key><foundation:ObjectName>CopperWeight</foundation:ObjectName></property:Key>
        <property:Value>1oz</property:Value>
      </property:UserProperty>
      <property:UserProperty xsi:type="property:EDMDUserSimpleProperty">
        <property:Key><foundation:ObjectName>LayerType</foundation:ObjectName></property:Key>
        <property:Value>SIGNAL</property:Value>
      </property:UserProperty>
      <property:UserProperty xsi:type="property:EDMDUserSimpleProperty">
        <property:Key><foundation:ObjectName>LayerOrder</foundation:ObjectName></property:Key>
        <property:Value>1</property:Value>
      </property:UserProperty>
    </pdm:Item>

    <d2:CurveSet2d id="CS_BEND" xsi:type="d2:EDMDCurveSet2d">
      <d2:LowerBound>0.0</d2:LowerBound>
      <d2:UpperBound>0.0</d2:UpperBound>
      <d2:DetailedGeometricModelElement xsi:type="d2:EDMDLine">
        <d2:StartPoint><d2:X>30.0</d2:X><d2:Y>0.0</d2:Y></d2:StartPoint>
        <d2:EndPoint><d2:X>30.0</d2:X><d2:Y>20.0</d2:Y></d2:EndPoint>
      </d2:DetailedGeometricModelElement>
    </d2:CurveSet2d>
    <pdm:Item id="ITEM_BEND" ItemType="single" geometryType="BEND_AREA">
      <foundation:Name>FlexBend90</foundation:Name>
      <pdm:Shape><pdm:DefiningShape>CS_BEND</pdm:DefiningShape></pdm:Shape>
      <property:UserProperty xsi:type="property:EDMDLengthProperty">
        <property:Key><foundation:ObjectName>BendRadius</foundation:ObjectName></property:Key>
        <property:Value>2.5</property:Value>
      </property:UserProperty>
      <property:UserProperty xsi:type="property:EDMDUserSimpleProperty">
        <property:Key><foundation:ObjectName>BendAngle</foundation:ObjectName></property:Key>
        <property:Value>90.0</property:Value>
      </property:UserProperty>
      <property:UserProperty xsi:type="property:EDMDUserSimpleProperty">
        <property:Key><foundation:ObjectName>BendInnerSide</foundation:ObjectName></property:Key>
        <property:Value>BOTTOM</property:Value>
      </property:UserProperty>
      <property:UserProperty xsi:type="property:EDMDUserSimpleProperty">
        <property:Key><foundation:ObjectName>NeutralFactor</foundation:ObjectName></property:Key>
        <property:Value>0.42</property:Value>
      </property:UserProperty>
    </pdm:Item>
  </foundation:Body>
  <foundation:ProcessInstruction xsi:type="foundation:SendChanges">
    <foundation:Transaction id="TX_42">
      <foundation:Actor><foundation:Name>ECAD Lead</foundation:Name></foundation:Actor>
      <foundation:Description>Add flex bend and cutout</foundation:Description>
      <foundation:Changes>
        <foundation:NewItem id="CHG_NEW">
          <pdm:Identifier>
            <foundation:Number>CUT-01</foundation:Number>
            <foundation:Sequence>3</foundation:Sequence>
          </pdm:Identifier>
        </foundation:NewItem>
        <foundation:ModifiedItem href="#ITEM_BEND">
          <pdm:Identifier>
            <foundation:Number>BEND-01</foundation:Number>
            <foundation:Sequence>2</foundation:Sequence>
          </pdm:Identifier>
        </foundation:ModifiedItem>
        <foundation:DeletedItem>OLD_SLOT</foundation:DeletedItem>
        <foundation:Accept>CHG_BEND</foundation:Accept>
        <foundation:Reject>CHG_NEW</foundation:Reject>
      </foundation:Changes>
    </foundation:Transaction>
  </foundation:ProcessInstruction>
</foundation:EDMDDataSet>"##;

    let decoded = decode_bytes(xml.as_bytes()).expect("decode stackup + bend + send changes");
    let ir = decoded.ir();
    assert_valid(ir);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| IdxLossCode::IncrementalTransaction.matches(l)));

    let source = ir.source.as_ref().expect("source meta");
    let attr =
        |k: cadmpeg_core::text::NonBlankString| source.attributes.get(&k).map(String::as_str);
    assert_eq!(
        attr(cadmpeg_core::nonblank_const!("idx.stackup.count")),
        Some("1")
    );
    assert_eq!(
        attr(cadmpeg_core::nonblank_const!("idx.bend_area.count")),
        Some("1")
    );
    assert_eq!(
        attr(cadmpeg_core::nonblank_const!("idx.transaction_id")),
        Some("TX_42")
    );
    assert_eq!(
        attr(cadmpeg_core::nonblank_const!("idx.transaction_state")),
        Some("partial")
    );
    assert_eq!(
        attr(cadmpeg_core::nonblank_const!(
            "idx.transaction_new_item_count"
        )),
        Some("1")
    );
    assert_eq!(
        attr(cadmpeg_core::nonblank_const!(
            "idx.transaction_modified_item_count"
        )),
        Some("1")
    );
    assert_eq!(
        attr(cadmpeg_core::nonblank_const!(
            "idx.transaction_deleted_item_count"
        )),
        Some("1")
    );
    assert_eq!(
        attr(cadmpeg_core::nonblank_const!(
            "idx.transaction_new_item_ids"
        )),
        Some("CHG_NEW")
    );
    assert_eq!(
        attr(cadmpeg_core::nonblank_const!(
            "idx.transaction_modified_item_ids"
        )),
        Some("ITEM_BEND")
    );
    assert_eq!(
        attr(cadmpeg_core::nonblank_const!(
            "idx.transaction_deleted_item_ids"
        )),
        Some("OLD_SLOT")
    );
    assert_eq!(
        attr(cadmpeg_core::nonblank_const!(
            "idx.transaction_identifier_sequences"
        )),
        Some("CUT-01:seq=3,BEND-01:seq=2")
    );

    // Find stackup and bend product definitions (index 0 is synthetic root assembly).
    let stackup_idx = ir
        .model
        .product_definitions
        .iter()
        .position(|d| d.source_name.as_deref() == Some("RigidFlexStackup"))
        .expect("stackup def");
    assert!(
        (def_attr_float(ir, stackup_idx, "idx.stackup.dielectric_thickness_mm").unwrap() - 0.254)
            .abs()
            < 1e-9
    );
    assert!(
        (def_attr_float(ir, stackup_idx, "idx.stackup.copper_thickness_mm").unwrap() - 0.035).abs()
            < 1e-9
    );
    assert_eq!(
        def_attr_str(ir, stackup_idx, "idx.stackup.copper_weight"),
        Some("1oz")
    );
    assert_eq!(
        def_attr_str(ir, stackup_idx, "idx.stackup.layer_type"),
        Some("SIGNAL")
    );
    assert_eq!(
        def_attr_str(ir, stackup_idx, "idx.stackup.layer_order"),
        Some("1")
    );

    let bend_idx = ir
        .model
        .product_definitions
        .iter()
        .position(|d| d.source_name.as_deref() == Some("FlexBend90"))
        .expect("bend def");
    assert!((def_attr_float(ir, bend_idx, "idx.bend.radius_mm").unwrap() - 2.5).abs() < 1e-9);
    assert!((def_attr_float(ir, bend_idx, "idx.bend.angle_deg").unwrap() - 90.0).abs() < 1e-9);
    assert_eq!(
        def_attr_str(ir, bend_idx, "idx.bend.inner_side"),
        Some("BOTTOM")
    );
    assert!((def_attr_float(ir, bend_idx, "idx.bend.neutral_factor").unwrap() - 0.42).abs() < 1e-9);
    assert_eq!(body_attr_str(ir, 0, "idx.bend.inner_side"), Some("BOTTOM"));
}

#[test]
fn keeps_cutout_pending_for_blind_and_boundary_crossing_cutouts() {
    // 1. Partial-depth blind pocket (0.8..1.6 inside 0.0..1.6 board).
    // 2. Boundary-crossing cutout extending outside X = 100.
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<EDMDDataSet xmlns="http://www.prostep.org/EDMD/Foundation"
             xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <Header><Version>4.5</Version><GlobalUnitLength>UNIT_MM</GlobalUnitLength></Header>
  <Body>
    <CurveSet2d id="CS_BOARD" xsi:type="EDMDCurveSet2d">
      <LowerBound>0.0</LowerBound><UpperBound>1.6</UpperBound>
      <DetailedGeometricModelElement xsi:type="EDMDPolyLine" Closed="true">
        <Point><X>0.0</X><Y>0.0</Y></Point>
        <Point><X>100.0</X><Y>0.0</Y></Point>
        <Point><X>100.0</X><Y>60.0</Y></Point>
        <Point><X>0.0</X><Y>60.0</Y></Point>
      </DetailedGeometricModelElement>
    </CurveSet2d>
    <CurveSet2d id="CS_BLIND" xsi:type="EDMDCurveSet2d">
      <LowerBound>0.8</LowerBound><UpperBound>1.6</UpperBound>
      <DetailedGeometricModelElement xsi:type="EDMDCircleCenter">
        <CenterPoint><X>20.0</X><Y>20.0</Y></CenterPoint>
        <Diameter>5.0</Diameter>
      </DetailedGeometricModelElement>
    </CurveSet2d>
    <CurveSet2d id="CS_CROSS" xsi:type="EDMDCurveSet2d">
      <LowerBound>0.0</LowerBound><UpperBound>1.6</UpperBound>
      <DetailedGeometricModelElement xsi:type="EDMDPolyLine" Closed="true">
        <Point><X>95.0</X><Y>20.0</Y></Point>
        <Point><X>110.0</X><Y>20.0</Y></Point>
        <Point><X>110.0</X><Y>30.0</Y></Point>
        <Point><X>95.0</X><Y>30.0</Y></Point>
      </DetailedGeometricModelElement>
    </CurveSet2d>
    <ShapeElement id="SE_BOARD"><Inverted>false</Inverted><DefiningShape>CS_BOARD</DefiningShape></ShapeElement>
    <ShapeElement id="SE_BLIND"><Inverted>true</Inverted><DefiningShape>CS_BLIND</DefiningShape></ShapeElement>
    <ShapeElement id="SE_CROSS"><Inverted>true</Inverted><DefiningShape>CS_CROSS</DefiningShape></ShapeElement>
    <Item id="BOARD" ItemType="single" geometryType="BOARD_OUTLINE">
      <Shape>SE_BOARD</Shape>
      <Shape>SE_BLIND</Shape>
      <Shape>SE_CROSS</Shape>
    </Item>
  </Body>
  <ProcessInstruction xsi:type="SendInformation"/>
</EDMDDataSet>"#;

    let decoded = decode_bytes(xml.as_bytes()).expect("decode non-qualifying cutouts");
    let ir = decoded.ir();
    assert_valid(ir);
    assert_eq!(ir.geometry.bodies.len(), 3);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| IdxLossCode::CutoutBooleanPending.matches(l)));
}
