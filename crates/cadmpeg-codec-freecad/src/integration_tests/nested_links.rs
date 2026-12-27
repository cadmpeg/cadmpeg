// SPDX-License-Identifier: Apache-2.0
//! Content and placement resolution through local link chains.

use cadmpeg_ir::products::{Occurrence, ProductDefinition};
use cadmpeg_ir::DecodeResult;
use cadmpeg_test_support::losses::charged_kind;

use super::shape_placement::{decode_result, located_vertex, shape, Frame};
use crate::loss::FreecadLossCode;
use crate::test_support::test_archive::assert_valid_document;
use crate::test_support::{decode_without_native, link_list_property};

const EPS_TRANSFORM: f64 = 1.0e-12;

fn flag(name: &str, value: bool) -> String {
    format!(
        r#"<Property name="{name}" type="App::PropertyBool"><Bool value="{value}"/></Property>"#
    )
}

fn linked(target: &str, position: [f64; 3], follows: bool) -> Vec<String> {
    vec![
        format!(
            r#"<Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="{target}"/></Property>"#
        ),
        Frame::new(position, false).property("LinkPlacement"),
        flag("LinkTransform", follows),
    ]
}

fn source() -> Vec<String> {
    vec![
        shape("Shape"),
        Frame::new([5.0, 0.0, 0.0], false).property("Placement"),
    ]
}

fn payloads() -> Vec<(String, Vec<u8>)> {
    vec![(
        "Shape.Shape.brp".to_owned(),
        located_vertex(&Frame::new([5.0, 0.0, 0.0], false), [1.0, 0.0, 0.0]).into_bytes(),
    )]
}

fn occurrence<'a>(result: &'a DecodeResult, name: &str) -> &'a Occurrence {
    let id = format!("fcstd:model:occurrence#{name}:instance");
    result
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.id.as_str() == id)
        .expect("link occurrence")
}

fn definition<'a>(result: &'a DecodeResult, name: &str) -> &'a ProductDefinition {
    let id = format!("fcstd:model:product_definition#{name}:definition");
    result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.id.as_str() == id)
        .expect("content definition")
}

fn assert_use(result: &DecodeResult, name: &str, prototype: &str, expected: [[f64; 4]; 3]) {
    let occurrence = occurrence(result, name);
    assert_eq!(occurrence.prototype, definition(result, prototype).id);
    let actual = occurrence
        .transform
        .expect("stated transform")
        .affine_rows();
    for (actual, expected) in actual.iter().flatten().zip(expected.iter().flatten()) {
        assert!((actual - expected).abs() < EPS_TRANSFORM, "{name}");
    }
}

fn translation([x, y, z]: [f64; 3]) -> [[f64; 4]; 3] {
    [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]]
}

fn has_loss(result: &DecodeResult, code: FreecadLossCode) -> bool {
    !charged_kind(&result.report().losses, &code.note("").code).is_empty()
}

#[test]
fn two_links_select_the_shape_and_keep_the_middle_transform_policy() {
    for follows in [false, true] {
        for distance in [10.0, 30.0] {
            let result = decode_result(
                &[
                    ("Shape", "Part::Feature", source()),
                    (
                        "Inner",
                        "App::Link",
                        linked("Shape", [distance, 0.0, 0.0], follows),
                    ),
                    (
                        "Outer",
                        "App::Link",
                        linked("Inner", [0.0, 20.0, 0.0], true),
                    ),
                    (
                        "Override",
                        "App::Link",
                        linked("Inner", [0.0, 0.0, 7.0], false),
                    ),
                ],
                &payloads(),
            );
            let x = distance + if follows { 5.0 } else { 0.0 };
            assert_use(&result, "Inner", "Shape", translation([x, 0.0, 0.0]));
            assert_use(&result, "Outer", "Shape", translation([x, 20.0, 0.0]));
            let content = if follows { 5.0 } else { 0.0 };
            assert_use(
                &result,
                "Override",
                "Shape",
                translation([content, 0.0, 7.0]),
            );
            assert_eq!(definition(&result, "Shape").bodies.len(), 1);
            assert!(has_loss(
                &result,
                FreecadLossCode::FeatureLinkPlacementUnresolved
            ));
            assert!(!has_loss(
                &result,
                FreecadLossCode::FeatureLinkContentUnresolved
            ));
            assert_valid_document(result.ir());
        }
    }
}

