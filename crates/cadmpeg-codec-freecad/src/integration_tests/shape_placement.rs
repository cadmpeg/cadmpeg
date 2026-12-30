// SPDX-License-Identifier: Apache-2.0
//! World placement of shape payloads in containers and link uses.

use crate::test_support::link_list_property;
use std::collections::HashMap;
use std::fmt::Write;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::transform::Transform;

use crate::test_support::test_archive::archive_entries;
use crate::FcstdCodec;

const EPS_COORDINATE: f64 = 1.0e-9;

pub(super) struct Frame {
    pub(super) position: [f64; 3],
    pub(super) quarter_turn: bool,
}

impl Frame {
    pub(super) const fn new(position: [f64; 3], quarter_turn: bool) -> Self {
        Self {
            position,
            quarter_turn,
        }
    }

    pub(super) fn property(&self, name: &str) -> String {
        let [x, y, z] = self.position;
        let qz = usize::from(self.quarter_turn);
        format!(
            r#"<Property name="{name}" type="App::PropertyPlacement"><PropertyPlacement Px="{x}" Py="{y}" Pz="{z}" Q0="0" Q1="0" Q2="{qz}" Q3="1"/></Property>"#
        )
    }

    fn location_rows(&self) -> String {
        let [x, y, z] = self.position;
        let (cos, sin) = if self.quarter_turn { (0, 1) } else { (1, 0) };
        format!("{cos} {} 0 {x}\n{sin} {cos} 0 {y}\n0 0 1 {z}\n", -sin)
    }
}

pub(super) fn located_vertex(frame: &Frame, local: [f64; 3]) -> String {
    let [x, y, z] = local;
    format!(
        "CASCADE Topology V1, (c) Matra-Datavision\nLocations 1\n1\n{}Curve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 1\nVe 0.001 {x} {y} {z} 0 0 1001000 *\n+1 1",
        frame.location_rows()
    )
}

pub(super) fn shape(object: &str) -> String {
    format!(
        r#"<Property name="Shape" type="Part::PropertyPartShape"><Part file="{object}.Shape.brp"/></Property>"#
    )
}

fn decode(objects: &[(&str, &str, Vec<String>)], payloads: &[(String, String)]) -> CadIr {
    decode_result(objects, payloads).ir().clone()
}

fn decode_case(
    case: &str,
    objects: &[(&str, &str, Vec<String>)],
    payloads: &[(String, String)],
) -> CadIr {
    try_decode_result(objects, payloads)
        .unwrap_or_else(|error| panic!("{case}: placed shape archive: {error:?}"))
        .ir()
        .clone()
}

pub(super) fn decode_result(
    objects: &[(&str, &str, Vec<String>)],
    payloads: &[(impl AsRef<str>, impl AsRef<[u8]>)],
) -> cadmpeg_ir::DecodeResult {
    try_decode_result(objects, payloads).expect("placed shape archive")
}

pub(super) fn try_decode_result(
    objects: &[(&str, &str, Vec<String>)],
    payloads: &[(impl AsRef<str>, impl AsRef<[u8]>)],
) -> Result<cadmpeg_ir::DecodeResult, cadmpeg_ir::DecodeFailure> {
    let mut declarations = String::new();
    let mut data = String::new();
    for (name, kind, properties) in objects {
        write!(declarations, r#"<Object name="{name}" type="{kind}"/>"#).unwrap();
        let transient = properties
            .iter()
            .filter(|property| property.starts_with("<_Property "))
            .count();
        write!(
            data,
            r#"<Object name="{name}"><Properties Count="{}" TransientCount="{transient}">{}</Properties></Object>"#,
            properties.len().checked_sub(transient).unwrap(),
            properties.concat()
        )
        .unwrap();
    }
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="{}">{declarations}</Objects><ObjectData Count="{}">{data}</ObjectData></Document>"#,
        objects.len(),
        objects.len()
    );
    let mut entries = vec![("Document.xml", document.as_bytes())];
    entries.extend(
        payloads
            .iter()
            .map(|(name, brep)| (name.as_ref(), brep.as_ref())),
    );
    FcstdCodec.decode(
        &mut Cursor::new(archive_entries(&entries)),
        &DecodeOptions::default(),
    )
}

