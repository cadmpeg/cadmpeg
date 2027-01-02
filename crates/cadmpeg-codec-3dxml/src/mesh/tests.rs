// SPDX-License-Identifier: Apache-2.0
//! Synthetic packages for the lists, grouping and look of tessellated
//! representations, read through the public decoder.

use std::fmt::Write;
use std::io::Cursor;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::appearance::{Appearance, AppearanceTarget};
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::tessellation::Tessellation;
use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

use crate::loss::ThreeDxmlLossCode;
use crate::ThreeDxmlCodec;

const MANIFEST: &[u8] = br"<Manifest><Root>Model.3dxml</Root></Manifest>";

/// An assembly that places one part twice; `extra` follows the product
/// structure.
fn model(extra: &str) -> String {
    format!(
        r#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<ProductStructure root="1">
<Reference3D id="1" name="Asm"/><Reference3D id="2" name="Part"/>
<ReferenceRep id="3" name="Rep" format="TESSELLATED" associatedFile="urn:3DXML:Part.3DRep"/>
<InstanceRep id="4"><IsAggregatedBy>2</IsAggregatedBy><IsInstanceOf>3</IsInstanceOf></InstanceRep>
<Instance3D id="10" name="Part.1"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>2</IsInstanceOf></Instance3D>
<Instance3D id="11" name="Part.2"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>2</IsInstanceOf></Instance3D>
</ProductStructure>{extra}</Model_3dxml>"#
    )
}

fn representation(root: &str) -> String {
    format!(
        r#"<XMLRepresentation xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">{root}</XMLRepresentation>"#
    )
}

fn decode(model: &str, members: &[(&str, &str)]) -> DecodeResult {
    let mut entries = vec![
        RawEntry::stored("Manifest.xml", MANIFEST),
        RawEntry::stored("Model.3dxml", model.as_bytes()),
    ];
    for (name, data) in members {
        entries.push(RawEntry::stored(name, data.as_bytes()));
    }
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    };
    ThreeDxmlCodec
        .decode(&mut Cursor::new(archive(&entries)), &options)
        .expect("decode succeeds")
}

fn decode_rep(root: &str) -> DecodeResult {
    decode(&model(""), &[("Part.3DRep", &representation(root))])
}

fn polygonal(buffer: &str, faces: &str) -> String {
    format!(
        r#"<Rep xsi:type="PolygonalRepType"><VertexBuffer>{buffer}</VertexBuffer><Faces>{faces}</Faces></Rep>"#
    )
}

fn bag(children: &str) -> String {
    format!(r#"<Root xsi:type="BagRepType">{children}</Root>"#)
}

fn lost(result: &DecodeResult, code: ThreeDxmlLossCode, part: &str) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| code.matches(loss) && loss.message.contains(part))
}

fn only_mesh(result: &DecodeResult) -> &Tessellation {
    assert_eq!(result.ir().model.tessellations.len(), 1);
    &result.ir().model.tessellations[0]
}

const SQUARE: &str = "<Positions>0 0 0,1 0 0,1 1 0,0 1 0,2 0 0</Positions>";

#[test]
fn reads_every_list_kind_of_one_face_and_empty_ones() {
    let result = decode_rep(&bag(&polygonal(
        SQUARE,
        r#"<Face triangles=" 0 1 2  " strips="0 1 3 2 , 1 4 2" fans="0 1 2 3"/><Face triangles="" strips="" fans=""/>"#,
    )));
    let mesh = only_mesh(&result);
    assert_eq!(
        mesh.triangles(),
        [
            [0, 1, 2],
            [0, 1, 3],
            [1, 2, 3],
            [1, 4, 2],
            [0, 1, 2],
            [0, 2, 3]
        ]
    );
    // A face without triangles has no group.
    assert_eq!(mesh.triangle_groups().len(), 1);
    assert!(!lost(&result, ThreeDxmlLossCode::TessellationInvalid, ""));
}

#[test]
fn keeps_degenerate_triangles_and_stored_normals() {
    let result = decode_rep(&bag(&polygonal(
        "<Positions>0 0 0 1 0 0 2 0 0</Positions><Normals>0 0 0 0 0 5 0 0 1</Normals>",
        r#"<Face triangles="0 1 2 0 0 1"/>"#,
    )));
    let mesh = only_mesh(&result);
    assert_eq!(mesh.triangle_count(), 2);
    assert_eq!(mesh.vertex_normals()[0].get().z, 0.0);
    assert_eq!(mesh.vertex_normals()[1].get().z, 5.0);
}