#[test]
fn three_links_use_one_content_definition_and_each_placement_once() {
    for reverse in [false, true] {
        let mut objects = vec![
            ("Shape", "Part::Feature", source()),
            (
                "Inner",
                "App::Link",
                linked("Shape", [10.0, 0.0, 0.0], true),
            ),
            (
                "Middle",
                "App::Link",
                linked("Inner", [0.0, 20.0, 0.0], true),
            ),
            (
                "Outer",
                "App::Link",
                linked("Middle", [0.0, 0.0, 30.0], true),
            ),
        ];
        if reverse {
            objects.reverse();
        }
        let result = decode_result(&objects, &payloads());
        for (name, position) in [
            ("Inner", [15.0, 0.0, 0.0]),
            ("Middle", [15.0, 20.0, 0.0]),
            ("Outer", [15.0, 20.0, 30.0]),
        ] {
            assert_use(&result, name, "Shape", translation(position));
        }
        assert_eq!(definition(&result, "Shape").bodies.len(), 1);
        assert_valid_document(result.ir());
    }
}

#[test]
fn a_link_chain_keeps_a_parts_member_occurrences() {
    for kind in ["App::Part", "App::LinkGroup"] {
        let result = decode_result(
            &[
                ("Shape", "Part::Feature", source()),
                (
                    "Part",
                    kind,
                    vec![
                        link_list_property("Group", &["Shape"]),
                        Frame::new([7.0, 0.0, 0.0], false).property("Placement"),
                    ],
                ),
                ("Inner", "App::Link", linked("Part", [10.0, 0.0, 0.0], true)),
                (
                    "Outer",
                    "App::Link",
                    linked("Inner", [0.0, 20.0, 0.0], true),
                ),
            ],
            &payloads(),
        );
        let x = 17.0;
        assert_use(&result, "Inner", "Part", translation([x, 0.0, 0.0]));
        assert_use(&result, "Outer", "Part", translation([x, 20.0, 0.0]));
        let part = definition(&result, "Part");
        assert_eq!(part.occurrences.len(), 1);
        let member = result
            .ir()
            .model
            .occurrences
            .iter()
            .find(|occurrence| occurrence.id == part.occurrences[0])
            .expect("part member");
        assert_eq!(member.prototype, definition(&result, "Shape").id);
        assert_eq!(definition(&result, "Shape").bodies.len(), 1);
        assert_valid_document(result.ir());
    }
}

