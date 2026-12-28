// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::products::{ProductDefinitionKind, Storage};
use cadmpeg_ir::topology::BodyKind;

use crate::loss::UsdLossCode;
use crate::test_support::decode;

const EPS_LENGTH: f64 = 1e-9;

fn has_loss(result: &cadmpeg_ir::codec::DecodeResult, code: UsdLossCode) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == code.kind())
}

#[test]
fn lengths_scale_from_scene_units_to_millimetres() {
    let result = decode(
        "#usda 1.0\n(\n    metersPerUnit = 0.01\n)\ndef Xform \"A\"\n{\n    double3 xformOp:translate = (1, 2, 3)\n    uniform token[] xformOpOrder = [\"xformOp:translate\"]\n    def Mesh \"M\"\n    {\n        int[] faceVertexCounts = [3]\n        int[] faceVertexIndices = [0, 1, 2]\n        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]\n        uniform token subdivisionScheme = \"none\"\n    }\n}\n",
    );
    let ir = result.ir();
    let root = ir
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.name.as_deref() == Some("A"))
        .unwrap();
    assert_eq!(root.transform.unwrap().affine_rows()[0][3], 10.0);
    assert_eq!(root.transform.unwrap().affine_rows()[2][3], 30.0);
    let vertices = ir.model.tessellations[0].vertices();
    assert!((vertices[1].get().x - 10.0).abs() <= EPS_LENGTH);
    assert_eq!(ir.up_axis, Some(cadmpeg_ir::up_axis::UpAxis::Y));
}

#[test]
fn prims_become_definitions_and_occurrences() {
    let result = decode(
        "#usda 1.0\ndef Xform \"Asm\" (\n    kind = \"assembly\"\n)\n{\n    def Mesh \"Part\"\n    {\n        int[] faceVertexCounts = [3]\n        int[] faceVertexIndices = [0, 1, 2]\n        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]\n    }\n    def Camera \"Cam\"\n    {\n    }\n}\n",
    );
    let ir = result.ir();
    assert_eq!(ir.model.occurrences.len(), 2);
    let kinds: Vec<_> = ir
        .model
        .product_definitions
        .iter()
        .filter_map(|definition| definition.kind)
        .collect();
    assert!(kinds.contains(&ProductDefinitionKind::Part));
    assert!(kinds.contains(&ProductDefinitionKind::Object));
    assert!(ir.geometry.bodies.is_empty());
    let part = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.kind == Some(ProductDefinitionKind::Object))
        .unwrap();
    assert_eq!(
        ir.model.tessellations[0].of,
        cadmpeg_ir::tessellation::Meshed::definition(part.id.clone())
    );
    assert!(has_loss(&result, UsdLossCode::PrimTypeNotTransferred));
    assert!(has_loss(&result, UsdLossCode::MeshSubdivisionNotApplied));
}

#[test]
fn instances_of_one_prototype_share_definitions() {
    let result = decode(
        "#usda 1.0\nclass \"Proto\"\n{\n    def Mesh \"Part\"\n    {\n        int[] faceVertexCounts = [3]\n        int[] faceVertexIndices = [0, 1, 2]\n        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]\n        uniform token subdivisionScheme = \"none\"\n    }\n}\ndef \"I1\" (\n    instanceable = true\n    references = </Proto>\n)\n{\n}\ndef \"I2\" (\n    instanceable = true\n    references = </Proto>\n)\n{\n}\n",
    );
    // §8.1: both instances place one definition, which states its `Part`
    // occurrence once.
    let ir = result.ir();
    assert_eq!(ir.model.occurrences.len(), 3);
    assert_eq!(ir.model.tessellations.len(), 1);
    let prototype = |name: &str| {
        ir.model
            .occurrences
            .iter()
            .find(|occurrence| occurrence.name.as_deref() == Some(name))
            .map(|occurrence| occurrence.prototype.clone())
            .unwrap()
    };
    assert_eq!(prototype("I1"), prototype("I2"));
    let shared = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.id == prototype("I1"))
        .unwrap();
    let [part] = shared.occurrences.as_slice() else {
        panic!("one Part occurrence: {:?}", shared.occurrences);
    };
    assert!(ir
        .model
        .occurrences
        .iter()
        .any(|occurrence| &occurrence.id == part && occurrence.name.as_deref() == Some("Part")));
}

