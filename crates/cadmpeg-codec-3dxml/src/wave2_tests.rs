// SPDX-License-Identifier: Apache-2.0
//! Synthetic tests for materials with pictures, `<DefaultView>` viewpoints,
//! texture coordinates and line widths.

use std::io::Cursor;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::appearance::{AppearanceTarget, TextureAssetId};
use cadmpeg_ir::assets::AssetContent;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::tessellation::TextureCoordinateAddressing;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::views::ViewProjection;
use cadmpeg_test_support::zip_fixture::{archive, deflate_stored_block, RawEntry, DEFLATE};

use crate::loss::ThreeDxmlLossCode;
use crate::ThreeDxmlCodec;

const MANIFEST_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8" ?>
<Manifest xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="Manifest.xsd">
	<Root>Model.3dxml</Root>
	<Date>2026-04-15</Date>
	<WithAuthoringData>false</WithAuthoringData>
</Manifest>
"#;

// Minimal valid 1x1 PNG bytes (magic + IHDR + IDAT + IEND).
const VALID_PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D', b'R',
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xde, 0x00, 0x00, 0x00, 0x0c, b'I', b'D', b'A', b'T', 0x08, 0xd7, 0x63, 0xf8, 0xcf, 0xc0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d, 0xb0, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N',
    b'D', 0xae, 0x42, 0x60, 0x82,
];

// Minimal valid JPEG SOI + APP0 + EOI bytes.
const VALID_JPEG: &[u8] = &[
    0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01, 0x01, 0x00, 0x00, 0x01,
    0x00, 0x01, 0x00, 0x00, 0xff, 0xd9,
];

fn decode_design(bytes: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    };
    ThreeDxmlCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("decode succeeds")
}

fn build_archive(model_xml: &[u8], extra: &[(&str, &[u8])]) -> Vec<u8> {
    let mut entries = vec![
        RawEntry::compressed(
            "Manifest.xml",
            DEFLATE,
            &deflate_stored_block(MANIFEST_XML),
            MANIFEST_XML,
        ),
        RawEntry::stored("Model.3dxml", model_xml),
    ];
    for &(name, data) in extra {
        entries.push(RawEntry::stored(name, data));
    }
    archive(&entries)
}

