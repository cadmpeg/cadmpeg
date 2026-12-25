// SPDX-License-Identifier: Apache-2.0

use std::fmt::Write as _;

use super::{display_color, read, MeshData, Normals};
use crate::schema::tests::with_layer;

fn mesh_layer(body: &str) -> String {
    format!("#usda 1.0\ndef Mesh \"M\"\n{{\n    point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0), (2, 0, 0)]\n{body}\n}}\n")
}

/// Runs `check` on the mesh that `body` states over the points of
/// [`mesh_layer`].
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
            // The `u` of a corner is its point.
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
fn a_constant_display_color_and_opacity_are_read() {
    with_layer(
        &mesh_layer("color3f[] primvars:displayColor = [(1, 0.5, 0)]\nfloat[] primvars:displayOpacity = [0.25] (\n    interpolation = \"constant\"\n)"),
        |stage, issues| {
            let (color, dropped) = display_color(&stage.prims[0], issues);
            assert_eq!(color, Some([1.0, 0.5, 0.0, 0.25]));
            assert!(!dropped);
        },
    );
    with_layer(
        &mesh_layer("color3f[] primvars:displayColor = [(1, 0, 0), (0, 1, 0)] (\n    interpolation = \"vertex\"\n)"),
        |stage, issues| {
            let (color, dropped) = display_color(&stage.prims[0], issues);
            assert_eq!(color, None);
            assert!(dropped);
        },
    );
}

#[test]
fn color_and_opacity_interpolations_combine() {
    use cadmpeg_ir::tessellation::ColorAddressing;
    let topology =
        "int[] faceVertexCounts = [3, 4]\nint[] faceVertexIndices = [0, 1, 4, 0, 1, 2, 3]";
    let variants = [
        None,
        Some("constant"),
        Some("uniform"),
        Some("vertex"),
        Some("varying"),
        Some("faceVarying"),
    ];
    for color_interp in variants {
        for opacity_interp in variants {
            let count = |interp| match interp {
                None => 0,
                Some("constant") => 1,
                Some("uniform") => 2,
                Some("vertex" | "varying") => 5,
                Some("faceVarying") => 7,
                _ => panic!("unexpected branch"),
            };
            let mut body = topology.to_owned();
            if let Some(interp) = color_interp {
                let values = vec!["(1, 0, 0)"; count(color_interp)].join(", ");
                write!(body, "\ncolor3f[] primvars:displayColor = [{values}] (\n interpolation = \"{interp}\"\n)").unwrap();
            }
            if let Some(interp) = opacity_interp {
                let values = vec!["0.5"; count(opacity_interp)].join(", ");
                write!(body, "\nfloat[] primvars:displayOpacity = [{values}] (\n interpolation = \"{interp}\"\n)").unwrap();
            }
            with_layer(&mesh_layer(&body), |stage, issues| {
                let mesh = read(stage, &stage.prims[0], issues).unwrap();
                assert!(mesh.dropped_colors.is_empty());
                let vertex = |i| matches!(i, Some("vertex" | "varying"));
                let uniform = |i| i == Some("uniform");
                let corner = color_interp == Some("faceVarying")
                    || opacity_interp == Some("faceVarying")
                    || (vertex(color_interp) && uniform(opacity_interp))
                    || (uniform(color_interp) && vertex(opacity_interp));
                let expected = if corner {
                    Some((ColorAddressing::Corner, 9))
                } else if vertex(color_interp) || vertex(opacity_interp) {
                    Some((ColorAddressing::Vertex, 5))
                } else if uniform(color_interp) || uniform(opacity_interp) {
                    Some((ColorAddressing::Triangle, 3))
                } else {
                    None
                };
                assert_eq!(
                    mesh.colors.as_ref().map(|(a, v)| (*a, v.len())),
                    expected,
                    "{color_interp:?} {opacity_interp:?}"
                );
                let rgba = [
                    if color_interp.is_some() { 1.0 } else { 0.5 },
                    if color_interp.is_some() { 0.0 } else { 0.5 },
                    if color_interp.is_some() { 0.0 } else { 0.5 },
                    if opacity_interp.is_some() { 0.5 } else { 1.0 },
                ];
                if let Some((_, values)) = mesh.colors {
                    assert!(values.iter().all(|value| *value == rgba));
                } else {
                    assert_eq!(
                        mesh.color,
                        if color_interp.is_some() || opacity_interp.is_some() {
                            Some(rgba)
                        } else {
                            None
                        }
                    );
                }
            });
        }
    }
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