#[test]
fn an_external_arc_is_an_external_prototype() {
    let result =
        decode("#usda 1.0\ndef Xform \"A\" (\n    references = @parts/bolt.usd@</Bolt>\n)\n{\n}\n");
    let external: Vec<_> = result
        .ir()
        .model
        .product_definitions
        .iter()
        .filter_map(|definition| match &definition.storage {
            Storage::External(document) => Some(document.object.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(external, [cadmpeg_core::text::NonBlankString::new("/Bolt")]);
    assert!(has_loss(&result, UsdLossCode::CompositionExternalArc));
}

#[test]
fn curves_become_wire_bodies() {
    let result = decode(
        "#usda 1.0\n(\n    metersPerUnit = 0.001\n)\ndef BasisCurves \"C\"\n{\n    uniform token type = \"linear\"\n    int[] curveVertexCounts = [2, 3]\n    point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 0, 1), (1, 0, 1), (0, 0, 1)]\n}\n",
    );
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Wire);
    assert_eq!(ir.geometry.edges.len(), 2);
    assert_eq!(ir.geometry.curves.len(), 2);
    let closed = &ir.geometry.edges[1];
    assert_eq!(
        closed.ends.as_ref().unwrap().start,
        closed.ends.as_ref().unwrap().end
    );
    assert_eq!(ir.geometry.vertices.len(), 3);
}

#[test]
fn a_preview_material_becomes_an_appearance() {
    let result = decode(
        "#usda 1.0\ndef Material \"M\"\n{\n    token outputs:surface.connect = </M/S.outputs:surface>\n    def Shader \"S\"\n    {\n        uniform token info:id = \"UsdPreviewSurface\"\n        color3f inputs:diffuseColor = (0.5, 0.25, 1)\n        float inputs:opacity = 0.5\n        token outputs:surface\n    }\n}\ndef Mesh \"Part\"\n{\n    int[] faceVertexCounts = [3]\n    int[] faceVertexIndices = [0, 1, 2]\n    point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]\n    rel material:binding = </M>\n}\n",
    );
    let ir = result.ir();
    let color = ir.model.appearances[0].base_color.unwrap();
    assert!((color.r() - 0.735_356_983_052_449_5).abs() < 1e-14);
    assert!((color.g() - 0.537_098_730_483_194_2).abs() < 1e-14);
    assert_eq!((color.b(), color.a()), (1.0, 0.5));
    assert_eq!(ir.model.appearance_bindings.len(), 1);
}

#[test]
fn an_unparsable_mass_unit_or_up_axis_is_reported() {
    for metadata in [
        "kilogramsPerUnit = \"heavy\"",
        "kilogramsPerUnit = 0",
        "upAxis = \"W\"",
        "upAxis = 1",
    ] {
        let result = decode(&format!(
            "#usda 1.0\n(\n    {metadata}\n)\ndef \"A\" {{\n}}\n"
        ));
        assert!(
            has_loss(&result, UsdLossCode::AttributeValueMalformed),
            "{metadata}"
        );
    }
    let clean = decode(
        "#usda 1.0\n(\n    kilogramsPerUnit = 0.001\n    upAxis = \"Z\"\n)\ndef \"A\" {\n}\n",
    );
    assert!(!has_loss(&clean, UsdLossCode::AttributeValueMalformed));
}

#[test]
fn instance_bindings_are_stated_on_occurrences() {
    use cadmpeg_ir::appearance::AppearanceTarget;
    use cadmpeg_ir::design::configuration::AppearancePrecedence;
    let result = decode(
        r#"#usda 1.0
class "Proto" {
    def Mesh "Part" {
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
        uniform token subdivisionScheme = "none"
        rel material:binding = </Proto/Blue>
    }
    def Material "Blue" {
        token outputs:surface.connect = </Proto/Blue/S.outputs:surface>
        def Shader "S" {
            uniform token info:id = "UsdPreviewSurface"
        }
    }
}
def "I1" (instanceable = true; references = </Proto>) {
    rel material:binding = </Red> (bindMaterialAs = "strongerThanDescendants")
}
def "I2" (instanceable = true; references = </Proto>) {
    rel material:binding = </Blue>
}
def Material "Red" {
    token outputs:surface.connect = </Red/S.outputs:surface>
    def Shader "S" {
        uniform token info:id = "UsdPreviewSurface"
    }
}
def Material "Blue" {
    token outputs:surface.connect = </Blue/S.outputs:surface>
    def Shader "S" {
        uniform token info:id = "UsdPreviewSurface"
    }
}
"#,
    );
    let model = &result.ir().model;
    let occurrence = |name: &str| {
        model
            .occurrences
            .iter()
            .find(|o| o.name.as_deref() == Some(name))
            .unwrap()
    };
    assert_eq!(occurrence("I1").prototype, occurrence("I2").prototype);
    let part = occurrence("Part");
    let inner = model
        .appearance_bindings
        .iter()
        .find(|binding| binding.target.entity == AppearanceTarget::Occurrence(part.id.clone()))
        .unwrap();
    assert_eq!(
        model
            .appearances
            .iter()
            .find(|appearance| appearance.id == inner.appearance)
            .unwrap()
            .name
            .as_deref(),
        Some("Blue")
    );
    for (name, material, strength) in [
        ("I1", "Red", AppearancePrecedence::Outer),
        ("I2", "Blue", AppearancePrecedence::Nearest),
    ] {
        let binding = model
            .appearance_bindings
            .iter()
            .find(|b| b.target.entity == AppearanceTarget::Occurrence(occurrence(name).id.clone()))
            .unwrap();
        assert_eq!(binding.target.path, None);
        assert_eq!(binding.precedence, Some(strength));
        assert_eq!(
            model
                .appearances
                .iter()
                .find(|a| a.id == binding.appearance)
                .unwrap()
                .name
                .as_deref(),
            Some(material)
        );
    }
}

#[test]
fn preview_binding_wins_and_other_purposes_and_collections_are_named() {
    use cadmpeg_ir::appearance::AppearanceTarget;
    let result = decode(
        r#"#usda 1.0
 def Mesh "Part" {
    int[] faceVertexCounts = [3]
    int[] faceVertexIndices = [0, 1, 2]
    point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
    uniform token subdivisionScheme = "none"
    rel material:binding = </All>
    rel material:binding:preview = </Preview>
    rel material:binding:full = </Full>
    rel material:binding:collection:metal = [</Collection>, </All>]
    rel material:binding:physics = </Physics>
 }
 def Material "Preview" {
    token outputs:surface.connect = </Preview/S.outputs:surface>
    def Shader "S" {
        uniform token info:id = "UsdPreviewSurface"
    }
 }
"#,
    );
    let model = &result.ir().model;
    let binding = model
        .appearance_bindings
        .iter()
        .find(|b| matches!(b.target.entity, AppearanceTarget::Occurrence(_)))
        .unwrap();
    assert_eq!(
        model
            .appearances
            .iter()
            .find(|a| a.id == binding.appearance)
            .unwrap()
            .name
            .as_deref(),
        Some("Preview")
    );
    let loss = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == UsdLossCode::MaterialNotTransferred.kind())
        .unwrap();
    for name in [
        "/Part: material:binding",
        "/Part: material:binding:full",
        "/Part: material:binding:collection:metal",
        "/Part: material:binding:physics",
    ] {
        assert!(loss.message.contains(name), "{}", loss.message);
    }
}

#[test]
fn ancestor_preview_takes_priority_over_descendant_all_purpose() {
    use cadmpeg_ir::appearance::AppearanceTarget;
    let result = decode(
        r#"#usda 1.0
def Xform "Root" {
    rel material:binding:preview = </Preview>
    def Mesh "Part" {
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
        uniform token subdivisionScheme = "none"
        rel material:binding = </All>
    }
}
def Material "Preview" {
    token outputs:surface.connect = </Preview/S.outputs:surface>
    def Shader "S" {
        uniform token info:id = "UsdPreviewSurface"
    }
}
"#,
    );
    let model = &result.ir().model;
    let root = model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("Root"))
        .unwrap();
    let part = model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("Part"))
        .unwrap();
    assert!(model
        .appearance_bindings
        .iter()
        .any(|b| b.target.entity == AppearanceTarget::Occurrence(root.id.clone())));
    assert!(!model
        .appearance_bindings
        .iter()
        .any(|b| b.target.entity == AppearanceTarget::Occurrence(part.id.clone())));
    assert!(result.report().losses.iter().any(|loss| loss.code
        == UsdLossCode::MaterialNotTransferred.kind()
        && loss.message.contains("/Root/Part")
        && loss.message.contains("/Preview")));
}

