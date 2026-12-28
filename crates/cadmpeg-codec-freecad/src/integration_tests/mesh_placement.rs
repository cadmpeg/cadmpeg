// SPDX-License-Identifier: Apache-2.0
//! World-coordinate application mesh contracts.

use crate::test_support::link_list_property;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::{Codec, DecodeOptions};
use std::fmt::Write;

use crate::test_support::test_archive::archive_entries;
use crate::FcstdCodec;

const EPS_COORDINATE: f64 = 1.0e-10;

fn placement(name: &str, position: [f64; 3], quarter_turn: bool) -> String {
    let [x, y, z] = position;
    let qz = usize::from(quarter_turn);
    format!(
        r#"<Property name="{name}" type="App::PropertyPlacement"><PropertyPlacement Px="{x}" Py="{y}" Pz="{z}" Q0="0" Q1="0" Q2="{qz}" Q3="1"/></Property>"#
    )
}

fn linked(target: &str, include_prototype_placement: bool) -> Vec<String> {
    vec![
        format!(
            r#"<Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="{target}"/></Property>"#
        ),
        format!(
            r#"<Property name="LinkTransform" type="App::PropertyBool"><Bool value="{include_prototype_placement}"/></Property>"#
        ),
    ]
}

fn loss_codes(result: &cadmpeg_ir::DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.to_string())
        .collect()
}

fn mesh_properties(position: [f64; 3], quarter_turn: bool) -> Vec<String> {
    vec![
        r#"<Property name="Mesh" type="Mesh::PropertyMeshKernel"><Mesh file="triangle"/></Property>"#.to_owned(),
        placement("Placement", position, quarter_turn),
    ]
}

fn decode(
    objects: &[(&str, &str, Vec<String>)],
    entries: &[(&str, &[u8])],
) -> cadmpeg_ir::DecodeResult {
    let mut declarations = String::new();
    let mut data = String::new();
    for (name, kind, properties) in objects {
        write!(declarations, r#"<Object name="{name}" type="{kind}"/>"#).unwrap();
        write!(
            data,
            r#"<Object name="{name}"><Properties Count="{}">{}</Properties></Object>"#,
            properties.len(),
            properties.concat()
        )
        .unwrap();
    }
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="{}">{declarations}</Objects><ObjectData Count="{}">{data}</ObjectData></Document>"#,
        objects.len(),
        objects.len()
    );
    let mut triangle = Vec::new();
    triangle.extend_from_slice(&0xa0b0_c0d0_u32.to_le_bytes());
    triangle.extend_from_slice(&0x0001_0000_u32.to_le_bytes());
    triangle.extend_from_slice(&[0; 256]);
    triangle.extend_from_slice(&3_u32.to_le_bytes());
    triangle.extend_from_slice(&1_u32.to_le_bytes());
    for value in [0.0_f32, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 3.0, 0.0] {
        triangle.extend_from_slice(&value.to_le_bytes());
    }
    for value in [0_u32, 1, 2, u32::MAX, u32::MAX, u32::MAX] {
        triangle.extend_from_slice(&value.to_le_bytes());
    }
    for value in [0.0_f32, 2.0, 0.0, 3.0, 0.0, 0.0] {
        triangle.extend_from_slice(&value.to_le_bytes());
    }
    let mut members = vec![
        ("Document.xml", document.as_bytes()),
        ("triangle", triangle.as_slice()),
    ];
    members.extend_from_slice(entries);
    FcstdCodec
        .decode(
            &mut std::io::Cursor::new(archive_entries(&members)),
            &DecodeOptions::default(),
        )
        .expect("mesh archive")
}

fn assert_vertices(result: &cadmpeg_ir::DecodeResult, index: usize, expected: [[f64; 3]; 3]) {
    let meshes = &result.ir().model.tessellations;
    let is_source = |mesh: &&cadmpeg_ir::tessellation::Tessellation| {
        mesh.source_object
            .as_ref()
            .is_some_and(|source| source.instance_path.is_empty())
    };
    let mesh = if index == 0 {
        meshes.iter().find(is_source)
    } else {
        meshes.iter().filter(|mesh| !is_source(mesh)).nth(index - 1)
    }
    .expect("placed mesh use");
    assert_eq!(mesh.triangles().len(), 1);
    assert_eq!(mesh.vertex_count(), 3);
    for (corner, expected) in mesh.triangles()[0].into_iter().zip(expected) {
        let point = mesh.vertices()[usize::try_from(corner).unwrap()].get();
        for (actual, expected) in [point.x, point.y, point.z].into_iter().zip(expected) {
            assert!(
                (actual - expected).abs() < EPS_COORDINATE,
                "{actual} != {expected}"
            );
        }
    }
}