#[test]
fn drops_normals_of_the_wrong_count_and_keeps_the_mesh() {
    let result = decode_rep(&bag(&polygonal(
        "<Positions>0 0 0,1 0 0,0 1 0</Positions><Normals>0 0 1</Normals>",
        r#"<Face triangles="0 1 2"/>"#,
    )));
    assert!(only_mesh(&result).vertex_normals().is_empty());
    assert!(lost(
        &result,
        ThreeDxmlLossCode::TessellationInvalid,
        "normals for 3 positions"
    ));
}

#[test]
fn reads_texture_coordinates_of_each_dimension_and_channel() {
    let result = decode_rep(&bag(&polygonal(
        r#"<Positions>0 0 0,1 0 0,0 1 0</Positions>
<TextureCoordinates dimension="3D" channel="1">1 2 3,4 5 6,7 8 9</TextureCoordinates>
<TextureCoordinates dimension="1D" channel="0">0.25 0.5 0.75</TextureCoordinates>"#,
        r#"<Face triangles="0 1 2"/>"#,
    )));
    let mesh = only_mesh(&result);
    let sets = mesh.texture_coordinates();
    assert_eq!(sets.len(), 2);
    assert_eq!(sets[0].name.as_str(), "UV0");
    assert_eq!(sets[0].values[1].get().u, 0.5);
    assert_eq!(sets[0].values[1].get().v, 0.0);
    assert_eq!(sets[1].name.as_str(), "UV1");
    assert_eq!(sets[1].values[2].get().v, 8.0);
    assert_eq!(mesh.channels().len(), 1);
}

#[test]
fn makes_one_mesh_of_the_face_representations_of_a_bag_and_one_per_bag() {
    let face = polygonal(
        "<Positions>0 0 0,1 0 0,0 1 0</Positions>",
        r#"<Face triangles="0 1 2"/>"#,
    );
    let root = bag(&format!(
        r#"<Rep xsi:type="BagRepType">{face}{face}</Rep><Rep xsi:type="BagRepType">{face}</Rep>"#
    ));
    let result = decode_rep(&root);
    let meshes = &result.ir().model.tessellations;
    assert_eq!(meshes.len(), 2);
    assert_eq!(meshes[0].vertex_count(), 6);
    assert_eq!(meshes[0].triangles(), [[0, 1, 2], [3, 4, 5]]);
    assert_eq!(meshes[0].triangle_groups().len(), 2);
    assert_ne!(meshes[0].id, meshes[1].id);
}

#[test]
fn reports_elements_and_line_types_it_does_not_read() {
    let result = decode_rep(&bag(
        r#"<Rep xsi:type="PolygonalRepType"><Points vertices="0 0 0"/>
<Edges><LineAttributes lineType="DASHED" thickness="2"/><Polyline vertices="0 0 0,1 0 0,1 1 0"/></Edges></Rep>"#,
    ));
    assert!(lost(
        &result,
        ThreeDxmlLossCode::RepresentationContentUnread,
        "<Points>"
    ));
    assert!(lost(
        &result,
        ThreeDxmlLossCode::RepresentationContentUnread,
        "DASHED"
    ));
    assert_eq!(result.ir().geometry.bodies.len(), 1);
}

#[test]
fn puts_the_lines_of_a_bag_in_one_body_and_binds_differing_styles_by_edge() {
    let line = |red: u8, z: u8| {
        format!(
            r#"<Edges><LineAttributes><Color red="{red}" green="0" blue="0"/></LineAttributes><Polyline vertices="0 0 {z},1 0 {z}"/></Edges>"#
        )
    };
    let result = decode_rep(&bag(&format!(
        r#"<Rep xsi:type="PolygonalRepType">{}{}</Rep>"#,
        line(0, 0),
        line(1, 1)
    )));
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.edges.len(), 2);
    let edges = ir
        .model
        .appearance_bindings
        .iter()
        .filter(|binding| matches!(binding.target.entity, AppearanceTarget::Edge(_)))
        .count();
    assert_eq!(edges, 2);
}

