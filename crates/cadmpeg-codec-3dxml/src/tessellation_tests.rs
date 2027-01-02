// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests for `3DXML` XML `<XMLRepresentation>`
//! tessellation lowering and `<SurfaceAttributes>` /
//! `<DefaultView>` / `CATMaterialRef.3dxml` appearance bindings.

use std::io::Cursor;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::tessellation::{Meshed, TextureCoordinateAddressing};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_test_support::zip_fixture::{archive, deflate_stored_block, RawEntry, DEFLATE};

use crate::loss::ThreeDxmlLossCode;
use crate::ThreeDxmlCodec;

const MANIFEST_BOX: &[u8] = br#"<?xml version="1.0" encoding="utf-8" ?>
<Manifest xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="Manifest.xsd">
	<Root>Model.3dxml</Root>
	<Date>2026-04-01</Date>
	<WithAuthoringData>false</WithAuthoringData>
</Manifest>
"#;

fn decode_design(bytes: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    };
    ThreeDxmlCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("decode succeeds")
}

fn signed_volume(ir: &cadmpeg_ir::CadIr, tess_idx: usize) -> f64 {
    let tess = &ir.model.tessellations[tess_idx];
    let verts = tess.vertices();
    let mut vol6 = 0.0_f64;
    for [i0, i1, i2] in tess.triangles() {
        let p0 = verts[usize::try_from(i0).expect("vertex index")].get();
        let p1 = verts[usize::try_from(i1).expect("vertex index")].get();
        let p2 = verts[usize::try_from(i2).expect("vertex index")].get();
        let cx = p1.y * p2.z - p1.z * p2.y;
        let cy = p1.z * p2.x - p1.x * p2.z;
        let cz = p1.x * p2.y - p1.y * p2.x;
        vol6 += p0.x * cx + p0.y * cy + p0.z * cz;
    }
    vol6 / 6.0
}

fn build_archive(model_xml: &[u8], extra: &[(&str, &[u8])]) -> Vec<u8> {
    let mut entries = vec![
        RawEntry::compressed(
            "Manifest.xml",
            DEFLATE,
            &deflate_stored_block(MANIFEST_BOX),
            MANIFEST_BOX,
        ),
        RawEntry::stored("Model.3dxml", model_xml),
    ];
    for &(name, data) in extra {
        entries.push(RawEntry::stored(name, data));
    }
    archive(&entries)
}

#[test]
fn a_file_with_meshes_states_transferred_geometry() {
    let model = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Header><SchemaVersion>4.3</SchemaVersion></Header>
	<ProductStructure root="1">
		<Reference3D xsi:type="Reference3DType" id="1" name="Box"/>
		<ReferenceRep xsi:type="ReferenceRepType" id="2" name="Box" format="TESSELLATED" associatedFile="urn:3DXML:Box.3DRep"/>
		<InstanceRep xsi:type="InstanceRepType" id="3" name="Box"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>2</IsInstanceOf></InstanceRep>
	</ProductStructure>
</Model_3dxml>
"#;
    let rep = br#"<?xml version="1.0" encoding="utf-8" ?>
<XMLRepresentation xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Root xsi:type="BagRepType" id="1">
		<Rep xsi:type="PolygonalRepType" id="2">
			<VertexBuffer><Positions>0 0 0  10 0 0  0 10 0</Positions></VertexBuffer>
			<Faces><Face triangles="0 1 2"/></Faces>
		</Rep>
	</Root>
</XMLRepresentation>
"#;
    let result = decode_design(&build_archive(model, &[("Box.3DRep", rep)]));
    assert!(!result.ir().model.tessellations.is_empty());
    assert!(result.report().geometry_transferred());
}