fn mesh_visibility(result: &cadmpeg_ir::DecodeResult, index: usize) -> Option<bool> {
    let meshes = &result.ir().model.tessellations;
    let is_source = |mesh: &&cadmpeg_ir::tessellation::Tessellation| {
        mesh.source_object
            .as_ref()
            .is_some_and(|source| source.instance_path.is_empty())
    };
    let mesh = if index == 0 {
        meshes.iter().find(is_source)
    } else {
        meshes.iter().filter(|mesh| !is_source(mesh)).nth(index - 1)
    }
    .expect("mesh use");
    match &mesh.of {
        cadmpeg_ir::tessellation::Meshed::Definition { visible, .. } => *visible,
        other => panic!("unexpected mesh: {other:?}"),
    }
}

fn assert_usd_hidden_count(result: &cadmpeg_ir::DecodeResult, expected: usize, meshes: usize) {
    let plan = cadmpeg_codec_usd::UsdCodec
        .plan(EncodeInput::new(result.ir(), None).with_target(TargetRequest::Explicit("usda-1.0")))
        .unwrap();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert_eq!(text.matches("def Mesh ").count(), meshes, "{text}");
    assert_eq!(
        text.matches("token visibility = \"invisible\"").count(),
        expected,
        "{text}"
    );
}

#[test]
fn application_mesh_applies_own_translation_and_rotation_once() {
    let result = decode(
        &[(
            "Mesh",
            "Mesh::Feature",
            mesh_properties([100.0, 200.0, 300.0], true),
        )],
        &[],
    );
    assert_vertices(
        &result,
        0,
        [
            [100.0, 200.0, 300.0],
            [100.0, 202.0, 300.0],
            [97.0, 200.0, 300.0],
        ],
    );
    assert!(result.report().losses.is_empty());
}

#[test]
fn application_mesh_composes_nested_container_placements() {
    let result = decode(
        &[
            (
                "Outer",
                "App::Part",
                vec![
                    link_list_property("Group", &["Inner"]),
                    placement("Placement", [10.0, 0.0, 0.0], true),
                ],
            ),
            (
                "Inner",
                "App::Part",
                vec![
                    link_list_property("Group", &["Mesh"]),
                    placement("Placement", [2.0, 0.0, 0.0], false),
                ],
            ),
            (
                "Mesh",
                "Mesh::Feature",
                mesh_properties([1.0, 0.0, 0.0], false),
            ),
        ],
        &[],
    );
    assert_vertices(
        &result,
        0,
        [[10.0, 3.0, 0.0], [10.0, 5.0, 0.0], [7.0, 3.0, 0.0]],
    );
    assert!(result.report().losses.is_empty());
}

#[test]
fn application_mesh_in_an_unplaced_container_keeps_its_own_placement() {
    let result = decode(
        &[
            (
                "Holder",
                "App::Part",
                vec![
                    link_list_property("Group", &["Mesh"]),
                    r#"<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="NaN"/></Property>"#.to_owned(),
                ],
            ),
            (
                "Mesh",
                "Mesh::Feature",
                mesh_properties([5.0, 0.0, 0.0], false),
            ),
        ],
        &[],
    );
    assert_vertices(
        &result,
        0,
        [[5.0, 0.0, 0.0], [7.0, 0.0, 0.0], [5.0, 3.0, 0.0]],
    );
    assert!(loss_codes(&result).contains(
        &crate::loss::FreecadLossCode::MeshPlacementNotTransferred
            .note(String::new())
            .code
            .to_string()
    ));
}

