// SPDX-License-Identifier: Apache-2.0
//! Texture coordinates and image textures through decode, write, and
//! decode again, as layers and as packages.

use cadmpeg_core::decode::{CompanionError, ResourceDimension};
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::AssetContent;
use cadmpeg_ir::codec::write::target::TargetRequest;
use cadmpeg_ir::codec::{Codec, DecodeFailure, DecodeOptions};
use cadmpeg_ir::tessellation::TextureCoordinateAddressing;

use crate::loss::UsdLossCode;
use crate::test_support::{decode, decode_bytes, decode_with, encode, encode_bytes, Files};
use crate::UsdCodec;

const EPS_BINARY32: f64 = 1e-7;

const QUAD: &str = r#"#usda 1.0
def Mesh "Quad" (
    prepend apiSchemas = ["MaterialBindingAPI"]
)
{
    int[] faceVertexCounts = [4]
    int[] faceVertexIndices = [0, 1, 2, 3]
    point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
    texCoord2f[] primvars:st = [(0, 0), (1, 0), (1, 1), (0, 1)] (
        interpolation = "faceVarying"
    )
    int[] primvars:st:indices = [0, 1, 2, 3]
    uniform token subdivisionScheme = "none"
    rel material:binding = </Looks/Wood>
}
def Scope "Looks"
{
    def Material "Wood"
    {
        token outputs:surface.connect = </Looks/Wood/Surface.outputs:surface>
        def Shader "Surface"
        {
            uniform token info:id = "UsdPreviewSurface"
            color3f inputs:diffuseColor.connect = </Looks/Wood/Diffuse.outputs:rgb>
            float inputs:roughness.connect = </Looks/Wood/Packed.outputs:g>
            token outputs:surface
        }
        def Shader "Diffuse"
        {
            uniform token info:id = "UsdUVTexture"
            asset inputs:file = @./wood.png@
            float2 inputs:st.connect = </Looks/Wood/Transform.outputs:result>
            float3 outputs:rgb
        }
        def Shader "Packed"
        {
            uniform token info:id = "UsdUVTexture"
            asset inputs:file = @./orm.png@
            float2 inputs:st.connect = </Looks/Wood/Reader.outputs:result>
            float outputs:g
        }
        def Shader "Transform"
        {
            uniform token info:id = "UsdTransform2d"
            float2 inputs:in.connect = </Looks/Wood/Reader.outputs:result>
            float2 inputs:scale = (2, 2)
            float2 outputs:result
        }
        def Shader "Reader"
        {
            uniform token info:id = "UsdPrimvarReader_float2"
            string inputs:varname = "st"
            float2 outputs:result
        }
    }
}
"#;

fn texture_asset(texture: &cadmpeg_ir::appearance::TextureRef) -> &str {
    match &texture.asset_guid {
        cadmpeg_ir::appearance::TextureAssetId::Asset(id) => id.as_str(),
        cadmpeg_ir::appearance::TextureAssetId::Guid(_) => {
            panic!("a USD texture names a document asset")
        }
    }
}

fn files() -> Files {
    Files(vec![("wood.png", b"wood"), ("orm.png", b"orm")])
}

fn textures(
    result: &cadmpeg_ir::codec::DecodeResult,
) -> Vec<(String, String, f64, Option<String>)> {
    let model = &result.ir().model;
    model.appearances[0]
        .textures
        .iter()
        .map(|texture| {
            let asset = model
                .assets
                .iter()
                .find(|asset| asset.id.as_str() == texture_asset(texture))
                .expect("the texture's asset");
            let file = match &asset.content {
                AssetContent::External { uri } => uri.to_string(),
                AssetContent::Embedded { .. } => "embedded".to_owned(),
            };
            (
                texture.slot.clone(),
                file,
                texture.mapping.u_scale.expect("scale").get(),
                texture
                    .mapping
                    .coordinates
                    .as_ref()
                    .map(|name| name.as_str().to_owned()),
            )
        })
        .collect()
}