pub(super) fn world_vertices(ir: &CadIr) -> HashMap<String, Vec<[f64; 3]>> {
    let definitions = ir
        .model
        .product_definitions
        .iter()
        .map(|definition| (&definition.id, definition))
        .collect::<HashMap<_, _>>();
    let occurrences = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| (&occurrence.id, occurrence))
        .collect::<HashMap<_, _>>();
    let mut uses = HashMap::<_, Vec<Transform>>::new();
    let mut pending = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| definition.is_root())
        .map(|definition| (definition, Transform::identity(), true))
        .collect::<Vec<_>>();
    while let Some((definition, placement, root)) = pending.pop() {
        if !root {
            for body in &definition.bodies {
                uses.entry(body.clone()).or_default().push(placement);
            }
        }
        for id in &definition.occurrences {
            let occurrence = occurrences[id];
            let placed = placement
                .compose(occurrence.transform.unwrap_or_default())
                .expect("composed transform");
            pending.push((definitions[&occurrence.prototype], placed, false));
        }
    }
    let mut world = HashMap::new();
    for body in &ir.geometry.bodies {
        let payload = body
            .id
            .as_str()
            .split(':')
            .find(|part| part.contains(".brp"))
            .expect("payload name")
            .to_owned();
        let own = body.transform.unwrap_or_else(Transform::identity);
        let point = ir.geometry.points.iter().find(|point| {
            ir.geometry
                .vertices
                .iter()
                .any(|vertex| vertex.point == point.id && vertex.id.as_str().contains(&payload))
        });
        let local = point.expect("payload vertex").position().get();
        let placements = uses
            .get(&body.id)
            .cloned()
            .unwrap_or_else(|| vec![Transform::identity()]);
        let mut positions = placements
            .into_iter()
            .map(|chain| {
                let p = chain
                    .compose(own)
                    .expect("body transform")
                    .apply_point(Point3::new(local.x, local.y, local.z))
                    .expect("finite point")
                    .get();
                [p.x, p.y, p.z]
            })
            .collect::<Vec<_>>();
        positions.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
        world.insert(payload, positions);
    }
    world
}

fn assert_world_case(
    case: &str,
    world: &HashMap<String, Vec<[f64; 3]>>,
    payload: &str,
    expected: &[[f64; 3]],
) {
    let actual = world
        .get(payload)
        .unwrap_or_else(|| panic!("{case}: missing payload {payload}"));
    let mut expected = expected.to_vec();
    expected.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
    assert_eq!(
        actual.len(),
        expected.len(),
        "{case}: {payload}: {actual:?}"
    );
    for (actual, expected) in actual.iter().zip(&expected) {
        for (a, e) in actual.iter().zip(expected) {
            assert!(
                (a - e).abs() < EPS_COORDINATE,
                "{case}: {payload}: {actual:?} != {expected:?}"
            );
        }
    }
}

pub(super) fn assert_world(
    world: &HashMap<String, Vec<[f64; 3]>>,
    payload: &str,
    expected: &[[f64; 3]],
) {
    assert_world_case("assert_world", world, payload, expected);
}