#[test]
fn application_mesh_links_select_prototype_placement_once() {
    for prototype_transform in [false, true] {
        let mut link = linked("Mesh", prototype_transform);
        link.push(placement("LinkPlacement", [10.0, 20.0, 30.0], false));
        let result = decode(
            &[
                (
                    "Mesh",
                    "Mesh::Feature",
                    mesh_properties([100.0, 200.0, 300.0], true),
                ),
                ("Link", "App::Link", link),
            ],
            &[],
        );
        assert_eq!(result.ir().model.tessellations.len(), 2);
        assert_vertices(
            &result,
            0,
            [
                [100.0, 200.0, 300.0],
                [100.0, 202.0, 300.0],
                [97.0, 200.0, 300.0],
            ],
        );
        let expected = if prototype_transform {
            [
                [110.0, 220.0, 330.0],
                [110.0, 222.0, 330.0],
                [107.0, 220.0, 330.0],
            ]
        } else {
            [[10.0, 20.0, 30.0], [12.0, 20.0, 30.0], [10.0, 23.0, 30.0]]
        };
        assert_vertices(&result, 1, expected);
        assert_eq!(
            result
                .ir()
                .model
                .tessellations
                .iter()
                .filter_map(|mesh| mesh.source_object.as_ref())
                .filter(|source| !source.instance_path.is_empty())
                .map(|source| source.instance_path.len())
                .next()
                .unwrap(),
            1
        );
        assert_eq!(loss_codes(&result), Vec::<String>::new());
    }
}

#[test]
fn hidden_mesh_link_does_not_hide_original() {
    let gui = br#"<Document SchemaVersion="1"><ViewProviderData Count="2"><ViewProvider name="Mesh"><Properties Count="1"><Property name="Visibility" type="App::PropertyBool"><Bool value="true"/></Property></Properties></ViewProvider><ViewProvider name="Link"><Properties Count="1"><Property name="Visibility" type="App::PropertyBool"><Bool value="false"/></Property></Properties></ViewProvider></ViewProviderData><Camera settings=""/></Document>"#;
    let result = decode(
        &[
            (
                "Mesh",
                "Mesh::Feature",
                mesh_properties([0.0, 0.0, 0.0], false),
            ),
            ("Link", "App::Link", linked("Mesh", false)),
        ],
        &[("GuiDocument.xml", gui)],
    );
    assert_eq!(
        [mesh_visibility(&result, 0), mesh_visibility(&result, 1)],
        [None, Some(false)]
    );
    assert_usd_hidden_count(&result, 2, 2);
}

#[test]
fn hidden_part_hides_its_mesh_but_linked_part_keeps_child_visibility() {
    let gui = br#"<Document SchemaVersion="1"><ViewProviderData Count="2"><ViewProvider name="Part"><Properties Count="1"><Property name="Visibility" type="App::PropertyBool"><Bool value="false"/></Property></Properties></ViewProvider><ViewProvider name="Link"><Properties Count="1"><Property name="Visibility" type="App::PropertyBool"><Bool value="true"/></Property></Properties></ViewProvider></ViewProviderData><Camera settings=""/></Document>"#;
    let result = decode(
        &[
            (
                "Part",
                "App::Part",
                vec![
                    link_list_property("Group", &["Mesh"]),
                    placement("Placement", [0.0, 0.0, 0.0], false),
                ],
            ),
            (
                "Mesh",
                "Mesh::Feature",
                mesh_properties([0.0, 0.0, 0.0], false),
            ),
            ("Link", "App::Link", linked("Part", false)),
        ],
        &[("GuiDocument.xml", gui)],
    );
    assert_eq!(
        [mesh_visibility(&result, 0), mesh_visibility(&result, 1)],
        [Some(false), None]
    );
    assert_usd_hidden_count(&result, 2, 2);
}

