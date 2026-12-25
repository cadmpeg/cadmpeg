// SPDX-License-Identifier: Apache-2.0
//! Current mesh bodies of a design whose segment also stores the records of
//! earlier mesh states, of consumed bodies or of bodies that do not join.

use crate::test_support::mesh_design_fixture::{
    f3d_with_mesh_bodies, f3d_with_mesh_bodies_and_inline_mesh, f3d_with_textured_mesh, BodyScene,
    BodyScope, MeshBodyCase,
};
use cadmpeg_ir::design::feature::FeatureOperation;

/// The least and greatest corner of each current mesh, in millimetres.
fn boxes(bytes: &'static [u8]) -> Vec<[[f64; 3]; 2]> {
    let result = super::corpus_decode(bytes);
    let mut boxes = result
        .ir()
        .model
        .tessellations
        .iter()
        .map(|tessellation| {
            tessellation.vertices().into_iter().fold(
                [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]],
                |[least, greatest], point| {
                    let point = point.get();
                    let point = [point.x, point.y, point.z];
                    [
                        std::array::from_fn(|axis| least[axis].min(point[axis])),
                        std::array::from_fn(|axis| greatest[axis].max(point[axis])),
                    ]
                },
            )
        })
        .collect::<Vec<_>>();
    boxes.sort_by(|left, right| {
        let corner = |mesh: &[[f64; 3]; 2]| mesh[0];
        corner(left)
            .partial_cmp(&corner(right))
            .expect("finite corners")
    });
    boxes
}

fn assert_boxes(bytes: &'static [u8], expected: &[[[f64; 3]; 2]]) {
    let actual = boxes(bytes);
    assert_eq!(actual.len(), expected.len(), "{actual:?}");
    for (actual, expected) in actual.iter().zip(expected) {
        for (actual, expected) in actual.iter().flatten().zip(expected.iter().flatten()) {
            assert!((actual - expected).abs() < 1e-4, "{actual} {expected}");
        }
    }
}

/// A mesh whose texture file is not one readable image keeps its triangles and
/// names the file as an external image.
#[test]
fn a_mesh_with_a_missing_texture_file_transfers() {
    use cadmpeg_ir::assets::AssetContent;

    let unresolved = crate::loss::F3dLossCode::MeshTextureUnresolved.kind();
    for (image, embedded) in [
        (Some(&b"PNG"[..]), true),
        (Some(&[][..]), false),
        (None, false),
    ] {
        let archive = f3d_with_textured_mesh("wood.png", image);
        let decoded = crate::test_support::native_fixture::decode_full(&archive);
        assert_eq!(decoded.ir().model.tessellations.len(), 1);
        let [asset] = decoded.ir().model.assets.as_slice() else {
            panic!("one texture asset: {:?}", decoded.ir().model.assets);
        };
        assert_eq!(asset.media_type.as_ref().unwrap().as_str(), "image/png");
        match &asset.content {
            AssetContent::Embedded { data } => {
                assert!(embedded);
                assert_eq!(data.as_bytes(), b"PNG");
            }
            AssetContent::External { uri } => {
                assert!(!embedded);
                assert_eq!(uri.as_str(), "wood.png");
            }
        }
        let losses = &decoded.report().losses;
        assert_eq!(losses.iter().any(|loss| loss.code == unresolved), !embedded);
    }
}

/// The folders of a stored texture path can name a person, so the document and
/// the report hold the file name alone.
#[test]
fn a_missing_texture_file_is_named_without_its_folders() {
    let mut ids = std::collections::BTreeSet::new();
    for stored in [r"D:\people\someone\wood.png", "/people/someone/wood.png"] {
        let decoded =
            crate::test_support::native_fixture::decode_full(&f3d_with_textured_mesh(stored, None));
        let [asset] = decoded.ir().model.assets.as_slice() else {
            panic!("one texture asset: {:?}", decoded.ir().model.assets);
        };
        assert_eq!(asset.name.as_ref().unwrap().as_str(), "wood.png");
        let cadmpeg_ir::assets::AssetContent::External { uri } = &asset.content else {
            panic!("the archive has no image");
        };
        assert_eq!(uri.as_str(), "wood.png");
        ids.insert(asset.id.clone());
        let losses = &decoded.report().losses;
        assert!(losses.iter().any(|loss| loss.message.contains("wood.png")));
        assert!(!format!("{losses:?}").contains("someone"));
        assert!(!decoded
            .ir()
            .to_canonical_json()
            .unwrap()
            .contains("someone"));
    }
    assert_eq!(ids.len(), 2, "two stored paths are two files");
}

/// A tessellated 20 mm box is a current mesh body. Its record names its Scene
/// state without a Scene node.
#[test]
fn a_tessellated_box_transfers_its_mesh() {
    assert_boxes(
        include_bytes!("../../../../corpus/f3d/tessellate_one_body.f3d"),
        &[[[-10.0, -10.0, 0.0], [10.0, 10.0, 20.0]]],
    );
    assert_boxes(
        include_bytes!("../../../../corpus/f3d/tessellate_two_bodies.f3d"),
        &[
            [[-30.0, -10.0, 0.0], [-10.0, 10.0, 20.0]],
            [[10.0, -10.0, 0.0], [30.0, 10.0, 20.0]],
        ],
    );
}