#[test]
fn coordinates_and_textures_are_read_and_written_back() {
    let first = decode_with(QUAD, &files());
    let model = &first.ir().model;
    let [set] = model.tessellations[0].texture_coordinates() else {
        panic!("one coordinate set");
    };
    assert_eq!(set.name.as_str(), "st");
    assert_eq!(set.addressing, TextureCoordinateAddressing::Corner);
    assert_eq!(set.values.len(), 6);
    let expected = vec![
        (
            "diffuseColor".to_owned(),
            "./wood.png".to_owned(),
            2.0,
            Some("st".to_owned()),
        ),
        (
            "roughness.g".to_owned(),
            "./orm.png".to_owned(),
            1.0,
            Some("st".to_owned()),
        ),
    ];
    assert_eq!(textures(&first), expected);
    assert!(!first.report().losses.iter().any(|loss| loss.code
        == UsdLossCode::MaterialNotTransferred.kind()
        || loss.code == UsdLossCode::MeshPrimvarNotTransferred.kind()));

    let (written, _) = encode(first.ir());
    assert!(written.contains("info:id = \"UsdUVTexture\""), "{written}");
    assert!(
        written.contains("info:id = \"ND_image_color3\""),
        "{written}"
    );
    let second = decode_with(&written, &files());
    assert_eq!(textures(&second), expected, "{written}");
    let again = second.ir().model.tessellations[0].texture_coordinates();
    for (left, right) in set.values.iter().zip(&again[0].values) {
        let (left, right) = (left.get(), right.get());
        assert!((left.u - right.u).abs() <= EPS_BINARY32, "{written}");
        assert!((left.v - right.v).abs() <= EPS_BINARY32, "{written}");
    }
}

#[test]
fn a_mapping_that_states_nothing_writes_no_mapping_input() {
    let mut ir = decode_with(QUAD, &files()).ir().clone();
    for texture in &mut ir.model.appearances[0].textures {
        let mapping = &mut texture.mapping;
        (mapping.u_offset, mapping.v_offset) = (None, None);
        (mapping.u_scale, mapping.v_scale) = (None, None);
        (mapping.rotation, mapping.repeat_u, mapping.repeat_v) = (None, None, None);
    }
    let (written, _) = encode(&ir);
    assert!(written.contains("UsdUVTexture"), "{written}");
    for input in [
        "UsdTransform2d",
        "inputs:wrapS",
        "inputs:wrapT",
        "addressmode",
        "ND_multiply_vector2",
        "ND_rotate2d_vector2",
        "ND_add_vector2",
    ] {
        assert!(!written.contains(input), "{input}: {written}");
    }
    for texture in &mut ir.model.appearances[0].textures {
        texture.mapping.rotation = cadmpeg_ir::scalar::Angle::new(std::f64::consts::PI);
    }
    let (written, _) = encode(&ir);
    assert!(written.contains("inputs:rotation = 180"), "{written}");
    assert!(!written.contains("inputs:translation"), "{written}");
}

#[test]
fn the_materialx_network_keeps_the_mapping_of_a_texture() {
    let source = QUAD
        .replace(
            "float2 inputs:scale = (2, 2)",
            "float2 inputs:scale = (2, 3)\nfloat inputs:rotation = 30\nfloat2 inputs:translation = (0.5, 0.25)",
        )
        .replace(
            "asset inputs:file = @./wood.png@",
            "asset inputs:file = @./wood.png@\ntoken inputs:wrapS = \"clamp\"\ntoken inputs:wrapT = \"repeat\"",
        );
    let first = decode_with(&source, &files());
    let (written, _) = encode(first.ir());
    let network = written.replace(
        "token outputs:surface.connect",
        "token outputs:unused.connect",
    );
    assert_ne!(network, written);
    let second = decode_with(&network, &files());
    let mapping = |result: &cadmpeg_ir::codec::DecodeResult| {
        let texture = result.ir().model.appearances[0]
            .textures
            .iter()
            .find(|texture| texture.slot.contains("olor"))
            .expect("the color texture")
            .mapping
            .clone();
        let numbers = [
            texture.u_scale,
            texture.v_scale,
            texture.u_offset,
            texture.v_offset,
        ]
        .map(|value| value.expect("stated").get());
        let rotation = texture.rotation.expect("stated").get();
        (numbers, rotation, [texture.repeat_u, texture.repeat_v])
    };
    let (numbers, rotation, repeat) = mapping(&second);
    let (first_numbers, first_rotation, first_repeat) = mapping(&first);
    assert_eq!(first_numbers, [2.0, 3.0, 0.5, 0.25]);
    assert_eq!(first_repeat, [Some(false), Some(true)]);
    assert_eq!(repeat, first_repeat, "{written}");
    for (left, right) in numbers.iter().zip(&first_numbers) {
        assert!((left - right).abs() <= EPS_BINARY32, "{written}");
    }
    assert!(
        (rotation - first_rotation).abs() <= EPS_BINARY32,
        "{written}"
    );
}

