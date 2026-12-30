// SPDX-License-Identifier: Apache-2.0

use super::{read, MeshData, Normals};
use crate::schema::tests::with_layer;

fn mesh_layer(body: &str) -> String {
    format!("#usda 1.0\ndef Mesh \"M\"\n{{\n    point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0), (2, 0, 0)]\n{body}\n}}\n")
}

fn with_mesh(body: &str, check: impl FnOnce(MeshData)) {
    with_layer(&mesh_layer(body), |stage, issues| {
        check(read(stage, &stage.prims[0], issues).unwrap());
    });
}

#[test]
fn convex_faces_fan_from_their_first_vertex() {
    with_mesh(
        "int[] faceVertexCounts = [4, 3]\nint[] faceVertexIndices = [0, 1, 2, 3, 1, 4, 2]\nuniform token subdivisionScheme = \"none\"",
        |mesh| {
            assert_eq!(mesh.triangles, [[0, 1, 2], [0, 2, 3], [1, 4, 2]]);
            assert_eq!(mesh.subdivision, None);
            assert_eq!(mesh.rejected_faces, 0);
        },
    );
}

#[test]
fn a_concave_face_is_cut_inside_its_sides_with_its_corner_values() {
    let dart = |orientation: &str| {
        format!(
            "#usda 1.0\ndef Mesh \"M\"\n{{\n    point3f[] points = [(0, 0, 0), (4, 0, 0), (1, 1, 0), (0, 4, 0)]\n    int[] faceVertexCounts = [4]\n    int[] faceVertexIndices = [1, 2, 3, 0]\n    uniform token orientation = \"{orientation}\"\n    texCoord2f[] primvars:st = [(1, 0), (2, 0), (3, 0), (0, 0)] (\n        interpolation = \"faceVarying\"\n    )\n}}\n"
        )
    };
    for (orientation, expected) in [
        ("rightHanded", [[0, 1, 2], [2, 3, 0]]),
        ("leftHanded", [[0, 2, 1], [2, 0, 3]]),
    ] {
        with_layer(&dart(orientation), |stage, issues| {
            let mesh = read(stage, &stage.prims[0], issues).unwrap();
            assert_eq!(mesh.triangles, expected);
            let corners: Vec<f64> = mesh
                .triangles
                .iter()
                .flatten()
                .map(|at| f64::from(*at))
                .collect();
            let values: Vec<f64> = mesh.texture_coordinates[0]
                .values
                .iter()
                .map(|uv| uv[0])
                .collect();
            assert_eq!(values, corners);
        });
    }
}

#[test]
fn a_left_handed_mesh_reverses_each_triangle() {
    with_mesh(
        "int[] faceVertexCounts = [4]\nint[] faceVertexIndices = [0, 1, 2, 3]\nuniform token orientation = \"leftHanded\"",
        |mesh| {
            assert_eq!(mesh.triangles, [[0, 2, 1], [0, 3, 2]]);
            assert_eq!(mesh.subdivision.as_deref(), Some("catmullClark"));
        },
    );
}

#[test]
fn holes_degenerate_faces_and_bad_indices_drop_their_faces() {
    with_mesh(
        "int[] faceVertexCounts = [3, 2, 3, 3]\nint[] faceVertexIndices = [0, 1, 2, 0, 1, 0, 1, 9, 1, 4, 2]\nint[] holeIndices = [3]",
        |mesh| {
            assert_eq!(mesh.triangles, [[0, 1, 2]]);
            assert_eq!(mesh.rejected_faces, 2);
        },
    );
}

#[test]
fn normals_map_by_their_interpolation() {
    let counts = "int[] faceVertexCounts = [4]\nint[] faceVertexIndices = [0, 1, 2, 3]";
    with_mesh(
        &format!("{counts}\nnormal3f[] normals = [(0, 0, 1), (0, 0, 1), (0, 0, 1), (0, 0, 1), (0, 0, 1)]"),
        |mesh| {
            assert!(matches!(mesh.normals, Normals::Vertex(ref normals) if normals.len() == 5));
        },
    );
    with_mesh(
        &format!("{counts}\nnormal3f[] normals = [(1, 0, 0), (0, 1, 0), (0, 0, 1), (1, 1, 0)] (\n    interpolation = \"faceVarying\"\n)"),
        |mesh| {
            assert_eq!(
                mesh.normals,
                Normals::Corner(vec![
                    [1.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0],
                    [0.0, 0.0, 1.0],
                    [1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0],
                    [1.0, 1.0, 0.0]
                ])
            );
        },
    );
    with_mesh(
        &format!("{counts}\nnormal3f[] primvars:normals = [(0, 0, 1)] (\n    interpolation = \"uniform\"\n)\nnormal3f[] normals = [(9, 9, 9)]"),
        |mesh| {
            assert_eq!(mesh.normals, Normals::Corner(vec![[0.0, 0.0, 1.0]; 6]));
        },
    );
    with_mesh(
        &format!("{counts}\nnormal3f[] normals = [(0, 0, 1)]"),
        |mesh| {
            assert_eq!(mesh.normals, Normals::None);
            assert!(mesh.dropped_normals);
        },
    );
}