const MATERIALS: &str = r#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML">
<CATMaterialRef>
<CATMatReference id="1" name="Blue"/>
<MaterialDomain id="2" format="TECHREP" associatedFile="urn:3DXML:Blue.3DRep"/>
<MaterialDomainInstance id="3"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>2</IsInstanceOf></MaterialDomainInstance>
</CATMaterialRef></Model_3dxml>"#;

const BLUE: &str = r#"<Osm><Feature Alias="RenderingFeature">
<Attr Name="DiffuseColor" Type="double" Value="[0,0,0.8]"/>
<Attr Name="Transparency" Type="double" Value="0"/>
</Feature></Osm>"#;

fn face_with_material(color: &str) -> String {
    format!(
        r#"<Face triangles="0 1 2"><SurfaceAttributes>{color}<MaterialApplication mappingChannel="0"><MaterialId id="urn:3DXML:CATMaterialRef.3dxml#1"/></MaterialApplication></SurfaceAttributes></Face>"#
    )
}

fn decode_with_material(extra: &str, faces: &str) -> DecodeResult {
    let rep = representation(&bag(&polygonal(
        "<Positions>0 0 0,1 0 0,0 1 0</Positions>",
        faces,
    )));
    decode(
        &model(extra),
        &[
            ("Part.3DRep", &rep),
            ("CATMaterialRef.3dxml", MATERIALS),
            ("Blue.3DRep", BLUE),
        ],
    )
}

fn appearance_of<'a>(result: &'a DecodeResult, target: &AppearanceTarget) -> &'a Appearance {
    let ir = result.ir();
    let binding = ir
        .model
        .appearance_bindings
        .iter()
        .find(|binding| &binding.target.entity == target)
        .expect("binding");
    ir.model
        .appearances
        .iter()
        .find(|appearance| appearance.id == binding.appearance)
        .expect("appearance")
}

#[test]
fn a_face_colour_replaces_the_colour_of_its_material_only_where_it_differs() {
    let same = r#"<Color red="0" green="0" blue="0.8000001"/>"#;
    let other = r#"<Color red="1" green="0" blue="0"/>"#;
    let result = decode_with_material(
        "",
        &format!("{}{}", face_with_material(same), face_with_material(other)),
    );
    let tessellation = only_mesh(&result).id.clone();
    let group = |name: &str| AppearanceTarget::TriangleGroup {
        tessellation: tessellation.clone(),
        group: name.to_owned(),
    };
    let first = appearance_of(&result, &group("r0f0"));
    let second = appearance_of(&result, &group("r0f1"));
    assert_eq!(first.name.as_deref(), Some("Blue"));
    assert!((first.base_color.expect("colour").b() - 0.8).abs() < 1e-6);
    assert_eq!(second.name.as_deref(), Some("Blue"));
    assert!((second.base_color.expect("colour").r() - 1.0).abs() < 1e-6);
    assert_eq!(result.ir().model.appearances.len(), 2);
}

#[test]
fn a_material_connection_dresses_one_occurrence_by_its_highest_layer() {
    let connection = |id: u8, layer: u8| {
        format!(
            r#"<CATMatConnection id="{id}"><PLMRelation><C_Role>CATMaterialToReferenceLink</C_Role><Ids><id>urn:3DXML:CATMaterialRef.3dxml#1</id></Ids></PLMRelation><PLMRelation><C_Role>CATMaterialDressByLink</C_Role><Ids><id>urn:3DXML:Model.3dxml#11</id></Ids></PLMRelation><V_Layer>{layer}</V_Layer></CATMatConnection>"#
        )
    };
    let view = r#"<DefaultView><DefaultViewProperty><OccurenceId><id>urn:3DXML:Model.3dxml#11</id></OccurenceId><GraphicProperties><SurfaceAttributes><Color red="0" green="1" blue="0"/></SurfaceAttributes></GraphicProperties></DefaultViewProperty></DefaultView>"#;
    let result = decode_with_material(
        &format!(
            "<CATMaterial>{}{}</CATMaterial>{view}",
            connection(7, 1),
            connection(8, 2)
        ),
        r#"<Face triangles="0 1 2"/>"#,
    );
    let ir = result.ir();
    let occurrence = ir
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.name.as_deref() == Some("Part.2"))
        .expect("occurrence");
    let bindings: Vec<_> = ir
        .model
        .appearance_bindings
        .iter()
        .filter(|binding| {
            binding.target.entity == AppearanceTarget::Occurrence(occurrence.id.clone())
        })
        .collect();
    // The colour of the view is the colour of this material here.
    assert_eq!(bindings.len(), 1);
    assert!(bindings[0].id.to_string().ends_with("connection8"));
    assert_eq!(bindings[0].precedence, Some(AppearancePrecedence::Outer));
    let appearance = appearance_of(
        &result,
        &AppearanceTarget::Occurrence(occurrence.id.clone()),
    );
    assert_eq!(appearance.name.as_deref(), Some("Blue"));
    assert!((appearance.base_color.expect("colour").g() - 1.0).abs() < 1e-6);
    assert!(lost(
        &result,
        ThreeDxmlLossCode::MaterialDecodePending,
        "lies under another"
    ));
}