#[test]
fn decodes_textured_materials_views_and_line_width_cleanly() {
    let model = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Header>
		<SchemaVersion>4.3</SchemaVersion>
		<Title>Textured Two-Part Assembly</Title>
	</Header>
	<ProductStructure root="1">
		<Reference3D id="1" name="RootAsm"/>
		<Reference3D id="2" name="Panel"/>
		<Reference3D id="3" name="Trim"/>
		<ReferenceRep id="4" name="PanelRep" format="TESSELLATED" version="1.2" associatedFile="urn:3DXML:Panel.3DRep"/>
		<ReferenceRep id="5" name="TrimRep" format="TESSELLATED" version="1.2" associatedFile="urn:3DXML:Trim.3DRep"/>
		<InstanceRep id="6" name="PanelInstRep">
			<IsAggregatedBy>2</IsAggregatedBy>
			<IsInstanceOf>4</IsInstanceOf>
		</InstanceRep>
		<InstanceRep id="7" name="TrimInstRep">
			<IsAggregatedBy>3</IsAggregatedBy>
			<IsInstanceOf>5</IsInstanceOf>
		</InstanceRep>
		<Instance3D id="10" name="Panel.1">
			<IsAggregatedBy>1</IsAggregatedBy>
			<IsInstanceOf>2</IsInstanceOf>
			<RelativeMatrix>1 0 0 0 1 0 0 0 1 0 0 0</RelativeMatrix>
		</Instance3D>
		<Instance3D id="11" name="Trim.1">
			<IsAggregatedBy>1</IsAggregatedBy>
			<IsInstanceOf>3</IsInstanceOf>
			<RelativeMatrix>1 0 0 0 1 0 0 0 1 20 0 0</RelativeMatrix>
		</Instance3D>
	</ProductStructure>
	<DefaultView>
		<Viewpoint xsi:type="PerspectiveViewpointType" fieldOfView="25" targetDistance="150">
			<Position>10 -150 0</Position>
			<Sight>0 1 0</Sight>
			<Up>0 0 1</Up>
		</Viewpoint>
		<Viewpoint xsi:type="ParallelViewpointType" targetDistance="200" visualizedHeight="30">
			<Position>10 5 200</Position>
			<Sight>0 0 -1</Sight>
			<Up>0 1 0</Up>
		</Viewpoint>
		<DefaultViewProperty>
			<OccurenceId><id>urn:3DXML:Model.3dxml#10</id></OccurenceId>
			<GraphicProperties xsi:type="GraphicPropertiesType">
				<SurfaceAttributes>
					<MaterialApplication>
						<MaterialId id="urn:3DXML:CATMaterialRef.3dxml#20"/>
					</MaterialApplication>
				</SurfaceAttributes>
			</GraphicProperties>
		</DefaultViewProperty>
		<DefaultViewProperty>
			<OccurenceId><id>urn:3DXML:Model.3dxml#11</id></OccurenceId>
			<GraphicProperties xsi:type="GraphicPropertiesType">
				<SurfaceAttributes>
					<MaterialApplication>
						<MaterialId id="urn:3DXML:CATMaterialRef.3dxml#30"/>
					</MaterialApplication>
				</SurfaceAttributes>
			</GraphicProperties>
		</DefaultViewProperty>
	</DefaultView>
</Model_3dxml>
"#;

    let panel_rep = br#"<?xml version="1.0" encoding="utf-8" ?>
<XMLRepresentation version="1.2" xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Root xsi:type="BagRepType">
		<Rep xsi:type="PolygonalRepType" name="PanelMesh">
			<VertexBuffer>
				<Positions>0 0 0  10 0 0  0 10 0  10 10 0</Positions>
				<TextureCoordinates dimension="2D">0 0, 1 0, 0 1, 1 1</TextureCoordinates>
			</VertexBuffer>
			<Faces>
				<Face strips="0 1 2 3"/>
			</Faces>
			<Edges>
				<LineAttributes lineType="SOLID" thickness="2.5">
					<Color xsi:type="RGBAColorType" red="0.1" green="0.2" blue="0.9" alpha="1.0"/>
				</LineAttributes>
				<Polyline name="Outline" vertices="0 0 0, 10 0 0, 10 10 0, 0 10 0, 0 0 0"/>
			</Edges>
		</Rep>
	</Root>
</XMLRepresentation>
"#;

    let trim_rep = br#"<?xml version="1.0" encoding="utf-8" ?>
<XMLRepresentation version="1.2" xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Root xsi:type="BagRepType">
		<Rep xsi:type="PolygonalRepType" name="TrimMesh">
			<VertexBuffer>
				<Positions>0 0 0  5 0 0  5 5 0  0 5 0</Positions>
				<TextureCoordinates dimension="2D">0 0  1 0  1 1  0 1</TextureCoordinates>
			</VertexBuffer>
			<Faces>
				<Face triangles="0 1 2  0 2 3"/>
			</Faces>
		</Rep>
	</Root>
</XMLRepresentation>
"#;

    let mat_xml = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Header><SchemaVersion>4.3</SchemaVersion><Title>Materials</Title></Header>
	<CATMaterialRef>
		<CATMatReference id="20" name="PaintedPanel"/>
		<MaterialDomain id="21" format="TECHREP" name="PanelDomain" associatedFile="urn:3DXML:PanelMat.3DRep">
			<PLMRelation>
				<C_Semantics>Reference</C_Semantics>
				<C_Role>CATMaterialReferenceToTextureLink</C_Role>
				<Ids><id>urn:3DXML:CATRepImage.3dxml#100</id></Ids>
			</PLMRelation>
		</MaterialDomain>
		<MaterialDomainInstance id="22">
			<IsAggregatedBy>20</IsAggregatedBy>
			<IsInstanceOf>21</IsInstanceOf>
		</MaterialDomainInstance>
		<CATMatReference id="30" name="BrushedTrim"/>
		<MaterialDomain id="31" format="TECHREP" name="TrimDomain" associatedFile="urn:3DXML:TrimMat.3DRep"/>
		<MaterialDomainInstance id="32">
			<IsAggregatedBy>30</IsAggregatedBy>
			<IsInstanceOf>31</IsInstanceOf>
		</MaterialDomainInstance>
	</CATMaterialRef>
</Model_3dxml>
"#;

    let img_xml = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Header><SchemaVersion>4.3</SchemaVersion><Title>Images</Title></Header>
	<CATRepImage>
		<CATRepresentationImage id="100" name="PanelDiffuse" associatedFile="urn:3DXML:panel_albedo.png" format="png">
			<V_PrimaryMimeType>image/png</V_PrimaryMimeType>
			<V_PrimaryFileName>panel_albedo.png</V_PrimaryFileName>
		</CATRepresentationImage>
		<CATRepresentationImage id="101" name="TrimDiffuse" associatedFile="urn:3DXML:trim_albedo.jpg" format="jpg">
			<V_PrimaryMimeType>image/jpeg</V_PrimaryMimeType>
			<V_PrimaryFileName>trim_albedo.jpg</V_PrimaryFileName>
		</CATRepresentationImage>
	</CATRepImage>
</Model_3dxml>
"#;

    let panel_techrep = br#"<?xml version="1.0" encoding="utf-8" ?>
<Osm xmlns="http://www.3ds.com/xsd/osm.xsd">
	<Feature Alias="RenderingRootFeature" Id="1"/>
	<Feature Alias="RenderingFeature" Id="2">
		<Attr Name="DiffuseColor" Type="double" Value="[0.8,0.4,0.2]"/>
		<Attr Name="DiffuseCoef" Type="double" Value="0.5"/>
		<Attr Name="Transparency" Type="double" Value="0.25"/>
		<Attr Name="SpecularExponent" Type="double" Value="0.35"/>
		<Attr Name="MappingType" Type="int" Value="1"/>
		<Attr Name="ScaleU" Type="double" Value="2"/>
		<Attr Name="ScaleV" Type="double" Value="3"/>
		<Attr Name="TranslationU" Type="double" Value="0.5"/>
		<Attr Name="FlipU" Type="boolean" Value="false"/>
	</Feature>
</Osm>
"#;

    let trim_techrep = br#"<?xml version="1.0" encoding="utf-8" ?>
<Osm xmlns="http://www.3ds.com/xsd/osm.xsd">
	<Feature Alias="RenderingFeature" Id="2">
		<Attr Name="DiffuseColor" Type="double" Value="[0.7,0.72,0.75]"/>
		<Attr Name="ScaleU" Type="double" Value="4"/>
		<Attr Name="TextureImage" Type="external" Value="urn:3DXML:CATRepImage.3dxml#101"/>
	</Feature>
</Osm>
"#;

    let bytes = build_archive(
        model,
        &[
            ("Panel.3DRep", panel_rep),
            ("Trim.3DRep", trim_rep),
            ("CATMaterialRef.3dxml", mat_xml),
            ("CATRepImage.3dxml", img_xml),
            ("PanelMat.3DRep", panel_techrep),
            ("TrimMat.3DRep", trim_techrep),
            ("panel_albedo.png", VALID_PNG),
            ("trim_albedo.jpg", VALID_JPEG),
        ],
    );

    let result = decode_design(&bytes);
    let ir = result.ir();
    let losses = &result.report().losses;

    // No pending material, body, or tessellation losses when all payloads decode cleanly.
    assert!(
        losses
            .iter()
            .all(|l| !ThreeDxmlLossCode::MaterialDecodePending.matches(l)),
        "unexpected MaterialDecodePending: {losses:?}"
    );
    assert!(
        losses
            .iter()
            .all(|l| !ThreeDxmlLossCode::BodyDecodePending.matches(l)),
        "unexpected BodyDecodePending: {losses:?}"
    );
    assert!(
        losses
            .iter()
            .all(|l| !ThreeDxmlLossCode::TessellationInvalid.matches(l)),
        "unexpected TessellationInvalid: {losses:?}"
    );

    // Embedded PNG and JPEG assets stored with validated MIME types.
    assert_eq!(ir.model.assets.len(), 2);
    let png_asset = ir
        .model
        .assets
        .iter()
        .find(|a| {
            a.media_type
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str)
                == Some("image/png")
        })
        .expect("PNG asset");
    let jpg_asset = ir
        .model
        .assets
        .iter()
        .find(|a| {
            a.media_type
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str)
                == Some("image/jpeg")
        })
        .expect("JPEG asset");
    assert!(matches!(
        &png_asset.content,
        AssetContent::Embedded { data } if data.as_bytes() == VALID_PNG
    ));
    assert!(matches!(
        &jpg_asset.content,
        AssetContent::Embedded { data } if data.as_bytes() == VALID_JPEG
    ));

    // Both meshes carry one coordinate for each vertex.
    assert_eq!(ir.model.tessellations.len(), 2);
    let panel_tess = &ir.model.tessellations[0];
    assert_eq!(panel_tess.triangle_count(), 2);
    assert_eq!(panel_tess.triangles()[1], [1, 3, 2]);
    assert_eq!(panel_tess.texture_coordinates().len(), 1);
    assert_eq!(panel_tess.texture_coordinates()[0].name.as_str(), "UV0");
    assert_eq!(
        panel_tess.texture_coordinates()[0].addressing,
        TextureCoordinateAddressing::Vertex
    );
    assert_eq!(panel_tess.texture_coordinates()[0].values.len(), 4);

    let trim_tess = &ir.model.tessellations[1];
    assert_eq!(trim_tess.triangle_count(), 2);
    assert_eq!(trim_tess.texture_coordinates().len(), 1);
    assert_eq!(trim_tess.texture_coordinates()[0].name.as_str(), "UV0");
    assert_eq!(
        trim_tess.texture_coordinates()[0].addressing,
        TextureCoordinateAddressing::Vertex
    );
    assert_eq!(trim_tess.texture_coordinates()[0].values.len(), 4);

    // Wire body carries LineAttributes color + width appearance property.
    assert_eq!(ir.geometry.bodies.len(), 1);
    let wire = &ir.geometry.bodies[0];
    assert_eq!(wire.kind, BodyKind::Wire);
    assert!(wire.color.is_some());
    let wire_bind = ir
        .model
        .appearance_bindings
        .iter()
        .find(|b| matches!(&b.target.entity, AppearanceTarget::Body(id) if id == &wire.id))
        .expect("wire appearance binding");
    assert!(wire_bind.precedence.is_none());
    let wire_app = ir
        .model
        .appearances
        .iter()
        .find(|a| a.id == wire_bind.appearance)
        .expect("wire appearance");
    assert_eq!(
        wire_app.properties.get("line_width").map(|v| v.get()),
        Some(2.5)
    );

    // Occurrence bindings carry AppearancePrecedence::Outer, XML TECHREP params, and embedded textures.
    let occ1 = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("Panel.1"))
        .expect("Panel.1");
    let bind1 = ir
        .model
        .appearance_bindings
        .iter()
        .find(|b| matches!(&b.target.entity, AppearanceTarget::Occurrence(id) if id == &occ1.id))
        .expect("Panel.1 binding");
    assert_eq!(bind1.precedence, Some(AppearancePrecedence::Outer));
    let app1 = ir
        .model
        .appearances
        .iter()
        .find(|a| a.id == bind1.appearance)
        .expect("Panel appearance");
    assert_eq!(app1.name.as_deref(), Some("PaintedPanel"));
    let c1 = app1.base_color.expect("diffuse color");
    assert!((c1.r() - 0.8).abs() < 1e-9);
    // The stored diffuse colour stands unmultiplied; its factor is a property.
    assert!((c1.a() - 0.75).abs() < 1e-9);
    assert_eq!(
        app1.properties.get("diffuse_coef").map(|v| v.get()),
        Some(0.5)
    );
    assert_eq!(
        app1.properties.get("specular_exponent").map(|v| v.get()),
        Some(0.35)
    );
    assert_eq!(app1.textures.len(), 1);
    assert_eq!(app1.textures[0].slot, "generic_diffuse");
    assert!(matches!(
        &app1.textures[0].asset_guid,
        TextureAssetId::Asset(id) if id == &png_asset.id
    ));
    assert_eq!(
        app1.textures[0]
            .mapping
            .coordinates
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("UV0")
    );
    assert_eq!(
        app1.textures[0]
            .mapping
            .u_scale
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(2.0)
    );
    assert_eq!(
        app1.textures[0]
            .mapping
            .v_scale
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(3.0)
    );
    assert_eq!(
        app1.textures[0]
            .mapping
            .u_offset
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(0.5)
    );
    assert_eq!(app1.textures[0].mapping.uvw_source, Some(1));

    let occ2 = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("Trim.1"))
        .expect("Trim.1");
    let bind2 = ir
        .model
        .appearance_bindings
        .iter()
        .find(|b| matches!(&b.target.entity, AppearanceTarget::Occurrence(id) if id == &occ2.id))
        .expect("Trim.1 binding");
    assert_eq!(bind2.precedence, Some(AppearancePrecedence::Outer));
    let app2 = ir
        .model
        .appearances
        .iter()
        .find(|a| a.id == bind2.appearance)
        .expect("Trim appearance");
    assert_eq!(app2.name.as_deref(), Some("BrushedTrim"));
    assert_eq!(app2.textures.len(), 1);
    assert!(matches!(
        &app2.textures[0].asset_guid,
        TextureAssetId::Asset(id) if id == &jpg_asset.id
    ));
    assert_eq!(
        app2.textures[0]
            .mapping
            .u_scale
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(4.0)
    );

    // SavedView cameras: perspective (home) and parallel (orthographic).
    assert_eq!(ir.model.saved_views.len(), 2);
    let hero = &ir.model.saved_views[0];
    assert!(hero.home);
    assert!(hero.definition.is_none());
    let hero_cam = hero.camera.as_ref().expect("hero camera");
    assert!(matches!(
        hero_cam.projection,
        ViewProjection::Perspective { field_of_view }
            if (field_of_view.get() - 50.0_f64.to_radians()).abs() < 1e-9
    ));

    let top = &ir.model.saved_views[1];
    assert!(!top.home);
    assert!(top.definition.is_none());
    let top_cam = top.camera.as_ref().expect("top camera");
    assert!(matches!(
        top_cam.projection,
        ViewProjection::Orthographic { height } if (height.get() - 60.0).abs() < 1e-9
    ));
    assert!((top_cam.target.get().z - 0.0).abs() < 1e-9);
}