#[test]
fn application_mesh_link_array_restores_element_placements() {
    for expanded in [false, true] {
        let mut link = linked("Mesh", false);
        link.extend([
            placement("LinkPlacement", [10.0, 0.0, 0.0], false),
            r#"<Property name="ElementCount" type="App::PropertyIntegerConstraint"><Integer value="2"/></Property>"#.to_owned(),
            format!(r#"<Property name="ShowElement" type="App::PropertyBool"><Bool value="{expanded}"/></Property>"#),
            r#"<Property name="PlacementList" type="App::PropertyPlacementList"><PlacementList file="placements"/></Property>"#.to_owned(),
            r#"<Property name="VisibilityList" type="App::PropertyBoolList"><BoolList value="01"/></Property>"#.to_owned(),
        ]);
        let mut objects = vec![(
            "Mesh",
            "Mesh::Feature",
            mesh_properties([100.0, 0.0, 0.0], false),
        )];
        if expanded {
            link.push(r#"<Property name="ElementList" type="App::PropertyLinkList"><LinkList count="2"><Link value="A"/><Link value="B"/></LinkList></Property>"#.to_owned());
            objects.push((
                "A",
                "App::LinkElement",
                vec![placement("Placement", [1.0, 0.0, 0.0], false)],
            ));
            objects.push((
                "B",
                "App::LinkElement",
                vec![placement("Placement", [4.0, 0.0, 0.0], true)],
            ));
        }
        objects.push(("Array", "App::Link", link));
        let mut placements = 2_u32.to_le_bytes().to_vec();
        for value in [
            1.0_f64, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 4.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0,
        ] {
            placements.extend_from_slice(&value.to_le_bytes());
        }
        let gui = br#"<Document SchemaVersion="1"><ViewProviderData Count="1"><ViewProvider name="A"><Properties Count="1"><Property name="Visibility" type="App::PropertyBool"><Bool value="false"/></Property></Properties></ViewProvider></ViewProviderData><Camera settings=""/></Document>"#;
        let entries: Vec<(&str, &[u8])> = if expanded {
            vec![("placements", &placements), ("GuiDocument.xml", gui)]
        } else {
            vec![("placements", &placements)]
        };
        let result = decode(&objects, &entries);
        assert_eq!(result.ir().model.tessellations.len(), 3);
        assert_eq!(
            [
                mesh_visibility(&result, 0),
                mesh_visibility(&result, 1),
                mesh_visibility(&result, 2)
            ],
            [None, None, Some(false)]
        );
        assert_usd_hidden_count(&result, 2, 3);
        assert_vertices(
            &result,
            1,
            [[11.0, 0.0, 0.0], [13.0, 0.0, 0.0], [11.0, 3.0, 0.0]],
        );
        assert_vertices(
            &result,
            2,
            [[14.0, 0.0, 0.0], [14.0, 2.0, 0.0], [11.0, 0.0, 0.0]],
        );
        assert!(result.report().losses.is_empty());
    }
}

#[test]
fn application_mesh_linked_container_uses_relative_child_placement() {
    for prototype_transform in [false, true] {
        let mut link = linked("Part", prototype_transform);
        link.push(placement("LinkPlacement", [10.0, 0.0, 0.0], false));
        let result = decode(
            &[
                (
                    "Part",
                    "App::Part",
                    vec![
                        link_list_property("Group", &["Mesh"]),
                        placement("Placement", [4.0, 0.0, 0.0], false),
                    ],
                ),
                (
                    "Mesh",
                    "Mesh::Feature",
                    mesh_properties([1.0, 0.0, 0.0], false),
                ),
                ("Link", "App::Link", link),
            ],
            &[],
        );
        assert_eq!(result.ir().model.tessellations.len(), 2);
        let x = if prototype_transform { 15.0 } else { 11.0 };
        assert_vertices(
            &result,
            1,
            [[x, 0.0, 0.0], [x + 2.0, 0.0, 0.0], [x, 3.0, 0.0]],
        );
        assert!(result.report().losses.is_empty());
    }
}

#[test]
fn application_mesh_nested_link_is_placed_through_the_chain() {
    let mut inner = linked("Mesh", true);
    inner.push(placement("LinkPlacement", [10.0, 0.0, 0.0], false));
    let mut outer = linked("Inner", true);
    outer.push(placement("LinkPlacement", [20.0, 0.0, 0.0], false));
    let result = decode(
        &[
            (
                "Mesh",
                "Mesh::Feature",
                mesh_properties([1.0, 0.0, 0.0], false),
            ),
            ("Inner", "App::Link", inner),
            ("Outer", "App::Link", outer),
        ],
        &[],
    );
    assert_eq!(result.ir().model.tessellations.len(), 3);
    for (index, x) in [(0, 1.0), (1, 11.0), (2, 31.0)] {
        assert_vertices(
            &result,
            index,
            [[x, 0.0, 0.0], [x + 2.0, 0.0, 0.0], [x, 3.0, 0.0]],
        );
    }
    assert!(!loss_codes(&result)
        .iter()
        .any(|code| code == "fcstd/geometry.mesh-placement-not-transferred"));
}

#[test]
fn application_mesh_link_to_a_subelement_link_withholds_the_whole_mesh() {
    let mut inner = linked("Mesh", true);
    inner[0] = r#"<Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="Mesh" count="1"><Sub value="Facet1"/></XLink></Property>"#.to_owned();
    let result = decode(
        &[
            (
                "Mesh",
                "Mesh::Feature",
                mesh_properties([1.0, 0.0, 0.0], false),
            ),
            ("Inner", "App::Link", inner),
            ("Outer", "App::Link", linked("Inner", true)),
        ],
        &[],
    );
    assert_eq!(result.ir().model.tessellations.len(), 1);
    assert!(loss_codes(&result)
        .iter()
        .any(|code| code == "fcstd/feature.link-subelement-unresolved"));
}

#[test]
fn application_mesh_link_scale_transforms_prototype_translation_and_vertices() {
    let mut link = linked("Mesh", true);
    link.push(placement("LinkPlacement", [10.0, 0.0, 0.0], false));
    link.push(r#"<Property name="ScaleVector" type="App::PropertyVector"><PropertyVector valueX="-2" valueY="3" valueZ="1"/></Property>"#.to_owned());
    let result = decode(
        &[
            (
                "Mesh",
                "Mesh::Feature",
                mesh_properties([2.0, 0.0, 0.0], false),
            ),
            ("Link", "App::Link", link),
        ],
        &[],
    );
    assert_vertices(
        &result,
        1,
        [[6.0, 0.0, 0.0], [6.0, 9.0, 0.0], [2.0, 0.0, 0.0]],
    );
    assert_eq!(loss_codes(&result), Vec::<String>::new());
}

#[test]
fn application_mesh_subelement_link_withholds_unresolved_selection() {
    let mut link = linked("Mesh", true);
    link[0] = r#"<Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="Mesh" count="1"><Sub value="Facet1"/></XLink></Property>"#.to_owned();
    let result = decode(
        &[
            (
                "Mesh",
                "Mesh::Feature",
                mesh_properties([1.0, 0.0, 0.0], false),
            ),
            ("Link", "App::Link", link),
        ],
        &[],
    );
    assert_eq!(result.ir().model.tessellations.len(), 1);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == "fcstd/feature.link-subelement-unresolved"));
}

#[test]
fn application_mesh_nested_link_fanout_has_a_shared_work_bound() {
    let child_names = (0..300)
        .map(|index| format!("Child{index}"))
        .collect::<Vec<_>>();
    let group_members = child_names.iter().map(String::as_str).collect::<Vec<_>>();
    let mut objects = vec![
        (
            "Mesh".to_owned(),
            "Mesh::Feature",
            mesh_properties([0.0; 3], false),
        ),
        ("Inner".to_owned(), "App::Link", linked("Mesh", true)),
        (
            "Part".to_owned(),
            "App::Part",
            vec![link_list_property("Group", &group_members)],
        ),
    ];
    for name in &child_names {
        objects.push((name.clone(), "App::Link", linked("Inner", true)));
    }
    for index in 0..300 {
        objects.push((format!("Outer{index}"), "App::Link", linked("Part", true)));
    }
    let object_refs = objects
        .iter()
        .map(|(name, kind, properties)| (name.as_str(), *kind, properties.clone()))
        .collect::<Vec<_>>();
    let result = decode(&object_refs, &[]);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == "fcstd/geometry.mesh-placement-bounded"));
    // The mesh, `Inner`, and the children, then whole uses of `Part` up to the bound.
    let part_uses = result.ir().model.tessellations.len() - 302;
    assert_eq!(part_uses % 300, 0);
    assert!(part_uses > 0 && part_uses < 300 * 300);
    assert_vertices(
        &result,
        0,
        [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 3.0, 0.0]],
    );
}