#[test]
fn decodes_closed_box_strips_with_positive_signed_volume() {
    // Closed unit cube [0,10] x [0,20] x [0,30] (volume = 6000 mm^3),
    // encoded as six outward-oriented 4-vertex triangle strips.
    let model = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Header>
		<SchemaVersion>4.3</SchemaVersion>
		<Title>Unit Box Strips</Title>
	</Header>
	<ProductStructure root="1">
		<Reference3D id="1" name="BoxPart"/>
		<ReferenceRep id="2" name="BoxRep" format="TESSELLATED" version="1.2" associatedFile="urn:3DXML:Box.3DRep"/>
		<InstanceRep id="3" name="BoxInstRep">
			<IsAggregatedBy>1</IsAggregatedBy>
			<IsInstanceOf>2</IsInstanceOf>
		</InstanceRep>
	</ProductStructure>
</Model_3dxml>
"#;
    // 24 distinct face-corner vertices (4 per face) so outward strips give exact +6000 volume:
    // Each strip [a, b, c, d] emits (a,b,c) and (b,d,c).
    let rep = br#"<?xml version="1.0" encoding="utf-8" ?>
<XMLRepresentation version="1.2" xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Root xsi:type="BagRepType">
		<SurfaceAttributes>
			<Color xsi:type="RGBAColorType" red="0.2" green="0.5" blue="0.8" alpha="1.0"/>
		</SurfaceAttributes>
		<Rep xsi:type="PolygonalRepType" name="BoxMesh">
			<VertexBuffer>
				<Positions>
					0 0 0  0 20 0  10 0 0  10 20 0
					0 0 30  10 0 30  0 20 30  10 20 30
					0 0 0  10 0 0  0 0 30  10 0 30
					0 20 0  0 20 30  10 20 0  10 20 30
					0 0 0  0 0 30  0 20 0  0 20 30
					10 0 0  10 20 0  10 0 30  10 20 30
				</Positions>
			</VertexBuffer>
			<Faces>
				<Face strips="0 1 2 3, 4 5 6 7, 8 9 10 11, 12 13 14 15, 16 17 18 19, 20 21 22 23"/>
			</Faces>
		</Rep>
	</Root>
</XMLRepresentation>
"#;
    let bytes = build_archive(model, &[("Box.3DRep", rep)]);
    let result = decode_design(&bytes);
    let ir = result.ir();

    assert_eq!(ir.model.tessellations.len(), 1);
    let tess = &ir.model.tessellations[0];
    assert_eq!(tess.vertex_count(), 24);
    assert_eq!(tess.triangle_count(), 12);
    assert!(matches!(
        &tess.of,
        Meshed::Definition { name: Some(n), .. } if n.as_str() == "BoxMesh"
    ));

    let vol = signed_volume(ir, 0);
    assert!(
        (vol - 6000.0).abs() < 1e-6,
        "expected signed volume +6000.0, got {vol}"
    );

    // Inherited BagRepType surface color bound to tessellation.
    assert_eq!(ir.model.appearances.len(), 1);
    let app = &ir.model.appearances[0];
    let c = app.base_color.expect("base color");
    assert!((c.r() - 0.2).abs() < 1e-9);
    assert!((c.g() - 0.5).abs() < 1e-9);
    assert!((c.b() - 0.8).abs() < 1e-9);
    assert!((c.a() - 1.0).abs() < 1e-9);
    assert!(ir.model.appearance_bindings.iter().any(|b| {
        matches!(&b.target.entity, AppearanceTarget::Tessellation(id) if id == &tess.id)
    }));

    // Clean XML tessellation emits no BodyDecodePending or MaterialDecodePending.
    let losses = &result.report().losses;
    assert!(
        !losses
            .iter()
            .any(|l| ThreeDxmlLossCode::BodyDecodePending.matches(l)),
        "unexpected BodyDecodePending: {losses:?}"
    );
    assert!(
        !losses
            .iter()
            .any(|l| ThreeDxmlLossCode::MaterialDecodePending.matches(l)),
        "unexpected MaterialDecodePending: {losses:?}"
    );
}

