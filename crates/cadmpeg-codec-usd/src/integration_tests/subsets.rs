// SPDX-License-Identifier: Apache-2.0
//! Geometry subsets: partial partitions and the materials they bind.

use cadmpeg_ir::appearance::AppearanceTarget;

use crate::test_support::{decode, encode};

/// A quad of two triangles whose first face has its own material, and
/// whose mesh binds another.
const QUAD: &str = r#"#usda 1.0
def Mesh "M" (
    prepend apiSchemas = ["MaterialBindingAPI"]
)
{
    int[] faceVertexCounts = [3, 3]
    int[] faceVertexIndices = [0, 1, 2, 0, 2, 3]
    point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
    uniform token subdivisionScheme = "none"
    rel material:binding = </Looks/Grey>
    def GeomSubset "Front" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    )
    {
        uniform token elementType = "face"
        uniform token familyName = "materialBind"
        int[] indices = [0]
        rel material:binding = </Looks/Red>
    }
}
def Scope "Looks"
{
    def Material "Grey"
    {
        token outputs:surface.connect = </Looks/Grey/S.outputs:surface>
        def Shader "S"
        {
            uniform token info:id = "UsdPreviewSurface"
            color3f inputs:diffuseColor = (0.5, 0.5, 0.5)
            token outputs:surface
        }
    }
    def Material "Red"
    {
        token outputs:surface.connect = </Looks/Red/S.outputs:surface>
        def Shader "S"
        {
            uniform token info:id = "UsdPreviewSurface"
            color3f inputs:diffuseColor = (1, 0, 0)
            token outputs:surface
        }
    }
}
"#;