#[test]
fn a_link_to_a_mesh_places_after_the_mesh_occurrence() {
    let mut link = linked("Mesh", true);
    link.push(placement("LinkPlacement", [10.0, 20.0, 30.0], false));
    let result = decode(
        &[
            (
                "Mesh",
                "Mesh::Feature",
                mesh_properties([100.0, 200.0, 300.0], true),
            ),
            ("Link", "App::Link", link),
        ],
        &[],
    );
    let ir = result.ir();
    let own = ir
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.id.as_str().ends_with("#Mesh:container"))
        .unwrap_or_else(|| panic!("{:?}", ir.model.occurrences));
    let rows = own.transform.expect("the mesh's Placement").affine_rows();
    assert_eq!([rows[0][3], rows[1][3], rows[2][3]], [100.0, 200.0, 300.0]);
    let place = ir
        .design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            cadmpeg_ir::design::feature::FeatureOperation::Place(place)
                if feature
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    == Some("fcstd:native:object#Link") =>
            {
                Some(place)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{:?}", ir.design.features));
    assert_eq!(
        place.base,
        Some(cadmpeg_ir::design::ops::assembly::PlacementBase::OwnOccurrence)
    );
    let origin = place
        .placement
        .as_ref()
        .expect("the link's LinkPlacement")
        .resolved
        .as_ref()
        .expect("a resolved frame")
        .origin
        .get();
    assert_eq!([origin.x, origin.y, origin.z], [10.0, 20.0, 30.0]);
    assert_eq!(loss_codes(&result), Vec::<String>::new());
}