/// A reduce keeps the tessellated body and the records of the mesh before it.
#[test]
fn a_reduced_tessellated_box_transfers_its_current_mesh() {
    let bytes = include_bytes!("../../../../corpus/f3d/tessellate_reduce.f3d");
    assert_boxes(bytes, &[[[-10.0, -10.0, 0.0], [10.0, 10.0, 20.0]]]);
}

/// The leg of each decoded triangle in millimetres, ascending, and the `mesh`
/// loss codes of a generated design.
fn legs(cases: &[MeshBodyCase]) -> (Vec<f64>, Vec<String>) {
    let result = super::decode(f3d_with_mesh_bodies(cases));
    let mut legs = result
        .ir()
        .model
        .tessellations
        .iter()
        .map(|tessellation| {
            tessellation
                .vertices()
                .into_iter()
                .map(|point| point.get().x)
                .fold(0.0, f64::max)
        })
        .collect::<Vec<_>>();
    legs.sort_by(f64::total_cmp);
    let codes = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .filter(|code| {
            [
                "mesh.body-unjoined",
                "mesh.record-unjoined",
                "mesh.container-unjoined",
                "mesh.container-undecoded",
            ]
            .contains(&code.as_str())
        })
        .collect();
    (legs, codes)
}

#[test]
fn an_imported_mesh_body_transfers_its_mesh() {
    assert_eq!(legs(&[MeshBodyCase::imported(2.0)]), (vec![20.0], vec![]));
}

/// The mesh of the state before the operation stays out of the model.
#[test]
fn a_changed_mesh_body_transfers_the_mesh_of_its_newest_state() {
    let changed = MeshBodyCase {
        earlier: Some(3.0),
        ..MeshBodyCase::imported(2.0)
    };
    assert_eq!(
        legs(&[changed]),
        (vec![20.0], vec!["mesh.container-unjoined".to_owned()])
    );
}

#[test]
fn a_body_that_an_operation_makes_transfers_beside_an_imported_one() {
    let made = MeshBodyCase {
        scope: BodyScope::Operation,
        ..MeshBodyCase::imported(3.0)
    };
    assert_eq!(
        legs(&[MeshBodyCase::imported(2.0), made]),
        (vec![20.0, 30.0], vec![])
    );
}

/// The collection does not list a tool body that a combine consumes.
#[test]
fn a_consumed_mesh_body_leaves_the_listed_body() {
    for scope in [BodyScope::Import, BodyScope::Operation] {
        let consumed = MeshBodyCase {
            listed: false,
            scope,
            ..MeshBodyCase::imported(3.0)
        };
        let (legs, codes) = legs(&[MeshBodyCase::imported(2.0), consumed]);
        assert_eq!(legs, [20.0]);
        assert_eq!(codes, ["mesh.record-unjoined", "mesh.container-unjoined"]);
    }
}

#[test]
fn a_body_that_names_its_scene_state_directly_transfers_its_mesh() {
    for scope in [BodyScope::Import, BodyScope::Operation] {
        let direct = MeshBodyCase {
            scope,
            scene: BodyScene::State,
            ..MeshBodyCase::imported(2.0)
        };
        assert_eq!(legs(&[direct]), (vec![20.0], vec![]));
    }
}

#[test]
fn a_body_without_its_wrapper_costs_its_own_mesh() {
    let unwrapped = MeshBodyCase {
        wrapped: false,
        ..MeshBodyCase::imported(3.0)
    };
    let (legs, codes) = legs(&[MeshBodyCase::imported(2.0), unwrapped]);
    assert_eq!(legs, [20.0]);
    assert_eq!(codes, ["mesh.body-unjoined", "mesh.container-unjoined"]);
}