#[test]
fn decodes_triangles_fans_normals_uvs_nested_bags_face_colors_and_polylines() {
    let model = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Header><SchemaVersion>4.3</SchemaVersion><Title>Rich Rep</Title></Header>
	<ProductStructure root="1">
		<Reference3D id="1" name="Part"/>
		<ReferenceRep id="2" name="RichRep" format="TESSELLATED" version="1.2" associatedFile="urn:3DXML:Rich.3DRep"/>
		<InstanceRep id="3" name="InstRep">
			<IsAggregatedBy>1</IsAggregatedBy>
			<IsInstanceOf>2</IsInstanceOf>
		</InstanceRep>
	</ProductStructure>
</Model_3dxml>
"#;
    let rep = br#"<?xml version="1.0" encoding="utf-8" ?>
<XMLRepresentation version="1.2" xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Root xsi:type="BagRepType">
		<Rep xsi:type="BagRepType">
			<SurfaceAttributes>
				<Color xsi:type="RGBAColorType" red="0.1" green="0.1" blue="0.1" alpha="1"/>
			</SurfaceAttributes>
			<Rep xsi:type="PolygonalRepType" name="QuadAndFan">
				<VertexBuffer>
					<Positions>
						0 0 0  10 0 0  10 10 0  0 10 0  5 5 0
					</Positions>
					<Normals>
						0 0 2  0 0 2  0 0 2  0 0 2  0 0 5
					</Normals>
					<TextureCoordinates dimension="2D">
						0 0  1 0  1 1  0 1  0.5 0.5
					</TextureCoordinates>
				</VertexBuffer>
				<Faces>
					<Face triangles="0 1 2">
						<SurfaceAttributes>
							<Color xsi:type="RGBAColorType" red="1.0" green="0.0" blue="0.0" alpha="0.75"/>
						</SurfaceAttributes>
					</Face>
					<Face fans="4 0 1 2 3 0"/>
				</Faces>
				<Edges>
					<LineAttributes>
						<Color xsi:type="RGBAColorType" red="0" green="1" blue="0" alpha="1"/>
					</LineAttributes>
					<Polyline name="Border" vertices="0 0 0, 10 0 0, 10 10 0, 0 10 0, 0 0 0"/>
				</Edges>
			</Rep>
		</Rep>
	</Root>
</XMLRepresentation>
"#;
    let bytes = build_archive(model, &[("Rich.3DRep", rep)]);
    let result = decode_design(&bytes);
    let ir = result.ir();

    assert_eq!(ir.model.tessellations.len(), 1);
    let tess = &ir.model.tessellations[0];
    assert_eq!(tess.vertex_count(), 5);
    // 1 direct triangle + 4 fan triangles = 5 triangles.
    assert_eq!(tess.triangle_count(), 5);
    assert_eq!(tess.vertex_normals().len(), 5);
    // Stored normals keep their length.
    assert_eq!(tess.vertex_normals()[0].get().z, 2.0);
    assert_eq!(tess.vertex_normals()[4].get().z, 5.0);

    assert_eq!(tess.texture_coordinates().len(), 1);
    let uv = &tess.texture_coordinates()[0];
    assert_eq!(uv.name.as_str(), "UV0");
    assert_eq!(uv.addressing, TextureCoordinateAddressing::Vertex);
    assert_eq!(uv.values.len(), 5);

    // Triangle groups cover all 5 triangles: face_0 has [0], face_1 has [1, 2, 3, 4].
    assert_eq!(tess.triangle_groups().len(), 2);
    assert_eq!(tess.triangle_groups()[0].triangles, vec![0]);
    assert_eq!(tess.triangle_groups()[1].triangles, vec![1, 2, 3, 4]);

    // The face with its own colour and the face with the inherited one differ,
    // so each group carries its binding.
    let bound: Vec<&str> = ir
        .model
        .appearance_bindings
        .iter()
        .filter_map(|b| match &b.target.entity {
            AppearanceTarget::TriangleGroup {
                tessellation,
                group,
            } if tessellation == &tess.id => Some(group.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(bound, ["r0f0", "r0f1"]);

    // Closed wireframe polyline lowered to a Wire Body attached to the Part definition.
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Wire);
    assert_eq!(ir.geometry.bodies[0].name.as_deref(), Some("QuadAndFan"));
    assert_eq!(ir.model.product_definitions[0].bodies.len(), 1);
    assert!(result
        .report()
        .losses
        .iter()
        .all(|l| !ThreeDxmlLossCode::BodyDecodePending.matches(l)));
}

#[test]
fn selects_finest_polygonal_lod_and_reports_omitted_coarser_levels() {
    let model = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Header><SchemaVersion>4.3</SchemaVersion><Title>LOD Test</Title></Header>
	<ProductStructure root="1">
		<Reference3D id="1" name="Part"/>
		<ReferenceRep id="2" name="LodRep" format="TESSELLATED" version="1.2" associatedFile="urn:3DXML:Lod.3DRep"/>
		<InstanceRep id="3" name="InstRep">
			<IsAggregatedBy>1</IsAggregatedBy>
			<IsInstanceOf>2</IsInstanceOf>
		</InstanceRep>
	</ProductStructure>
</Model_3dxml>
"#;
    let rep_lod_only = br#"<?xml version="1.0" encoding="utf-8" ?>
<XMLRepresentation version="1.2" xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Root xsi:type="BagRepType">
		<Rep xsi:type="PolygonalRepType" name="LodMesh">
			<VertexBuffer>
				<Positions>0 0 0  10 0 0  10 10 0  0 10 0</Positions>
			</VertexBuffer>
			<PolygonalLOD accuracy="2.5">
				<Faces><Face triangles="0 1 2"/></Faces>
			</PolygonalLOD>
			<PolygonalLOD accuracy="0.25">
				<Faces><Face triangles="0 1 2  0 2 3"/></Faces>
			</PolygonalLOD>
			<PolygonalLOD accuracy="1.0">
				<Faces><Face triangles="0 1 2"/></Faces>
			</PolygonalLOD>
		</Rep>
	</Root>
</XMLRepresentation>
"#;
    let res = decode_design(&build_archive(model, &[("Lod.3DRep", rep_lod_only)]));
    assert_eq!(res.ir().model.tessellations.len(), 1);
    assert_eq!(res.ir().model.tessellations[0].triangle_count(), 2);
    assert_eq!(
        res.ir().model.tessellations[0]
            .chordal_deflection()
            .map(cadmpeg_ir::scalar::NonNegativeReal::get),
        Some(0.25)
    );
    assert!(res
        .report()
        .losses
        .iter()
        .any(|l| ThreeDxmlLossCode::TessellationLodOmitted.matches(l)
            && l.message.contains("2 coarser")));

    // When primary <Faces> exist alongside <PolygonalLOD>, prefer primary <Faces>.
    let rep_primary_plus_lod = br#"<?xml version="1.0" encoding="utf-8" ?>
<XMLRepresentation version="1.2" xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Root xsi:type="BagRepType">
		<Rep xsi:type="PolygonalRepType" name="PrimaryMesh">
			<VertexBuffer>
				<Positions>0 0 0  10 0 0  10 10 0  0 10 0</Positions>
			</VertexBuffer>
			<Faces>
				<Face triangles="0 1 2  0 2 3"/>
			</Faces>
			<PolygonalLOD accuracy="1.5">
				<Faces><Face triangles="0 1 2"/></Faces>
			</PolygonalLOD>
		</Rep>
	</Root>
</XMLRepresentation>
"#;
    let res2 = decode_design(&build_archive(
        model,
        &[("Lod.3DRep", rep_primary_plus_lod)],
    ));
    assert_eq!(res2.ir().model.tessellations[0].triangle_count(), 2);
    assert!(res2
        .report()
        .losses
        .iter()
        .any(|l| ThreeDxmlLossCode::TessellationLodOmitted.matches(l)
            && l.message.contains("1 coarser")));
}

#[test]
fn applies_default_view_occurrence_color_visibility_and_material_ref() {
    let model = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Header><SchemaVersion>4.3</SchemaVersion><Title>Multi Instance View</Title></Header>
	<ProductStructure root="1">
		<Reference3D id="1" name="Asm"/>
		<Reference3D id="2" name="Block"/>
		<ReferenceRep id="3" name="BlockRep" format="TESSELLATED" version="1.2" associatedFile="urn:3DXML:Block.3DRep"/>
		<InstanceRep id="4" name="BlockInstRep">
			<IsAggregatedBy>2</IsAggregatedBy>
			<IsInstanceOf>3</IsInstanceOf>
		</InstanceRep>
		<Instance3D id="10" name="Block.1">
			<IsAggregatedBy>1</IsAggregatedBy>
			<IsInstanceOf>2</IsInstanceOf>
			<RelativeMatrix>1 0 0 0 1 0 0 0 1 0 0 0</RelativeMatrix>
		</Instance3D>
		<Instance3D id="11" name="Block.2">
			<IsAggregatedBy>1</IsAggregatedBy>
			<IsInstanceOf>2</IsInstanceOf>
			<RelativeMatrix>1 0 0 0 1 0 0 0 1 50 0 0</RelativeMatrix>
		</Instance3D>
	</ProductStructure>
	<DefaultView>
		<DefaultViewProperty>
			<OccurenceId><id>urn:3DXML:Model.3dxml#10</id></OccurenceId>
			<GraphicProperties xsi:type="GraphicPropertiesType">
				<SurfaceAttributes>
					<Color xsi:type="RGBAColorType" red="1" green="0.5" blue="0" alpha="0.8"/>
				</SurfaceAttributes>
				<GeneralAttributes visible="true"/>
			</GraphicProperties>
		</DefaultViewProperty>
		<DefaultViewProperty>
			<OccurenceId><id>urn:3DXML:Model.3dxml#11</id></OccurenceId>
			<GraphicProperties xsi:type="GraphicPropertiesType">
				<GeneralAttributes visible="false"/>
				<SurfaceAttributes>
					<MaterialApplication>
						<MaterialId id="urn:3DXML:CATMaterialRef.3dxml#20"/>
					</MaterialApplication>
				</SurfaceAttributes>
			</GraphicProperties>
		</DefaultViewProperty>
	</DefaultView>
</Model_3dxml>
"#;
    let rep = br#"<?xml version="1.0" encoding="utf-8" ?>
<XMLRepresentation version="1.2" xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Root xsi:type="BagRepType">
		<Rep xsi:type="PolygonalRepType" name="Tri">
			<VertexBuffer><Positions>0 0 0  10 0 0  0 10 0</Positions></VertexBuffer>
			<Faces><Face triangles="0 1 2"/></Faces>
		</Rep>
	</Root>
</XMLRepresentation>
"#;
    let mat_xml = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Header><SchemaVersion>4.3</SchemaVersion><Title>Mats</Title></Header>
	<CATMaterialRef>
		<CATMatReference id="20" name="AnodizedSteel"/>
		<MaterialDomain id="21" format="TECHREP" name="SteelDomain" associatedFile="urn:3DXML:Steel.3DRep">
		</MaterialDomain>
		<MaterialDomainInstance id="22">
			<IsAggregatedBy>20</IsAggregatedBy>
			<IsInstanceOf>21</IsInstanceOf>
		</MaterialDomainInstance>
	</CATMaterialRef>
</Model_3dxml>
"#;
    let feature = br#"<?xml version="1.0" encoding="utf-8" ?>
<Osm xmlns="http://www.3ds.com/xsd/osm.xsd">
	<Feature Alias="RenderingFeature" Id="2">
		<Attr Name="DiffuseColor" Type="double" Value="[0.4,0.45,0.5]"/>
	</Feature>
</Osm>
"#;
    let bytes = build_archive(
        model,
        &[
            ("Block.3DRep", rep),
            ("CATMaterialRef.3dxml", mat_xml),
            ("Steel.3DRep", feature),
        ],
    );
    let res = decode_design(&bytes);
    let ir = res.ir();

    assert_eq!(ir.model.product_definitions.len(), 2);
    assert_eq!(ir.model.occurrences.len(), 2);
    assert_eq!(ir.model.tessellations.len(), 1);

    let occ1 = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("Block.1"))
        .expect("Block.1");
    let occ2 = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("Block.2"))
        .expect("Block.2");
    assert_eq!(occ1.visible, Some(true));
    assert_eq!(occ2.visible, Some(false));

    let bind1 = ir
        .model
        .appearance_bindings
        .iter()
        .find(|b| matches!(&b.target.entity, AppearanceTarget::Occurrence(id) if id == &occ1.id))
        .expect("occ1 binding");
    assert_eq!(bind1.precedence, Some(AppearancePrecedence::Outer));
    let app1 = ir
        .model
        .appearances
        .iter()
        .find(|a| a.id == bind1.appearance)
        .expect("app1");
    assert!((app1.base_color.expect("c").r() - 1.0).abs() < 1e-9);
    assert!((app1.base_color.expect("c").g() - 0.5).abs() < 1e-9);

    let bind2 = ir
        .model
        .appearance_bindings
        .iter()
        .find(|b| matches!(&b.target.entity, AppearanceTarget::Occurrence(id) if id == &occ2.id))
        .expect("occ2 binding");
    let app2 = ir
        .model
        .appearances
        .iter()
        .find(|a| a.id == bind2.appearance)
        .expect("app2");
    assert_eq!(app2.name.as_deref(), Some("AnodizedSteel"));
    assert!((app2.base_color.expect("c").b() - 0.5).abs() < 1e-9);

    assert!(res
        .report()
        .losses
        .iter()
        .all(|l| !ThreeDxmlLossCode::MaterialDecodePending.matches(l)));
    // XML tessellation decoded cleanly, no BodyDecodePending.
    assert!(res
        .report()
        .losses
        .iter()
        .all(|l| !ThreeDxmlLossCode::BodyDecodePending.matches(l)));
}