#[test]
fn unconverted_authored_color_spaces_report_and_do_not_state_a_color() {
    for source in [
        "#usda 1.0\ndef Mesh \"M\" {\n int[] faceVertexCounts = [3]\n int[] faceVertexIndices = [0, 1, 2]\n point3f[] points = [(0,0,0), (1,0,0), (0,1,0)]\n color3f[] primvars:displayColor = [(0.5, 0.25, 1)] ( colorSpace = \"srgb_p3d65_scene\" )\n}",
        "#usda 1.0\ndef Xform \"Root\" ( prepend apiSchemas = [\"ColorSpaceAPI\"] ) {\n uniform token colorSpace:name = \"srgb_p3d65_scene\"\n def Mesh \"M\" {\n int[] faceVertexCounts = [3]\n int[] faceVertexIndices = [0, 1, 2]\n point3f[] points = [(0,0,0), (1,0,0), (0,1,0)]\n color3f[] primvars:displayColor = [(0.5, 0.25, 1)]\n }\n}",
    ] {
        let result = decode(source);
        let cadmpeg_ir::tessellation::Meshed::Definition { color, .. } = &result.ir().model.tessellations[0].of else { panic!("mesh") };
        assert!(color.is_none());
        assert!(has_loss(&result, UsdLossCode::MetadataNotTransferred));
    }
}