#[test]
fn a_mapping_that_is_read_in_part_is_reported() {
    let approximated = |source: &str| {
        decode_with(source, &files())
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == UsdLossCode::TextureMappingApproximated.kind())
    };
    let chained = |outer: &str| {
        QUAD.replace(
            "float2 inputs:st.connect = </Looks/Wood/Transform.outputs:result>",
            "float2 inputs:st.connect = </Looks/Wood/Outer.outputs:result>",
        )
        .replace(
            "float2 inputs:scale = (2, 2)",
            "float2 inputs:scale = (2, 2)\nfloat inputs:rotation = 30",
        )
        .replace(
            "        def Shader \"Reader\"",
            &format!("        def Shader \"Outer\"\n        {{\n            uniform token info:id = \"UsdTransform2d\"\n            float2 inputs:in.connect = </Looks/Wood/Transform.outputs:result>\n            float2 inputs:scale = {outer}\n            float2 outputs:result\n        }}\n        def Shader \"Reader\""),
        )
    };
    assert!(!approximated(QUAD));
    assert!(!approximated(&chained("(3, 3)")));
    assert!(approximated(&chained("(3, 1)")));
}

#[test]
fn a_package_embeds_the_images_of_its_textures() {
    let source = crate::usdz::package(&[
        ("root.usda", QUAD.as_bytes()),
        ("wood.png", b"wood"),
        ("orm.png", b"orm"),
    ])
    .0;
    let first = decode_bytes(&source);
    let embedded = |result: &cadmpeg_ir::codec::DecodeResult| -> Vec<Vec<u8>> {
        result
            .ir()
            .model
            .assets
            .iter()
            .filter_map(|asset| match &asset.content {
                AssetContent::Embedded { data } => Some(data.as_bytes().to_vec()),
                AssetContent::External { .. } => None,
            })
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect()
    };
    assert_eq!(embedded(&first), [b"orm".to_vec(), b"wood".to_vec()]);
    let package = encode_bytes(first.ir(), TargetRequest::Explicit("usdz"));
    let second = decode_bytes(&package);
    assert_eq!(embedded(&second), [b"orm".to_vec(), b"wood".to_vec()]);
    let slots: Vec<String> = textures(&second).into_iter().map(|row| row.0).collect();
    assert_eq!(slots, ["diffuseColor", "roughness.g"]);

    let (_, report) = encode(first.ir());
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.code == UsdLossCode::ExportTextureExternal.kind()));
}

#[test]
fn the_images_of_a_package_count_as_retained_bytes() {
    let image = vec![7_u8; 1 << 20];
    let source = crate::usdz::package(&[("root.usda", QUAD.as_bytes()), ("wood.png", &image)]).0;
    let mut options = DecodeOptions::default();
    options.policy.limits.max_retained_bytes = (1 << 20) - 1;
    let refused = UsdCodec.decode(&mut std::io::Cursor::new(source), &options);
    assert!(matches!(
        refused,
        Err(DecodeFailure::Codec(CodecError::ResourceLimit(limit)))
            if limit.dimension == ResourceDimension::RetainedBytes
    ));
}

#[test]
fn textures_that_name_one_package_member_share_its_asset() {
    let root = QUAD.replace("./orm.png", "./wood.png");
    let source = crate::usdz::package(&[("root.usda", root.as_bytes()), ("wood.png", b"wood")]).0;
    let result = decode_bytes(&source);
    let model = &result.ir().model;
    let [first, second] = model.appearances[0].textures.as_slice() else {
        panic!("two textures");
    };
    assert_eq!(first.asset_guid, second.asset_guid);
    let asset = model
        .assets
        .iter()
        .find(|asset| asset.id.as_str() == texture_asset(first))
        .expect("the texture's asset");
    assert!(
        matches!(&asset.content, AssetContent::Embedded { data } if data.as_bytes() == b"wood")
    );
}

