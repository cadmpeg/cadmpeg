// SPDX-License-Identifier: Apache-2.0

use super::{connected, omni_pbr, Transform2d};
use crate::schema::tests::with_layer;

const EPS_COORDINATE: f64 = 1e-12;

fn map(scale: [f64; 2], rotation: f64, translation: [f64; 2]) -> Transform2d {
    Transform2d {
        scale,
        rotation,
        translation,
    }
}

#[track_caller]
fn assert_close(left: [f64; 2], right: [f64; 2]) {
    for (left, right) in left.into_iter().zip(right) {
        assert!((left - right).abs() <= EPS_COORDINATE, "{left} {right}");
    }
}

#[test]
fn a_transform_after_another_maps_as_the_two_in_order() {
    let inner = [
        map([1.0, 1.0], 0.0, [0.0, 0.0]),
        map([2.0, 0.5], 0.0, [0.25, -1.0]),
        map([2.0, 0.5], 90.0, [0.25, -1.0]),
        map([2.0, 0.5], -180.0, [0.0, 0.5]),
    ];
    let turned = map([2.0, 0.5], 30.0, [0.25, -1.0]);
    let stretch = map([3.0, 0.25], 20.0, [1.0, 2.0]);
    let uniform = map([3.0, 3.0], 20.0, [1.0, 2.0]);
    let mirror = map([-3.0, 3.0], 20.0, [1.0, 2.0]);
    let cases = inner
        .iter()
        .map(|inner| (stretch, *inner))
        .chain([(uniform, turned), (mirror, turned)]);
    for (outer, inner) in cases {
        let (both, exact) = outer.after(&inner);
        assert!(exact, "{outer:?} {inner:?}");
        for uv in [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [0.3, -0.7]] {
            assert_close(both.apply(uv), outer.apply(inner.apply(uv)));
        }
    }
}

#[test]
fn a_transform_that_shears_keeps_its_first_axis_and_its_area() {
    let outer = map([3.0, 0.5], 20.0, [1.0, 2.0]);
    let inner = map([2.0, 0.5], 30.0, [0.25, -1.0]);
    let (both, exact) = outer.after(&inner);
    assert!(!exact);
    for uv in [[0.0, 0.0], [1.0, 0.0]] {
        assert_close(both.apply(uv), outer.apply(inner.apply(uv)));
    }
    let area = |map: &Transform2d| map.scale[0] * map.scale[1];
    assert!((area(&both) - area(&outer) * area(&inner)).abs() <= EPS_COORDINATE);
}

const PREVIEW: &str = r#"#usda 1.0
def Material "M"
{
    def Shader "Surface"
    {
        uniform token info:id = "UsdPreviewSurface"
        color3f inputs:diffuseColor.connect = </M/Diffuse.outputs:rgb>
        float inputs:roughness.connect = </M/Packed.outputs:g>
        token outputs:surface
    }
    def Shader "Diffuse"
    {
        uniform token info:id = "UsdUVTexture"
        asset inputs:file = @./wood.png@
        float2 inputs:st.connect = </M/Transform.outputs:result>
        token inputs:wrapS = "clamp"
        float3 outputs:rgb
    }
    def Shader "Packed"
    {
        uniform token info:id = "UsdUVTexture"
        asset inputs:file = @./orm.png@
        float2 inputs:st.connect = </M/Reader.outputs:result>
        float outputs:g
    }
    def Shader "Transform"
    {
        uniform token info:id = "UsdTransform2d"
        float2 inputs:in.connect = </M/Reader.outputs:result>
        float2 inputs:scale = (2, 3)
        float inputs:rotation = 90
        float2 inputs:translation = (0.5, 0.25)
        float2 outputs:result
    }
    def Shader "Reader"
    {
        uniform token info:id = "UsdPrimvarReader_float2"
        string inputs:varname = "uv"
        float2 outputs:result
    }
}
"#;

#[test]
fn a_preview_texture_reads_its_file_coordinates_transform_and_wrap() {
    with_layer(PREVIEW, |stage, issues| {
        let surface = stage.find("/M/Surface").expect("surface");
        let diffuse = connected(stage, surface, "inputs:diffuseColor", issues).expect("diffuse");
        assert_eq!(diffuse.node, "UsdUVTexture");
        assert_eq!(diffuse.file, "./wood.png");
        assert_eq!(diffuse.coordinates.as_deref(), Some("uv"));
        assert_eq!(diffuse.transform.scale, [2.0, 3.0]);
        assert_eq!(diffuse.transform.translation, [0.5, 0.25]);
        assert_eq!(diffuse.transform.rotation, 90.0);
        assert_eq!(diffuse.repeat, [false, true]);
        assert_eq!(diffuse.channel, None);
        let roughness = connected(stage, surface, "inputs:roughness", issues).expect("roughness");
        assert_eq!(roughness.file, "./orm.png");
        assert_eq!(roughness.channel, Some('g'));
        assert_eq!(roughness.transform.scale, [1.0, 1.0]);
    });
}

