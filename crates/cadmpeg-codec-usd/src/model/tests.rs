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
fn a_patch_becomes_a_sheet_body_face() {
    let result = decode(
        "#usda 1.0\ndef NurbsPatch \"P\"\n{\n    int uVertexCount = 2\n    int vVertexCount = 2\n    int uOrder = 2\n    int vOrder = 2\n    double[] uKnots = [0, 0, 1, 1]\n    double[] vKnots = [0, 0, 1, 1]\n    uniform token orientation = \"leftHanded\"\n    point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0), (1, 1, 0)]\n    int[] trimCurve:counts = [1]\n    int[] trimCurve:orders = [2]\n    int[] trimCurve:vertexCounts = [2]\n    double[] trimCurve:knots = [0, 0, 1, 1]\n    double3[] trimCurve:points = [(0, 0, 1), (1, 1, 1)]\n}\n",
    );
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(
        ir.geometry.faces[0].sense,
        cadmpeg_ir::topology::Sense::Reversed
    );
    assert_eq!(ir.geometry.faces[0].loops.stated().count(), 1);
    assert_eq!(ir.geometry.coedges.len(), 4);
    assert!(has_loss(&result, UsdLossCode::NurbsTrimNotTransferred));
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
fn an_unparsable_unit_is_reported() {
    let result = decode("#usda 1.0\n(\n    metersPerUnit = -1\n)\ndef \"A\" {\n}\n");
    assert!(has_loss(&result, UsdLossCode::AttributeValueMalformed));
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
fn a_partial_brep_face_is_a_loss_that_names_it() {
    let reason = "/B: face#0: no loop on a plane, which no face covers whole";
    let tallies = super::Tallies {
        unstated_boundaries: vec![reason.to_owned()],
        ..super::Tallies::default()
    };
    let metrics = super::Metrics {
        scale: 1.0,
        meters_per_unit: 0.001,
        kilograms_per_unit: 1.0,
        up_axis: cadmpeg_ir::up_axis::UpAxis::Z,
        default_prim: None,
        malformed_units: false,
        malformed_mass_units: false,
        malformed_up_axis: false,
    };
    let losses = super::tally_losses(&tallies, &crate::schema::Issues::default(), &metrics);
    let unstated: Vec<_> = losses
        .iter()
        .filter(|loss| loss.code == UsdLossCode::TopologyFaceBoundaryUnstated.kind())
        .collect();
    let [loss] = unstated.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert!(loss.message.ends_with(reason), "{}", loss.message);
}

#[test]
fn instance_bindings_are_stated_on_occurrences() {
    use cadmpeg_ir::appearance::{AppearancePrecedence, AppearanceTarget};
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
    ] {
        assert!(loss.message.contains(name), "{}", loss.message);
    }
    assert!(!loss.message.contains("material:binding:physics"));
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
fn binding_on_a_skipped_prim_names_its_prim_and_material() {
    let result = decode(
        r#"#usda 1.0
def Camera "Camera" {
    rel material:binding = </Paint>
}
"#,
    );
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == UsdLossCode::MaterialNotTransferred.kind() && loss.message.contains("/Camera")
    }));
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
fn unconverted_shader_color_space_is_reported() {
    let result = decode("#usda 1.0\ndef Material \"M\" {\n token outputs:surface.connect = </M/S.outputs:surface>\n def Shader \"S\" {\n uniform token info:id = \"UsdPreviewSurface\"\n color3f inputs:diffuseColor = (0.5, 0.25, 1) ( colorSpace = \"srgb_p3d65_scene\" )\n token outputs:surface\n }\n}\ndef Mesh \"Part\" {\n int[] faceVertexCounts = [3]\n int[] faceVertexIndices = [0, 1, 2]\n point3f[] points = [(0,0,0), (1,0,0), (0,1,0)]\n rel material:binding = </M>\n}");
    assert!(result.ir().model.appearances[0].base_color.is_none());
    assert!(has_loss(&result, UsdLossCode::MetadataNotTransferred));
}

#[test]
fn authored_rec709_and_data_color_spaces_are_preserved() {
    for (space, encoded) in [
        ("lin_rec709_scene", false),
        ("lin_rec709", false),
        ("lin_srgb", false),
        ("raw", false),
        ("data", false),
        ("identity", false),
        ("", false),
        ("srgb_rec709_scene", true),
        ("srgb_rec709_display", true),
        ("srgb_texture", true),
        ("sRGB", true),
    ] {
        let mesh = format!("#usda 1.0\ndef Mesh \"M\" {{\n int[] faceVertexCounts = [3]\n int[] faceVertexIndices = [0, 1, 2]\n point3f[] points = [(0,0,0), (1,0,0), (0,1,0)]\n color3f[] primvars:displayColor = [(0.5, 0.25, 1)] ( colorSpace = \"{space}\" )\n}}\n");
        let result = decode(&mesh);
        let cadmpeg_ir::tessellation::Meshed::Definition {
            color: Some(color), ..
        } = &result.ir().model.tessellations[0].of
        else {
            panic!("{space}")
        };
        let expected = if encoded {
            0.5
        } else {
            crate::color::encode(0.5)
        };
        assert_eq!(color.r(), expected, "{space}");
        assert!(
            !has_loss(&result, UsdLossCode::MetadataNotTransferred),
            "{space}"
        );

        let shader = format!("#usda 1.0\ndef Material \"M\" {{\n token outputs:surface.connect = </M/S.outputs:surface>\n def Shader \"S\" {{\n uniform token info:id = \"UsdPreviewSurface\"\n color3f inputs:diffuseColor = (0.5, 0.25, 1) ( colorSpace = \"{space}\" )\n token outputs:surface\n }}\n}}\ndef Mesh \"Part\" {{\n int[] faceVertexCounts = [3]\n int[] faceVertexIndices = [0, 1, 2]\n point3f[] points = [(0,0,0), (1,0,0), (0,1,0)]\n rel material:binding = </M>\n}}\n");
        let result = decode(&shader);
        let color = result.ir().model.appearances[0].base_color.unwrap();
        assert!((color.r() - expected).abs() < 1e-7, "{space}");
        assert!(
            !has_loss(&result, UsdLossCode::MetadataNotTransferred),
            "{space}"
        );
    }
}

#[test]
fn other_authored_color_spaces_are_reported() {
    for space in [
        "lin_p3d65_scene",
        "lin_adobergb_scene",
        "lin_ap1_scene",
        "lin_ciexyzd65_scene",
        "custom",
    ] {
        let source = format!("#usda 1.0\ndef Mesh \"M\" {{\n int[] faceVertexCounts = [3]\n int[] faceVertexIndices = [0, 1, 2]\n point3f[] points = [(0,0,0), (1,0,0), (0,1,0)]\n color3f[] primvars:displayColor = [(0.5, 0.25, 1)] ( colorSpace = \"{space}\" )\n}}\n");
        let result = decode(&source);
        let cadmpeg_ir::tessellation::Meshed::Definition { color, .. } =
            &result.ir().model.tessellations[0].of
        else {
            panic!("mesh")
        };
        assert!(color.is_none(), "{space}");
        assert!(
            has_loss(&result, UsdLossCode::MetadataNotTransferred),
            "{space}"
        );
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