#[test]
fn a_package_holds_the_images_that_its_asset_source_reads() {
    use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
    use cadmpeg_ir::codec::Codec;
    let first = decode_with(QUAD, &files());
    assert!(first
        .ir()
        .model
        .assets
        .iter()
        .all(|asset| matches!(asset.content, AssetContent::External { .. })));
    let write = |assets: &Files| {
        let plan = crate::UsdCodec
            .plan(
                EncodeInput::new(first.ir(), None)
                    .with_assets(assets)
                    .with_target(TargetRequest::Explicit("usdz")),
            )
            .expect("plan the write");
        let mut bytes = Vec::new();
        let report = plan.write_to(&mut bytes).expect("write");
        (bytes, report)
    };
    let (package, report) = write(&files());
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code == UsdLossCode::ExportTextureExternal.kind()));
    let second = crate::UsdCodec
        .decode(
            &mut std::io::Cursor::new(&package),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .expect("decode the package");
    let mut held: Vec<Vec<u8>> = second
        .ir()
        .model
        .assets
        .iter()
        .filter_map(|asset| match &asset.content {
            AssetContent::Embedded { data } => Some(data.as_bytes().to_vec()),
            AssetContent::External { .. } => None,
        })
        .collect();
    held.sort();
    held.dedup();
    assert_eq!(held, [b"orm".to_vec(), b"wood".to_vec()]);

    let (_, report) = write(&Files(vec![("wood.png", b"wood")]));
    let missing: Vec<&str> = report
        .losses
        .iter()
        .filter(|loss| loss.code == UsdLossCode::ExportTextureExternal.kind())
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert!(missing[0].contains("./orm.png (not found)"), "{missing:?}");
}

#[test]
fn a_texture_that_names_no_file_keeps_its_path() {
    let result = decode(QUAD);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == UsdLossCode::TextureUnlocated.kind()));
    let files: Vec<String> = textures(&result).into_iter().map(|row| row.1).collect();
    assert_eq!(files, ["./wood.png", "./orm.png"]);
}

#[derive(Debug)]
struct Disk;

const HERE: &str = "/srv/reader/project";

const LINK: (&str, &str) = (
    "/srv/reader/project/linked/panel.usda",
    "/srv/reader/library/parts/panel.usda",
);

impl Disk {
    fn read(anchor: Option<&str>, path: &str) -> Result<(String, &'static [u8]), CompanionError> {
        let anchor = anchor.map_or(HERE, |file| file.rsplit_once('/').map_or("", |(at, _)| at));
        let mut parts: Vec<&str> = anchor.split('/').collect();
        for part in path.split('/') {
            match part {
                "." => {}
                ".." => {
                    parts.pop();
                }
                part => parts.push(part),
            }
        }
        let mut id = parts.join("/");
        if id == LINK.0 {
            LINK.1.clone_into(&mut id);
        }
        let bytes: &[u8] = match id.strip_prefix("/srv/reader") {
            Some("/project/parts/panel.usda" | "/library/parts/panel.usda") => PANEL.as_bytes(),
            Some("/project/images/wood.png") => b"wood",
            Some("/library/images/wood.png") => b"other wood",
            Some("/project/parts/Steel.mdl" | "/library/parts/Steel.mdl") => b"mdl 1.7;",
            _ => return Err(CompanionError::NotFound),
        };
        Ok((id, bytes))
    }
}

impl cadmpeg_core::decode::Companions for Disk {
    fn open(
        &self,
        anchor: Option<&str>,
        path: &str,
        _max_bytes: u64,
    ) -> Result<cadmpeg_core::decode::Companion, CompanionError> {
        Self::read(anchor, path).map(|(id, bytes)| cadmpeg_core::decode::Companion {
            id,
            bytes: bytes.to_vec(),
        })
    }

    fn locate(&self, anchor: Option<&str>, path: &str) -> Result<String, CompanionError> {
        Self::read(anchor, path).map(|(id, _)| id)
    }
}

const PANEL: &str = r#"#usda 1.0
(
    defaultPrim = "Panel"
)
def Xform "Panel"
{
    def Mesh "Face" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    )
    {
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
        rel material:binding = </Panel/Steel>
    }
    def Material "Steel"
    {
        token outputs:surface.connect = </Panel/Steel/Surface.outputs:surface>
        token outputs:mdl:surface.connect = </Panel/Steel/Mdl.outputs:out>
        def Shader "Surface"
        {
            uniform token info:id = "UsdPreviewSurface"
            color3f inputs:diffuseColor.connect = </Panel/Steel/Image.outputs:rgb>
            token outputs:surface
        }
        def Shader "Image"
        {
            uniform token info:id = "UsdUVTexture"
            asset inputs:file = @../images/wood.png@
            float3 outputs:rgb
        }
        def Shader "Mdl"
        {
            uniform token info:implementationSource = "sourceAsset"
            uniform asset info:mdl:sourceAsset = @./Steel.mdl@
            uniform token info:mdl:sourceAsset:subIdentifier = "OmniPBR"
            float inputs:metallic_constant = 1
            token outputs:out
        }
    }
}
"#;