#[test]
fn a_materialx_image_reads_its_geometric_property_and_extracted_channel() {
    let text = r#"#usda 1.0
def Material "M"
{
    def Shader "Surface"
    {
        uniform token info:id = "ND_open_pbr_surface_surfaceshader"
        float inputs:specular_roughness.connect = </M/Extract.outputs:out>
        token outputs:out
    }
    def Shader "Extract"
    {
        uniform token info:id = "ND_extract_color4"
        color4f inputs:in.connect = </M/Image.outputs:out>
        int inputs:index = 2
        float outputs:out
    }
    def Shader "Image"
    {
        uniform token info:id = "ND_tiledimage_color4"
        asset inputs:file = @orm.png@
        float2 inputs:texcoord.connect = </M/Coordinates.outputs:out>
        float2 inputs:uvtiling = (4, 4)
        color4f outputs:out
    }
    def Shader "Coordinates"
    {
        uniform token info:id = "ND_geompropvalue_vector2"
        string inputs:geomprop = "st1"
        float2 outputs:out
    }
}
"#;
    with_layer(text, |stage, issues| {
        let surface = stage.find("/M/Surface").expect("surface");
        let texture =
            connected(stage, surface, "inputs:specular_roughness", issues).expect("texture");
        assert_eq!(texture.node, "ND_tiledimage_color4");
        assert_eq!(texture.channel, Some('b'));
        assert_eq!(texture.coordinates.as_deref(), Some("st1"));
        assert_eq!(texture.transform.scale, [4.0, 4.0]);
    });
}

fn with_network(image: &str, nodes: &str, run: impl FnOnce(super::Texture)) {
    let text = format!(
        r#"#usda 1.0
def Material "M"
{{
    def Shader "Surface"
    {{
        uniform token info:id = "ND_open_pbr_surface_surfaceshader"
        color3f inputs:base_color.connect = </M/Image.outputs:out>
        token outputs:out
    }}
    def Shader "Image"
    {{
        asset inputs:file = @wood.png@
        float2 inputs:texcoord.connect = </M/Last.outputs:out>
        color3f outputs:out
{image}
    }}
{nodes}
    def Shader "Reader"
    {{
        uniform token info:id = "ND_geompropvalue_vector2"
        string inputs:geomprop = "st"
        float2 outputs:out
    }}
}}
"#
    );
    with_layer(&text, |stage, issues| {
        let surface = stage.find("/M/Surface").expect("surface");
        run(connected(stage, surface, "inputs:base_color", issues).expect("texture"));
    });
}

fn node(name: &str, id: &str, input: &str, from: &str, inputs: &str) -> String {
    format!(
        "    def Shader \"{name}\"\n    {{\n        uniform token info:id = \"{id}\"\n        float2 inputs:{input}.connect = </M/{from}.outputs:out>\n{inputs}\n        float2 outputs:out\n    }}\n"
    )
}

#[test]
fn a_tiled_image_applies_its_tiling_after_its_coordinate_nodes() {
    let turn = node(
        "Last",
        "UsdTransform2d",
        "in",
        "Reader",
        "float inputs:rotation = 90\nfloat2 inputs:translation = (0.5, 0)",
    );
    let image = "uniform token info:id = \"ND_tiledimage_color3\"\nfloat2 inputs:uvtiling = (2, 3)\nfloat2 inputs:uvoffset = (0.25, -1)";
    with_network(image, &turn, |texture| {
        assert!(texture.mapped);
        assert_eq!(texture.coordinates.as_deref(), Some("st"));
        for [s, t] in [[0.0, 0.0], [1.0, 0.0], [0.25, 0.75]] {
            assert_close(
                texture.transform.apply([s, t]),
                [2.0 * (0.5 - t) - 0.25, 3.0 * s + 1.0],
            );
        }
    });
}

/// The library node `rotate2d` turns a vector clockwise by its amount.
#[test]
fn coordinate_nodes_of_materialx_compose_to_one_transform() {
    let nodes = [
        node(
            "Scale",
            "ND_multiply_vector2",
            "in2",
            "Reader",
            "float2 inputs:in1 = (2, 3)",
        ),
        node(
            "Turn",
            "ND_rotate2d_vector2",
            "in",
            "Scale",
            "float inputs:amount = 90",
        ),
        node(
            "Last",
            "ND_add_vector2",
            "in1",
            "Turn",
            "float2 inputs:in2 = (0.5, 0.25)",
        ),
    ]
    .concat();
    let image = "uniform token info:id = \"ND_image_color3\"";
    with_network(image, &nodes, |texture| {
        assert!(texture.mapped);
        assert_eq!(texture.coordinates.as_deref(), Some("st"));
        for [s, t] in [[0.0, 0.0], [1.0, 0.0], [0.25, 0.75]] {
            assert_close(
                texture.transform.apply([s, t]),
                [3.0 * t + 0.5, 0.25 - 2.0 * s],
            );
        }
    });
}