#[test]
fn a_mesh_link_to_an_array_uses_local_elements_and_preserves_hidden_members() {
    let mut array = linked("Mesh", false);
    array.extend([
        placement("LinkPlacement", [10.0, 0.0, 0.0], false),
        r#"<Property name="ShowElement" type="App::PropertyBool"><Bool value="false"/></Property>"#.to_owned(),
        r#"<Property name="ElementCount" type="App::PropertyIntegerConstraint"><Integer value="3"/></Property>"#.to_owned(),
        r#"<Property name="PlacementList" type="App::PropertyPlacementList"><PlacementList file="placements"/></Property>"#.to_owned(),
        r#"<Property name="VisibilityList" type="App::PropertyBoolList"><BoolList value="101"/></Property>"#.to_owned(),
    ]);
    let mut outer = linked("Array", true);
    outer.push(placement("LinkPlacement", [0.0, 20.0, 0.0], false));
    let mut placements = 3_u32.to_le_bytes().to_vec();
    for x in [1.0_f64, 3.0, 7.0] {
        placements.extend(
            [x, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]
                .into_iter()
                .flat_map(f64::to_le_bytes),
        );
    }
    let result = decode(
        &[
            (
                "Mesh",
                "Mesh::Feature",
                mesh_properties([100.0, 0.0, 0.0], false),
            ),
            ("Array", "App::Link", array),
            ("Outer", "App::Link", outer),
        ],
        &[("placements", &placements)],
    );
    assert_eq!(result.ir().model.tessellations.len(), 7);
    for (index, x) in [(4, 11.0), (5, 13.0), (6, 17.0)] {
        assert_vertices(
            &result,
            index,
            [[x, 20.0, 0.0], [x + 2.0, 20.0, 0.0], [x, 23.0, 0.0]],
        );
        assert_eq!(
            mesh_visibility(&result, index),
            (index == 5).then_some(false)
        );
    }
    assert!(!loss_codes(&result)
        .iter()
        .any(|code| code == "fcstd/geometry.mesh-placement-not-transferred"));
}

#[test]
fn a_cycle_between_mesh_links_finishes_and_reports_the_cycle() {
    let result = decode(
        &[
            ("Mesh", "Mesh::Feature", mesh_properties([0.0; 3], false)),
            (
                "PartA",
                "App::Part",
                vec![link_list_property("Group", &["Mesh", "LinkToB"])],
            ),
            ("LinkToB", "App::Link", linked("PartB", true)),
            (
                "PartB",
                "App::Part",
                vec![link_list_property("Group", &["LinkToA"])],
            ),
            ("LinkToA", "App::Link", linked("PartA", true)),
        ],
        &[],
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == "fcstd/geometry.mesh-placement-not-transferred"));
}