#[test]
fn a_model_and_its_outputs_hold_no_path_of_the_machine() {
    use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
    let root = "#usda 1.0\ndef Xform \"Panel\" (\n    references = @./parts/panel.usda@\n)\n{\n}\n";
    let read = decode_with(root, &Disk);
    let model = &read.ir().model;
    let images: Vec<&str> = model
        .assets
        .iter()
        .filter_map(|asset| match &asset.content {
            AssetContent::External { uri } => Some(uri.as_str()),
            AssetContent::Embedded { .. } => None,
        })
        .collect();
    assert_eq!(images, ["./parts/../images/wood.png"]);
    assert_eq!(
        model.appearances[0].library_id.as_deref(),
        Some("./parts/Steel.mdl")
    );
    let document = read.ir().to_canonical_json().expect("serialize");
    assert!(!document.contains(HERE), "{document}");

    let (layer, report) = encode(read.ir());
    assert!(!layer.contains(HERE), "{layer}");
    let external: Vec<&str> = report
        .losses
        .iter()
        .filter(|loss| loss.code == UsdLossCode::ExportTextureExternal.kind())
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(external.len(), 1, "{external:?}");
    assert!(
        external[0].ends_with(": ./parts/../images/wood.png, ./parts/Steel.mdl"),
        "{external:?}"
    );

    let plan = crate::UsdCodec
        .plan(
            EncodeInput::new(read.ir(), None)
                .with_assets(&Disk)
                .with_target(TargetRequest::Explicit("usdz")),
        )
        .expect("plan the write");
    let mut package = Vec::new();
    plan.write_to(&mut package).expect("write");
    assert!(decode_bytes(&package)
        .ir()
        .model
        .assets
        .iter()
        .any(|asset| matches!(&asset.content, AssetContent::Embedded { data } if data.as_bytes() == b"wood")));
}

#[test]
fn an_image_that_its_path_from_the_input_does_not_open_is_unlocated() {
    let root =
        "#usda 1.0\ndef Xform \"Panel\" (\n    references = @./linked/panel.usda@\n)\n{\n}\n";
    let read = decode_with(root, &Disk);
    let unlocated: Vec<&str> = read
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == UsdLossCode::TextureUnlocated.kind())
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(unlocated.len(), 1, "{unlocated:?}");
    assert!(
        unlocated[0].ends_with(": ./linked/../images/wood.png"),
        "{unlocated:?}"
    );
}

#[test]
fn a_module_of_the_search_path_is_no_external_file() {
    let layer = PANEL
        .replace("@../images/wood.png@", "@/images/wood.png@")
        .replace("@./Steel.mdl@", "@OmniPBR.mdl@");
    let read = decode(&layer);
    assert_eq!(
        read.ir().model.appearances[0].library_id.as_deref(),
        Some("OmniPBR.mdl")
    );
    let (_, report) = encode(read.ir());
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code == UsdLossCode::ExportTextureExternal.kind()));
}

#[test]
fn materialx_usd_uv_texture_node_is_read() {
    for node in ["ND_UsdUVTexture_22", "ND_UsdUVTexture_23"] {
        let layer = format!(
            r#"#usda 1.0
def Mesh "Quad" (
    prepend apiSchemas = ["MaterialBindingAPI"]
)
{{
    int[] faceVertexCounts = [4]
    int[] faceVertexIndices = [0, 1, 2, 3]
    point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
    texCoord2f[] primvars:st = [(0, 0), (1, 0), (1, 1), (0, 1)] (
        interpolation = "faceVarying"
    )
    uniform token subdivisionScheme = "none"
    rel material:binding = </Looks/Wood>
}}
def Scope "Looks"
{{
    def Material "Wood"
    {{
        token outputs:mtlx:surface.connect = </Looks/Wood/Surface.outputs:out>
        def Shader "Surface"
        {{
            uniform token info:id = "ND_open_pbr_surface_surfaceshader"
            color3f inputs:base_color.connect = </Looks/Wood/Diffuse.outputs:rgb>
            token outputs:out
        }}
        def Shader "Diffuse"
        {{
            uniform token info:id = "{node}"
            asset inputs:file = @./wood.png@
            float2 inputs:st.connect = </Looks/Wood/Reader.outputs:result>
            float3 outputs:rgb
        }}
        def Shader "Reader"
        {{
            uniform token info:id = "ND_UsdPrimvarReader_vector2"
            string inputs:varname = "st"
            float2 outputs:result
        }}
    }}
}}
"#
        );
        let decoded = decode_with(&layer, &files());
        assert_eq!(
            textures(&decoded),
            vec![(
                "diffuseColor".to_owned(),
                "./wood.png".to_owned(),
                1.0,
                Some("st".to_owned()),
            )],
            "{node}"
        );
    }
}

