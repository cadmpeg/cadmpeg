// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests for Wave 2 (`QIF-01` binary mesh arrays,
//! color/transparency appearances, `<ViewSet>` saved views, and extended
//! `QIF-03` semantic PMI lowering).

use std::io::Cursor;

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::pmi::modifiers::ToleranceModifier;
use cadmpeg_ir::pmi::{GeometricToleranceKind, PmiDefinition};
use cadmpeg_ir::tessellation::TessellationMesh;
use cadmpeg_ir::views::ViewProjection;
use cadmpeg_ir::CadIr;

use crate::loss::QifLossCode;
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

fn encode_b64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let n = (b0 << 16) | (b1 << 8) | b2;
        let idx =
            |shift: u32| -> usize { usize::from(u8::try_from((n >> shift) & 63).unwrap_or(0)) };
        out.push(char::from(TABLE[idx(18)]));
        out.push(char::from(TABLE[idx(12)]));
        if chunk.len() > 1 {
            out.push(char::from(TABLE[idx(6)]));
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(char::from(TABLE[idx(0)]));
        } else {
            out.push('=');
        }
    }
    out
}

fn pack_f32(values: &[f32]) -> String {
    let mut bytes = Vec::with_capacity(values.len() * 4);
    for &v in values {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    encode_b64(&bytes)
}

fn pack_f64(values: &[f64]) -> String {
    let mut bytes = Vec::with_capacity(values.len() * 8);
    for &v in values {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    encode_b64(&bytes)
}

fn pack_u16(values: &[u16]) -> String {
    let mut bytes = Vec::with_capacity(values.len() * 2);
    for &v in values {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    encode_b64(&bytes)
}

fn pack_u32(values: &[u32]) -> String {
    let mut bytes = Vec::with_capacity(values.len() * 4);
    for &v in values {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    encode_b64(&bytes)
}

fn pack_u64(values: &[u64]) -> String {
    let mut bytes = Vec::with_capacity(values.len() * 8);
    for &v in values {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    encode_b64(&bytes)
}

#[test]
fn decodes_binary_surface_and_face_meshes_across_widths_with_zero_losses() {
    let verts_f32 = pack_f32(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    // Deliberately non-unit normals to verify normalization.
    let norms_f32 = pack_f32(&[0.0, 0.0, 2.0, 0.0, 0.0, 5.0, 0.0, 0.0, 3.0]);
    let tris_u32 = pack_u32(&[0, 1, 2]);

    let verts_f64 = pack_f64(&[0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 2.0, 0.0]);
    let norms_f64 = pack_f64(&[0.0, 0.0, 4.0, 0.0, 0.0, 4.0, 0.0, 0.0, 4.0]);
    let tris_u64 = pack_u64(&[0, 1, 2]);

    let tris_u16 = pack_u16(&[0, 1, 2]);

    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0" idMax="100">
  <FileUnits>
    <PrimaryUnits>
      <LinearUnit>
        <SIUnitName>meter</SIUnitName>
        <UnitName>inch</UnitName>
        <UnitConversion><Factor>0.0254</Factor></UnitConversion>
      </LinearUnit>
    </PrimaryUnits>
  </FileUnits>
  <Product>
    <RootPart><Id>1</Id></RootPart>
    <PartSet n="1">
      <Part id="1"><Name>BinaryMeshPart</Name></Part>
    </PartSet>
    <GeometrySet>
      <SurfaceSet n="3">
        <SurfaceMesh id="10">
          <Name>BinMeshF32U32</Name>
          <VerticesBinary count="3" sizeBit="32" elementType="float">{verts_f32}</VerticesBinary>
          <NormalsBinary count="3" sizeBit="32" elementType="float">{norms_f32}</NormalsBinary>
          <TrianglesBinary count="1" sizeBit="32" elementType="uint32">{tris_u32}</TrianglesBinary>
        </SurfaceMesh>
        <SurfaceMesh id="11">
          <Name>BinMeshF64U64</Name>
          <VerticesBinary count="3">{verts_f64}</VerticesBinary>
          <NormalsBinary count="3">{norms_f64}</NormalsBinary>
          <TrianglesBinary count="1">{tris_u64}</TrianglesBinary>
        </SurfaceMesh>
        <SurfaceMesh id="12">
          <Name>FaceMeshBacking</Name>
          <VerticesBinary count="3">{verts_f32}</VerticesBinary>
        </SurfaceMesh>
      </SurfaceSet>
    </GeometrySet>
    <TopologySet>
      <FaceSet n="1">
        <FaceMesh id="20">
          <Name>BinFaceMeshU16</Name>
          <Surface><Id>12</Id></Surface>
          <TrianglesBinary count="1" elementType="uint16">{tris_u16}</TrianglesBinary>
        </FaceMesh>
      </FaceSet>
    </TopologySet>
  </Product>
</QIFDocument>"#
    );

    let result = decode_bytes(xml.as_bytes());
    let ir = result.ir();
    assert_clean_neutral(ir);
    assert!(
        result.report().losses.is_empty(),
        "expected 0 losses, got: {:#?}",
        result.report().losses
    );

    assert_eq!(ir.model.tessellations.len(), 3);
    let m10 = ir
        .model
        .tessellations
        .iter()
        .find(|t| t.id.as_str().ends_with("#10"))
        .expect("SurfaceMesh 10");
    match m10.mesh() {
        TessellationMesh::ShadedList {
            vertices,
            triangles,
        } => {
            assert_eq!(vertices.len(), 3);
            assert_eq!(triangles, &[[0, 1, 2]]);
            assert!((vertices[1].position.get().x - 25.4).abs() < 1e-5);
            assert!((vertices[0].normal.get().z - 1.0).abs() < 1e-9);
        }
        other => panic!("expected ShadedList for m10, got {other:?}"),
    }

    let m11 = ir
        .model
        .tessellations
        .iter()
        .find(|t| t.id.as_str().ends_with("#11"))
        .expect("SurfaceMesh 11");
    assert!((m11.vertices()[1].get().x - 50.8).abs() < 1e-9);

    let fm20 = ir
        .model
        .tessellations
        .iter()
        .find(|t| t.id.as_str().contains("face-mesh#20"))
        .expect("FaceMesh 20");
    assert_eq!(fm20.vertices().len(), 3);
    assert!((fm20.vertices()[2].get().y - 25.4).abs() < 1e-5);
}

#[test]
fn reports_honest_losses_for_ambiguous_or_corrupt_binary_meshes() {
    let nan_verts = pack_f32(&[0.0, f32::NAN, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    let zero_norms = pack_f32(&[0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
    let good_verts = pack_f32(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    let oob_tris = pack_u32(&[0, 1, 9]);
    let short_tris = pack_u32(&[0, 1]);

    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0">
  <FileUnits>
    <PrimaryUnits>
      <LinearUnit><UnitName>mm</UnitName><UnitConversion><Factor>0.001</Factor></UnitConversion></LinearUnit>
    </PrimaryUnits>
  </FileUnits>
  <Product>
    <GeometrySet>
      <SurfaceSet n="6">
        <SurfaceMesh id="1">
          <VerticesBinary>AAAA</VerticesBinary>
          <TrianglesBinary>AAAA</TrianglesBinary>
        </SurfaceMesh>
        <SurfaceMesh id="2">
          <VerticesBinary count="3" sizeBit="24">{good_verts}</VerticesBinary>
          <TrianglesBinary count="1" sizeBit="32">{short_tris}</TrianglesBinary>
        </SurfaceMesh>
        <SurfaceMesh id="3">
          <VerticesBinary count="3">!!!bad!!!</VerticesBinary>
          <TrianglesBinary count="1">{short_tris}</TrianglesBinary>
        </SurfaceMesh>
        <SurfaceMesh id="4">
          <VerticesBinary count="3">{nan_verts}</VerticesBinary>
          <TrianglesBinary count="1">{oob_tris}</TrianglesBinary>
        </SurfaceMesh>
        <SurfaceMesh id="5">
          <VerticesBinary count="3">{good_verts}</VerticesBinary>
          <NormalsBinary count="3">{zero_norms}</NormalsBinary>
          <TrianglesBinary count="1">{short_tris}</TrianglesBinary>
        </SurfaceMesh>
        <SurfaceMesh id="6">
          <VerticesBinary count="3">{good_verts}</VerticesBinary>
          <TrianglesBinary count="1">{oob_tris}</TrianglesBinary>
        </SurfaceMesh>
      </SurfaceSet>
    </GeometrySet>
  </Product>
</QIFDocument>"#
    );

    let result = decode_bytes(xml.as_bytes());
    assert_clean_neutral(result.ir());
    assert!(result.ir().model.tessellations.is_empty());

    let losses = &result.report().losses;
    let pending_count = losses
        .iter()
        .filter(|n| QifLossCode::BinaryMeshPending.matches_kind(&n.code))
        .count();
    let invalid_count = losses
        .iter()
        .filter(|n| QifLossCode::MeshInvalid.matches_kind(&n.code))
        .count();
    assert!(
        pending_count >= 2,
        "expected >= 2 BinaryMeshPending losses, got {pending_count}: {losses:#?}"
    );
    assert!(
        invalid_count >= 4,
        "expected >= 4 MeshInvalid losses, got {invalid_count}: {losses:#?}"
    );
}

#[test]
fn lowers_deduplicated_color_and_transparency_appearances_cleanly() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0" idMax="200">
  <FileUnits>
    <PrimaryUnits>
      <LinearUnit><UnitName>mm</UnitName><UnitConversion><Factor>0.001</Factor></UnitConversion></LinearUnit>
    </PrimaryUnits>
  </FileUnits>
  <Product>
    <RootAssembly><Id>10</Id></RootAssembly>
    <PartSet n="1">
      <Part id="1">
        <Name>ColoredPart</Name>
        <Color>255 0 0</Color>
        <DefinitionInternal id="2"><BodyIds n="1"><Id>100</Id></BodyIds></DefinitionInternal>
      </Part>
    </PartSet>
    <AssemblySet n="1">
      <Assembly id="10">
        <Name>TopAsm</Name>
        <DefinitionInternal id="11"><ComponentIds n="1"><Id>20</Id></ComponentIds></DefinitionInternal>
      </Assembly>
    </AssemblySet>
    <ComponentSet n="1">
      <Component id="20">
        <Name>Inst</Name>
        <Part><Id>1</Id></Part>
        <Color>0.0 0.5 1.0</Color>
        <Transparency>0.25</Transparency>
      </Component>
    </ComponentSet>
    <GeometrySet>
      <PointSet n="3">
        <Point id="30"><XYZ>0 0 0</XYZ></Point>
        <Point id="31"><XYZ>10 0 0</XYZ></Point>
        <Point id="32"><XYZ>0 10 0</XYZ></Point>
      </PointSet>
      <Curve13Set n="3">
        <Line id="40"><StartPoint>0 0 0</StartPoint><EndPoint>10 0 0</EndPoint></Line>
        <Line id="41"><StartPoint>10 0 0</StartPoint><EndPoint>0 10 0</EndPoint></Line>
        <Line id="42"><StartPoint>0 10 0</StartPoint><EndPoint>0 0 0</EndPoint></Line>
      </Curve13Set>
      <SurfaceSet n="2">
        <Plane id="60"><Origin>0 0 0</Origin><Normal>0 0 1</Normal><UDirection>1 0 0</UDirection></Plane>
        <SurfaceMesh id="70">
          <Color>255 0 0</Color>
          <Vertices>0 0 0 10 0 0 0 10 0</Vertices>
          <Triangles>0 1 2</Triangles>
        </SurfaceMesh>
      </SurfaceSet>
    </GeometrySet>
    <TopologySet>
      <VertexSet n="3">
        <Vertex id="35"><Point><Id>30</Id></Point></Vertex>
        <Vertex id="36"><Point><Id>31</Id></Point></Vertex>
        <Vertex id="37"><Point><Id>32</Id></Point></Vertex>
      </VertexSet>
      <EdgeSet n="3">
        <Edge id="50"><Curve><Id>40</Id></Curve><VertexBeg><Id>35</Id></VertexBeg><VertexEnd><Id>36</Id></VertexEnd></Edge>
        <Edge id="51"><Curve><Id>41</Id></Curve><VertexBeg><Id>36</Id></VertexBeg><VertexEnd><Id>37</Id></VertexEnd></Edge>
        <Edge id="52"><Curve><Id>42</Id></Curve><VertexBeg><Id>37</Id></VertexBeg><VertexEnd><Id>35</Id></VertexEnd></Edge>
      </EdgeSet>
      <LoopSet n="1">
        <Loop id="80">
          <CoEdges>
            <CoEdge><EdgeOriented turned="false"><Id>50</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="false"><Id>51</Id></EdgeOriented></CoEdge>
            <CoEdge><EdgeOriented turned="false"><Id>52</Id></EdgeOriented></CoEdge>
          </CoEdges>
        </Loop>
      </LoopSet>
      <FaceSet n="1">
        <Face id="90" turned="false">
          <Color>0.2 0.8 0.2</Color>
          <Surface><Id>60</Id></Surface>
          <LoopIds n="1"><Id>80</Id></LoopIds>
        </Face>
      </FaceSet>
      <ShellSet n="1">
        <Shell id="99" closed="false"><FaceIds n="1"><Id>90</Id></FaceIds></Shell>
      </ShellSet>
      <BodySet n="1">
        <Body id="100">
          <Color>0.0 0.5 1.0</Color>
          <Transparency>0.25</Transparency>
          <ShellIds n="1"><Id>99</Id></ShellIds>
        </Body>
      </BodySet>
    </TopologySet>
  </Product>
</QIFDocument>"#;

    let result = decode_bytes(xml.as_bytes());
    let ir = result.ir();
    assert_clean_neutral(ir);

    // 5 bindings (Part, Component, SurfaceMesh, Face, Body) deduplicated to 3 unique appearances.
    assert_eq!(ir.model.appearances.len(), 3);
    assert_eq!(ir.model.appearance_bindings.len(), 5);

    let comp_binding = ir
        .model
        .appearance_bindings
        .iter()
        .find(|b| matches!(b.target.entity, AppearanceTarget::Occurrence(_)))
        .expect("occurrence binding");
    assert_eq!(comp_binding.precedence, Some(AppearancePrecedence::Outer));
    let comp_app = ir
        .model
        .appearances
        .iter()
        .find(|a| a.id == comp_binding.appearance)
        .expect("component appearance");
    let color = comp_app.base_color.expect("base color");
    assert!((color.g.get() - 0.5).abs() < 1e-9);
    assert!((color.b.get() - 1.0).abs() < 1e-9);
    assert!((color.a.get() - 0.75).abs() < 1e-9);

    for binding in &ir.model.appearance_bindings {
        if matches!(
            binding.target.entity,
            AppearanceTarget::Face(_)
                | AppearanceTarget::Body(_)
                | AppearanceTarget::Tessellation(_)
                | AppearanceTarget::Definition(_)
        ) {
            assert_eq!(binding.precedence, None);
        }
    }
}

#[test]
fn lowers_viewset_saved_views_and_extended_pmi_characteristics() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0" idMax="400">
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
  <DatumDefinitions n="2">
    <DatumDefinition id="1"><DatumLabel>A</DatumLabel></DatumDefinition>
    <DatumDefinition id="2"><DatumLabel>B</DatumLabel></DatumDefinition>
  </DatumDefinitions>
  <DatumReferenceFrames n="2">
    <DatumReferenceFrame id="10">
      <Name>DRF-AB</Name>
      <Datums>
        <Datum><SimpleDatum><DatumDefinitionId>1</DatumDefinitionId></SimpleDatum><Precedence>1</Precedence></Datum>
        <Datum><SimpleDatum><DatumDefinitionId>2</DatumDefinitionId></SimpleDatum><Precedence>2</Precedence></Datum>
      </Datums>
    </DatumReferenceFrame>
    <DatumReferenceFrame id="11">
      <Name>DRF-A</Name>
      <Datums>
        <Datum><SimpleDatum><DatumDefinitionId>1</DatumDefinitionId></SimpleDatum><Precedence>1</Precedence></Datum>
      </Datums>
    </DatumReferenceFrame>
  </DatumReferenceFrames>
  <Product>
    <ViewSet n="2">
      <SavedView id="1">
        <Name>IsoOrtho</Name>
        <Home>true</Home>
        <Camera>
          <Location>100 100 100</Location>
          <Direction>-1 -1 -1</Direction>
          <Up>0 0 1</Up>
          <Scale>150</Scale>
        </Camera>
      </SavedView>
      <View id="2">
        <Name>FrontPersp</Name>
        <Home>true</Home>
        <Eye>0 -200 0</Eye>
        <Target>0 0 0</Target>
        <Up>0 0 1</Up>
        <Fov>45</Fov>
      </View>
    </ViewSet>
  </Product>
  <Characteristics>
    <CharacteristicDefinitions n="8">
      <PositionCharacteristicDefinition id="100">
        <ToleranceValue>0.25</ToleranceValue>
        <DatumReferenceFrameId>10</DatumReferenceFrameId>
        <MaterialCondition><MaterialModifierEnum>MMC</MaterialModifierEnum></MaterialCondition>
        <ProjectedToleranceZone><Length>12.5</Length></ProjectedToleranceZone>
        <CompositeSegment>
          <ToleranceValue>0.05</ToleranceValue>
          <DatumReferenceFrameId>11</DatumReferenceFrameId>
        </CompositeSegment>
      </PositionCharacteristicDefinition>
      <PositionCharacteristicDefinition id="101">
        <ToleranceValue>0.08</ToleranceValue>
        <DatumReferenceFrameId>11</DatumReferenceFrameId>
        <CompositeOf><Id>100</Id></CompositeOf>
      </PositionCharacteristicDefinition>
      <CircularRunoutCharacteristicDefinition id="102">
        <ToleranceValue>0.03</ToleranceValue>
        <DatumReferenceFrameId>11</DatumReferenceFrameId>
      </CircularRunoutCharacteristicDefinition>
      <TotalRunoutToleranceCharacteristicDefinition id="103">
        <ToleranceValue>0.06</ToleranceValue>
        <DatumReferenceFrameId>11</DatumReferenceFrameId>
      </TotalRunoutToleranceCharacteristicDefinition>
      <ProfileLineCharacteristicDefinition id="104">
        <ToleranceValue>0.1</ToleranceValue>
      </ProfileLineCharacteristicDefinition>
      <ProfileSurfaceCharacteristicDefinition id="105">
        <ToleranceValue>0.2</ToleranceValue>
        <MaterialCondition><MaterialModifierEnum>ALL_AROUND</MaterialModifierEnum></MaterialCondition>
      </ProfileSurfaceCharacteristicDefinition>
      <ConcentricityCharacteristicDefinition id="106">
        <ToleranceValue>0.04</ToleranceValue>
        <DatumReferenceFrameId>11</DatumReferenceFrameId>
      </ConcentricityCharacteristicDefinition>
      <SymmetryCharacteristicDefinition id="107">
        <ToleranceValue>0.05</ToleranceValue>
        <DatumReferenceFrameId>11</DatumReferenceFrameId>
      </SymmetryCharacteristicDefinition>
      <ThreadPitchCharacteristicDefinition id="199">
        <ToleranceValue>0.02</ToleranceValue>
      </ThreadPitchCharacteristicDefinition>
    </CharacteristicDefinitions>
  </Characteristics>
</QIFDocument>"#;

    let result = decode_bytes(xml.as_bytes());
    let ir = result.ir();
    assert_clean_neutral(ir);

    // Saved views: 1 orthographic (home=true) + 1 perspective (home deduplicated to false).
    assert_eq!(ir.model.saved_views.len(), 2);
    let ortho = &ir.model.saved_views[0];
    assert_eq!(ortho.name.as_deref(), Some("IsoOrtho"));
    assert!(ortho.home);
    assert!(matches!(
        ortho.camera.as_ref().expect("ortho camera").projection,
        ViewProjection::Orthographic { height } if (height.get() - 150.0).abs() < 1e-9
    ));
    let persp = &ir.model.saved_views[1];
    assert_eq!(persp.name.as_deref(), Some("FrontPersp"));
    assert!(!persp.home);
    assert!(matches!(
        persp.camera.as_ref().expect("persp camera").projection,
        ViewProjection::Perspective { field_of_view }
            if (field_of_view.get() - std::f64::consts::FRAC_PI_4).abs() < 1e-9
    ));

    // Projected tolerance zone modifier preserved on definition 100.
    let pos_100 = ir
        .model
        .pmi
        .iter()
        .find(|a| a.id.as_str().ends_with("characteristic#100"))
        .expect("pos 100");
    match &pos_100.definition {
        PmiDefinition::GeometricTolerance {
            tolerance,
            modifiers,
            ..
        } => {
            assert_eq!(*tolerance, GeometricToleranceKind::Position);
            assert!(modifiers.iter().any(|m| matches!(
                m,
                ToleranceModifier::ProjectedZone { length: Some(l) } if (l.get() - 12.5).abs() < 1e-9
            )));
            assert!(modifiers
                .iter()
                .any(|m| matches!(m, ToleranceModifier::MaximumMaterialRequirement)));
        }
        other => panic!("expected GeometricTolerance, got {other:?}"),
    }

    // Both inline composite segment and cross-reference CompositeOf link to pos 100.
    let inline_seg = ir
        .model
        .pmi
        .iter()
        .find(|a| a.id.as_str().contains("composite"))
        .expect("inline composite segment");
    assert!(matches!(
        &inline_seg.definition,
        PmiDefinition::GeometricTolerance { composite_of: Some(p), .. } if p == &pos_100.id
    ));
    let xref_seg = ir
        .model
        .pmi
        .iter()
        .find(|a| a.id.as_str().ends_with("characteristic#101"))
        .expect("xref composite segment");
    assert!(matches!(
        &xref_seg.definition,
        PmiDefinition::GeometricTolerance { composite_of: Some(p), .. } if p == &pos_100.id
    ));

    // All extended geometric tolerance kinds lowered.
    let kinds: Vec<GeometricToleranceKind> = ir
        .model
        .pmi
        .iter()
        .filter_map(|a| match &a.definition {
            PmiDefinition::GeometricTolerance { tolerance, .. } => Some(tolerance.clone()),
            _ => None,
        })
        .collect();
    for expected in [
        GeometricToleranceKind::Position,
        GeometricToleranceKind::CircularRunout,
        GeometricToleranceKind::TotalRunout,
        GeometricToleranceKind::LineProfile,
        GeometricToleranceKind::SurfaceProfile,
        GeometricToleranceKind::Concentricity,
        GeometricToleranceKind::Symmetry,
    ] {
        assert!(kinds.contains(&expected), "missing {expected:?}");
    }

    // Unsupported ThreadPitch still honestly reports PmiDecodePending.
    assert!(result
        .report()
        .losses
        .iter()
        .any(|n| QifLossCode::PmiDecodePending.matches_kind(&n.code)));

    // Deterministic CADIR JSON round-trip.
    let second = decode_bytes(xml.as_bytes());
    let first_json = json::to_string(ir).expect("json 1");
    let second_json = json::to_string(second.ir()).expect("json 2");
    assert_eq!(first_json, second_json);
    let reparsed: CadIr = json::from_slice(first_json.as_bytes()).expect("reparse");
    assert_clean_neutral(&reparsed);
}

#[test]
fn a_datum_frame_with_a_missing_doubled_or_skipped_precedence_states_no_datum_system() {
    let datum = |id: u32, precedence: &str| {
        format!(
            "<Datum><SimpleDatum><DatumDefinitionId>{id}</DatumDefinitionId></SimpleDatum>{precedence}</Datum>"
        )
    };
    let at = |place: u32| format!("<Precedence>{place}</Precedence>");
    for second in [
        String::new(),
        at(1),
        at(3),
        "<Precedence>x</Precedence>".to_owned(),
    ] {
        let document = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0">
  <DatumDefinitions n="2">
    <DatumDefinition id="1"><DatumLabel>A</DatumLabel></DatumDefinition>
    <DatumDefinition id="2"><DatumLabel>B</DatumLabel></DatumDefinition>
  </DatumDefinitions>
  <DatumReferenceFrames n="1">
    <DatumReferenceFrame id="10"><Datums>{}{}</Datums></DatumReferenceFrame>
  </DatumReferenceFrames>
</QIFDocument>"#,
            datum(1, &at(1)),
            datum(2, &second),
        );
        let decoded = decode_bytes(document.as_bytes());
        assert!(
            !decoded.ir().model.pmi.iter().any(|annotation| matches!(
                annotation.definition,
                PmiDefinition::DatumSystem { .. }
            )),
            "{second}"
        );
        assert!(
            decoded
                .report()
                .losses
                .iter()
                .any(|loss| loss.message.contains("DatumReferenceFrame id=10")),
            "{second}: {:?}",
            decoded.report().losses
        );
    }
}