#[test]
fn encoded_shader_color_is_scaled_in_linear_light() {
    let result = decode("#usda 1.0\ndef Material \"M\" {\n token outputs:surface.connect = </M/S.outputs:surface>\n def Shader \"S\" {\n uniform token info:id = \"ND_open_pbr_surface_surfaceshader\"\n color3f inputs:base_color = (0.5, 0.25, 1) ( colorSpace = \"srgb_texture\" )\n float inputs:base_weight = 0.5\n token outputs:surface\n }\n}\ndef Mesh \"Part\" {\n int[] faceVertexCounts = [3]\n int[] faceVertexIndices = [0, 1, 2]\n point3f[] points = [(0,0,0), (1,0,0), (0,1,0)]\n rel material:binding = </M>\n}\n");
    let color = result.ir().model.appearances[0].base_color.unwrap();
    let linear = f64::from(crate::text::value::round_f32(
        crate::color::decode(0.5) * 0.5,
    ));
    assert_eq!(color.r(), crate::color::encode(linear));
}

#[test]
fn joined_loss_notes_limit_the_listed_names() {
    use std::fmt::Write;
    let mut source = String::from("#usda 1.0\n");
    for i in 0..100 {
        writeln!(
            source,
            "def Xform \"P{i:03}\" {{\n    double3 xformOp:translate.timeSamples = {{ 0: ({i}, 0, 0) }}\n    uniform token[] xformOpOrder = [\"xformOp:translate\"]\n}}"
        )
        .unwrap();
    }
    let result = decode(&source);
    let loss = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == UsdLossCode::AttributeAnimationNotTransferred.kind())
        .expect("animation loss");
    assert!(loss.message.contains("100 attributes"), "{}", loss.message);
    assert!(
        !loss.message.contains("/P099.xformOp:translate"),
        "expected truncation: {}",
        loss.message
    );
    assert!(loss.message.contains("more"), "{}", loss.message);
}

#[test]
fn a_periodic_curve_with_rounded_endpoints_closes_on_one_vertex() {
    let result = decode(
        "#usda 1.0\n(\n    metersPerUnit = 0.001\n)\ndef NurbsCurves \"C\"\n{\n    int[] curveVertexCounts = [7]\n    int[] order = [4]\n    double[] knots = [0.0, 0.1, 0.3, 0.7, 1.0, 1.1, 1.3, 1.7, 2.0, 2.1, 2.3]\n    point3f[] points = [(1, 2, 0), (3, -1, 1), (-2, -1, 2), (-1, 3, -1), (1, 2, 0), (3, -1, 1), (-2, -1, 2)]\n}\n",
    );
    let ir = result.ir();
    assert_eq!(ir.geometry.edges.len(), 1);
    let ends = ir.geometry.edges[0].ends.as_ref().expect("ends");
    assert_eq!(
        ends.start, ends.end,
        "periodic curve should close on one vertex"
    );
    assert_eq!(ir.geometry.vertices.len(), 1);
}

#[test]
fn a_shader_input_with_unwritten_width_is_reported() {
    for attr in [
        "float2 inputs:uv = (1, 2)",
        "color4f inputs:tint = (1, 0, 0, 1)",
    ] {
        let result = decode(&format!(
            "#usda 1.0\ndef Material \"M\" {{\n    token outputs:surface.connect = </M/S.outputs:surface>\n    def Shader \"S\" {{\n        uniform token info:id = \"UsdPreviewSurface\"\n        color3f inputs:diffuseColor = (0.5, 0.5, 0.5)\n        {attr}\n        token outputs:surface\n    }}\n}}\ndef Mesh \"Part\" {{\n    int[] faceVertexCounts = [3]\n    int[] faceVertexIndices = [0, 1, 2]\n    point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]\n    rel material:binding = </M>\n}}\n"
        ));
        assert!(
            has_loss(&result, UsdLossCode::MaterialNotTransferred),
            "{attr}: {:?}",
            result.report().losses
        );
    }
}