#[test]
fn shape_features_apply_their_placement_once() {
    let outer = Frame {
        position: [10.0, 0.0, 0.0],
        quarter_turn: true,
    };
    let member = Frame {
        position: [1.0, 2.0, 0.0],
        quarter_turn: false,
    };
    let free = Frame {
        position: [5.0, 0.0, 0.0],
        quarter_turn: true,
    };
    let source = Frame {
        position: [0.0, 0.0, 7.0],
        quarter_turn: false,
    };
    let link = Frame {
        position: [0.0, 30.0, 0.0],
        quarter_turn: false,
    };
    let linked = |transform: bool| {
        vec![
            r#"<Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="Source"/></Property>"#.to_owned(),
            format!(r#"<Property name="LinkTransform" type="App::PropertyBool"><Bool value="{transform}"/></Property>"#),
            link.property("LinkPlacement"),
        ]
    };
    for link_transform in [false, true] {
        let ir = decode(
            &[
                (
                    "Outer",
                    "App::Part",
                    vec![
                        r#"<Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Member"/></LinkList></Property>"#.to_owned(),
                        outer.property("Placement"),
                    ],
                ),
                ("Member", "Part::Feature", vec![shape("Member"), member.property("Placement")]),
                ("Free", "Part::Feature", vec![shape("Free"), free.property("Placement")]),
                ("Source", "Part::Feature", vec![shape("Source"), source.property("Placement")]),
                ("Link", "App::Link", linked(link_transform)),
            ],
            &[
                ("Member.Shape.brp".to_owned(), located_vertex(&member, [1.0, 0.0, 0.0])),
                ("Free.Shape.brp".to_owned(), located_vertex(&free, [1.0, 0.0, 0.0])),
                ("Source.Shape.brp".to_owned(), located_vertex(&source, [1.0, 0.0, 0.0])),
            ],
        );
        let world = world_vertices(&ir);
        assert_world(&world, "Member.Shape.brp", &[[8.0, 2.0, 0.0]]);
        assert_world(&world, "Free.Shape.brp", &[[5.0, 1.0, 0.0]]);
        let link_use = if link_transform {
            [1.0, 30.0, 7.0]
        } else {
            [1.0, 30.0, 0.0]
        };
        assert_world(&world, "Source.Shape.brp", &[link_use, [1.0, 0.0, 7.0]]);
    }
}

#[test]
fn a_root_location_that_is_not_rigid_keeps_what_the_placement_does_not_hold() {
    let outer = Frame::new([10.0, 0.0, 0.0], true);
    let member = Frame::new([1.0, 2.0, 0.0], false);
    let rigid = located_vertex(&member, [1.0, 0.0, 0.0]);
    for (case, first, rest, expected) in [
        ("scaled", "2 0 0 1\n", "0 2 0 2\n0 0 2 0\n", [8.0, 3.0, 0.0]),
        (
            "mirrored",
            "-1 0 0 1\n",
            "0 1 0 2\n0 0 1 0\n",
            [8.0, 0.0, 0.0],
        ),
    ] {
        let payload = rigid.replace(&member.location_rows(), &format!("{first}{rest}"));
        assert_ne!(payload, rigid, "{case}");
        for placement in [None, Some(member.property("Placement"))] {
            let ir = decode_case(
                case,
                &[
                    (
                        "Outer",
                        "App::Part",
                        vec![
                            link_list_property("Group", &["Member"]),
                            outer.property("Placement"),
                        ],
                    ),
                    (
                        "Member",
                        "Part::Feature",
                        std::iter::once(shape("Member")).chain(placement).collect(),
                    ),
                ],
                &[("Member.Shape.brp".to_owned(), payload.clone())],
            );
            let world = world_vertices(&ir);
            assert_world_case(case, &world, "Member.Shape.brp", &[expected]);
        }
    }
}

#[test]
fn a_body_at_the_placement_of_its_object_has_no_location_of_its_own() {
    let (sin, cos) = 0.3_f64.sin_cos();
    let rows = |x: f64| format!("1\n{cos} {} 0 {x}\n{sin} {cos} 0 -7.3\n0 0 1 2.1\n", -sin);
    let payload = format!(
        "CASCADE Topology V1, (c) Matra-Datavision\nLocations 2\n{}{}Curve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 1\nVe 0.001 1 0 0 0 0 1001000 *\n+1 1 +1 2",
        rows(1234.7),
        rows(1239.7)
    );
    let (sin, cos) = 0.15_f64.sin_cos();
    let placement = format!(
        r#"<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="1234.7" Py="-7.3" Pz="2.1" Q0="0" Q1="0" Q2="{sin}" Q3="{cos}"/></Property>"#
    );
    let ir = decode(
        &[
            (
                "Outer",
                "App::Part",
                vec![link_list_property("Group", &["Pair"])],
            ),
            ("Pair", "Part::Feature", vec![shape("Pair"), placement]),
        ],
        &[("Pair.Shape.brp".to_owned(), payload)],
    );
    let own = ir.geometry.bodies.iter().map(|body| body.transform);
    let own = own.collect::<Vec<_>>();
    assert!(matches!(own[..], [None, Some(_)]), "{own:?}");
}

#[test]
fn container_member_placement_cases() {
    let zero = Frame::new([0.0, 0.0, 0.0], false);
    #[rustfmt::skip]
    let cases = [
        ("shape_feature_placement_is_its_shape_root_location", "Outer", "App::Part", "Group", &zero, Frame::new([5.0, 0.0, 0.0], true), [5.0, 1.0, 0.0]),
        ("link_group_element_keeps_its_own_placement", "Group", "App::LinkGroup", "ElementList", &Frame::new([1.0, 2.0, 0.0], true), Frame::new([1.0, 2.0, 0.0], true), [1.0, 3.0, 0.0]),
    ];
    for (case, holder, kind, prop, member_prop, location, expected) in cases {
        let ir = decode_case(
            case,
            &[
                (
                    holder,
                    kind,
                    vec![
                        link_list_property(prop, &["Member"]),
                        zero.property("Placement"),
                    ],
                ),
                (
                    "Member",
                    "Part::Feature",
                    vec![shape("Member"), member_prop.property("Placement")],
                ),
            ],
            &[(
                "Member.Shape.brp".to_owned(),
                located_vertex(&location, [1.0, 0.0, 0.0]),
            )],
        );
        assert_world_case(case, &world_vertices(&ir), "Member.Shape.brp", &[expected]);
    }
}

#[test]
fn linked_prototype_visibility_cases() {
    let feature = Frame::new([0.0, 0.0, 7.0], false);
    let link = Frame::new([0.0, 30.0, 0.0], false);
    #[rustfmt::skip]
    let cases: [(&str, &str, &str, &[[f64; 3]]); 2] = [
        ("listed_link_prototype_is_shown_only_through_its_links", "Body", "PartDesign::Body", &[[1.0, 30.0, 7.0]]),
        ("python_group_member_link_prototype_keeps_its_own_use", "Holder", "App::DocumentObjectGroupPython", &[[1.0, 0.0, 7.0], [1.0, 30.0, 7.0]]),
    ];
    for (case, holder, kind, expected) in cases {
        let ir = decode_case(
            case,
            &[
                (holder, kind, vec![link_list_property("Group", &["Feature"])]),
                ("Feature", "Part::Feature", vec![shape("Feature"), feature.property("Placement")]),
                (
                    "Link",
                    "App::Link",
                    vec![
                        r#"<Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="Feature"/></Property>"#.to_owned(),
                        r#"<Property name="LinkTransform" type="App::PropertyBool"><Bool value="true"/></Property>"#.to_owned(),
                        link.property("LinkPlacement"),
                    ],
                ),
            ],
            &[("Feature.Shape.brp".to_owned(), located_vertex(&feature, [1.0, 0.0, 0.0]))],
        );
        assert_world_case(case, &world_vertices(&ir), "Feature.Shape.brp", expected);
    }
}

#[test]
fn only_the_shape_property_is_a_definition_body() {
    let feature = Frame {
        position: [0.0, 0.0, 7.0],
        quarter_turn: false,
    };
    let origin = Frame {
        position: [0.0, 0.0, 0.0],
        quarter_turn: false,
    };
    let link = Frame {
        position: [0.0, 30.0, 0.0],
        quarter_turn: false,
    };
    let ir = decode(
        &[
            (
                "Feature",
                "Part::Feature",
                vec![
                    shape("Feature"),
                    r#"<Property name="AddSubShape" type="Part::PropertyPartShape"><Part file="Feature.AddSubShape.brp"/></Property>"#.to_owned(),
                    feature.property("Placement"),
                ],
            ),
            (
                "Link",
                "App::Link",
                vec![
                    r#"<Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="Feature"/></Property>"#.to_owned(),
                    r#"<Property name="LinkTransform" type="App::PropertyBool"><Bool value="true"/></Property>"#.to_owned(),
                    link.property("LinkPlacement"),
                ],
            ),
        ],
        &[
            (
                "Feature.Shape.brp".to_owned(),
                located_vertex(&feature, [1.0, 0.0, 0.0]),
            ),
            (
                "Feature.AddSubShape.brp".to_owned(),
                located_vertex(&origin, [2.0, 0.0, 0.0]),
            ),
        ],
    );
    assert_world(
        &world_vertices(&ir),
        "Feature.Shape.brp",
        &[[1.0, 0.0, 7.0], [1.0, 30.0, 7.0]],
    );
    assert!(ir
        .model
        .product_definitions
        .iter()
        .flat_map(|definition| &definition.bodies)
        .all(|body| !body.as_str().contains("AddSubShape")));
}

#[test]
fn an_unreadable_part_placement_keeps_the_assembly() {
    let origin = Frame {
        position: [0.0, 0.0, 0.0],
        quarter_turn: false,
    };
    let second = Frame {
        position: [0.0, 4.0, 0.0],
        quarter_turn: false,
    };
    let unreadable = r#"<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="1" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="NaN"/></Property>"#;
    let result = decode_result(
        &[
            (
                "Assembly",
                "App::Part",
                vec![link_list_property("Group", &["First", "Second"])],
            ),
            (
                "First",
                "App::Part",
                vec![
                    link_list_property("Group", &["FirstShape"]),
                    unreadable.to_owned(),
                ],
            ),
            (
                "Second",
                "App::Part",
                vec![
                    link_list_property("Group", &["SecondShape"]),
                    second.property("Placement"),
                ],
            ),
            (
                "FirstShape",
                "Part::Feature",
                vec![shape("FirstShape"), origin.property("Placement")],
            ),
            (
                "SecondShape",
                "Part::Feature",
                vec![shape("SecondShape"), origin.property("Placement")],
            ),
        ],
        &[
            (
                "FirstShape.Shape.brp".to_owned(),
                located_vertex(&origin, [1.0, 0.0, 0.0]),
            ),
            (
                "SecondShape.Shape.brp".to_owned(),
                located_vertex(&origin, [2.0, 0.0, 0.0]),
            ),
        ],
    );
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 2);
    let transform = |suffix: &str| {
        ir.model
            .occurrences
            .iter()
            .find(|occurrence| occurrence.id.as_str().ends_with(suffix))
            .unwrap_or_else(|| panic!("{suffix}: {:?}", ir.model.occurrences))
            .transform
    };
    assert_eq!(transform("#First:container"), None);
    assert!(transform("#FirstShape:container").is_some());
    let rows = transform("#Second:container")
        .expect("the readable part keeps its placement")
        .affine_rows();
    assert_eq!([rows[0][3], rows[1][3], rows[2][3]], [0.0, 4.0, 0.0]);
    assert_world(
        &world_vertices(ir),
        "SecondShape.Shape.brp",
        &[[2.0, 4.0, 0.0]],
    );
    let head = "record fcstd:native:property#First:Placement given up";
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()
                && loss.message.starts_with(head)
        }),
        "{:?}",
        result.report().losses
    );
}