#[test]
fn materialx_normalmap_scale_is_kept_or_reported() {
    let layer = r#"#usda 1.0
def Mesh "Quad" (
    prepend apiSchemas = ["MaterialBindingAPI"]
)
{
    int[] faceVertexCounts = [4]
    int[] faceVertexIndices = [0, 1, 2, 3]
    point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
    texCoord2f[] primvars:st = [(0, 0), (1, 0), (1, 1), (0, 1)] (
        interpolation = "faceVarying"
    )
    uniform token subdivisionScheme = "none"
    rel material:binding = </Looks/Wood>
}
def Scope "Looks"
{
    def Material "Wood"
    {
        token outputs:mtlx:surface.connect = </Looks/Wood/Surface.outputs:out>
        def Shader "Surface"
        {
            uniform token info:id = "ND_open_pbr_surface_surfaceshader"
            vector3f inputs:geometry_normal.connect = </Looks/Wood/NormalMap.outputs:out>
            token outputs:out
        }
        def Shader "NormalMap"
        {
            uniform token info:id = "ND_normalmap_vector2"
            float inputs:scale = 0.5
            vector3f inputs:in.connect = </Looks/Wood/Normal.outputs:out>
            vector3f outputs:out
        }
        def Shader "Normal"
        {
            uniform token info:id = "ND_image_vector3"
            asset inputs:file = @./wood.png@
            float2 inputs:texcoord.connect = </Looks/Wood/Reader.outputs:result>
            vector3f outputs:out
        }
        def Shader "Reader"
        {
            uniform token info:id = "ND_geompropvalue_vector2"
            string inputs:geomprop = "st"
            float2 outputs:out
        }
    }
}
"#;
    let decoded = decode_with(layer, &files());
    let tex = &decoded.ir().model.appearances[0].textures[0];
    let scale = tex
        .bump
        .as_ref()
        .and_then(|bump| bump.normal_scale)
        .map(cadmpeg_ir::scalar::FiniteReal::get);
    let reported = decoded.report().losses.iter().any(|loss| {
        loss.code == UsdLossCode::TextureValueApproximated.kind()
            && loss.message.contains("inputs:scale")
    });
    assert!(
        scale == Some(0.5) || reported,
        "expected normal_scale = 0.5 or TextureValueApproximated, got bump={:?} losses={:?}",
        tex.bump,
        decoded.report().losses
    );
}

#[test]
fn unread_normalmap_scale_is_reported_on_usd_uv_texture_normal_map() {
    for scale_line in [
        "float2 inputs:scale = (0.5, 1.0)",
        "float inputs:scale = nan",
    ] {
        let layer = format!(
            r#"#usda 1.0
def Mesh "Quad" (
    prepend apiSchemas = ["MaterialBindingAPI"]
)
{{
    int[] faceVertexCounts = [4]
    int[] faceVertexIndices = [0, 1, 2, 3]
    point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
    texCoord2f[] primvars:st = [(0, 0), (1, 0), (1, 1), (0, 1)] (
        interpolation = "faceVarying"
    )
    uniform token subdivisionScheme = "none"
    rel material:binding = </Looks/Wood>
}}
def Scope "Looks"
{{
    def Material "Wood"
    {{
        token outputs:surface.connect = </Looks/Wood/Surface.outputs:surface>
        def Shader "Surface"
        {{
            uniform token info:id = "UsdPreviewSurface"
            normal3f inputs:normal.connect = </Looks/Wood/NormalMap.outputs:out>
            token outputs:surface
        }}
        def Shader "NormalMap"
        {{
            uniform token info:id = "ND_normalmap_vector2"
            {scale_line}
            vector3f inputs:in.connect = </Looks/Wood/Normal.outputs:rgb>
            vector3f outputs:out
        }}
        def Shader "Normal"
        {{
            uniform token info:id = "UsdUVTexture"
            asset inputs:file = @./wood.png@
            float4 inputs:scale = (2, 2, 2, 1)
            float4 inputs:bias = (-1, -1, -1, 0)
            float2 inputs:st.connect = </Looks/Wood/Reader.outputs:result>
            float3 outputs:rgb
        }}
        def Shader "Reader"
        {{
            uniform token info:id = "UsdPrimvarReader_float2"
            string inputs:varname = "st"
            float2 outputs:result
        }}
    }}
}}
"#
        );
        let decoded = decode_with(&layer, &files());
        let reported = decoded.report().losses.iter().any(|loss| {
            loss.code == UsdLossCode::TextureValueApproximated.kind()
                && loss.message.contains("inputs:scale")
        });
        assert!(
            reported,
            "{scale_line}: expected TextureValueApproximated naming inputs:scale, got {:?}",
            decoded.report().losses
        );
    }
}

