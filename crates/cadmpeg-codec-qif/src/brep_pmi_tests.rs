// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests for ISO 23952 exact B-rep (`QIF-02`), semantic
//! PMI/GD&T lowering (`QIF-03`), and `OtherUnits` scoped overrides (`QIF-04`).

use std::io::Cursor;

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::parameter::Tolerance;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::pmi::modifiers::{DatumModifier, ToleranceModifier};
use cadmpeg_ir::pmi::zones::ToleranceZoneForm;
use cadmpeg_ir::pmi::{
    GeometricToleranceKind, PmiDefinition, PmiDimensionKind, PmiQuantity, PmiTarget,
};
use cadmpeg_ir::topology::{BodyKind, Sense};
use cadmpeg_ir::CadIr;

use crate::loss::QifLossCode;
use crate::model::ARENA_CHARACTERISTICS;
use crate::QifCodec;

fn decode_bytes(bytes: &[u8]) -> DecodeResult {
    QifCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode")
}

fn assert_clean_neutral(ir: &CadIr) {
    let report = cadmpeg_check::validate::validate_neutral(ir).expect("validate_neutral");
    assert!(
        report.findings.is_empty(),
        "expected 0 validation errors and 0 warnings, got: {:#?}",
        report.findings
    );
}

fn exact_box_qif(linear_unit: &str, factor: &str) -> String {
    // Unit cube [0,1]^3 with 8 vertices, 12 edges, 6 outward-oriented planar faces.
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0" idMax="200">
  <QPId>aaaaaaaa-bbbb-4ccc-8ddd-000000000001</QPId>
  <FileUnits>
    <PrimaryUnits>
      <LinearUnit>
        <SIUnitName>meter</SIUnitName>
        <UnitName>{linear_unit}</UnitName>
        <UnitConversion><Factor>{factor}</Factor></UnitConversion>
      </LinearUnit>
      <AngularUnit>
        <SIUnitName>radian</SIUnitName>
        <UnitName>degree</UnitName>
        <UnitConversion><Factor>0.017453292519943295</Factor></UnitConversion>
      </AngularUnit>
    </PrimaryUnits>
  </FileUnits>
  <Product>
    <RootPart><Id>1</Id></RootPart>
    <PartSet n="1">
      <Part id="1">
        <Name>ExactBoxPart</Name>
        <DefinitionInternal id="2">
          <BodyIds n="1"><Id>100</Id></BodyIds>
        </DefinitionInternal>
      </Part>
    </PartSet>
    <GeometrySet>
      <PointSet n="8">
        <Point id="10"><XYZ>0 0 0</XYZ></Point>
        <Point id="11"><XYZ>1 0 0</XYZ></Point>
        <Point id="12"><XYZ>1 1 0</XYZ></Point>
        <Point id="13"><XYZ>0 1 0</XYZ></Point>
        <Point id="14"><XYZ>0 0 1</XYZ></Point>
        <Point id="15"><XYZ>1 0 1</XYZ></Point>
        <Point id="16"><XYZ>1 1 1</XYZ></Point>
        <Point id="17"><XYZ>0 1 1</XYZ></Point>
      </PointSet>
      <Curve13Set n="12">
        <Line id="30"><StartPoint>0 0 0</StartPoint><EndPoint>1 0 0</EndPoint></Line>
        <Line id="31"><StartPoint>1 0 0</StartPoint><EndPoint>1 1 0</EndPoint></Line>
        <Line id="32"><StartPoint>1 1 0</StartPoint><EndPoint>0 1 0</EndPoint></Line>
        <Line id="33"><StartPoint>0 1 0</StartPoint><EndPoint>0 0 0</EndPoint></Line>
        <Line id="34"><StartPoint>0 0 1</StartPoint><EndPoint>1 0 1</EndPoint></Line>
        <Line id="35"><StartPoint>1 0 1</StartPoint><EndPoint>1 1 1</EndPoint></Line>
        <Line id="36"><StartPoint>1 1 1</StartPoint><EndPoint>0 1 1</EndPoint></Line>
        <Line id="37"><StartPoint>0 1 1</StartPoint><EndPoint>0 0 1</EndPoint></Line>
        <Line id="38"><StartPoint>0 0 0</StartPoint><EndPoint>0 0 1</EndPoint></Line>
        <Line id="39"><StartPoint>1 0 0</StartPoint><EndPoint>1 0 1</EndPoint></Line>
        <Line id="40"><StartPoint>1 1 0</StartPoint><EndPoint>1 1 1</EndPoint></Line>
        <Line id="41"><StartPoint>0 1 0</StartPoint><EndPoint>0 1 1</EndPoint></Line>
      </Curve13Set>
      <SurfaceSet n="6">
        <Plane id="60"><Origin>0 0 0</Origin><Normal>0 0 -1</Normal><UDirection>1 0 0</UDirection></Plane>
        <Plane id="61"><Origin>0 0 1</Origin><Normal>0 0 1</Normal><UDirection>1 0 0</UDirection></Plane>
        <Plane id="62"><Origin>0 0 0</Origin><Normal>0 -1 0</Normal><UDirection>1 0 0</UDirection></Plane>
        <Plane id="63"><Origin>1 0 0</Origin><Normal>1 0 0</Normal><UDirection>0 1 0</UDirection></Plane>
        <Plane id="64"><Origin>0 1 0</Origin><Normal>0 1 0</Normal><UDirection>-1 0 0</UDirection></Plane>
        <Plane id="65"><Origin>0 0 0</Origin><Normal>-1 0 0</Normal><UDirection>0 -1 0</UDirection></Plane>
      </SurfaceSet>
    </GeometrySet>
    <TopologySet>
      <VertexSet n="8">
        <Vertex id="20"><Point><Id>10</Id></Point></Vertex>
        <Vertex id="21"><Point><Id>11</Id></Point></Vertex>
        <Vertex id="22"><Point><Id>12</Id></Point></Vertex>
        <Vertex id="23"><Point><Id>13</Id></Point></Vertex>
        <Vertex id="24"><Point><Id>14</Id></Point></Vertex>
        <Vertex id="25"><Point><Id>15</Id></Point></Vertex>
        <Vertex id="26"><Point><Id>16</Id></Point></Vertex>
        <Vertex id="27"><Point><Id>17</Id></Point></Vertex>
      </VertexSet>
      <EdgeSet n="12">
        <Edge id="50"><Curve><Id>30</Id></Curve><VertexBeg><Id>20</Id></VertexBeg><VertexEnd><Id>21</Id></VertexEnd></Edge>
        <Edge id="51"><Curve><Id>31</Id></Curve><VertexBeg><Id>21</Id></VertexBeg><VertexEnd><Id>22</Id></VertexEnd></Edge>
        <Edge id="52"><Curve><Id>32</Id></Curve><VertexBeg><Id>22</Id></VertexBeg><VertexEnd><Id>23</Id></VertexEnd></Edge>
        <Edge id="53"><Curve><Id>33</Id></Curve><VertexBeg><Id>23</Id></VertexBeg><VertexEnd><Id>20</Id></VertexEnd></Edge>
        <Edge id="54"><Curve><Id>34</Id></Curve><VertexBeg><Id>24</Id></VertexBeg><VertexEnd><Id>25</Id></VertexEnd></Edge>
        <Edge id="55"><Curve><Id>35</Id></Curve><VertexBeg><Id>25</Id></VertexBeg><VertexEnd><Id>26</Id></VertexEnd></Edge>
        <Edge id="56"><Curve><Id>36</Id></Curve><VertexBeg><Id>26</Id></VertexBeg><VertexEnd><Id>27</Id></VertexEnd></Edge>
        <Edge id="57"><Curve><Id>37</Id></Curve><VertexBeg><Id>27</Id></VertexBeg><VertexEnd><Id>24</Id></VertexEnd></Edge>
        <Edge id="58"><Curve><Id>38</Id></Curve><VertexBeg><Id>20</Id></VertexBeg><VertexEnd><Id>24</Id></VertexEnd></Edge>
        <Edge id="59"><Curve><Id>39</Id></Curve><VertexBeg><Id>21</Id></VertexBeg><VertexEnd><Id>25</Id></VertexEnd></Edge>
        <Edge id="70"><Curve><Id>40</Id></Curve><VertexBeg><Id>22</Id></VertexBeg><VertexEnd><Id>26</Id></VertexEnd></Edge>
        <Edge id="71"><Curve><Id>41</Id></Curve><VertexBeg><Id>23</Id></VertexBeg><VertexEnd><Id>27</Id></VertexEnd></Edge>
      </EdgeSet>
      <LoopSet n="6">
        <Loop id="80">
          <CoEdges>
            <CoEdge><EdgeOriented turned="true"><Id>53</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="true"><Id>52</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="true"><Id>51</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="true"><Id>50</Id></EdgeOriented></CoEdge>
          </CoEdges>
        </Loop>
        <Loop id="81">
          <CoEdges>
            <CoEdge><EdgeOriented turned="false"><Id>54</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="false"><Id>55</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="false"><Id>56</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="false"><Id>57</Id></EdgeOriented></CoEdge>
          </CoEdges>
        </Loop>
        <Loop id="82">
          <CoEdges>
            <CoEdge><EdgeOriented turned="false"><Id>50</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="false"><Id>59</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="true"><Id>54</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="true"><Id>58</Id></EdgeOriented></CoEdge>
          </CoEdges>
        </Loop>
        <Loop id="83">
          <CoEdges>
            <CoEdge><EdgeOriented turned="false"><Id>51</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="false"><Id>70</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="true"><Id>55</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="true"><Id>59</Id></EdgeOriented></CoEdge>
          </CoEdges>
        </Loop>
        <Loop id="84">
          <CoEdges>
            <CoEdge><EdgeOriented turned="false"><Id>52</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="false"><Id>71</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="true"><Id>56</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="true"><Id>70</Id></EdgeOriented></CoEdge>
          </CoEdges>
        </Loop>
        <Loop id="85">
          <CoEdges>
            <CoEdge><EdgeOriented turned="false"><Id>53</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="false"><Id>58</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="true"><Id>57</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="true"><Id>71</Id></EdgeOriented></CoEdge>
          </CoEdges>
        </Loop>
      </LoopSet>
      <FaceSet n="6">
        <Face id="90" turned="false"><Name>Bottom</Name><Surface><Id>60</Id></Surface><LoopIds n="1"><Id>80</Id></LoopIds></Face>
        <Face id="91" turned="false"><Name>Top</Name><Surface><Id>61</Id></Surface><LoopIds n="1"><Id>81</Id></LoopIds></Face>
        <Face id="92" turned="false"><Name>Front</Name><Surface><Id>62</Id></Surface><LoopIds n="1"><Id>82</Id></LoopIds></Face>
        <Face id="93" turned="false"><Name>Right</Name><Surface><Id>63</Id></Surface><LoopIds n="1"><Id>83</Id></LoopIds></Face>
        <Face id="94" turned="false"><Name>Back</Name><Surface><Id>64</Id></Surface><LoopIds n="1"><Id>84</Id></LoopIds></Face>
        <Face id="95" turned="false"><Name>Left</Name><Surface><Id>65</Id></Surface><LoopIds n="1"><Id>85</Id></LoopIds></Face>
      </FaceSet>
      <ShellSet n="1">
        <Shell id="99" closed="true">
          <FaceIds n="6"><Id>90</Id><Id>91</Id><Id>92</Id><Id>93</Id><Id>94</Id><Id>95</Id></FaceIds>
        </Shell>
      </ShellSet>
      <BodySet n="1">
        <Body id="100">
          <Name>BoxSolid</Name>
          <ShellIds n="1"><Id>99</Id></ShellIds>
        </Body>
      </BodySet>
    </TopologySet>
  </Product>
</QIFDocument>"#
    )
}