#[test]
fn handles_inline_xml_representation_in_standalone_document() {
    let model = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Header><SchemaVersion>4.3</SchemaVersion><Title>Inline Rep</Title></Header>
	<ProductStructure root="1">
		<Reference3D id="1" name="InlinePart"/>
		<ReferenceRep id="2" name="InlineRep" format="TESSELLATED" version="1.2">
			<XMLRepresentation version="1.2">
				<Root xsi:type="BagRepType">
					<Rep xsi:type="PolygonalRepType" name="InlineTri">
						<VertexBuffer>
							<Positions>0 0 0  5 0 0  0 5 0</Positions>
						</VertexBuffer>
						<Faces>
							<Face triangles="0 1 2"/>
						</Faces>
					</Rep>
				</Root>
			</XMLRepresentation>
		</ReferenceRep>
		<InstanceRep id="3" name="InlineInstRep">
			<IsAggregatedBy>1</IsAggregatedBy>
			<IsInstanceOf>2</IsInstanceOf>
		</InstanceRep>
	</ProductStructure>
</Model_3dxml>
"#;
    let res = decode_design(model);
    assert_eq!(res.ir().model.tessellations.len(), 1);
    assert_eq!(res.ir().model.tessellations[0].triangle_count(), 1);
    assert!(res
        .report()
        .losses
        .iter()
        .all(|l| !ThreeDxmlLossCode::BodyDecodePending.matches(l)));
}