/// The appearance name of each triangle group binding, by group.
fn group_bindings(result: &cadmpeg_ir::codec::DecodeResult) -> Vec<(String, String)> {
    let model = &result.ir().model;
    model
        .appearance_bindings
        .iter()
        .filter_map(|binding| match &binding.target.entity {
            AppearanceTarget::TriangleGroup { group, .. } => {
                let appearance = model
                    .appearances
                    .iter()
                    .find(|appearance| appearance.id == binding.appearance)?;
                Some((
                    group.rsplit('/').next()?.to_owned(),
                    appearance.name.clone()?,
                ))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_partial_subset_keeps_its_mesh_and_binds_its_material() {
    let first = decode(QUAD);
    let model = &first.ir().model;
    let [mesh] = model.tessellations.as_slice() else {
        panic!("one mesh");
    };
    let groups: Vec<(Option<&str>, &[u32])> = mesh
        .triangle_groups()
        .iter()
        .map(|group| (group.source_id.as_deref(), group.triangles.as_slice()))
        .collect();
    assert_eq!(groups, [(Some("/M/Front"), &[0][..]), (None, &[1][..])]);
    assert_eq!(
        group_bindings(&first),
        [("Front".to_owned(), "Red".to_owned())]
    );
    assert!(!first
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("material")));

    let (written, report) = encode(first.ir());
    assert!(
        written.contains("uniform token familyName = \"materialBind\""),
        "{written}"
    );
    assert!(
        written.contains("subsetFamily:materialBind:familyType"),
        "{written}"
    );
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.message.contains("appearance bindings")));
    let second = decode(&written);
    assert_eq!(group_bindings(&second), group_bindings(&first), "{written}");
}

/// A `face` subset of a `BrepArray` binds its material to the faces it
/// selects, and the faces keep the material through a round trip.
#[test]
fn a_face_subset_of_a_brep_array_binds_its_faces() {
    use cadmpeg_ir::appearance::AppearanceTarget;
    let text = std::fs::read_to_string(format!(
        "{}/tests/golden/fixtures/brep_array_box.usda",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("fixture");
    let first = crate::test_support::decode(&text);
    let faces = |result: &cadmpeg_ir::codec::DecodeResult| {
        result
            .ir()
            .model
            .appearance_bindings
            .iter()
            .filter(|binding| matches!(binding.target.entity, AppearanceTarget::Face(_)))
            .count()
    };
    assert_eq!(faces(&first), 6);
    let (written, _) = crate::test_support::encode(first.ir());
    assert!(
        written.contains("uniform token elementType = \"face\""),
        "{written}"
    );
    assert_eq!(faces(&crate::test_support::decode(&written)), 6);
}

/// A mesh from the document binds the material of each face that a triangle
/// group names to that group's triangles, in a `materialBind` subset; the
/// group's face identity stays a loss.
#[test]
fn a_face_named_by_a_triangle_group_binds_its_material_to_the_group() {
    use cadmpeg_ir::tessellation::TessellationTriangleGroup;
    let text = std::fs::read_to_string(format!(
        "{}/tests/golden/fixtures/brep_array_box.usda",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("fixture");
    let mut ir = decode(&text).ir().clone();
    let faces: Vec<_> = ir
        .geometry
        .faces
        .iter()
        .map(|face| face.id.clone())
        .collect();
    // Face 0 gets a material of its own.
    let mut other = ir.model.appearances[0].clone();
    other.id = cadmpeg_ir::ids::AppearanceId::try_from("test:usd:appearance#other".to_owned())
        .expect("an id");
    other.name = Some("Other".into());
    let other_id = other.id.clone();
    ir.model.appearances.push(other);
    for binding in &mut ir.model.appearance_bindings {
        if binding.target.entity == AppearanceTarget::Face(faces[0].clone()) {
            binding.appearance = other_id.clone();
        }
    }
    let mesh = &mut ir.model.tessellations[0];
    let count = u32::try_from(mesh.triangles().len()).expect("a count");
    let half = count / 2;
    let groups = vec![
        TessellationTriangleGroup::new(None, (0..half).collect()).with_face(faces[0].clone()),
        TessellationTriangleGroup::new(None, (half..count).collect()).with_face(faces[1].clone()),
    ];
    *mesh = mesh
        .clone()
        .with_triangle_groups(groups)
        .expect("a partition");
    let (written, report) = encode(&ir);
    // The mesh's subsets: the BrepArray before it has face subsets of the same names.
    let mesh_prim = &written[written.find("def Mesh").expect("the mesh")..];
    let indices = |name: &str| -> Vec<u32> {
        let at = mesh_prim
            .find(&format!("def GeomSubset \"{name}\""))
            .unwrap_or_else(|| panic!("no {name} subset:\n{written}"));
        let rest = &mesh_prim[at..];
        let body = &rest[rest.find("int[] indices = [").unwrap() + 17..];
        body[..body.find(']').unwrap()]
            .split(',')
            .filter_map(|value| value.trim().parse().ok())
            .collect()
    };
    assert_eq!(indices("Other"), (0..half).collect::<Vec<_>>());
    assert_eq!(
        indices("Box_face_1_material"),
        (half..count).collect::<Vec<_>>()
    );
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::UsdLossCode::ExportGroupFaceNotWritten.kind()));
    assert!(
        !report
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::UsdLossCode::ExportAppearanceReduced.kind()),
        "{:#?}",
        report.losses
    );
}

/// A material bound to a `NurbsPatch` binds to its occurrence.
#[test]
fn a_patch_material_binds_its_occurrence() {
    let text = r#"#usda 1.0
def NurbsPatch "Sheet" (
    prepend apiSchemas = ["MaterialBindingAPI"]
)
{
    int uVertexCount = 2
    int vVertexCount = 2
    int uOrder = 2
    int vOrder = 2
    double[] uKnots = [0, 0, 1, 1]
    double[] vKnots = [0, 0, 1, 1]
    point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0), (1, 1, 0)]
    rel material:binding = </Looks/Red>
}
def Scope "Looks"
{
    def Material "Red"
    {
        token outputs:surface.connect = </Looks/Red/S.outputs:surface>
        def Shader "S"
        {
            uniform token info:id = "UsdPreviewSurface"
            color3f inputs:diffuseColor = (1, 0, 0)
            token outputs:surface
        }
    }
}
"#;
    let decoded = decode(text);
    let model = &decoded.ir().model;
    let occurrence = model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.name.as_deref() == Some("Sheet"))
        .unwrap();
    let bound: Vec<_> = model
        .appearance_bindings
        .iter()
        .filter(|binding| {
            binding.target.entity == AppearanceTarget::Occurrence(occurrence.id.clone())
        })
        .filter_map(|binding| {
            model
                .appearances
                .iter()
                .find(|appearance| appearance.id == binding.appearance)
        })
        .collect();
    assert_eq!(bound.len(), 1, "{:?}", model.appearance_bindings);
    assert_eq!(bound[0].name.as_deref(), Some("Red"));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("material")));
}