#[test]
fn indexed_normals_expand_through_their_indices() {
    with_mesh(
        "int[] faceVertexCounts = [3]\nint[] faceVertexIndices = [0, 1, 2]\nnormal3f[] primvars:normals = [(0, 0, 1), (1, 0, 0)] (\n    interpolation = \"faceVarying\"\n)\nint[] primvars:normals:indices = [1, 0, 0]",
        |mesh| {
            assert_eq!(
                mesh.normals,
                Normals::Corner(vec![[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]])
            );
        },
    );
}

#[test]
fn face_subsets_become_triangle_sets() {
    let subsets = "def GeomSubset \"Left\"\n{\n    uniform token elementType = \"face\"\n    uniform token familyName = \"materialBind\"\n    int[] indices = [1]\n}\ndef GeomSubset \"Again\"\n{\n    int[] indices = [1]\n}\ndef GeomSubset \"Points\"\n{\n    uniform token elementType = \"point\"\n    int[] indices = [0]\n}";
    with_mesh(
        &format!("int[] faceVertexCounts = [3, 4]\nint[] faceVertexIndices = [1, 4, 2, 0, 1, 2, 3]\n{subsets}"),
        |mesh| {
            assert_eq!(mesh.subsets.len(), 1);
            assert_eq!(mesh.subsets[0].path, "/M/Left");
            assert_eq!(mesh.subsets[0].family.as_deref(), Some("materialBind"));
            assert_eq!(mesh.subsets[0].triangles, [1, 2]);
            assert_eq!(mesh.dropped_subsets, ["/M/Again", "/M/Points"]);
        },
    );
}

#[test]
fn indexed_corner_colors_follow_retained_faces_and_winding() {
    with_layer(&mesh_layer("int[] faceVertexCounts = [2, 4]\nint[] faceVertexIndices = [0, 1, 0, 1, 2, 3]\nuniform token orientation = \"leftHanded\"\ncolor3f[] primvars:displayColor = [(1, 0, 0), (0, 1, 0), (0, 0, 1)] (\n interpolation = \"faceVarying\"\n)\nint[] primvars:displayColor:indices = [0, 0, 1, 2, 0, 1]"), |stage, issues| {
        let mesh = read(stage, &stage.prims[0], issues).unwrap();
        let (_, values) = mesh.colors.unwrap();
        assert_eq!(values, [[0., 1., 0., 1.], [1., 0., 0., 1.], [0., 0., 1., 1.], [0., 1., 0., 1.], [0., 1., 0., 1.], [1., 0., 0., 1.]]);
    });
}

#[test]
fn vertex_color_and_uniform_opacity_expand_to_corners() {
    with_layer(&mesh_layer("int[] faceVertexCounts = [3, 3]\nint[] faceVertexIndices = [0, 1, 2, 0, 2, 3]\ncolor3f[] primvars:displayColor = [(1, 0, 0), (0, 1, 0), (0, 0, 1), (1, 1, 0), (1, 1, 1)] (\n interpolation = \"vertex\"\n)\nfloat[] primvars:displayOpacity = [0.25, 0.75] (\n interpolation = \"uniform\"\n)"), |stage, issues| {
        let mesh = read(stage, &stage.prims[0], issues).unwrap();
        let (addressing, values) = mesh.colors.unwrap();
        assert_eq!(addressing, cadmpeg_ir::tessellation::ColorAddressing::Corner);
        assert_eq!(values, [[1., 0., 0., 0.25], [0., 1., 0., 0.25], [0., 0., 1., 0.25], [1., 0., 0., 0.75], [0., 0., 1., 0.75], [1., 1., 0., 0.75]]);
    });
}