#[test]
fn rejects_hostile_and_malformed_xml_reps_without_panicking() {
    let model = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Header><SchemaVersion>4.3</SchemaVersion><Title>Hostile</Title></Header>
	<ProductStructure root="1">
		<Reference3D id="1" name="Part"/>
		<ReferenceRep id="2" name="BadRep" format="TESSELLATED" version="1.2" associatedFile="urn:3DXML:Bad.3DRep"/>
		<InstanceRep id="3" name="InstRep">
			<IsAggregatedBy>1</IsAggregatedBy>
			<IsInstanceOf>2</IsInstanceOf>
		</InstanceRep>
	</ProductStructure>
</Model_3dxml>
"#;

    // 1. Out-of-bounds vertex index skips bad triangle, keeps valid triangle, emits TessellationInvalid.
    let oob_rep = br#"<?xml version="1.0" encoding="utf-8" ?>
<XMLRepresentation version="1.2" xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Root xsi:type="BagRepType">
		<Rep xsi:type="PolygonalRepType">
			<VertexBuffer><Positions>0 0 0  1 0 0  0 1 0</Positions></VertexBuffer>
			<Faces>
				<Face triangles="0 1 2  0 1 99" strips="0 1" fans="0 1"/>
			</Faces>
		</Rep>
	</Root>
</XMLRepresentation>
"#;
    let res_oob = decode_design(&build_archive(model, &[("Bad.3DRep", oob_rep)]));
    assert_eq!(res_oob.ir().model.tessellations.len(), 1);
    assert_eq!(res_oob.ir().model.tessellations[0].triangle_count(), 1);
    assert!(res_oob
        .report()
        .losses
        .iter()
        .any(|l| ThreeDxmlLossCode::TessellationInvalid.matches(l)));

    // 2. Non-finite coordinates rejected cleanly.
    let nan_rep = br#"<?xml version="1.0" encoding="utf-8" ?>
<XMLRepresentation version="1.2" xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Root xsi:type="BagRepType">
		<Rep xsi:type="PolygonalRepType">
			<VertexBuffer><Positions>0 0 0  NaN 0 0  0 inf 0</Positions></VertexBuffer>
			<Faces><Face triangles="0 1 2"/></Faces>
		</Rep>
	</Root>
</XMLRepresentation>
"#;
    let res_nan = decode_design(&build_archive(model, &[("Bad.3DRep", nan_rep)]));
    assert!(res_nan.ir().model.tessellations.is_empty());
    assert!(res_nan
        .report()
        .losses
        .iter()
        .any(|l| ThreeDxmlLossCode::TessellationInvalid.matches(l)));

    // 3. DTD/entity-expansion bomb rejected cleanly.
    let dtd_rep = br#"<?xml version="1.0" encoding="utf-8" ?>
<!DOCTYPE XMLRepresentation [
  <!ENTITY a "xxxxxxxxxx">
  <!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;">
]>
<XMLRepresentation version="1.2" xmlns="http://www.3ds.com/xsd/3DXML">
	<Root xsi:type="BagRepType"/>
</XMLRepresentation>
"#;
    let res_dtd = decode_design(&build_archive(model, &[("Bad.3DRep", dtd_rep)]));
    assert!(res_dtd.ir().model.tessellations.is_empty());
    assert!(res_dtd
        .report()
        .losses
        .iter()
        .any(|l| ThreeDxmlLossCode::TessellationInvalid.matches(l)));

    // 4. Missing .3DRep member emits TessellationInvalid + BodyDecodePending.
    let res_missing = decode_design(&build_archive(model, &[]));
    assert!(res_missing
        .report()
        .losses
        .iter()
        .any(|l| ThreeDxmlLossCode::TessellationInvalid.matches(l)));
    assert!(res_missing
        .report()
        .losses
        .iter()
        .any(|l| ThreeDxmlLossCode::BodyDecodePending.matches(l)));

    // 5. Binary UVR payload under .3DRep keeps honest AuthoredTessellationOpaque loss.
    let res_uvr = decode_design(&build_archive(
        model,
        &[("Bad.3DRep", b"UVR\x00\x01\x02binary-payload")],
    ));
    assert!(res_uvr.ir().model.tessellations.is_empty());
    assert!(res_uvr
        .report()
        .losses
        .iter()
        .any(|l| ThreeDxmlLossCode::AuthoredTessellationOpaque.matches(l)));
}