fn decode_with_policy(
    model: &str,
    members: &[(&str, &[u8])],
    policy: cadmpeg_core::decode::DecodePolicy,
) -> Result<DecodeResult, cadmpeg_ir::codec::DecodeFailure> {
    let mut entries = vec![
        RawEntry::stored("Manifest.xml", MANIFEST),
        RawEntry::stored("Model.3dxml", model.as_bytes()),
    ];
    for &(name, data) in members {
        entries.push(RawEntry::stored(name, data));
    }
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy,
        ..DecodeOptions::default()
    };
    ThreeDxmlCodec.decode(&mut Cursor::new(archive(&entries)), &options)
}

#[test]
fn material_connections_do_not_reparse_the_root_document() {
    let mut connections = String::new();
    for i in 0..200 {
        write!(
            connections,
            r#"<CATMatConnection id="{i}"><PLMRelation><C_Role>CATMaterialToReferenceLink</C_Role><Ids><id>urn:3DXML:CATMaterialRef.3dxml#1</id></Ids></PLMRelation><PLMRelation><C_Role>CATMaterialDressByLink</C_Role><Ids><id>urn:3DXML:Model.3dxml#11</id></Ids></PLMRelation><V_Layer>{i}</V_Layer></CATMatConnection>"#
        )
        .expect("write");
    }
    let model_xml = model(&format!("<CATMaterial>{connections}</CATMaterial>"));
    let rep = representation(&bag(&polygonal(
        "<Positions>0 0 0,1 0 0,0 1 0</Positions>",
        r#"<Face triangles="0 1 2"/>"#,
    )));
    // Each connection adds ~10 XML nodes (~2.5 KB of parse tree charge). A single
    // pass over the root XML stays well below 1.2 MB; re-parsing it exceeds 1.2 MB.
    // Find a tight threshold via a standalone parse budget so the test does not
    // depend on internal constants of the XML parser.
    let mut policy = cadmpeg_core::decode::DecodePolicy::default();
    let mut lo = 0_u64;
    let mut hi = 4_000_000_u64;
    while lo + 1024 < hi {
        let mid = lo + (hi - lo) / 2;
        policy.limits.max_decompressed_bytes_total = mid;
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            model_xml.as_bytes(),
            &arena,
            &policy,
        )
        .expect("ctx");
        if crate::xml::parse_model_xml(&ctx, model_xml.as_bytes(), &mut 0).is_ok() {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    // Budget holds ~1.4x one root parse: enough for the small auxiliary files,
    // not enough for a second full parse of the root document.
    policy.limits.max_decompressed_bytes_total = hi + hi / 2;
    let result = decode_with_policy(
        &model_xml,
        &[
            ("Part.3DRep", rep.as_bytes()),
            ("CATMaterialRef.3dxml", MATERIALS.as_bytes()),
            ("Blue.3DRep", BLUE.as_bytes()),
        ],
        policy,
    )
    .expect("root XML must be parsed once");
    assert!(result
        .ir()
        .model
        .appearances
        .iter()
        .any(|appearance| appearance.name.as_deref() == Some("Blue")));
}

#[test]
fn cross_document_duplicate_image_ids_keep_both_assets() {
    let img_a = r#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML"><CATRepImage><CATRepresentationImage id="1" associatedFile="urn:3DXML:a.png"/></CATRepImage></Model_3dxml>"#;
    let img_b = r#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML"><CATRepImage><CATRepresentationImage id="1" associatedFile="urn:3DXML:b.png"/></CATRepImage></Model_3dxml>"#;
    let mats = r#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML"><CATMaterialRef>
<CATMatReference id="1" name="A"/><MaterialDomain id="2" format="TECHREP" associatedFile="urn:3DXML:Blue.3DRep"><PLMRelation><C_Role>CATMaterialReferenceToTextureLink</C_Role><Ids><id>urn:3DXML:ImgA.3dxml#1</id></Ids></PLMRelation></MaterialDomain><MaterialDomainInstance id="3"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>2</IsInstanceOf></MaterialDomainInstance>
<CATMatReference id="4" name="B"/><MaterialDomain id="5" format="TECHREP" associatedFile="urn:3DXML:Blue.3DRep"><PLMRelation><C_Role>CATMaterialReferenceToTextureLink</C_Role><Ids><id>urn:3DXML:ImgB.3dxml#1</id></Ids></PLMRelation></MaterialDomain><MaterialDomainInstance id="6"><IsAggregatedBy>4</IsAggregatedBy><IsInstanceOf>5</IsInstanceOf></MaterialDomainInstance>
</CATMaterialRef></Model_3dxml>"#;
    let png_a: &[u8] = b"\x89PNG\r\n\x1a\naaaa";
    let png_b: &[u8] = b"\x89PNG\r\n\x1a\nbbbb";
    let rep = representation(&bag(&polygonal(
        "<Positions>0 0 0,1 0 0,0 1 0</Positions>",
        r#"<Face triangles="0 1 2"/>"#,
    )));
    let result = decode_with_policy(
        &model(""),
        &[
            ("Part.3DRep", rep.as_bytes()),
            ("CATMaterialRef.3dxml", mats.as_bytes()),
            ("ImgA.3dxml", img_a.as_bytes()),
            ("ImgB.3dxml", img_b.as_bytes()),
            ("Blue.3DRep", BLUE.as_bytes()),
            ("a.png", png_a),
            ("b.png", png_b),
        ],
        cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("decode");
    assert_eq!(result.ir().model.assets.len(), 2);
}

#[test]
fn image_asset_limit_counts_unique_assets_not_alias_keys() {
    let mut images_xml =
        String::from(r#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML"><CATRepImage>"#);
    let mut entries = vec![
        RawEntry::stored("Manifest.xml", MANIFEST),
        RawEntry::stored(
            "Model.3dxml",
            br#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML"/>"#,
        ),
    ];
    let png: &[u8] = b"\x89PNG\r\n\x1a\nimg";
    let names: Vec<String> = (0..140).map(|i| format!("tex{i}.png")).collect();
    for (i, name) in names.iter().enumerate() {
        write!(
            images_xml,
            r#"<CATRepresentationImage id="{i}" associatedFile="urn:3DXML:./{name}"/>"#
        )
        .expect("write");
        entries.push(RawEntry::stored(name, png));
    }
    images_xml.push_str("</CATRepImage></Model_3dxml>");
    entries.push(RawEntry::stored("CATRepImage.3dxml", images_xml.as_bytes()));
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    };
    let result = ThreeDxmlCodec
        .decode(&mut Cursor::new(archive(&entries)), &options)
        .expect("decode");
    assert_eq!(result.ir().model.assets.len(), 140);
}

#[test]
fn rep_member_cache_shares_dot_slash_and_plain_targets() {
    use cadmpeg_test_support::zip_fixture::{deflate_stored_block, DEFLATE};
    let model_xml = r#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<ProductStructure root="1">
<Reference3D id="1" name="Asm"/><Reference3D id="2" name="A"/><Reference3D id="3" name="B"/>
<ReferenceRep id="4" format="TESSELLATED" associatedFile="urn:3DXML:./Part.3DRep"/>
<ReferenceRep id="5" format="TESSELLATED" associatedFile="urn:3DXML:Part.3DRep"/>
<InstanceRep id="6"><IsAggregatedBy>2</IsAggregatedBy><IsInstanceOf>4</IsInstanceOf></InstanceRep>
<InstanceRep id="7"><IsAggregatedBy>3</IsAggregatedBy><IsInstanceOf>5</IsInstanceOf></InstanceRep>
<Instance3D id="8"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>2</IsInstanceOf></Instance3D>
<Instance3D id="9"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>3</IsInstanceOf></Instance3D>
</ProductStructure></Model_3dxml>"#;
    let rep = representation(&bag(&polygonal(
        "<Positions>0 0 0,1 0 0,0 1 0</Positions>",
        r#"<Face triangles="0 1 2"/>"#,
    )));
    let padded_rep = format!("{rep}<!-- {} -->", "x".repeat(60_000));
    let entries = vec![
        RawEntry::stored("Manifest.xml", MANIFEST),
        RawEntry::stored("Model.3dxml", model_xml.as_bytes()),
        RawEntry::compressed(
            "Part.3DRep",
            DEFLATE,
            &deflate_stored_block(padded_rep.as_bytes()),
            padded_rep.as_bytes(),
        ),
    ];
    let mut policy = cadmpeg_core::decode::DecodePolicy::default();
    // Large enough to inflate and parse Part.3DRep once, too small to inflate it twice.
    policy.limits.max_decompressed_bytes_total = 170_000;
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy,
        ..DecodeOptions::default()
    };
    let result = ThreeDxmlCodec
        .decode(&mut Cursor::new(archive(&entries)), &options)
        .expect("shared member must be inflated once");
    assert_eq!(result.ir().model.tessellations.len(), 2);
}

#[test]
fn mismatched_normals_do_not_allocate_beyond_positions() {
    let mut many_normals = String::new();
    for _ in 0..5000 {
        many_normals.push_str("0 0 1 ");
    }
    let rep = representation(&bag(&polygonal(
        &format!("<Positions>0 0 0,1 0 0,0 1 0</Positions><Normals>{many_normals}</Normals>"),
        r#"<Face triangles="0 1 2"/>"#,
    )));
    let mut policy = cadmpeg_core::decode::DecodePolicy::default();
    // Room for 3 positions (72 B) + 1 triangle (12 B) + tiny overhead, far below 5000 normals (120 KB).
    policy.limits.max_retained_bytes = 4096;
    let result = decode_with_policy(&model(""), &[("Part.3DRep", rep.as_bytes())], policy)
        .expect("mismatched normals must not exceed retained byte budget");
    assert_eq!(only_mesh(&result).triangle_count(), 1);
    assert!(only_mesh(&result).vertex_normals().is_empty());
    assert!(lost(
        &result,
        ThreeDxmlLossCode::TessellationInvalid,
        "normals for 3 positions"
    ));
}

#[test]
fn polylines_are_charged_to_retained_bytes() {
    let mut verts = String::new();
    for i in 0..200 {
        write!(verts, "{i} 0 0,").expect("write");
    }
    verts.push_str("200 0 0");
    let rep = representation(&bag(&format!(
        r#"<Rep xsi:type="PolygonalRepType"><Edges><Polyline vertices="{verts}"/></Edges></Rep>"#
    )));
    let mut policy = cadmpeg_core::decode::DecodePolicy::default();
    // 201 points * 24 B = 4824 B exceeds this limit.
    policy.limits.max_retained_bytes = 1024;
    let err = decode_with_policy(&model(""), &[("Part.3DRep", rep.as_bytes())], policy)
        .expect_err("polyline must be charged to retained bytes");
    assert!(matches!(
        err,
        cadmpeg_ir::codec::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
            if limit.dimension == cadmpeg_core::decode::ResourceDimension::RetainedBytes
    ));
}

#[test]
fn subdocument_sections_and_materials_are_merged() {
    let root = r#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<ProductStructure root="1">
<Reference3D id="1" name="Asm"/>
<Instance3D id="2" name="Sub.1"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>urn:3DXML:Reference:ext:Sub.3dxml#1</IsInstanceOf></Instance3D>
</ProductStructure></Model_3dxml>"#;
    let sub = r#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<ProductStructure root="1"><Reference3D id="1" name="Part"/></ProductStructure>
<Annotations><Set/></Annotations>
<CATMaterialRef>
<CATMatReference id="1" name="Blue"/>
<MaterialDomain id="2" format="TECHREP" associatedFile="urn:3DXML:Blue.3DRep"/>
<MaterialDomainInstance id="3"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>2</IsInstanceOf></MaterialDomainInstance>
</CATMaterialRef>
<CATMaterial><CATMatConnection id="9"><PLMRelation><C_Role>CATMaterialToReferenceLink</C_Role><Ids><id>urn:3DXML:Sub.3dxml#1</id></Ids></PLMRelation><PLMRelation><C_Role>CATMaterialDressByLink</C_Role><Ids><id>urn:3DXML:Sub.3dxml#1</id></Ids></PLMRelation></CATMatConnection></CATMaterial>
</Model_3dxml>"#
        .to_string();
    let result = decode(root, &[("Sub.3dxml", &sub), ("Blue.3DRep", BLUE)]);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::DocumentSectionNotTransferred.matches(loss)));
    assert!(result
        .ir()
        .model
        .appearances
        .iter()
        .any(|appearance| appearance.name.as_deref() == Some("Blue")));
}