#[test]
fn preview_on_the_mesh_takes_priority_over_an_all_purpose_subset() {
    let source = QUAD.replace(
        "rel material:binding = </Looks/Grey>",
        "rel material:binding:preview = </Looks/Grey>",
    );
    let result = decode(&source);
    assert!(group_bindings(&result).is_empty());
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == crate::loss::UsdLossCode::MaterialNotTransferred.kind()
            && loss.message.contains("/M/Front")
            && loss.message.contains("/Looks/Red")
            && loss.message.contains("/Looks/Grey")
    }));
}

/// Inside an instance, a preview binding in the same definition replaces an
/// all-purpose binding below it, because each instance shows it. A preview
/// binding above the instance applies to that instance only.
#[test]
fn a_preview_inside_the_prototype_takes_priority_in_every_instance() {
    let scene = QUAD.strip_prefix("#usda 1.0\n").expect("a layer header");
    let looks = &scene[scene.find("def Scope").expect("its materials")..];
    // A path outside the referenced prim names nothing (usd.md §8.2).
    let prototype = scene.replace("</Looks/", "</Proto/Looks/");
    let instance = |prototype: &str, above: &str| {
        decode(&format!(
            "#usda 1.0\nclass \"Proto\"\n{{\n{prototype}}}\ndef Xform \"Asm\" (\n    prepend apiSchemas = [\"MaterialBindingAPI\"]\n)\n{{\n    {above}\n    def \"I\" (\n        instanceable = true\n        references = </Proto>\n    )\n    {{\n    }}\n}}\n{looks}"
        ))
    };
    let red = [("Front".to_owned(), "Red".to_owned())];
    assert_eq!(group_bindings(&instance(&prototype, "")), red);
    let inside = prototype.replace(
        "rel material:binding = </Proto/Looks/Grey>",
        "rel material:binding:preview = </Proto/Looks/Grey>",
    );
    assert!(group_bindings(&instance(&inside, "")).is_empty());
    let above = instance(&prototype, "rel material:binding:preview = </Looks/Grey>");
    assert_eq!(group_bindings(&above), red);
}

/// A subset of a `BrepArray` whose material the reader does not read is named
/// among the dropped bindings.
#[test]
fn a_brep_subset_names_the_material_that_does_not_transfer() {
    let text = std::fs::read_to_string(format!(
        "{}/tests/golden/fixtures/brep_array_box.usda",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("fixture")
    .replace(
        "rel material:binding = </Looks/Box_face_1_material>",
        "rel material:binding = </Looks/Missing>",
    );
    let result = decode(&text);
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == crate::loss::UsdLossCode::MaterialNotTransferred.kind()
            && loss.message.contains("material /Looks/Missing")
    }));
}

/// A fallback `Mesh` of a `BrepArray` reports what the tessellation does not
/// keep, as a `Mesh` prim with no `BrepArray` does.
#[test]
fn a_fallback_mesh_reports_what_it_drops() {
    use crate::loss::UsdLossCode;
    let text = std::fs::read_to_string(format!(
        "{}/tests/golden/fixtures/brep_array_box.usda",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("fixture");
    let scheme = "        uniform token subdivisionScheme = \"none\"\n";
    let index = "            22, 21, 20, 23\n";
    assert!(text.contains(scheme) && text.contains(index));
    let changed = text
        .replace(
            scheme,
            "        color3f[] primvars:displayColor = [(1, 0, 0)]\n        float[] primvars:wear = [1]\n",
        )
        .replace(index, "            22, 21, 20, 99\n");
    let codes = |text: &str| {
        let result = decode(text);
        assert_eq!(result.ir().geometry.bodies.len(), 1);
        assert_eq!(result.ir().model.tessellations.len(), 1);
        [
            UsdLossCode::MeshSubdivisionNotApplied,
            UsdLossCode::MeshFaceRejected,
            UsdLossCode::MeshPrimvarNotTransferred,
            UsdLossCode::DisplayColorNotTransferred,
        ]
        .map(|code| {
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == code.kind())
        })
    };
    assert_eq!(codes(&text), [false; 4]);
    assert_eq!(codes(&changed), [true; 4]);
}