#[test]
fn nd_extract_channel_is_kept_over_usd_uv_texture() {
    let layer = r#"#usda 1.0
def Mesh "Quad" (
    prepend apiSchemas = ["MaterialBindingAPI"]
)
{
    int[] faceVertexCounts = [4]
    int[] faceVertexIndices = [0, 1, 2, 3]
    point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
    texCoord2f[] primvars:st = [(0, 0), (1, 0), (1, 1), (0, 1)] (
        interpolation = "faceVarying"
    )
    uniform token subdivisionScheme = "none"
    rel material:binding = </Looks/Wood>
}
def Scope "Looks"
{
    def Material "Wood"
    {
        token outputs:mtlx:surface.connect = </Looks/Wood/Surface.outputs:out>
        def Shader "Surface"
        {
            uniform token info:id = "ND_open_pbr_surface_surfaceshader"
            float inputs:specular_roughness.connect = </Looks/Wood/Extract.outputs:out>
            token outputs:out
        }
        def Shader "Extract"
        {
            uniform token info:id = "ND_extract_color3"
            int inputs:index = 1
            color3f inputs:in.connect = </Looks/Wood/Tex.outputs:rgb>
            float outputs:out
        }
        def Shader "Tex"
        {
            uniform token info:id = "ND_UsdUVTexture_23"
            asset inputs:file = @./wood.png@
            float2 inputs:st.connect = </Looks/Wood/Reader.outputs:result>
            color3f outputs:rgb
        }
        def Shader "Reader"
        {
            uniform token info:id = "ND_UsdPrimvarReader_vector2"
            string inputs:varname = "st"
            float2 outputs:result
        }
    }
}
"#;
    let decoded = decode_with(layer, &files());
    let tex = &decoded.ir().model.appearances[0].textures[0];
    assert_eq!(tex.slot, "roughness.g");
}

#[test]
fn connected_normalmap_scale_without_value_is_reported() {
    let layer = r#"#usda 1.0
def Mesh "Quad" (
    prepend apiSchemas = ["MaterialBindingAPI"]
)
{
    int[] faceVertexCounts = [4]
    int[] faceVertexIndices = [0, 1, 2, 3]
    point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
    texCoord2f[] primvars:st = [(0, 0), (1, 0), (1, 1), (0, 1)] (
        interpolation = "faceVarying"
    )
    uniform token subdivisionScheme = "none"
    rel material:binding = </Looks/Wood>
}
def Scope "Looks"
{
    def Material "Wood"
    {
        token outputs:mtlx:surface.connect = </Looks/Wood/Surface.outputs:out>
        def Shader "Surface"
        {
            uniform token info:id = "ND_open_pbr_surface_surfaceshader"
            vector3f inputs:geometry_normal.connect = </Looks/Wood/NormalMap.outputs:out>
            token outputs:out
        }
        def Shader "ScaleNode"
        {
            uniform token info:id = "ND_multiply_float"
            float outputs:out
        }
        def Shader "NormalMap"
        {
            uniform token info:id = "ND_normalmap_vector2"
            float inputs:scale.connect = </Looks/Wood/ScaleNode.outputs:out>
            vector3f inputs:in.connect = </Looks/Wood/Normal.outputs:out>
            vector3f outputs:out
        }
        def Shader "Normal"
        {
            uniform token info:id = "ND_image_vector3"
            asset inputs:file = @./wood.png@
            float2 inputs:texcoord.connect = </Looks/Wood/Reader.outputs:out>
            vector3f outputs:out
        }
        def Shader "Reader"
        {
            uniform token info:id = "ND_geompropvalue_vector2"
            string inputs:geomprop = "st"
            float2 outputs:out
        }
    }
}
"#;
    let decoded = decode_with(layer, &files());
    let reported = decoded.report().losses.iter().any(|loss| {
        loss.code == UsdLossCode::TextureValueApproximated.kind()
            && loss.message.contains("inputs:scale")
    });
    assert!(
        reported,
        "expected TextureValueApproximated naming inputs:scale, got {:?}",
        decoded.report().losses
    );
}