#[test]
fn a_primvar_with_a_wrong_element_size_or_count_is_dropped() {
    let faces = "int[] faceVertexCounts = [3]\nint[] faceVertexIndices = [0, 1, 2]";
    for (values, metadata) in [
        (
            "(0, 0), (1, 1)",
            "interpolation = \"constant\"\nelementSize = 2",
        ),
        ("(0, 0), (1, 1)", "interpolation = \"constant\""),
        (
            "(0, 0), (1, 1), (0, 1), (1, 0)",
            "interpolation = \"faceVarying\"",
        ),
        (
            "(0, 0), (1, 1), (0, 1)",
            "interpolation = \"faceVarying\"\nelementSize = 3",
        ),
        ("(0, 0)", "interpolation = 42"),
    ] {
        with_mesh(
            &format!("{faces}\ntexCoord2f[] primvars:st = [{values}] (\n{metadata}\n)"),
            |mesh| {
                assert_eq!(mesh.texture_coordinates, [], "{values} {metadata}");
                assert_eq!(mesh.dropped_texture_coordinates, ["st"]);
            },
        );
    }
    with_mesh(
        &format!("{faces}\nnormal3f[] primvars:normals = [(0, 0, 1), (1, 0, 0), (0, 1, 0), (0, 0, 1)] (\ninterpolation = \"faceVarying\"\n)"),
        |mesh| assert_eq!((mesh.normals, mesh.dropped_normals), (Normals::None, true)),
    );
}

#[test]
fn face_varying_values_follow_the_stored_indices_of_a_mesh_whose_last_face_is_cut_off() {
    let normals = "normal3f[] primvars:normals = [(0, 0, 1), (1, 0, 0), (0, 1, 0), (0, 0, 1)] (\ninterpolation = \"faceVarying\"\n)";
    with_mesh(
        &format!(
            "int[] faceVertexCounts = [3, 3]\nint[] faceVertexIndices = [0, 1, 2, 0]\n{normals}"
        ),
        |mesh| {
            assert_eq!(mesh.rejected_faces, 1);
            assert!(!mesh.dropped_normals);
            assert_eq!(
                mesh.normals,
                Normals::Corner(vec![[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]])
            );
        },
    );
}

#[test]
fn the_display_color_of_a_prim_that_is_no_mesh_follows_its_indices() {
    let colors = "color3f[] primvars:displayColor = [(1, 0, 0), (0, 1, 0)]";
    let green = Some([0.0, 1.0, 0.0, 1.0]);
    for (body, expected) in [
        (
            format!("{colors}\nint[] primvars:displayColor:indices = [1]"),
            (green, false),
        ),
        (colors.to_owned(), (None, true)),
        (
            "color3f[] primvars:displayColor = []".to_owned(),
            (None, false),
        ),
        (format!("{colors} (\nelementSize = 2\n)"), (None, true)),
        (
            "color3f[] primvars:displayColor = [(0, 1, 0)] (\ninterpolation = \"vertex\"\n)"
                .to_owned(),
            (green, false),
        ),
    ] {
        crate::schema::tests::with_prim(&body, |prim, issues| {
            assert_eq!(super::display_color(prim, issues), expected, "{body}");
        });
    }
}

#[test]
fn a_face_subset_index_that_names_no_face_is_reported() {
    let faces = "int[] faceVertexCounts = [3, 3, 2, 9]\nint[] faceVertexIndices = [0, 1, 2, 0, 2, 3, 0, 1]\nint[] holeIndices = [1]";
    for (indices, reported) in [
        ("[0, -1]", true),
        ("[0, 999]", true),
        ("[0, 1, 2, 3]", false),
    ] {
        let subset =
            format!("{faces}\ndef GeomSubset \"S\"\n{{\n    int[] indices = {indices}\n}}");
        with_layer(&mesh_layer(&subset), |stage, issues| {
            let mesh = read(stage, &stage.prims[0], issues).unwrap();
            assert_eq!(mesh.subsets[0].triangles, [0]);
            assert!(mesh.dropped_subsets.is_empty());
            let malformed = issues
                .malformed
                .iter()
                .any(|(path, _)| path == "/M/S.indices");
            assert_eq!(malformed, reported, "{indices}");
        });
    }
}

#[test]
fn a_hole_index_that_names_no_face_is_reported() {
    let faces = "int[] faceVertexCounts = [3]\nint[] faceVertexIndices = [0, 1, 2]";
    for (holes, reported) in [("[-1]", true), ("[999]", true), ("[0]", false)] {
        let body = format!("{faces}\nint[] holeIndices = {holes}");
        with_layer(&mesh_layer(&body), |stage, issues| {
            let _ = read(stage, &stage.prims[0], issues);
            let malformed = issues
                .malformed
                .iter()
                .any(|(path, _)| path == "/M.holeIndices");
            assert_eq!(malformed, reported, "{holes}");
        });
    }
}

#[test]
fn a_negative_face_vertex_count_stops_before_later_faces_read_wrong_indices() {
    let body = "int[] faceVertexCounts = [-1, 3]\nint[] faceVertexIndices = [0, 1, 2, 1, 2, 3]";
    with_layer(&mesh_layer(body), |stage, issues| {
        let err = read(stage, &stage.prims[0], issues);
        assert!(err.is_err(), "later face must not read indices[0..3]");
    });
}