#[test]
fn a_shell_without_a_closed_flag_is_solid_only_where_each_edge_runs_once_each_way() {
    let unflagged = exact_box_qif("inch", "0.0254").replace(r#" closed="true""#, "");
    let kind = |xml: &str| decode_bytes(xml.as_bytes()).ir().geometry.bodies[0].kind;
    assert_eq!(kind(&unflagged), BodyKind::Solid);

    let same_way = unflagged.replacen(r#"turned="true"><Id>53"#, r#"turned="false"><Id>53"#, 1);
    assert_ne!(same_way, unflagged);
    assert_eq!(kind(&same_way), BodyKind::Sheet);
}

#[test]
fn a_body_of_a_closed_and_an_open_shell_is_general() {
    let mixed = exact_box_qif("inch", "0.0254")
        .replace(
            r#"<FaceIds n="6"><Id>90</Id><Id>91</Id><Id>92</Id><Id>93</Id><Id>94</Id><Id>95</Id></FaceIds>
        </Shell>"#,
            r#"<FaceIds n="3"><Id>90</Id><Id>91</Id><Id>92</Id></FaceIds>
        </Shell>
        <Shell id="98" closed="false">
          <FaceIds n="3"><Id>93</Id><Id>94</Id><Id>95</Id></FaceIds>
        </Shell>"#,
        )
        .replace(
            r#"<ShellIds n="1"><Id>99</Id></ShellIds>"#,
            r#"<ShellIds n="2"><Id>99</Id><Id>98</Id></ShellIds>"#,
        )
        .replace(r#"<ShellSet n="1">"#, r#"<ShellSet n="2">"#);
    let decoded = decode_bytes(mixed.as_bytes());
    assert_eq!(decoded.ir().geometry.shells.len(), 2);
    assert_eq!(decoded.ir().geometry.bodies[0].kind, BodyKind::General);
}

#[test]
fn lowers_exact_planar_closed_box_with_unit_scaling_and_zero_check_findings() {
    let xml = exact_box_qif("inch", "0.0254");
    let output = decode_bytes(xml.as_bytes());
    let ir = output.ir();
    assert_clean_neutral(ir);

    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(ir.geometry.bodies[0].name.as_deref(), Some("BoxSolid"));
    assert_eq!(ir.geometry.regions.len(), 1);
    assert_eq!(ir.geometry.shells.len(), 1);
    assert_eq!(ir.geometry.faces.len(), 6);
    assert_eq!(ir.geometry.loops.len(), 6);
    assert_eq!(ir.geometry.coedges.len(), 24);
    assert_eq!(ir.geometry.edges.len(), 12);
    assert_eq!(ir.geometry.vertices.len(), 8);
    assert_eq!(ir.geometry.points.len(), 8);
    assert_eq!(ir.geometry.surfaces.len(), 6);
    assert_eq!(ir.geometry.curves.len(), 12);

    // Body is owned by ExactBoxPart.
    let part = ir
        .model
        .product_definitions
        .iter()
        .find(|p| p.source_name.as_deref() == Some("ExactBoxPart"))
        .expect("ExactBoxPart");
    assert_eq!(part.bodies, vec![ir.geometry.bodies[0].id.clone()]);

    // Verify inch -> mm scaling on farthest corner (1, 1, 1) -> (25.4, 25.4, 25.4).
    assert!(ir.geometry.points.iter().any(|p| {
        let pos = p.position().get();
        (pos.x - 25.4).abs() < 1e-9 && (pos.y - 25.4).abs() < 1e-9 && (pos.z - 25.4).abs() < 1e-9
    }));

    // No BrepDecodePending loss when every entity lowers cleanly.
    assert!(
        !output
            .report()
            .losses
            .iter()
            .any(|note| QifLossCode::BrepDecodePending.matches_kind(&note.code)),
        "unexpected BrepDecodePending: {:?}",
        output.report().losses
    );
}

#[test]
fn lowers_analytic_curved_and_nurbs_surfaces_curves_pcurves_with_turned_flags() {
    let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0" idMax="200">
  <FileUnits>
    <PrimaryUnits>
      <LinearUnit>
        <SIUnitName>meter</SIUnitName>
        <UnitName>mm</UnitName>
        <UnitConversion><Factor>0.001</Factor></UnitConversion>
      </LinearUnit>
      <AngularUnit>
        <SIUnitName>radian</SIUnitName>
        <UnitName>degree</UnitName>
        <UnitConversion><Factor>0.017453292519943295</Factor></UnitConversion>
      </AngularUnit>
    </PrimaryUnits>
  </FileUnits>
  <Product>
    <RootPart><Id>1</Id></RootPart>
    <PartSet n="1">
      <Part id="1">
        <Name>CurvedSheet</Name>
        <DefinitionInternal id="2"><BodyIds n="6"><Id>90</Id><Id>91</Id><Id>92</Id><Id>93</Id><Id>94</Id><Id>97</Id></BodyIds></DefinitionInternal>
      </Part>
    </PartSet>
    <GeometrySet>
      <PointSet n="9">
        <Point id="10"><XYZ>10 0 0</XYZ></Point>
        <Point id="11"><XYZ>10 0 20</XYZ></Point>
        <Point id="12"><XYZ>5 0 0</XYZ></Point>
        <Point id="13"><XYZ>10.773502691896258 0 10</XYZ></Point>
        <Point id="14"><XYZ>0 0 0</XYZ></Point>
        <Point id="15"><XYZ>10 0 0</XYZ></Point>
        <Point id="16"><XYZ>10 10 0</XYZ></Point>
        <Point id="17"><XYZ>0 10 0</XYZ></Point>
        <Point id="18"><XYZ>1 0 0</XYZ></Point>
      </PointSet>
      <Curve13Set n="9">
        <Circle13 id="20">
          <Center>0 0 0</Center><Axis>0 0 1</Axis><XDirection>1 0 0</XDirection><Radius>10</Radius>
        </Circle13>
        <Ellipse13 id="21">
          <Center>0 0 20</Center><Axis>0 0 1</Axis><MajorAxis>1 0 0</MajorAxis>
          <MajorRadius>10</MajorRadius><MinorRadius>10</MinorRadius>
        </Ellipse13>
        <Nurbs13 id="22">
          <Degree>1</Degree>
          <Knots>0 1</Knots>
          <KnotMultiplicities>2 2</KnotMultiplicities>
          <ControlPoints><CP><XYZ>0 0 0</XYZ></CP><CP><XYZ>10 0 0</XYZ></CP></ControlPoints>
        </Nurbs13>
        <Circle13 id="23">
          <Center>0 0 0</Center><Axis>0 0 1</Axis><XDirection>1 0 0</XDirection><Radius>5</Radius>
        </Circle13>
        <Circle13 id="24">
          <Center>0 0 10</Center><Axis>0 0 1</Axis><XDirection>1 0 0</XDirection><Radius>10.773502691896258</Radius>
        </Circle13>
        <Line id="25"><StartPoint>10 0 0</StartPoint><EndPoint>10 10 0</EndPoint></Line>
        <Line id="26"><StartPoint>10 10 0</StartPoint><EndPoint>0 10 0</EndPoint></Line>
        <Line id="27"><StartPoint>0 10 0</StartPoint><EndPoint>0 0 0</EndPoint></Line>
        <Circle13 id="28">
          <Center>0 0 0</Center><Axis>0 0 1</Axis><XDirection>1 0 0</XDirection><Radius>1</Radius>
        </Circle13>
      </Curve13Set>
      <Curve12Set n="3">
        <Line12 id="30"><Origin>0 0</Origin><Direction>1 0</Direction></Line12>
        <Circle12 id="31"><Center>0 0</Center><Radius>1</Radius></Circle12>
        <Nurbs12 id="32">
          <Degree>1</Degree>
          <Knots>0 0 1 1</Knots>
          <ControlPoints>0 0 10 0</ControlPoints>
        </Nurbs12>
      </Curve12Set>
      <SurfaceSet n="6">
        <Cylinder23 id="40">
          <Origin>0 0 0</Origin><Axis>0 0 1</Axis><XDirection>1 0 0</XDirection><Radius>10</Radius>
        </Cylinder23>
        <Cone23 id="41">
          <Origin>0 0 0</Origin><Axis>0 0 1</Axis><XDirection>1 0 0</XDirection>
          <Radius>5</Radius><HalfAngle>30</HalfAngle>
        </Cone23>
        <Sphere23 id="42">
          <Center>0 0 0</Center><Axis>0 0 1</Axis><XDirection>1 0 0</XDirection><Radius>10</Radius>
        </Sphere23>
        <Torus23 id="43">
          <Center>0 0 0</Center><Axis>0 0 1</Axis><XDirection>1 0 0</XDirection>
          <MajorRadius>20</MajorRadius><MinorRadius>5</MinorRadius>
        </Torus23>
        <Nurbs23 id="44">
          <DegreeU>1</DegreeU><DegreeV>1</DegreeV>
          <KnotsU>0 1</KnotsU><KnotMultiplicitiesU>2 2</KnotMultiplicitiesU>
          <KnotsV>0 1</KnotsV><KnotMultiplicitiesV>2 2</KnotMultiplicitiesV>
          <ControlPoints countU="2" countV="2">
            <CP><XYZ>0 0 0</XYZ></CP><CP><XYZ>0 10 0</XYZ></CP>
            <CP><XYZ>10 0 0</XYZ></CP><CP><XYZ>10 10 0</XYZ></CP>
          </ControlPoints>
          <Weights>1 1 1 1</Weights>
        </Nurbs23>
        <Plane id="45"><Origin>0 0 0</Origin><Normal>0 0 1</Normal><UDirection>1 0 0</UDirection></Plane>
      </SurfaceSet>
    </GeometrySet>
    <TopologySet>
      <VertexSet n="9">
        <Vertex id="50"><Point><Id>10</Id></Point></Vertex>
        <Vertex id="51"><Point><Id>11</Id></Point></Vertex>
        <Vertex id="52"><Point><Id>12</Id></Point></Vertex>
        <Vertex id="53"><Point><Id>13</Id></Point></Vertex>
        <Vertex id="54"><Point><Id>14</Id></Point></Vertex>
        <Vertex id="55"><Point><Id>15</Id></Point></Vertex>
        <Vertex id="56"><Point><Id>16</Id></Point></Vertex>
        <Vertex id="57"><Point><Id>17</Id></Point></Vertex>
        <Vertex id="58"><Point><Id>18</Id></Point></Vertex>
      </VertexSet>
      <EdgeSet n="9">
        <Edge id="60"><Curve><Id>20</Id></Curve><VertexBeg><Id>50</Id></VertexBeg><VertexEnd><Id>50</Id></VertexEnd><ParamRange>0 6.283185307179586</ParamRange></Edge>
        <Edge id="61"><Curve><Id>21</Id></Curve><VertexBeg><Id>51</Id></VertexBeg><VertexEnd><Id>51</Id></VertexEnd><ParamRange>0 6.283185307179586</ParamRange></Edge>
        <Edge id="62"><Curve><Id>22</Id></Curve><VertexBeg><Id>54</Id></VertexBeg><VertexEnd><Id>55</Id></VertexEnd><ParamRange>0 1</ParamRange></Edge>
        <Edge id="63"><Curve><Id>23</Id></Curve><VertexBeg><Id>52</Id></VertexBeg><VertexEnd><Id>52</Id></VertexEnd><ParamRange>0 6.283185307179586</ParamRange></Edge>
        <Edge id="64"><Curve><Id>24</Id></Curve><VertexBeg><Id>53</Id></VertexBeg><VertexEnd><Id>53</Id></VertexEnd><ParamRange>0 6.283185307179586</ParamRange></Edge>
        <Edge id="65"><Curve><Id>25</Id></Curve><VertexBeg><Id>55</Id></VertexBeg><VertexEnd><Id>56</Id></VertexEnd></Edge>
        <Edge id="66"><Curve><Id>26</Id></Curve><VertexBeg><Id>56</Id></VertexBeg><VertexEnd><Id>57</Id></VertexEnd></Edge>
        <Edge id="67"><Curve><Id>27</Id></Curve><VertexBeg><Id>57</Id></VertexBeg><VertexEnd><Id>54</Id></VertexEnd></Edge>
        <Edge id="68"><Curve><Id>28</Id></Curve><VertexBeg><Id>58</Id></VertexBeg><VertexEnd><Id>58</Id></VertexEnd><ParamRange>0 6.283185307179586</ParamRange></Edge>
      </EdgeSet>
      <LoopSet n="6">
        <Loop id="70"><CoEdges><CoEdge><EdgeOriented turned="true"><Id>60</Id></EdgeOriented><Curve12><Id>30</Id></Curve12><ParamRange>0 6.283185307179586</ParamRange></CoEdge></CoEdges></Loop>
        <Loop id="71"><CoEdges><CoEdge><EdgeOriented turned="false"><Id>61</Id></EdgeOriented></CoEdge></CoEdges></Loop>
        <Loop id="72"><CoEdges><CoEdge><EdgeOriented turned="true"><Id>63</Id></EdgeOriented></CoEdge></CoEdges></Loop>
        <Loop id="73"><CoEdges><CoEdge><EdgeOriented turned="false"><Id>64</Id></EdgeOriented></CoEdge></CoEdges></Loop>
        <Loop id="74">
          <CoEdges>
            <CoEdge><EdgeOriented turned="false"><Id>62</Id></EdgeOriented><Curve12><Id>32</Id></Curve12><ParamRange>0 1</ParamRange></CoEdge>
            <CoEdge><EdgeOriented turned="false"><Id>65</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="false"><Id>66</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="false"><Id>67</Id></EdgeOriented></CoEdge>
          </CoEdges>
        </Loop>
        <Loop id="75"><CoEdges><CoEdge><EdgeOriented turned="false"><Id>68</Id></EdgeOriented><Curve12><Id>31</Id></Curve12><ParamRange>0 6.283185307179586</ParamRange></CoEdge></CoEdges></Loop>
      </LoopSet>
      <FaceSet n="6">
        <Face id="80" turned="true"><Name>CylFace</Name><Surface><Id>40</Id></Surface><LoopIds><Id>70</Id><Id>71</Id></LoopIds></Face>
        <Face id="81" turned="false"><Name>ConeFace</Name><Surface><Id>41</Id></Surface><LoopIds><Id>72</Id><Id>73</Id></LoopIds></Face>
        <Face id="82" turned="false"><Name>SphereFace</Name><Surface><Id>42</Id></Surface></Face>
        <Face id="83" turned="false"><Name>TorusFace</Name><Surface><Id>43</Id></Surface></Face>
        <Face id="84" turned="true"><Name>NurbsFace</Name><Surface><Id>44</Id></Surface><LoopIds><Id>74</Id></LoopIds></Face>
        <Face id="85" turned="false"><Name>DiscFace</Name><Surface><Id>45</Id></Surface><LoopIds><Id>75</Id></LoopIds></Face>
      </FaceSet>
      <ShellSet n="6">
        <Shell id="86" closed="false"><FaceIds><Id>80</Id></FaceIds></Shell>
        <Shell id="87" closed="false"><FaceIds><Id>81</Id></FaceIds></Shell>
        <Shell id="88" closed="true"><FaceIds><Id>82</Id></FaceIds></Shell>
        <Shell id="89" closed="true"><FaceIds><Id>83</Id></FaceIds></Shell>
        <Shell id="95" closed="false"><FaceIds><Id>84</Id></FaceIds></Shell>
        <Shell id="96" closed="false"><FaceIds><Id>85</Id></FaceIds></Shell>
      </ShellSet>
      <BodySet n="6">
        <Body id="90"><ShellIds><Id>86</Id></ShellIds></Body>
        <Body id="91"><ShellIds><Id>87</Id></ShellIds></Body>
        <Body id="92"><ShellIds><Id>88</Id></ShellIds></Body>
        <Body id="93"><ShellIds><Id>89</Id></ShellIds></Body>
        <Body id="94"><ShellIds><Id>95</Id></ShellIds></Body>
        <Body id="97"><ShellIds><Id>96</Id></ShellIds></Body>
      </BodySet>
    </TopologySet>
  </Product>
</QIFDocument>"#;

    let output = decode_bytes(xml);
    let ir = output.ir();
    assert_clean_neutral(ir);
    assert_eq!(ir.geometry.bodies.len(), 6);
    assert_eq!(ir.geometry.faces.len(), 6);
    assert_eq!(ir.geometry.surfaces.len(), 6);
    assert_eq!(ir.geometry.curves.len(), 9);
    assert_eq!(ir.geometry.pcurves.len(), 3);

    let cyl_face = ir
        .geometry
        .faces
        .iter()
        .find(|f| f.name.as_deref() == Some("CylFace"))
        .expect("CylFace");
    assert_eq!(cyl_face.sense, Sense::Reversed);

    let nurbs_face = ir
        .geometry
        .faces
        .iter()
        .find(|f| f.name.as_deref() == Some("NurbsFace"))
        .expect("NurbsFace");
    assert_eq!(nurbs_face.sense, Sense::Reversed);

    assert!(ir.geometry.surfaces.iter().any(|s| matches!(
        &s.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(c))
            if (c.radius().get() - 10.0).abs() < 1e-9
    )));
    assert!(ir.geometry.surfaces.iter().any(|s| matches!(
        &s.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(c))
            if (c.half_angle().get() - 30.0_f64.to_radians()).abs() < 1e-9
    )));
    assert!(ir.geometry.surfaces.iter().any(|s| matches!(
        &s.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sp))
            if (sp.radius().get() - 10.0).abs() < 1e-9
    )));
    assert!(ir.geometry.surfaces.iter().any(|s| matches!(
        &s.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(t))
            if (t.major_radius().get() - 20.0).abs() < 1e-9
                && (t.minor_radius().get() - 5.0).abs() < 1e-9
    )));
    assert!(ir.geometry.surfaces.iter().any(|s| matches!(
        &s.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
    )));

    assert!(ir.geometry.curves.iter().any(|c| matches!(
        &c.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
    )));
    assert!(ir.geometry.curves.iter().any(|c| matches!(
        &c.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(_))
    )));
    assert!(ir.geometry.curves.iter().any(|c| matches!(
        &c.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
    )));

    assert!(ir
        .geometry
        .pcurves
        .iter()
        .any(|p| matches!(&p.geometry, PcurveGeometry::Line(_))));
    assert!(ir
        .geometry
        .pcurves
        .iter()
        .any(|p| matches!(&p.geometry, PcurveGeometry::Circle(_))));
    assert!(ir
        .geometry
        .pcurves
        .iter()
        .any(|p| matches!(&p.geometry, PcurveGeometry::Nurbs { .. })));

    assert!(
        !output
            .report()
            .losses
            .iter()
            .any(|note| QifLossCode::BrepDecodePending.matches_kind(&note.code)),
        "unexpected BrepDecodePending: {:?}",
        output.report().losses
    );
}