#[test]
fn reports_unreadable_feature_files_and_missing_or_unknown_pictures() {
    let base_model = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Header><SchemaVersion>4.3</SchemaVersion><Title>Fallback Cases</Title></Header>
	<ProductStructure root="1">
		<Reference3D id="1" name="Asm"/>
		<Reference3D id="2" name="Part"/>
		<Instance3D id="10" name="Part.1">
			<IsAggregatedBy>1</IsAggregatedBy>
			<IsInstanceOf>2</IsInstanceOf>
		</Instance3D>
	</ProductStructure>
	<DefaultView>
		<DefaultViewProperty>
			<OccurenceId><id>urn:3DXML:Model.3dxml#10</id></OccurenceId>
			<GraphicProperties>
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

    let mat_with_img = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML">
	<Header><SchemaVersion>4.3</SchemaVersion><Title>Mat</Title></Header>
	<CATMaterialRef>
		<CATMatReference id="20" name="Mat"/>
		<MaterialDomain id="21" format="TECHREP" associatedFile="urn:3DXML:Mat.3DRep">
			<PLMRelation>
				<C_Role>CATMaterialReferenceToTextureLink</C_Role>
				<Ids><id>urn:3DXML:CATRepImage.3dxml#100</id></Ids>
			</PLMRelation>
		</MaterialDomain>
		<MaterialDomainInstance id="22">
			<IsAggregatedBy>20</IsAggregatedBy>
			<IsInstanceOf>21</IsInstanceOf>
		</MaterialDomainInstance>
	</CATMaterialRef>
</Model_3dxml>
"#;

    let img_png = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML">
	<Header><SchemaVersion>4.3</SchemaVersion><Title>Img</Title></Header>
	<CATRepImage>
		<CATRepresentationImage id="100" associatedFile="urn:3DXML:tex.png" format="png"/>
	</CATRepImage>
</Model_3dxml>
"#;

    let img_bmp = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML">
	<Header><SchemaVersion>4.3</SchemaVersion><Title>Img</Title></Header>
	<CATRepImage>
		<CATRepresentationImage id="100" associatedFile="urn:3DXML:tex.bmp" format="bmp"/>
	</CATRepImage>
</Model_3dxml>
"#;

    // 1. Opaque binary TECHREP stream.
    let res_bin = decode_design(&build_archive(
        base_model,
        &[
            ("CATMaterialRef.3dxml", mat_with_img),
            ("CATRepImage.3dxml", img_png),
            ("Mat.3DRep", b"V5_CFV2\x00\x01opaque-techrep-binary"),
            ("tex.png", VALID_PNG),
        ],
    ));
    assert!(res_bin
        .report()
        .losses
        .iter()
        .any(|l| ThreeDxmlLossCode::MaterialDecodePending.matches(l)));

    // 2. A picture of no recognised form keeps its bytes, without a media type.
    let ok_techrep = br#"<?xml version="1.0" encoding="utf-8"?><Osm><Feature Alias="RenderingFeature"><Attr Name="DiffuseCoef" Type="double" Value="1"/></Feature></Osm>"#;
    let res_corrupt = decode_design(&build_archive(
        base_model,
        &[
            ("CATMaterialRef.3dxml", mat_with_img),
            ("CATRepImage.3dxml", img_png),
            ("Mat.3DRep", ok_techrep),
            ("tex.png", b"NOT_A_PNG_FILE"),
        ],
    ));
    assert_eq!(res_corrupt.ir().model.assets.len(), 1);
    assert!(res_corrupt.ir().model.assets[0].media_type.is_none());
    assert!(res_corrupt
        .report()
        .losses
        .iter()
        .any(|l| ThreeDxmlLossCode::MaterialDecodePending.matches(l)));

    // 3. A bitmap picture is carried like any other.
    let res_bmp = decode_design(&build_archive(
        base_model,
        &[
            ("CATMaterialRef.3dxml", mat_with_img),
            ("CATRepImage.3dxml", img_bmp),
            ("Mat.3DRep", ok_techrep),
            ("tex.bmp", b"BM\x00\x00\x00\x00"),
        ],
    ));
    assert_eq!(
        res_bmp.ir().model.assets[0]
            .media_type
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("image/bmp")
    );
    assert!(res_bmp
        .report()
        .losses
        .iter()
        .all(|l| !ThreeDxmlLossCode::MaterialDecodePending.matches(l)));

    // 4. Missing archive image member.
    let res_missing = decode_design(&build_archive(
        base_model,
        &[
            ("CATMaterialRef.3dxml", mat_with_img),
            ("CATRepImage.3dxml", img_png),
            ("Mat.3DRep", ok_techrep),
        ],
    ));
    assert!(res_missing.ir().model.assets.is_empty());
    assert!(res_missing
        .report()
        .losses
        .iter()
        .any(|l| ThreeDxmlLossCode::MaterialDecodePending.matches(l)));
}