#[test]
fn a_line_width_that_is_no_number_is_reported_and_keeps_the_color() {
    let model = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Header><SchemaVersion>4.3</SchemaVersion><Title>Width</Title></Header>
	<ProductStructure root="1">
		<Reference3D id="1" name="Part"/>
		<ReferenceRep id="2" name="Edges" format="TESSELLATED" version="1.2" associatedFile="urn:3DXML:Edges.3DRep"/>
		<InstanceRep id="3" name="InstRep">
			<IsAggregatedBy>1</IsAggregatedBy>
			<IsInstanceOf>2</IsInstanceOf>
		</InstanceRep>
	</ProductStructure>
</Model_3dxml>
"#;
    let rep = br#"<?xml version="1.0" encoding="utf-8" ?>
<XMLRepresentation version="1.2" xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Root xsi:type="BagRepType">
		<Edges>
			<LineAttributes thickness="abc">
				<Color xsi:type="RGBAColorType" red="0" green="1" blue="0" alpha="1"/>
			</LineAttributes>
			<Polyline name="Border" vertices="0 0 0, 10 0 0"/>
		</Edges>
	</Root>
</XMLRepresentation>
"#;
    let result = decode_design(&build_archive(model, &[("Edges.3DRep", rep)]));
    assert_eq!(result.ir().model.appearances.len(), 1);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::TessellationInvalid.matches(loss)));
}
