// SPDX-License-Identifier: Apache-2.0
//! Content and placement resolution through local link chains.

use cadmpeg_ir::products::{Occurrence, ProductDefinition};
use cadmpeg_ir::DecodeResult;
use cadmpeg_test_support::losses::charged_kind;

use super::shape_placement::{decode_result, located_vertex, shape, Frame};
use crate::loss::FreecadLossCode;
use crate::test_support::link_list_property;
use crate::test_support::test_archive::assert_valid_document;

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
            assert_use(&result, "Override", "Shape", translation([0.0, 0.0, 7.0]));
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
fn a_link_to_an_array_keeps_the_empty_definition_and_reports_the_unresolved_copies() {
    for expanded in [false, true] {
        let mut array = linked("Shape", [10.0, 0.0, 0.0], true);
        array.extend([
            flag("ShowElement", expanded),
            r#"<Property name="ElementCount" type="App::PropertyIntegerConstraint"><Integer value="2"/></Property>"#.to_owned(),
        ]);
        let mut entries = payloads();
        let mut objects = vec![
            ("Shape", "Part::Feature", source()),
            (
                "Outer",
                "App::Link",
                linked("Array", [0.0, 20.0, 0.0], true),
            ),
        ];
        if expanded {
            array.push(link_list_property("ElementList", &["First", "Second"]));
            for (name, x) in [("First", 1.0), ("Second", 3.0)] {
                objects.push((
                    name,
                    "App::LinkElement",
                    linked("Shape", [x, 0.0, 0.0], true),
                ));
            }
        } else {
            array.push(r#"<Property name="PlacementList" type="App::PropertyPlacementList"><PlacementList file="copies"/></Property>"#.to_owned());
            let mut placements = 2_u32.to_le_bytes().to_vec();
            for x in [1.0_f64, 3.0] {
                placements.extend(
                    [x, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]
                        .into_iter()
                        .flat_map(f64::to_le_bytes),
                );
            }
            entries.push(("copies".to_owned(), placements));
        }
        objects.push(("Array", "App::Link", array));
        let result = decode_result(&objects, &entries);
        assert_use(&result, "Outer", "Array", translation([15.0, 20.0, 0.0]));
        let copies = result
            .ir()
            .model
            .occurrences
            .iter()
            .filter(|occurrence| {
                occurrence
                    .native_ref
                    .as_ref()
                    .is_some_and(|id| id.as_str() == "fcstd:native:object#Array")
            })
            .collect::<Vec<_>>();
        assert_eq!(copies.len(), 2);
        for (copy, x) in copies.iter().zip([16.0, 18.0]) {
            assert_eq!(copy.prototype, definition(&result, "Shape").id);
            assert!(
                (copy.transform.expect("copy placement").affine_rows()[0][3] - x).abs()
                    < EPS_TRANSFORM
            );
        }
        let unresolved = definition(&result, "Array");
        assert!(unresolved.bodies.is_empty());
        assert!(unresolved.occurrences.is_empty());
        assert!(has_loss(
            &result,
            FreecadLossCode::FeatureLinkContentUnresolved
        ));
        assert_valid_document(result.ir());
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