#[test]
fn inline_xml_rep_attaches_to_all_owning_definitions() {
    let model_xml = r#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<ProductStructure root="1">
<Reference3D id="1" name="Asm"/><Reference3D id="2" name="A"/><Reference3D id="3" name="B"/>
<ReferenceRep id="4" format="TESSELLATED">
<XMLRepresentation><Root xsi:type="BagRepType"><Rep xsi:type="PolygonalRepType"><VertexBuffer><Positions>0 0 0,1 0 0,0 1 0</Positions></VertexBuffer><Faces><Face triangles="0 1 2"/></Faces></Rep></Root></XMLRepresentation>
</ReferenceRep>
<InstanceRep id="5"><IsAggregatedBy>2</IsAggregatedBy><IsInstanceOf>4</IsInstanceOf></InstanceRep>
<InstanceRep id="6"><IsAggregatedBy>3</IsAggregatedBy><IsInstanceOf>4</IsInstanceOf></InstanceRep>
<Instance3D id="7"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>2</IsInstanceOf></Instance3D>
<Instance3D id="8"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>3</IsInstanceOf></Instance3D>
</ProductStructure></Model_3dxml>"#;
    let result = decode(model_xml, &[]);
    assert_eq!(result.ir().model.tessellations.len(), 2);
}