#[test]
fn the_place_and_transform_nodes_of_materialx_are_read() {
    let image = "uniform token info:id = \"ND_image_color3\"";
    let set = "    def Shader \"Set\"\n    {\n        uniform token info:id = \"ND_geompropvalue_vector2\"\n        string inputs:geomprop = \"uv1\"\n        float2 outputs:out\n    }\n";
    let turn = "float2 inputs:scale = (2, 3)\nfloat inputs:rotation = 90\nfloat2 inputs:translation = (0.5, 0)";
    let usd = node("Last", "ND_UsdTransform2d", "in", "Set", turn) + set;
    with_network(image, &usd, |texture| {
        assert!(texture.mapped);
        assert_eq!(texture.coordinates.as_deref(), Some("uv1"));
        for [s, t] in [[0.0, 0.0], [1.0, 0.0], [0.25, 0.75]] {
            assert_close(texture.transform.apply([s, t]), [0.5 - 3.0 * t, 2.0 * s]);
        }
    });
    let place = "float2 inputs:pivot = (0.5, 0.25)\nfloat2 inputs:scale = (2, 2)\nfloat inputs:rotate = 90\nfloat2 inputs:offset = (0.125, 1)";
    let translate_first = format!("{place}\nint inputs:operationorder = 1");
    // The amount turns clockwise: (x, y) becomes (y, -x).
    for (inputs, translates_first) in [(place, false), (translate_first.as_str(), true)] {
        let nodes = node("Last", "ND_place2d_vector2", "texcoord", "Set", inputs) + set;
        with_network(image, &nodes, |texture| {
            assert!(texture.mapped);
            assert_eq!(texture.coordinates.as_deref(), Some("uv1"));
            for [s, t] in [[0.0, 0.0], [1.0, 0.0], [0.25, 0.75]] {
                let [x, y] = [s - 0.5, t - 0.25];
                let expected = if translates_first {
                    [(y - 1.0) / 2.0 + 0.5, -(x - 0.125) / 2.0 + 0.25]
                } else {
                    [y / 2.0 - 0.125 + 0.5, -x / 2.0 - 1.0 + 0.25]
                };
                assert_close(texture.transform.apply([s, t]), expected);
            }
        });
    }
}

#[test]
fn a_coordinate_node_takes_the_unauthored_value_of_its_second_input() {
    let image = "uniform token info:id = \"ND_image_color3\"";
    for id in ["ND_multiply_vector2", "ND_add_vector2"] {
        with_network(image, &node("Last", id, "in1", "Reader", ""), |texture| {
            assert!(texture.mapped, "{id}");
            assert_eq!(texture.coordinates.as_deref(), Some("st"));
            assert_eq!(texture.transform, Transform2d::IDENTITY);
        });
        let driven = "float2 inputs:in2.connect = </M/Reader.outputs:out>";
        with_network(
            image,
            &node("Last", id, "in1", "Reader", driven),
            |texture| {
                assert!(!texture.mapped, "{id}");
            },
        );
    }
}

#[test]
fn a_coordinate_node_that_is_not_read_leaves_the_mapping_in_part() {
    let nodes = node("Last", "ND_noise2d_vector2", "texcoord", "Reader", "");
    let image = "uniform token info:id = \"ND_image_color3\"";
    with_network(image, &nodes, |texture| assert!(!texture.mapped));
}

#[test]
fn an_omni_pbr_texture_takes_the_material_transform() {
    let text = r#"#usda 1.0
def Shader "S"
{
    uniform token info:implementationSource = "sourceAsset"
    uniform asset info:mdl:sourceAsset = @OmniPBR.mdl@
    asset inputs:diffuse_texture = @./albedo.png@
    float2 inputs:texture_scale = (2, 2)
    float inputs:texture_rotate = 45
}
"#;
    with_layer(text, |stage, issues| {
        let shader = stage.find("/S").expect("shader");
        let texture =
            omni_pbr(stage, shader, "inputs:diffuse_texture", "OmniPBR", issues).expect("texture");
        assert_eq!(texture.file, "./albedo.png");
        assert_eq!(texture.transform.scale, [2.0, 2.0]);
        assert_eq!(texture.transform.rotation, 45.0);
        assert!(omni_pbr(stage, shader, "inputs:normalmap_texture", "OmniPBR", issues).is_none());
    });
}