#[test]
fn materialx_export_writes_normalmap_scale() {
    let layer = r#"#usda 1.0
def Mesh "Quad" (
    prepend apiSchemas = ["MaterialBindingAPI"]
)
{
    int[] faceVertexCounts = [4]
    int[] faceVertexIndices = [0, 1, 2, 3]
    point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
    texCoord2f[] primvars:st = [(0, 0), (1, 0), (1, 1), (0, 1)] (
        interpolation = "faceVarying"
    )
    uniform token subdivisionScheme = "none"
    rel material:binding = </Looks/Wood>
}
def Scope "Looks"
{
    def Material "Wood"
    {
        token outputs:mtlx:surface.connect = </Looks/Wood/Surface.outputs:out>
        def Shader "Surface"
        {
            uniform token info:id = "ND_open_pbr_surface_surfaceshader"
            vector3f inputs:geometry_normal.connect = </Looks/Wood/NormalMap.outputs:out>
            token outputs:out
        }
        def Shader "NormalMap"
        {
            uniform token info:id = "ND_normalmap_vector2"
            float inputs:scale = 0.5
            vector3f inputs:in.connect = </Looks/Wood/Normal.outputs:out>
            vector3f outputs:out
        }
        def Shader "Normal"
        {
            uniform token info:id = "ND_image_vector3"
            asset inputs:file = @./wood.png@
            float2 inputs:texcoord.connect = </Looks/Wood/Reader.outputs:out>
            vector3f outputs:out
        }
        def Shader "Reader"
        {
            uniform token info:id = "ND_geompropvalue_vector2"
            string inputs:geomprop = "st"
            float2 outputs:out
        }
    }
}
"#;
    let decoded = decode_with(layer, &files());
    let (exported, report) = encode(decoded.ir());
    assert!(
        exported.contains("float inputs:scale = 0.5"),
        "exported MaterialX missing normal map scale:\n{exported}"
    );
    assert!(
        report
            .losses
            .iter()
            .any(|loss| loss.code == UsdLossCode::ExportAppearanceReduced.kind()),
        "expected ExportAppearanceReduced for UsdPreviewSurface normal scale: {:?}",
        report.losses
    );
}

#[test]
fn connected_usd_uv_texture_scale_and_bias_without_values_are_reported() {
    let layer = r#"#usda 1.0
def Mesh "Quad" (
    prepend apiSchemas = ["MaterialBindingAPI"]
)
{
    int[] faceVertexCounts = [4]
    int[] faceVertexIndices = [0, 1, 2, 3]
    point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
    texCoord2f[] primvars:st = [(0, 0), (1, 0), (1, 1), (0, 1)] (
        interpolation = "faceVarying"
    )
    uniform token subdivisionScheme = "none"
    rel material:binding = </Looks/Wood>
}
def Scope "Looks"
{
    def Material "Wood"
    {
        token outputs:surface.connect = </Looks/Wood/Surface.outputs:surface>
        def Shader "Surface"
        {
            uniform token info:id = "UsdPreviewSurface"
            color3f inputs:diffuseColor.connect = </Looks/Wood/Tex.outputs:rgb>
            token outputs:surface
        }
        def Shader "Factor"
        {
            uniform token info:id = "ND_constant_color4"
            color4f outputs:out
        }
        def Shader "Tex"
        {
            uniform token info:id = "UsdUVTexture"
            asset inputs:file = @./wood.png@
            float4 inputs:scale.connect = </Looks/Wood/Factor.outputs:out>
            float4 inputs:bias.connect = </Looks/Wood/Factor.outputs:out>
            float2 inputs:st.connect = </Looks/Wood/Reader.outputs:result>
            float3 outputs:rgb
        }
        def Shader "Reader"
        {
            uniform token info:id = "UsdPrimvarReader_float2"
            string inputs:varname = "st"
            float2 outputs:result
        }
    }
}
"#;
    let decoded = decode_with(layer, &files());
    let losses = &decoded.report().losses;
    for input in ["inputs:scale", "inputs:bias"] {
        assert!(
            losses.iter().any(|loss| {
                loss.code == UsdLossCode::TextureValueApproximated.kind()
                    && loss.message.contains(input)
            }),
            "expected TextureValueApproximated naming {input}: {losses:?}"
        );
    }
}