#[test]
fn rep_format_with_foreign_owner_is_not_linked() {
    let model_xml = r#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<ProductStructure root="1">
<Reference3D id="1" name="Part"/>
<ReferenceRep id="2"/>
<InstanceRep id="3"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>2</IsInstanceOf></InstanceRep>
<RepFormat format="TESSELLATED" owner="urn:3DXML:Other.3dxml#2" associatedFile="urn:3DXML:Representation:loc:7"/>
</ProductStructure>
<GeometricRepresentationSet><Representation id="7"><AssociatedXML xsi:type="BagRepType"><Rep xsi:type="PolygonalRepType"><VertexBuffer><Positions>0 0 0,1 0 0,0 1 0</Positions></VertexBuffer><Faces><Face triangles="0 1 2"/></Faces></Rep></AssociatedXML></Representation></GeometricRepresentationSet>
</Model_3dxml>"#;
    let result = decode(model_xml, &[]);
    assert!(result.ir().model.tessellations.is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::ProductStructureIncomplete.matches(loss)));
}

#[test]
fn catmaterial_member_emits_material_loss_not_authored_brep() {
    let model_xml = r#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<ProductStructure root="1">
<Reference3D id="1" name="Part"/>
<ReferenceRep id="2" associatedFile="urn:3DXML:Mat.CATMaterial"/>
<InstanceRep id="3"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>2</IsInstanceOf></InstanceRep>
</ProductStructure></Model_3dxml>"#;
    let result = decode(model_xml, &[("Mat.CATMaterial", "catmat")]);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::MaterialDecodePending.matches(loss)));
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| !ThreeDxmlLossCode::AuthoredBrepOpaque.matches(loss)));
}