#[test]
fn a_middle_scale_composes_between_its_rotation_and_the_next_placement() {
    let mut inner = linked("Shape", [10.0, 0.0, 0.0], true);
    inner[1] = Frame::new([10.0, 0.0, 0.0], true).property("LinkPlacement");
    inner.push(r#"<Property name="ScaleVector" type="App::PropertyVector"><PropertyVector valueX="2" valueY="3" valueZ="4"/></Property>"#.to_owned());
    let mut outer = linked("Inner", [0.0, 20.0, 0.0], true);
    outer.push(
        r#"<Property name="Scale" type="App::PropertyFloat"><Float value="2"/></Property>"#
            .to_owned(),
    );
    let result = decode_result(
        &[
            ("Shape", "Part::Feature", source()),
            ("Inner", "App::Link", inner),
            ("Outer", "App::Link", outer),
        ],
        &payloads(),
    );
    assert_use(
        &result,
        "Inner",
        "Shape",
        [
            [0.0, -3.0, 0.0, 10.0],
            [2.0, 0.0, 0.0, 10.0],
            [0.0, 0.0, 4.0, 0.0],
        ],
    );
    assert_use(
        &result,
        "Outer",
        "Shape",
        [
            [0.0, -6.0, 0.0, 20.0],
            [4.0, 0.0, 0.0, 40.0],
            [0.0, 0.0, 8.0, 0.0],
        ],
    );
    assert_valid_document(result.ir());
}

#[test]
fn a_link_that_does_not_follow_leaves_out_one_placement_and_keeps_scale_and_content() {
    let scale = |value: f64| {
        format!(
            r#"<Property name="Scale" type="App::PropertyFloat"><Float value="{value}"/></Property>"#
        )
    };
    for (inner_follows, outer_follows, expected) in [
        (
            true,
            true,
            [
                [0.0, -6.0, 0.0, 0.0],
                [6.0, 0.0, 0.0, 50.0],
                [0.0, 0.0, 6.0, 21.0],
            ],
        ),
        (
            true,
            false,
            [
                [6.0, 0.0, 0.0, 30.0],
                [0.0, 6.0, 0.0, 20.0],
                [0.0, 0.0, 6.0, 0.0],
            ],
        ),
        (
            false,
            true,
            [
                [0.0, -6.0, 0.0, 0.0],
                [6.0, 0.0, 0.0, 20.0],
                [0.0, 0.0, 6.0, 21.0],
            ],
        ),
        (
            false,
            false,
            [
                [6.0, 0.0, 0.0, 0.0],
                [0.0, 6.0, 0.0, 20.0],
                [0.0, 0.0, 6.0, 0.0],
            ],
        ),
    ] {
        let mut inner = linked("Shape", [0.0; 3], inner_follows);
        inner[1] = Frame::new([0.0, 0.0, 7.0], true).property("LinkPlacement");
        inner.push(scale(2.0));
        let mut outer = linked("Inner", [0.0, 20.0, 0.0], outer_follows);
        outer.push(scale(3.0));
        let result = decode_result(
            &[
                ("Shape", "Part::Feature", source()),
                ("Inner", "App::Link", inner),
                ("Outer", "App::Link", outer),
            ],
            &payloads(),
        );
        assert_use(&result, "Outer", "Shape", expected);
        assert_valid_document(result.ir());
    }
}

struct ArrayCase {
    array: Vec<String>,
    objects: Vec<(&'static str, &'static str, Vec<String>)>,
    entries: Vec<(String, Vec<u8>)>,
}

fn array_case(expanded: bool, count: usize) -> ArrayCase {
    let mut array = linked("Shape", [10.0, 0.0, 0.0], true);
    array.extend([flag("ShowElement", expanded), element_count(count as u32),
        r#"<Property name="Scale" type="App::PropertyFloat"><Float value="2"/></Property>"#.to_owned(),
        format!(r#"<Property name="VisibilityList" type="App::PropertyBoolList"><BoolList value="{}"/></Property>"#, &"1011"[..count].chars().rev().collect::<String>()),
    ]);
    let mut entries = payloads();
    let mut elements = Vec::new();
    let offsets = [1.0_f64, 3.0, 7.0, 9.0];
    if expanded {
        let names = ["First", "Second", "Third", "Fourth"];
        array.push(link_list_property("ElementList", &names[..count]));
        for (index, &name) in names[..count].iter().enumerate() {
            let mut properties = linked(
                "Shape",
                [offsets[index], 2.0 * (index + 1) as f64, 0.0],
                true,
            );
            properties.push(format!(r#"<Property name="Scale" type="App::PropertyFloat"><Float value="{}"/></Property>"#, index + 1));
            elements.push((name, "App::LinkElement", properties));
        }
    } else {
        array.extend([
            r#"<Property name="PlacementList" type="App::PropertyPlacementList"><PlacementList file="copies"/></Property>"#.to_owned(),
            r#"<Property name="ScaleList" type="App::PropertyVectorList"><VectorList file="scales"/></Property>"#.to_owned(),
        ]);
        let mut placements = (count as u32).to_le_bytes().to_vec();
        let mut scales = (count as u32).to_le_bytes().to_vec();
        for (index, &x) in offsets[..count].iter().enumerate() {
            placements.extend(
                [x, 2.0 * (index + 1) as f64, 0.0, 0.0, 0.0, 0.0, 1.0]
                    .into_iter()
                    .flat_map(f64::to_le_bytes),
            );
            scales.extend(
                [(index + 1) as f64; 3]
                    .into_iter()
                    .flat_map(f64::to_le_bytes),
            );
        }
        entries.extend([
            ("copies".to_owned(), placements),
            ("scales".to_owned(), scales),
        ]);
    }
    ArrayCase {
        array,
        objects: elements,
        entries,
    }
}

#[test]
fn nested_link_arrays_keep_shown_elements_placements_scales_and_transform_policy() {
    for expanded in [false, true] {
        for follows in [false, true] {
            for count in [1, 3, 4] {
                for reverse in [false, true] {
                    let ArrayCase {
                        array,
                        mut objects,
                        entries,
                    } = array_case(expanded, count);
                    objects.extend([
                        ("Shape", "Part::Feature", source()),
                        ("Array", "App::Link", array),
                        (
                            "Middle",
                            "App::Link",
                            linked("Array", [0.0, 20.0, 0.0], follows),
                        ),
                        (
                            "Outer",
                            "App::Link",
                            linked("Middle", [0.0, 0.0, 30.0], true),
                        ),
                    ]);
                    if reverse {
                        objects.reverse();
                    }
                    let result = decode_result(&objects, &entries);
                    let array = definition(&result, "Array");
                    assert_eq!(array.occurrences.len(), count);
                    assert!(array.bodies.is_empty());
                    for name in ["Middle", "Outer"] {
                        assert_eq!(occurrence(&result, name).prototype, array.id);
                    }
                    for (index, id) in array.occurrences.iter().enumerate() {
                        let child = result
                            .ir()
                            .model
                            .occurrences
                            .iter()
                            .find(|row| &row.id == id)
                            .expect("element occurrence");
                        assert_eq!(child.prototype, definition(&result, "Shape").id);
                        assert_eq!(child.visible, (index == 1).then_some(false));
                        let offset = [1.0, 3.0, 7.0, 9.0][index];
                        for name in ["Middle", "Outer"] {
                            let world = occurrence(&result, name)
                                .transform
                                .expect("outer placement")
                                .compose(child.transform.expect("element placement"))
                                .expect("finite transform")
                                .affine_rows();
                            let scale = 2.0;
                            let x = if follows { 10.0 } else { 0.0 }
                                + scale * (offset + 5.0 * (index + 1) as f64);
                            assert!((world[0][3] - x).abs() < EPS_TRANSFORM);
                            assert!(
                                (world[1][3] - (20.0 + scale * 2.0 * (index + 1) as f64)).abs()
                                    < EPS_TRANSFORM
                            );
                            assert!(
                                (world[2][3] - if name == "Outer" { 30.0 } else { 0.0 }).abs()
                                    < EPS_TRANSFORM
                            );
                            assert!(
                                (world[0][0] - scale * (index + 1) as f64).abs() < EPS_TRANSFORM
                            );
                        }
                    }
                    assert!(!has_loss(
                        &result,
                        FreecadLossCode::FeatureLinkContentUnresolved
                    ));
                    assert!(!has_loss(
                        &result,
                        FreecadLossCode::FeatureLinkContentAssumed
                    ));
                    assert_valid_document(result.ir());
                }
            }
        }
    }
}

#[test]
fn a_cycle_through_an_array_selects_no_content_in_either_object_order() {
    for expanded in [false, true] {
        for follows in [false, true] {
            let ArrayCase {
                mut array,
                mut objects,
                entries,
            } = array_case(expanded, 3);
            array[0] = linked("Outer", [0.0; 3], true).remove(0);
            objects.extend([
                ("Array", "App::Link", array),
                (
                    "Outer",
                    "App::Link",
                    linked("Array", [0.0, 20.0, 0.0], follows),
                ),
                (
                    "Entry",
                    "App::Link",
                    linked("Outer", [0.0, 0.0, 30.0], true),
                ),
            ]);
            for _ in 0..2 {
                let result = decode_result(&objects, &entries);
                for name in ["Outer", "Entry"] {
                    let row = occurrence(&result, name);
                    assert!(row.prototype.as_str().ends_with(":unresolved"));
                    let content = result
                        .ir()
                        .model
                        .product_definitions
                        .iter()
                        .find(|definition| definition.id == row.prototype)
                        .expect("unresolved definition");
                    assert!(content.bodies.is_empty());
                    assert!(content.occurrences.is_empty());
                }
                assert_valid_document(result.ir());
                objects.reverse();
            }
        }
    }
}

#[test]
fn a_link_cycle_has_no_transform_or_guessed_content() {
    let result = decode_result(
        &[
            ("Shape", "Part::Feature", source()),
            (
                "First",
                "App::Link",
                linked("Second", [1.0, 0.0, 0.0], true),
            ),
            (
                "Second",
                "App::Link",
                linked("First", [0.0, 2.0, 0.0], true),
            ),
            ("Entry", "App::Link", linked("First", [0.0, 0.0, 3.0], true)),
        ],
        &payloads(),
    );
    for name in ["First", "Second", "Entry"] {
        let occurrence = occurrence(&result, name);
        assert_eq!(occurrence.transform, None);
        let prototype = result
            .ir()
            .model
            .product_definitions
            .iter()
            .find(|definition| definition.id == occurrence.prototype)
            .expect("unresolved definition");
        assert!(prototype.id.as_str().ends_with(":unresolved"));
        assert!(prototype.bodies.is_empty());
        assert!(prototype.occurrences.is_empty());
    }
    assert!(!charged_kind(
        &result.report().losses,
        &cadmpeg_ir::unknown::part::record_unreadable_kind()
    )
    .is_empty());
    assert_valid_document(result.ir());
}

#[test]
fn a_chain_to_a_missing_or_external_object_selects_no_local_shape() {
    for external in [false, true] {
        let mut inner = linked("Shape", [10.0, 0.0, 0.0], true);
        inner[0] = if external {
            r#"<Property name="LinkedObject" type="App::PropertyXLink"><XLink file="other.FCStd" name="Shape"/></Property>"#.to_owned()
        } else {
            r#"<Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="Missing"/></Property>"#.to_owned()
        };
        let result = decode_result(
            &[
                ("Shape", "Part::Feature", source()),
                ("Inner", "App::Link", inner),
                (
                    "Outer",
                    "App::Link",
                    linked("Inner", [0.0, 20.0, 0.0], true),
                ),
            ],
            &payloads(),
        );
        let outer = occurrence(&result, "Outer");
        if external {
            assert!(outer.prototype.as_str().ends_with(":unresolved"));
        } else {
            assert_eq!(outer.prototype, definition(&result, "Missing").id);
        }
        let prototype = result
            .ir()
            .model
            .product_definitions
            .iter()
            .find(|definition| definition.id == outer.prototype)
            .expect("empty target definition");
        assert!(prototype.bodies.is_empty());
        assert!(prototype.occurrences.is_empty());
        assert_eq!(
            outer
                .transform
                .expect("stored chain placement")
                .affine_rows(),
            translation([10.0, 20.0, 0.0])
        );
        assert!(has_loss(
            &result,
            FreecadLossCode::FeatureLinkContentUnresolved
        ));
        assert_valid_document(result.ir());
    }
}

#[test]
fn an_unknown_middle_placement_keeps_the_content_unplaced() {
    let mut inner = linked("Shape", [10.0, 0.0, 0.0], true);
    inner[1] = r#"<Property name="LinkPlacement" type="App::PropertyPlacement"><PropertyPlacement Px="10" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="0"/></Property>"#.to_owned();
    let result = decode_result(
        &[
            ("Shape", "Part::Feature", source()),
            ("Inner", "App::Link", inner),
            (
                "Outer",
                "App::Link",
                linked("Inner", [0.0, 20.0, 0.0], true),
            ),
        ],
        &payloads(),
    );
    for name in ["Inner", "Outer"] {
        let occurrence = occurrence(&result, name);
        assert_eq!(occurrence.prototype, definition(&result, "Shape").id);
        assert_eq!(occurrence.transform, None);
    }
    assert!(!charged_kind(
        &result.report().losses,
        &cadmpeg_ir::unknown::part::record_unreadable_kind()
    )
    .is_empty());
    assert_valid_document(result.ir());
}

fn own_shape_link(root: f64) -> (Vec<String>, Vec<(String, Vec<u8>)>) {
    let mut own = linked("Shape", [10.0, 0.0, 0.0], true);
    own.push(shape("Own"));
    let mut entries = payloads();
    entries.push((
        "Own.Shape.brp".to_owned(),
        located_vertex(&Frame::new([root, 0.0, 0.0], false), [2.0, 0.0, 0.0]).into_bytes(),
    ));
    (own, entries)
}

#[test]
fn a_link_chain_stops_at_a_links_own_shape_and_uses_its_root_location() {
    for root in [10.0, 15.0] {
        let (own, entries) = own_shape_link(root);
        let result = decode_result(
            &[
                ("Shape", "Part::Feature", source()),
                ("Own", "App::Link", own),
                ("Outer", "App::Link", linked("Own", [0.0, 20.0, 0.0], true)),
            ],
            &entries,
        );
        assert_use(&result, "Outer", "Own", translation([root, 20.0, 0.0]));
        assert_eq!(definition(&result, "Own").bodies.len(), 1);
        assert_ne!(
            definition(&result, "Own").bodies,
            definition(&result, "Shape").bodies
        );
        assert_valid_document(result.ir());
    }
}

#[test]
fn a_link_to_an_array_with_its_own_shape_reports_no_unresolved_content() {
    let (mut own, entries) = own_shape_link(15.0);
    own.push(
        r#"<Property name="ElementCount" type="App::PropertyIntegerConstraint"><Integer value="2"/></Property>"#
            .to_owned(),
    );
    let result = decode_result(
        &[
            ("Shape", "Part::Feature", source()),
            ("Own", "App::Link", own),
            ("Outer", "App::Link", linked("Own", [0.0, 20.0, 0.0], true)),
        ],
        &entries,
    );
    assert_use(&result, "Outer", "Own", translation([15.0, 20.0, 0.0]));
    assert_eq!(definition(&result, "Own").bodies.len(), 1);
    assert!(!has_loss(
        &result,
        FreecadLossCode::FeatureLinkContentUnresolved
    ));
    assert_valid_document(result.ir());
}

#[test]
fn an_empty_shape_of_a_middle_link_does_not_hide_the_content() {
    let mut inner = linked("Shape", [10.0, 0.0, 0.0], true);
    inner.push(shape("Inner"));
    let mut entries = payloads();
    entries.push((
        "Inner.Shape.brp".to_owned(),
        b"CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 0\n*".to_vec(),
    ));
    let result = decode_result(
        &[
            ("Shape", "Part::Feature", source()),
            ("Inner", "App::Link", inner),
            (
                "Outer",
                "App::Link",
                linked("Inner", [0.0, 20.0, 0.0], true),
            ),
        ],
        &entries,
    );
    assert_use(&result, "Outer", "Shape", translation([15.0, 20.0, 0.0]));
    assert_valid_document(result.ir());
}

#[test]
fn a_content_cycle_with_transform_following_disabled_keeps_the_stored_transforms() {
    for reverse in [false, true] {
        let mut objects = vec![
            ("Shape", "Part::Feature", source()),
            (
                "First",
                "App::Link",
                linked("Second", [1.0, 0.0, 0.0], true),
            ),
            (
                "Second",
                "App::Link",
                linked("Third", [0.0, 2.0, 0.0], true),
            ),
            (
                "Third",
                "App::Link",
                linked("First", [0.0, 0.0, 3.0], false),
            ),
        ];
        if reverse {
            objects.reverse();
        }
        let result = decode_result(&objects, &payloads());
        for (name, position) in [
            ("First", [1.0, 2.0, 3.0]),
            ("Second", [0.0, 2.0, 3.0]),
            ("Third", [0.0, 0.0, 3.0]),
        ] {
            let occurrence = occurrence(&result, name);
            assert!(occurrence.prototype.as_str().ends_with(":unresolved"));
            assert_eq!(
                occurrence
                    .transform
                    .expect("stored transform")
                    .affine_rows(),
                translation(position)
            );
        }
        assert!(has_loss(
            &result,
            FreecadLossCode::FeatureLinkContentUnresolved
        ));
        assert_valid_document(result.ir());
    }
}

fn element_count(count: u32) -> String {
    format!(
        r#"<Property name="ElementCount" type="App::PropertyIntegerConstraint"><Integer value="{count}"/></Property>"#
    )
}

#[test]
fn inactive_array_carriers_do_not_make_a_middle_link_an_array() {
    let scale = r#"<Property name="ScaleVector" type="App::PropertyVector"><PropertyVector valueX="2" valueY="3" valueZ="4"/></Property>"#;
    for carriers in [
        vec![element_count(2)],
        vec![flag("ShowElement", true), element_count(2)],
        vec![
            flag("ShowElement", false),
            link_list_property("ElementList", &["Stale"]),
        ],
        vec![
            flag("ShowElement", false),
            element_count(0),
            link_list_property("ElementList", &["Stale"]),
        ],
    ] {
        let case = carriers.concat();
        let mut inner = linked("Shape", [10.0, 0.0, 0.0], true);
        inner.push(scale.to_owned());
        inner.extend(carriers);
        let result = decode_result(
            &[
                ("Shape", "Part::Feature", source()),
                (
                    "Stale",
                    "App::LinkElement",
                    linked("Shape", [1.0, 0.0, 0.0], true),
                ),
                ("Inner", "App::Link", inner),
                (
                    "Outer",
                    "App::Link",
                    linked("Inner", [0.0, 20.0, 0.0], true),
                ),
            ],
            &payloads(),
        );
        assert_use(
            &result,
            "Outer",
            "Shape",
            [
                [2.0, 0.0, 0.0, 20.0],
                [0.0, 3.0, 0.0, 20.0],
                [0.0, 0.0, 4.0, 0.0],
            ],
        );
        assert!(
            !has_loss(&result, FreecadLossCode::FeatureLinkContentUnresolved),
            "{case}"
        );
        assert_valid_document(result.ir());
    }
}

#[test]
fn a_content_cycle_through_a_subelement_link_does_not_depend_on_object_order() {
    let mut first = linked("Second", [1.0, 0.0, 0.0], false);
    first[0] = r#"<Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="Second" count="1"><Sub value="Face1"/></XLink></Property>"#.to_owned();
    let mut objects = vec![
        ("First", "App::Link", first),
        (
            "Second",
            "App::Link",
            linked("First", [0.0, 2.0, 0.0], true),
        ),
    ];
    for _ in 0..2 {
        let result = decode_result(&objects, &payloads());
        for (name, position) in [("First", [1.0, 0.0, 0.0]), ("Second", [1.0, 2.0, 0.0])] {
            let occurrence = occurrence(&result, name);
            assert!(occurrence.prototype.as_str().ends_with(":unresolved"));
            assert_eq!(
                occurrence
                    .transform
                    .expect("stored transform")
                    .affine_rows(),
                translation(position)
            );
        }
        assert!(has_loss(
            &result,
            FreecadLossCode::FeatureLinkContentUnresolved
        ));
        assert_valid_document(result.ir());
        objects.reverse();
    }
}

fn two_solid_payload() -> String {
    let (header, shapes) = crate::test_support::brep_text::CYLINDER
        .split_once("TShapes 17\n")
        .expect("shape table");
    let mut lines = shapes.lines().collect::<Vec<_>>();
    lines.pop();
    let mut payload = format!("{header}TShapes 18\n");
    for line in lines {
        let (geometry, uses) = line.split_once("1001000").expect("shape flags");
        payload.push_str(geometry);
        payload.push_str("1001000");
        for token in uses.split_whitespace() {
            payload.push(' ');
            if token
                .as_bytes()
                .first()
                .is_some_and(|byte| b"+-ie".contains(byte))
            {
                let number = &token[1..];
                let index: usize = number.parse().expect("shape reference");
                payload.push_str(&format!("{}{}", &token[..1], index + 1));
            } else {
                payload.push_str(token);
            }
        }
        payload.push('\n');
    }
    payload.push_str("Co 1001000 +2 0 +2 1 *\n+1 1 *");
    payload
}

fn selected(target: &str, selector: &str, follows: bool) -> Vec<String> {
    let mut link = linked(target, [10.0, 0.0, 0.0], follows);
    link[0] = format!(
        r#"<Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="{target}" count="1"><Sub value="{selector}"/></XLink></Property>"#
    );
    link
}

#[test]
fn links_to_selected_faces_and_solids_keep_only_the_selection_through_three_links() {
    use cadmpeg_ir::topology::body_reach::{BodyIndex, UsedRecord};
    for (selector, face_count) in [("Face1", 1), ("Solid2", 3)] {
        for follows in [false, true] {
            let mut objects = vec![
                (
                    "Shape",
                    "Part::Feature",
                    vec![
                        shape("Shape"),
                        Frame::new([99.0; 3], false).property("Placement"),
                    ],
                ),
                ("Inner", "App::Link", selected("Shape", selector, follows)),
                (
                    "Middle",
                    "App::Link",
                    linked("Inner", [0.0, 20.0, 0.0], true),
                ),
                (
                    "Outer",
                    "App::Link",
                    linked("Middle", [0.0, 0.0, 30.0], true),
                ),
                (
                    "Override",
                    "App::Link",
                    linked("Inner", [0.0, 0.0, 7.0], false),
                ),
            ];
            for _ in 0..2 {
                let result = decode_result(&objects, &[("Shape.Shape.brp", two_solid_payload())]);
                let content = definition(&result, "Inner");
                assert_eq!(content.bodies.len(), 1);
                assert_ne!(content.bodies, definition(&result, "Shape").bodies);
                let reach = BodyIndex::new(&result.ir().geometry)
                    .reach(UsedRecord::Body(&content.bodies[0]));
                assert_eq!(
                    result
                        .ir()
                        .geometry
                        .faces
                        .iter()
                        .filter(|face| reach.contains(face.id.as_str()))
                        .count(),
                    face_count
                );
                assert_eq!(
                    result
                        .ir()
                        .geometry
                        .regions
                        .iter()
                        .filter(|region| reach.contains(region.id.as_str()))
                        .count(),
                    1
                );
                assert_eq!(
                    result
                        .ir()
                        .geometry
                        .faces
                        .iter()
                        .filter(|face| face.id.as_str().contains("selection"))
                        .count(),
                    face_count
                );
                for (name, position) in [
                    (
                        "Inner",
                        if follows {
                            [20.0, 20.0, 30.0]
                        } else {
                            [10.0, 0.0, 0.0]
                        },
                    ),
                    (
                        "Middle",
                        if follows {
                            [20.0, 40.0, 30.0]
                        } else {
                            [10.0, 20.0, 0.0]
                        },
                    ),
                    (
                        "Outer",
                        if follows {
                            [20.0, 40.0, 60.0]
                        } else {
                            [10.0, 20.0, 30.0]
                        },
                    ),
                    (
                        "Override",
                        if follows {
                            [10.0, 20.0, 37.0]
                        } else {
                            [0.0, 0.0, 7.0]
                        },
                    ),
                ] {
                    assert_use(&result, name, "Inner", translation(position));
                }
                let points = result
                    .ir()
                    .geometry
                    .points
                    .iter()
                    .filter(|point| reach.contains(point.id.as_str()))
                    .collect::<Vec<_>>();
                assert!(!points.is_empty());
                for point in points {
                    let position = point.position().get();
                    if selector == "Face1" {
                        assert!((position.x - 1.0).abs() < EPS_TRANSFORM);
                        assert!(position.y.abs() < EPS_TRANSFORM);
                        assert!(position.z.abs() < EPS_TRANSFORM);
                    } else {
                        assert!((9.0..=11.0).contains(&position.x));
                        assert!((position.y - 20.0).abs() < EPS_TRANSFORM);
                        assert!((30.0..=32.0).contains(&position.z));
                    }
                }
                assert!(has_loss(
                    &result,
                    FreecadLossCode::FeatureLinkContentAssumed
                ));
                assert!(!has_loss(
                    &result,
                    FreecadLossCode::FeatureLinkContentUnresolved
                ));
                assert!(!has_loss(
                    &result,
                    FreecadLossCode::FeatureLinkSubelementUnresolved
                ));
                assert_valid_document(result.ir());
                objects.reverse();
            }
        }
    }
}

#[test]
fn unresolved_link_selections_never_substitute_the_whole_shape() {
    for selector in ["Face99", "Solid3", "Face0", "Child.Face1", "Edge1"] {
        let result = decode_result(
            &[
                ("Shape", "Part::Feature", source()),
                ("Inner", "App::Link", selected("Shape", selector, true)),
                (
                    "Outer",
                    "App::Link",
                    linked("Inner", [0.0, 20.0, 0.0], true),
                ),
            ],
            &payloads(),
        );
        for name in ["Inner", "Outer"] {
            assert!(occurrence(&result, name)
                .prototype
                .as_str()
                .ends_with(":unresolved"));
        }
        assert!(has_loss(
            &result,
            FreecadLossCode::FeatureLinkSubelementUnresolved
        ));
        assert_valid_document(result.ir());
    }
}

#[test]
fn an_outer_rotation_and_nonuniform_scale_apply_to_array_element_frames() {
    let ArrayCase {
        array,
        mut objects,
        entries,
    } = array_case(false, 3);
    let mut outer = linked("Array", [0.0, 20.0, 0.0], true);
    outer[1] = Frame::new([0.0, 20.0, 0.0], true).property("LinkPlacement");
    outer.push(r#"<Property name="ScaleVector" type="App::PropertyVector"><PropertyVector valueX="-2" valueY="3" valueZ="4"/></Property>"#.to_owned());
    objects.extend([
        ("Shape", "Part::Feature", source()),
        ("Array", "App::Link", array),
        ("Outer", "App::Link", outer),
    ]);
    let result = decode_result(&objects, &entries);
    let child = &definition(&result, "Array").occurrences[0];
    let child = result
        .ir()
        .model
        .occurrences
        .iter()
        .find(|row| &row.id == child)
        .expect("first element");
    let rows = occurrence(&result, "Outer")
        .transform
        .expect("outer placement")
        .compose(child.transform.expect("element placement"))
        .expect("finite placement")
        .affine_rows();
    let expected = [
        [0.0, -6.0, 0.0, -12.0],
        [-4.0, 0.0, 0.0, -24.0],
        [0.0, 0.0, 8.0, 0.0],
    ];
    for (actual, expected) in rows.iter().flatten().zip(expected.iter().flatten()) {
        assert!((actual - expected).abs() < EPS_TRANSFORM);
    }
    assert_valid_document(result.ir());
}

#[test]
fn empty_shapes_do_not_hide_array_or_selected_link_content() {
    for expanded in [false, true] {
        let ArrayCase {
            mut array,
            mut objects,
            mut entries,
        } = array_case(expanded, 3);
        array.push(shape("Array"));
        entries.push(("Array.Shape.brp".to_owned(), Vec::new()));
        let mut inner = selected("Compound", "Solid2", true);
        inner.push(shape("Inner"));
        entries.extend([
            ("Inner.Shape.brp".to_owned(), Vec::new()),
            (
                "Compound.Shape.brp".to_owned(),
                two_solid_payload().into_bytes(),
            ),
        ]);
        objects.extend([
            ("Shape", "Part::Feature", source()),
            ("Array", "App::Link", array),
            (
                "Outer",
                "App::Link",
                linked("Array", [0.0, 20.0, 0.0], true),
            ),
            ("Compound", "Part::Feature", vec![shape("Compound")]),
            ("Inner", "App::Link", inner),
            (
                "SelectedOuter",
                "App::Link",
                linked("Inner", [0.0, 20.0, 0.0], true),
            ),
        ]);
        let result = decode_result(&objects, &entries);
        assert_eq!(definition(&result, "Array").occurrences.len(), 3);
        assert_eq!(definition(&result, "Inner").bodies.len(), 1);
        assert_eq!(
            occurrence(&result, "Outer").prototype,
            definition(&result, "Array").id
        );
        assert_eq!(
            occurrence(&result, "SelectedOuter").prototype,
            definition(&result, "Inner").id
        );
        assert!(!has_loss(
            &result,
            FreecadLossCode::FeatureLinkContentUnresolved
        ));
        assert!(!has_loss(
            &result,
            FreecadLossCode::FeatureLinkSubelementUnresolved
        ));
        assert_valid_document(result.ir());
    }
}

#[test]
fn saved_link_arrays_stand_where_freecad_places_them() {
    let result = decode_without_native(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../corpus/freecad_fcstd/fixtures/link_arrays.FCStd"
    )));
    // The element frames FreeCAD 1.1.4 states for each use, with the scale on the diagonal.
    for (name, positions) in [
        (
            "Follows",
            [[22.0, 24.0, 0.0], [36.0, 28.0, 0.0], [54.0, 32.0, 0.0]],
        ),
        (
            "Overrides",
            [[12.0, 24.0, 0.0], [26.0, 28.0, 0.0], [44.0, 32.0, 0.0]],
        ),
        (
            "Third",
            [[22.0, 24.0, 30.0], [36.0, 28.0, 30.0], [54.0, 32.0, 30.0]],
        ),
    ] {
        for suffix in ["Lists", "Objects"] {
            let array = definition(&result, &format!("Array{suffix}"));
            let outer = occurrence(&result, &format!("{name}{suffix}"));
            assert_eq!(outer.prototype, array.id);
            assert_eq!(array.occurrences.len(), 3);
            for (index, id) in array.occurrences.iter().enumerate() {
                let element = result
                    .ir()
                    .model
                    .occurrences
                    .iter()
                    .find(|row| &row.id == id)
                    .expect("element occurrence");
                assert_eq!(element.visible, (index == 1).then_some(false));
                let world = outer
                    .transform
                    .expect("outer placement")
                    .compose(element.transform.expect("element placement"))
                    .expect("finite transform")
                    .affine_rows();
                for (axis, row) in world.iter().enumerate() {
                    assert!((row[3] - positions[index][axis]).abs() < EPS_TRANSFORM);
                    assert!((row[axis] - 2.0 * (index + 1) as f64).abs() < EPS_TRANSFORM);
                }
            }
        }
    }
}