#[test]
fn skips_degenerate_viewpoints_safely() {
    let model = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<Header><SchemaVersion>4.3</SchemaVersion><Title>Bad Viewpoints</Title></Header>
	<ProductStructure root="1">
		<Reference3D id="1" name="Part"/>
	</ProductStructure>
	<DefaultView>
		<Viewpoint xsi:type="ParallelViewpointType" targetDistance="0" visualizedHeight="10">
			<Position>10 10 10</Position><Sight>0 1 0</Sight><Up>0 0 1</Up>
		</Viewpoint>
		<Viewpoint xsi:type="ParallelViewpointType" targetDistance="10" visualizedHeight="10">
			<Position>0 0 10</Position><Sight>0 0 -1</Sight><Up>0 0 1</Up>
		</Viewpoint>
		<Viewpoint xsi:type="ParallelViewpointType" targetDistance="50" visualizedHeight="25">
			<Position>50 50 50</Position><Sight>-1 -1 -1</Sight><Up>0 0 1</Up>
		</Viewpoint>
	</DefaultView>
</Model_3dxml>
"#;
    let res = decode_design(model);
    assert_eq!(res.ir().model.saved_views.len(), 1);
    let view = &res.ir().model.saved_views[0];
    assert!(view.home);
    assert!(matches!(
        view.camera.as_ref().expect("cam").projection,
        ViewProjection::Orthographic { height } if (height.get() - 50.0).abs() < 1e-9
    ));
}