#[test]
fn thumb_image_is_kept_as_preview_without_material_loss() {
    let png: &[u8] = b"\x89PNG\r\n\x1a\nthumb";
    let result = decode_with_policy(
        r#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML"/>"#,
        &[("thumb.png", png)],
        cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("decode");
    assert_eq!(result.ir().model.assets.len(), 1);
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| !ThreeDxmlLossCode::MaterialDecodePending.matches(loss)));
}

#[test]
fn member_lookup_rejects_encoded_nul_and_separators() {
    let root = r#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML">
<ProductStructure root="1">
<Reference3D id="1" name="Asm"/>
<Instance3D id="2"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>urn:3DXML:Reference:ext:Sub%2fDoc.3dxml#1</IsInstanceOf></Instance3D>
<Instance3D id="3"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>urn:3DXML:Reference:ext:Sub%5cDoc.3dxml#1</IsInstanceOf></Instance3D>
<Instance3D id="4"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>urn:3DXML:Reference:ext:Sub%00Doc.3dxml#1</IsInstanceOf></Instance3D>
</ProductStructure></Model_3dxml>"#;
    let sub = r#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML"><ProductStructure root="1"><Reference3D id="1" name="Sub"/></ProductStructure></Model_3dxml>"#;
    let result = decode(
        root,
        &[
            ("Sub/Doc.3dxml", sub),
            (r"Sub\Doc.3dxml", sub),
            ("Sub\0Doc.3dxml", sub),
        ],
    );
    assert_eq!(result.ir().model.product_definitions.len(), 1);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::DocumentReferenceUnresolved.matches(loss)));
}