#[test]
fn lowers_semantic_pmi_bound_to_brep_faces_with_other_units_override() {
    let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0" idMax="300">
  <FileUnits>
    <PrimaryUnits>
      <LinearUnit>
        <SIUnitName>meter</SIUnitName>
        <UnitName>mm</UnitName>
        <UnitConversion><Factor>0.001</Factor></UnitConversion>
      </LinearUnit>
      <AngularUnit>
        <SIUnitName>radian</SIUnitName>
        <UnitName>degree</UnitName>
        <UnitConversion><Factor>0.017453292519943295</Factor></UnitConversion>
      </AngularUnit>
    </PrimaryUnits>
    <OtherUnits>
      <LinearUnit id="100">
        <SIUnitName>meter</SIUnitName>
        <UnitName>inch</UnitName>
        <UnitConversion><Factor>0.0254</Factor></UnitConversion>
      </LinearUnit>
    </OtherUnits>
  </FileUnits>
  <DatumDefinitions n="2">
    <DatumDefinition id="201">
      <DatumLabel>A</DatumLabel>
      <FeatureNominalIds><Id>210</Id></FeatureNominalIds>
    </DatumDefinition>
    <DatumDefinition id="202">
      <DatumLabel>B</DatumLabel>
      <FeatureNominalIds><Id>211</Id></FeatureNominalIds>
    </DatumDefinition>
  </DatumDefinitions>
  <DatumReferenceFrames n="1">
    <DatumReferenceFrame id="205">
      <Name>DRF_AB</Name>
      <Datums>
        <Datum>
          <Precedence>1</Precedence>
          <SimpleDatum><DatumDefinitionId><Id>201</Id></DatumDefinitionId></SimpleDatum>
        </Datum>
        <Datum>
          <Precedence>2</Precedence>
          <SimpleDatum>
            <DatumDefinitionId><Id>202</Id></DatumDefinitionId>
            <MaterialModifier><MaterialModifierEnum>MAXIMUM</MaterialModifierEnum></MaterialModifier>
          </SimpleDatum>
        </Datum>
      </Datums>
    </DatumReferenceFrame>
  </DatumReferenceFrames>
  <Product>
    <RootPart><Id>1</Id></RootPart>
    <PartSet n="1">
      <Part id="1">
        <Name>PmiBracket</Name>
        <DefinitionInternal id="2"><BodyIds n="1"><Id>90</Id></BodyIds></DefinitionInternal>
      </Part>
    </PartSet>
    <GeometrySet>
      <PointSet n="6">
        <Point id="10"><XYZ>0 0 0</XYZ></Point>
        <Point id="11"><XYZ>20 0 0</XYZ></Point>
        <Point id="12"><XYZ>20 20 0</XYZ></Point>
        <Point id="13"><XYZ>0 20 0</XYZ></Point>
        <Point id="14"><XYZ>15 10 0</XYZ></Point>
        <Point id="15"><XYZ>15 10 10</XYZ></Point>
      </PointSet>
      <Curve13Set n="6">
        <Line id="20"><StartPoint>0 0 0</StartPoint><EndPoint>20 0 0</EndPoint></Line>
        <Line id="21"><StartPoint>20 0 0</StartPoint><EndPoint>20 20 0</EndPoint></Line>
        <Line id="22"><StartPoint>20 20 0</StartPoint><EndPoint>0 20 0</EndPoint></Line>
        <Line id="23"><StartPoint>0 20 0</StartPoint><EndPoint>0 0 0</EndPoint></Line>
        <Circle13 id="24"><Center>10 10 0</Center><Axis>0 0 1</Axis><XDirection>1 0 0</XDirection><Radius>5</Radius></Circle13>
        <Circle13 id="25"><Center>10 10 10</Center><Axis>0 0 1</Axis><XDirection>1 0 0</XDirection><Radius>5</Radius></Circle13>
      </Curve13Set>
      <SurfaceSet n="2">
        <Plane id="30"><Origin>0 0 0</Origin><Normal>0 0 1</Normal><UDirection>1 0 0</UDirection></Plane>
        <Cylinder id="31"><Origin>10 10 0</Origin><Axis>0 0 1</Axis><XDirection>1 0 0</XDirection><Radius>5</Radius></Cylinder>
      </SurfaceSet>
    </GeometrySet>
    <TopologySet>
      <VertexSet n="6">
        <Vertex id="40"><Point><Id>10</Id></Point></Vertex>
        <Vertex id="41"><Point><Id>11</Id></Point></Vertex>
        <Vertex id="42"><Point><Id>12</Id></Point></Vertex>
        <Vertex id="43"><Point><Id>13</Id></Point></Vertex>
        <Vertex id="44"><Point><Id>14</Id></Point></Vertex>
        <Vertex id="45"><Point><Id>15</Id></Point></Vertex>
      </VertexSet>
      <EdgeSet n="6">
        <Edge id="50"><Curve><Id>20</Id></Curve><VertexBeg><Id>40</Id></VertexBeg><VertexEnd><Id>41</Id></VertexEnd></Edge>
        <Edge id="51"><Curve><Id>21</Id></Curve><VertexBeg><Id>41</Id></VertexBeg><VertexEnd><Id>42</Id></VertexEnd></Edge>
        <Edge id="52"><Curve><Id>22</Id></Curve><VertexBeg><Id>42</Id></VertexBeg><VertexEnd><Id>43</Id></VertexEnd></Edge>
        <Edge id="53"><Curve><Id>23</Id></Curve><VertexBeg><Id>43</Id></VertexBeg><VertexEnd><Id>40</Id></VertexEnd></Edge>
        <Edge id="54"><Curve><Id>24</Id></Curve><VertexBeg><Id>44</Id></VertexBeg><VertexEnd><Id>44</Id></VertexEnd><ParamRange>0 6.283185307179586</ParamRange></Edge>
        <Edge id="55"><Curve><Id>25</Id></Curve><VertexBeg><Id>45</Id></VertexBeg><VertexEnd><Id>45</Id></VertexEnd><ParamRange>0 6.283185307179586</ParamRange></Edge>
      </EdgeSet>
      <LoopSet n="4">
        <Loop id="60">
          <CoEdges>
            <CoEdge><EdgeOriented turned="false"><Id>50</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="false"><Id>51</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="false"><Id>52</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="false"><Id>53</Id></EdgeOriented></CoEdge>
          </CoEdges>
        </Loop>
        <Loop id="63"><CoEdges><CoEdge><EdgeOriented turned="false"><Id>54</Id></EdgeOriented></CoEdge></CoEdges></Loop>
        <Loop id="61"><CoEdges><CoEdge><EdgeOriented turned="true"><Id>54</Id></EdgeOriented></CoEdge></CoEdges></Loop>
        <Loop id="62"><CoEdges><CoEdge><EdgeOriented turned="false"><Id>55</Id></EdgeOriented></CoEdge></CoEdges></Loop>
      </LoopSet>
      <FaceSet n="2">
        <Face id="70" turned="false"><Name>DatumFaceA</Name><Surface><Id>30</Id></Surface><LoopIds><Id>60</Id><Id>63</Id></LoopIds></Face>
        <Face id="71" turned="false"><Name>BoreFaceB</Name><Surface><Id>31</Id></Surface><LoopIds><Id>61</Id><Id>62</Id></LoopIds></Face>
      </FaceSet>
      <ShellSet n="1">
        <Shell id="80" closed="false"><FaceIds><Id>70</Id><Id>71</Id></FaceIds></Shell>
      </ShellSet>
      <BodySet n="1">
        <Body id="90"><ShellIds><Id>80</Id></ShellIds></Body>
      </BodySet>
    </TopologySet>
  </Product>
  <Features>
    <FeatureDefinitions n="2">
      <PlaneFeatureDefinition id="208"/>
      <CylinderFeatureDefinition id="209"><Diameter>10</Diameter></CylinderFeatureDefinition>
    </FeatureDefinitions>
    <FeatureNominals n="2">
      <PlaneFeatureNominal id="210">
        <FeatureDefinitionId><Id>208</Id></FeatureDefinitionId>
        <EntityInternalIds><Id>70</Id></EntityInternalIds>
      </PlaneFeatureNominal>
      <CylinderFeatureNominal id="211">
        <FeatureDefinitionId><Id>209</Id></FeatureDefinitionId>
        <EntityInternalIds><Id>71</Id></EntityInternalIds>
      </CylinderFeatureNominal>
    </FeatureNominals>
    <FeatureItems n="2">
      <PlaneFeatureItem id="212"><FeatureNominalId><Id>210</Id></FeatureNominalId></PlaneFeatureItem>
      <CylinderFeatureItem id="213"><FeatureNominalId><Id>211</Id></FeatureNominalId></CylinderFeatureItem>
    </FeatureItems>
  </Features>
  <Characteristics>
    <CharacteristicDefinitions n="4">
      <FlatnessCharacteristicDefinition id="220">
        <ToleranceValue>0.05</ToleranceValue>
      </FlatnessCharacteristicDefinition>
      <PerpendicularityCharacteristicDefinition id="221">
        <ToleranceValue linearUnit="inch">0.004</ToleranceValue>
        <DatumReferenceFrameId><Id>205</Id></DatumReferenceFrameId>
      </PerpendicularityCharacteristicDefinition>
      <PositionCharacteristicDefinition id="222">
        <ToleranceValue>0.01</ToleranceValue>
        <UnitId><Id>100</Id></UnitId>
        <ZoneShape><CylindricalZone/></ZoneShape>
        <MaterialModifier><MaterialModifierEnum>MAXIMUM</MaterialModifierEnum></MaterialModifier>
        <DatumReferenceFrameId><Id>205</Id></DatumReferenceFrameId>
      </PositionCharacteristicDefinition>
      <DiameterCharacteristicDefinition id="223">
        <Tolerance>
          <PlusTolerance>0.02</PlusTolerance>
          <MinusTolerance>0.01</MinusTolerance>
        </Tolerance>
      </DiameterCharacteristicDefinition>
    </CharacteristicDefinitions>
    <CharacteristicNominals n="4">
      <FlatnessCharacteristicNominal id="230">
        <CharacteristicDefinitionId><Id>220</Id></CharacteristicDefinitionId>
        <FeatureNominalIds><Id>210</Id></FeatureNominalIds>
      </FlatnessCharacteristicNominal>
      <PerpendicularityCharacteristicNominal id="231">
        <CharacteristicDefinitionId><Id>221</Id></CharacteristicDefinitionId>
        <FeatureNominalIds><Id>211</Id></FeatureNominalIds>
      </PerpendicularityCharacteristicNominal>
      <PositionCharacteristicNominal id="232">
        <CharacteristicDefinitionId><Id>222</Id></CharacteristicDefinitionId>
        <FeatureNominalIds><Id>211</Id></FeatureNominalIds>
      </PositionCharacteristicNominal>
      <DiameterCharacteristicNominal id="233">
        <CharacteristicDefinitionId><Id>223</Id></CharacteristicDefinitionId>
        <TargetValue>10.0</TargetValue>
        <FeatureNominalIds><Id>211</Id></FeatureNominalIds>
      </DiameterCharacteristicNominal>
    </CharacteristicNominals>
    <CharacteristicItems n="4">
      <FlatnessCharacteristicItem id="240">
        <Name>FlatnessA</Name>
        <CharacteristicDefinitionId><Id>220</Id></CharacteristicDefinitionId>
        <CharacteristicNominalId><Id>230</Id></CharacteristicNominalId>
        <FeatureItemIds><Id>212</Id></FeatureItemIds>
      </FlatnessCharacteristicItem>
      <PerpendicularityCharacteristicItem id="241">
        <Name>PerpB</Name>
        <CharacteristicDefinitionId><Id>221</Id></CharacteristicDefinitionId>
        <CharacteristicNominalId><Id>231</Id></CharacteristicNominalId>
        <FeatureItemIds><Id>213</Id></FeatureItemIds>
      </PerpendicularityCharacteristicItem>
      <PositionCharacteristicItem id="242">
        <Name>PosB</Name>
        <CharacteristicDefinitionId><Id>222</Id></CharacteristicDefinitionId>
        <CharacteristicNominalId><Id>232</Id></CharacteristicNominalId>
        <FeatureItemIds><Id>213</Id></FeatureItemIds>
      </PositionCharacteristicItem>
      <DiameterCharacteristicItem id="243">
        <Name>DiaB</Name>
        <CharacteristicDefinitionId><Id>223</Id></CharacteristicDefinitionId>
        <CharacteristicNominalId><Id>233</Id></CharacteristicNominalId>
        <FeatureItemIds><Id>213</Id></FeatureItemIds>
      </DiameterCharacteristicItem>
    </CharacteristicItems>
  </Characteristics>
</QIFDocument>"#;

    let output = decode_bytes(xml);
    let ir = output.ir();
    assert_clean_neutral(ir);

    let face_a = ir
        .geometry
        .faces
        .iter()
        .find(|f| f.name.as_deref() == Some("DatumFaceA"))
        .expect("DatumFaceA");
    let face_b = ir
        .geometry
        .faces
        .iter()
        .find(|f| f.name.as_deref() == Some("BoreFaceB"))
        .expect("BoreFaceB");

    // 2 Datums + 1 DRF + 4 Characteristics = 7 annotations.
    assert_eq!(ir.model.pmi.len(), 7);

    let datum_a = ir
        .model
        .pmi
        .iter()
        .find(|a| matches!(&a.definition, PmiDefinition::Datum { identification: Some(l) } if l.as_str() == "A"))
        .expect("Datum A");
    assert_eq!(
        datum_a.targets[0].entity,
        PmiTarget::Face {
            face: face_a.id.clone()
        }
    );

    let datum_b = ir
        .model
        .pmi
        .iter()
        .find(|a| matches!(&a.definition, PmiDefinition::Datum { identification: Some(l) } if l.as_str() == "B"))
        .expect("Datum B");
    assert_eq!(
        datum_b.targets[0].entity,
        PmiTarget::Face {
            face: face_b.id.clone()
        }
    );

    let drf = ir
        .model
        .pmi
        .iter()
        .find(|a| matches!(&a.definition, PmiDefinition::DatumSystem { .. }))
        .expect("DRF");
    if let PmiDefinition::DatumSystem { references } = &drf.definition {
        assert_eq!(references.len(), 2);
        assert_eq!(references[0].datum, datum_a.id);
        assert_eq!(references[0].precedence.get(), 1);
        assert_eq!(references[1].datum, datum_b.id);
        assert_eq!(references[1].precedence.get(), 2);
        assert_eq!(
            references[1].modifiers,
            vec![DatumModifier::MaximumMaterialRequirement]
        );
    }

    // Flatness in primary mm.
    let flatness = ir
        .model
        .pmi
        .iter()
        .find(|a| a.name.as_deref() == Some("FlatnessA"))
        .expect("FlatnessA");
    assert_eq!(
        flatness.targets[0].entity,
        PmiTarget::Face {
            face: face_a.id.clone()
        }
    );
    assert!(matches!(
        &flatness.definition,
        PmiDefinition::GeometricTolerance {
            tolerance: GeometricToleranceKind::Flatness,
            magnitude: Some(m),
            ..
        } if (m.get().value.get() - 0.05).abs() < 1e-9
    ));

    // Perpendicularity with direct linearUnit="inch" attribute override: 0.004 in -> 0.1016 mm.
    let perp = ir
        .model
        .pmi
        .iter()
        .find(|a| a.name.as_deref() == Some("PerpB"))
        .expect("PerpB");
    assert!(matches!(
        &perp.definition,
        PmiDefinition::GeometricTolerance {
            tolerance: GeometricToleranceKind::Perpendicularity,
            magnitude: Some(m),
            ..
        } if (m.get().value.get() - 0.1016).abs() < 1e-9
    ));

    // Position with OtherUnits inch override: 0.01 in -> 0.254 mm!
    let pos = ir
        .model
        .pmi
        .iter()
        .find(|a| a.name.as_deref() == Some("PosB"))
        .expect("PosB");
    assert_eq!(
        pos.targets[0].entity,
        PmiTarget::Face {
            face: face_b.id.clone()
        }
    );
    if let PmiDefinition::GeometricTolerance {
        tolerance,
        magnitude,
        datum_system,
        modifiers,
        zones,
        ..
    } = &pos.definition
    {
        assert_eq!(tolerance, &GeometricToleranceKind::Position);
        let mag = magnitude.expect("magnitude").get();
        assert_eq!(mag.quantity, PmiQuantity::Length);
        assert!((mag.value.get() - 0.254).abs() < 1e-9);
        assert_eq!(datum_system.as_ref(), Some(&drf.id));
        assert_eq!(
            modifiers,
            &vec![ToleranceModifier::MaximumMaterialRequirement]
        );
        assert_eq!(zones.len(), 1);
        assert_eq!(zones[0].form, ToleranceZoneForm::CylindricalOrCircular);
    } else {
        panic!("expected GeometricTolerance for PosB");
    }

    // Raw native arena retains untouched value (0.01) and unit_id (100)!
    let char_arena = ir
        .native
        .namespace_any("qif")
        .expect("qif ns")
        .arenas()
        .get(ARENA_CHARACTERISTICS)
        .expect("char arena");
    let fields = char_arena[0].fields().expect("char fields");
    let defs = fields
        .get("characteristics")
        .and_then(|c| c.get("definitions"))
        .and_then(|d| d.as_array())
        .expect("char definitions");
    let raw_pos = defs
        .iter()
        .find(|d| d.get("id").and_then(serde_json::Value::as_u64) == Some(222))
        .expect("raw pos def");
    assert_eq!(
        raw_pos
            .get("tolerance_value")
            .and_then(serde_json::Value::as_f64),
        Some(0.01)
    );
    assert_eq!(
        raw_pos.get("unit_id").and_then(serde_json::Value::as_u64),
        Some(100)
    );

    // Dimensional tolerance (Diameter 10 +0.02/-0.01 mm).
    let dia = ir
        .model
        .pmi
        .iter()
        .find(|a| a.name.as_deref() == Some("DiaB"))
        .expect("DiaB");
    if let PmiDefinition::Dimension(dim) = &dia.definition {
        assert_eq!(dim.dimension, PmiDimensionKind::Diameter);
        assert!(matches!(
            dim.nominal,
            Some(Dimension::Literal(v)) if (v.value.get() - 10.0).abs() < 1e-9
        ));
        if let Some(Tolerance::Deviations(dev)) = &dim.tolerance {
            assert!((dev.lower.get() - (-0.01)).abs() < 1e-9);
            assert!((dev.upper.get() - 0.02).abs() < 1e-9);
        } else {
            panic!("expected Deviations tolerance");
        }
    } else {
        panic!("expected Dimension for DiaB");
    }

    // No pending losses for cleanly lowered B-rep and PMI.
    let losses = &output.report().losses;
    assert!(
        !losses
            .iter()
            .any(|note| QifLossCode::BrepDecodePending.matches_kind(&note.code)),
        "unexpected BrepDecodePending: {losses:?}"
    );
    assert!(
        !losses
            .iter()
            .any(|note| QifLossCode::PmiDecodePending.matches_kind(&note.code)),
        "unexpected PmiDecodePending: {losses:?}"
    );

    // Deterministic CADIR JSON round-trip.
    let first_json = json::to_string(ir).expect("json");
    let second = decode_bytes(xml);
    assert_eq!(first_json, json::to_string(second.ir()).expect("json 2"));
    let reparsed: CadIr = json::from_slice(first_json.as_bytes()).expect("roundtrip");
    assert_clean_neutral(&reparsed);
}

#[test]
fn emits_honest_pending_losses_for_unsupported_brep_and_pmi_constructs() {
    let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0" idMax="50">
  <FileUnits>
    <PrimaryUnits>
      <LinearUnit><UnitName>mm</UnitName></LinearUnit>
    </PrimaryUnits>
  </FileUnits>
  <Product>
    <GeometrySet>
      <Curve13Set n="1"><Hyperbola13 id="10"/></Curve13Set>
      <SurfaceSet n="1"><OffsetSurface23 id="11"/></SurfaceSet>
    </GeometrySet>
  </Product>
  <Characteristics>
    <CharacteristicDefinitions n="1">
      <SurfaceRoughnessCharacteristicDefinition id="20"><ToleranceValue>1.6</ToleranceValue></SurfaceRoughnessCharacteristicDefinition>
    </CharacteristicDefinitions>
  </Characteristics>
</QIFDocument>"#;

    let output = decode_bytes(xml);
    assert_clean_neutral(output.ir());
    let losses = &output.report().losses;
    assert!(losses
        .iter()
        .any(|note| QifLossCode::BrepDecodePending.matches_kind(&note.code)));
    assert!(losses
        .iter()
        .any(|note| QifLossCode::PmiDecodePending.matches_kind(&note.code)));
}