/// The meaning of the two mesh references of a face-group scope is not
/// settled. The import keeps the current mesh of a body whose state it names,
/// also after a reduce, and charges the assumption.
#[test]
fn a_mesh_import_keeps_the_mesh_of_a_body_that_a_face_group_scope_names() {
    let earlier = |size, earlier| MeshBodyCase {
        earlier: Some(earlier),
        ..MeshBodyCase::imported(size)
    };
    let grouped = |size, before| MeshBodyCase {
        face_groups: true,
        ..earlier(size, before)
    };
    let reduced = MeshBodyCase {
        reduced: Some(6.0),
        ..grouped(2.0, 3.0)
    };
    for cases in [
        &[grouped(2.0, 3.0)][..],
        &[reduced][..],
        &[
            MeshBodyCase::imported(2.0),
            grouped(3.0, 4.0),
            MeshBodyCase::imported(5.0),
        ][..],
        &[grouped(2.0, 3.0), earlier(4.0, 5.0)][..],
    ] {
        let result = super::decode(f3d_with_mesh_bodies(cases));
        let ir = result.ir();
        let mut meshes = ir
            .model
            .tessellations
            .iter()
            .map(|mesh| mesh.id.as_str())
            .collect::<Vec<_>>();
        meshes.sort_unstable();
        assert_eq!(meshes.len(), cases.len());
        let imports = ir
            .design
            .features
            .iter()
            .filter_map(|feature| match &feature.definition.operation {
                FeatureOperation::Stored { tessellations, .. } => Some(tessellations),
                _ => None,
            })
            .collect::<Vec<_>>();
        let [import] = imports.as_slice() else {
            panic!("one mesh import: {:#?}", ir.design.features)
        };
        let mut imported = import
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect::<Vec<_>>();
        imported.sort_unstable();
        assert_eq!(imported, meshes);
        let charged = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code.local_code() == "feature.mesh-import-state-assumed")
            .count();
        assert_eq!(charged, 1);
    }
}

/// An import that lists a consumed body states its other mesh and reports that
/// it leaves one out.
#[test]
fn a_mesh_import_with_a_consumed_body_is_partial() {
    let consumed = MeshBodyCase {
        listed: false,
        ..MeshBodyCase::imported(3.0)
    };
    for (cases, partial) in [
        (vec![MeshBodyCase::imported(2.0)], 0),
        (vec![MeshBodyCase::imported(2.0), consumed], 1),
    ] {
        let result = super::decode(f3d_with_mesh_bodies(&cases));
        let imported = result
            .ir()
            .design
            .features
            .iter()
            .filter_map(|feature| match &feature.definition.operation {
                FeatureOperation::Stored { tessellations, .. } => Some(tessellations.len()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(imported, [1]);
        let omitted = result
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.code.local_code() == "feature.design-operand-omitted"
                    && loss.message.contains("a mesh")
            })
            .count();
        assert_eq!(omitted, partial);
    }
}

/// The mesh that a `Mesh` scope stores in the Design stream is no mesh body.
/// It transfers beside the current bodies, and neither a leftover nor a body
/// that does not join counts it.
#[test]
fn an_inline_mesh_transfers_beside_the_current_mesh_bodies() {
    let changed = MeshBodyCase {
        earlier: Some(3.0),
        ..MeshBodyCase::imported(2.0)
    };
    let consumed = MeshBodyCase {
        listed: false,
        ..MeshBodyCase::imported(3.0)
    };
    let unwrapped = MeshBodyCase {
        wrapped: false,
        ..MeshBodyCase::imported(3.0)
    };
    for (cases, mesh_codes) in [
        (vec![MeshBodyCase::imported(2.0)], vec![]),
        (vec![changed], vec!["mesh.container-unjoined"]),
        (
            vec![MeshBodyCase::imported(2.0), consumed],
            vec!["mesh.record-unjoined", "mesh.container-unjoined"],
        ),
        (
            vec![MeshBodyCase::imported(2.0), unwrapped],
            vec!["mesh.body-unjoined", "mesh.container-unjoined"],
        ),
    ] {
        let result = super::decode(f3d_with_mesh_bodies_and_inline_mesh(&cases));
        let ir = result.ir();
        let mut legs = ir
            .model
            .tessellations
            .iter()
            .map(|mesh| {
                mesh.vertices()
                    .into_iter()
                    .map(|point| point.get().x)
                    .fold(0.0, f64::max)
            })
            .collect::<Vec<_>>();
        legs.sort_by(f64::total_cmp);
        assert_eq!(legs, [15.0, 20.0]);
        let mut stated = ir
            .design
            .features
            .iter()
            .filter_map(|feature| match &feature.definition.operation {
                FeatureOperation::Stored { tessellations, .. } => Some(tessellations),
                _ => None,
            })
            .flatten()
            .map(|id| id.as_str().to_owned())
            .collect::<Vec<_>>();
        stated.sort_unstable();
        let mut meshes = ir
            .model
            .tessellations
            .iter()
            .map(|mesh| mesh.id.as_str())
            .collect::<Vec<_>>();
        meshes.sort_unstable();
        assert_eq!(stated, meshes);

        let losses = &result.report().losses;
        let codes = losses
            .iter()
            .map(|loss| loss.code.local_code())
            .filter(|code| code.starts_with("mesh.") && code.contains("unjoined"))
            .collect::<Vec<_>>();
        assert_eq!(codes, mesh_codes);
        for (code, message) in [
            ("mesh.inline-frame-assumed", ""),
            ("mesh.inline-current-assumed", ""),
            ("mesh.vertex-precision-reduced", "2 mesh body"),
        ] {
            let named = losses
                .iter()
                .filter(|loss| loss.code.local_code() == code)
                .collect::<Vec<_>>();
            let [loss] = named.as_slice() else {
                panic!("one {code}: {losses:#?}")
            };
            assert!(loss.message.starts_with(message), "{}", loss.message);
        }
    }
}