#[test]
fn non_finite_relative_matrix_reports_incomplete_structure() {
    let model_xml = r#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML">
<ProductStructure root="1">
<Reference3D id="1" name="Asm"/><Reference3D id="2" name="Part"/>
<Instance3D id="3"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>2</IsInstanceOf><RelativeMatrix>1 0 0 0 1 0 0 0 1 NaN 0 0</RelativeMatrix></Instance3D>
</ProductStructure></Model_3dxml>"#;
    let result = decode(model_xml, &[]);
    assert!(result.ir().model.occurrences[0].transform.is_none());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::ProductStructureIncomplete.matches(loss)));
}

#[test]
fn threedxc_archive_and_vpm_elements_are_reported_clearly() {
    let threedxc = archive(&[RawEntry::stored("Part.3dxc", b"<data/>")]);
    let err = ThreeDxmlCodec
        .decode(&mut Cursor::new(threedxc), &DecodeOptions::default())
        .expect_err("3dxc refused");
    assert!(matches!(
        err,
        cadmpeg_ir::codec::DecodeFailure::Codec(cadmpeg_core::CodecError::WrongFormat(ref msg))
            if msg.contains(".3dxc") && msg.contains("not supported")
    ));

    let vpm = r#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML">
<ProductStructure root="1">
<Reference3D id="1" name="Root"/>
<VPMReference id="2"/><VPMInstance id="3"/><CAT3DRepReference id="4"/>
</ProductStructure></Model_3dxml>"#;
    let result = decode(vpm, &[]);
    for tag in ["VPMReference", "VPMInstance", "CAT3DRepReference"] {
        assert!(
            lost(&result, ThreeDxmlLossCode::StructureElementUnread, tag),
            "missing unread loss for {tag}"
        );
    }
}

#[test]
fn rendering_attr_cap_is_reported() {
    let mut attrs = String::new();
    for i in 0..257 {
        write!(attrs, r#"<Attr Name="A{i}" Type="int" Value="1"/>"#).expect("write");
    }
    let osm = format!(r#"<Osm><Feature Alias="RenderingFeature">{attrs}</Feature></Osm>"#);
    let rep = representation(&bag(&polygonal(
        "<Positions>0 0 0,1 0 0,0 1 0</Positions>",
        &face_with_material(""),
    )));
    let result = decode(
        &model(""),
        &[
            ("Part.3DRep", &rep),
            ("CATMaterialRef.3dxml", MATERIALS),
            ("Blue.3DRep", &osm),
        ],
    );
    assert!(lost(
        &result,
        ThreeDxmlLossCode::MaterialDecodePending,
        "attributes beyond limit"
    ));
}

#[test]
fn standalone_material_connection_keeps_self_document_path() {
    let xml = model(
        r#"<CATMaterial><CATMatConnection id="31">
<PLMRelation><C_Role>CATMaterialToReferenceLink</C_Role><Ids><id>urn:3DXML:CATMaterialRef.3dxml#1</id></Ids></PLMRelation>
<PLMRelation><C_Role>CATMaterialDressByLink</C_Role><Ids><id>urn:3DXML:Self.3dxml#11</id></Ids></PLMRelation>
</CATMatConnection></CATMaterial>"#,
    );
    let result = ThreeDxmlCodec
        .decode(
            &mut Cursor::new(xml.into_bytes()),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("decode");
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| !ThreeDxmlLossCode::DocumentReferenceUnresolved.matches(loss)));
    assert!(lost(
        &result,
        ThreeDxmlLossCode::MaterialDecodePending,
        "does not hold"
    ));
}
