// SPDX-License-Identifier: Apache-2.0
//! `Draft` arrays and mirrored products, decoded as occurrences of the object
//! they copy.

use std::fmt::Write;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::assembly::ComponentPattern;
use cadmpeg_ir::design::ops::shared::{LinearRun, PatternLayout, Spacing};
use cadmpeg_ir::design::selection::{PickContext, PickTarget, Picks, StepRef};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::products::{Occurrence, ProductDefinitionKind};
use cadmpeg_test_support::losses::charged_kind;

use super::shape_placement::{
    assert_world, decode_result, located_vertex, shape, world_vertices, Frame,
};
use crate::loss::FreecadLossCode;
use crate::test_support::test_archive::assert_valid_document;
use crate::test_support::{cached_full_decode, link_list_property};

const ARRAY: (&str, &str) = ("draftobjects.array", "Array");
const POINT_ARRAY: (&str, &str) = ("draftobjects.pointarray", "PointArray");
const PATH_ARRAY: (&str, &str) = ("draftobjects.patharray", "PathArray");

const LOCATED_COPIES: &str = "CASCADE Topology V1, (c) Matra-Datavision
Locations 6
1
1 0 0 1
0 1 0 0
0 0 1 0
1
1 0 0 -1
0 1 0 0
0 0 1 0
1
1 0 0 0
0 1 0 5
0 0 1 0
1
0 -1 0 0
1 0 0 10
0 0 1 0
2 1 1 2 1 3 1 0
2 1 1 2 1 4 1 0
Curve2ds 0
Curves 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 2
Ve 0.001 1 0 0 0 0 1001000 *
Co 1001000 +2 5 +2 6 *
+1 0 *";

fn at(position: [f64; 3]) -> Frame {
    Frame {
        position,
        quarter_turn: false,
    }
}

fn flag(name: &str, value: bool) -> String {
    format!(
        r#"<Property name="{name}" type="App::PropertyBool"><Bool value="{value}"/></Property>"#
    )
}

fn link(name: &str, target: &str) -> String {
    format!(
        r#"<Property name="{name}" type="App::PropertyLink"><Link value="{target}"/></Property>"#
    )
}

fn vector(name: &str, [x, y, z]: [f64; 3]) -> String {
    format!(
        r#"<Property name="{name}" type="App::PropertyVector"><PropertyVector valueX="{x}" valueY="{y}" valueZ="{z}"/></Property>"#
    )
}

fn array(
    (module, class): (&str, &str),
    base: &str,
    count: usize,
    placement: &Frame,
) -> Vec<String> {
    vec![
        format!(
            r#"<Property name="Proxy" type="App::PropertyPythonObject"><Python value="" encoded="yes" module="{module}" class="{class}"/></Property>"#
        ),
        link("Base", base),
        format!(
            r#"<Property name="Count" type="App::PropertyInteger"><Integer value="{count}"/></Property>"#
        ),
        placement.property("Placement"),
    ]
}

fn placement_list(object: &str) -> String {
    format!(
        r#"<Property name="PlacementList" type="App::PropertyPlacementList"><PlacementList file="{object}.PlacementList"/></Property>"#
    )
}

fn translations(positions: &[[f64; 3]]) -> Vec<u8> {
    let stored = positions
        .iter()
        .map(|&[x, y, z]| [x, y, z, 0.0, 0.0, 0.0, 1.0])
        .collect::<Vec<_>>();
    placements(&stored)
}

fn object_id(name: &str) -> String {
    format!("fcstd:native:object#{name}")
}

fn copies<'a>(ir: &'a CadIr, name: &str) -> Vec<&'a Occurrence> {
    let object = object_id(name);
    let definition = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| {
            definition.native_ref.as_ref().map(Identity::as_str) == Some(object.as_str())
        })
        .expect("array definition");
    assert_eq!(definition.kind, Some(ProductDefinitionKind::LinkGroup));
    assert!(definition.bodies.is_empty());
    definition
        .occurrences
        .iter()
        .map(|id| {
            ir.model
                .occurrences
                .iter()
                .find(|occurrence| occurrence.id == *id)
                .expect("listed occurrence")
        })
        .collect()
}

fn operation<'a>(ir: &'a CadIr, name: &str) -> &'a FeatureOperation {
    let object = object_id(name);
    let feature =
        ir.design.features.iter().find(|feature| {
            feature.native_ref.as_ref().map(Identity::as_str) == Some(object.as_str())
        });
    &feature.expect("feature of the object").definition.operation
}

fn refusals(result: &cadmpeg_ir::DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == FreecadLossCode::FeatureArrayCopiesUnstated.note("").code)
        .map(|loss| loss.message.clone())
        .collect()
}

#[test]
fn a_link_array_places_its_base_once_for_each_stored_placement() {
    let base = at([1.0, 0.0, 0.0]);
    let outer = Frame {
        position: [10.0, 0.0, 0.0],
        quarter_turn: true,
    };
    let mut properties = array(ARRAY, "Base", 3, &at([0.0, 0.0, 7.0]));
    properties.push(placement_list("Array"));
    let result = decode_result(
        &[
            (
                "Outer",
                "App::Part",
                vec![
                    link_list_property("Group", &["Base", "Array"]),
                    outer.property("Placement"),
                ],
            ),
            (
                "Base",
                "Part::Feature",
                vec![shape("Base"), base.property("Placement")],
            ),
            ("Array", "Part::FeaturePython", properties),
        ],
        &[
            (
                "Base.Shape.brp",
                located_vertex(&base, [1.0, 0.0, 0.0]).into_bytes(),
            ),
            (
                "Array.PlacementList",
                translations(&[[1.0, 0.0, 0.0], [1.0, 5.0, 0.0], [1.0, 10.0, 0.0]]),
            ),
        ],
    );
    let ir = result.ir();
    let placed = copies(ir, "Array");
    assert_eq!(placed.len(), 3);
    assert!(placed
        .iter()
        .all(|copy| copy.prototype == placed[0].prototype));
    let FeatureOperation::PlaceSet(set) = operation(ir, "Array") else {
        panic!("an array of three copies is a PlaceSet");
    };
    assert_eq!(set.occurrences.len(), 3);
    assert_world(
        &world_vertices(ir),
        "Base.Shape.brp",
        &[
            [10.0, 2.0, 0.0],
            [10.0, 2.0, 7.0],
            [5.0, 2.0, 7.0],
            [0.0, 2.0, 7.0],
        ],
    );
    assert_eq!(refusals(&result), Vec::<String>::new());
    assert_valid_document(ir);
    assert!(crate::test_support::validate_native(ir).is_empty());
}

#[test]
fn an_array_of_an_array_places_the_inner_array() {
    let origin = at([0.0, 0.0, 0.0]);
    let mut inner = array(ARRAY, "Base", 2, &at([0.0, 0.0, 7.0]));
    inner.push(placement_list("Inner"));
    let mut outer = array(ARRAY, "Inner", 2, &origin);
    outer.push(placement_list("Outer"));
    let result = decode_result(
        &[
            (
                "Base",
                "Part::Feature",
                vec![shape("Base"), origin.property("Placement")],
            ),
            ("Inner", "Part::FeaturePython", inner),
            ("Outer", "Part::FeaturePython", outer),
        ],
        &[
            (
                "Base.Shape.brp",
                located_vertex(&origin, [1.0, 0.0, 0.0]).into_bytes(),
            ),
            (
                "Inner.PlacementList",
                translations(&[[0.0, 0.0, 0.0], [0.0, 5.0, 0.0]]),
            ),
            (
                "Outer.PlacementList",
                translations(&[[0.0, 0.0, 7.0], [20.0, 0.0, 7.0]]),
            ),
        ],
    );
    assert_world(
        &world_vertices(result.ir()),
        "Base.Shape.brp",
        &[
            [1.0, 0.0, 0.0],
            [1.0, 0.0, 7.0],
            [1.0, 5.0, 7.0],
            [1.0, 0.0, 7.0],
            [1.0, 5.0, 7.0],
            [21.0, 0.0, 7.0],
            [21.0, 5.0, 7.0],
        ],
    );
    assert_valid_document(result.ir());
}

fn point_array(base: [f64; 3], stored: &str) -> cadmpeg_ir::DecodeResult {
    let base = at(base);
    let mut properties = array(POINT_ARRAY, "Base", 2, &at([0.0, 0.0, 0.0]));
    properties.push(shape("Array"));
    decode_result(
        &[
            (
                "Base",
                "Part::Feature",
                vec![shape("Base"), base.property("Placement")],
            ),
            ("Array", "Part::FeaturePython", properties),
        ],
        &[
            (
                "Base.Shape.brp",
                located_vertex(&base, [1.0, 0.0, 0.0]).into_bytes(),
            ),
            ("Array.Shape.brp", stored.as_bytes().to_vec()),
        ],
    )
}

#[test]
fn a_point_array_reads_its_copies_from_its_stored_compound() {
    let result = point_array([1.0, 0.0, 0.0], LOCATED_COPIES);
    let ir = result.ir();
    assert_eq!(copies(ir, "Array").len(), 2);
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_world(
        &world_vertices(ir),
        "Base.Shape.brp",
        &[[2.0, 0.0, 0.0], [1.0, 5.0, 0.0], [0.0, 11.0, 0.0]],
    );
    assert_eq!(refusals(&result), Vec::<String>::new());
    assert_valid_document(ir);
}

#[test]
fn an_array_with_a_list_and_a_shape_places_the_copies_both_state() {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    for (second, stated) in [(10.0, true), (9.0, false)] {
        let base = at([1.0, 0.0, 0.0]);
        let mut properties = array(ARRAY, "Base", 2, &at([0.0, 0.0, 0.0]));
        properties.extend([placement_list("Array"), shape("Array")]);
        let result = decode_result(
            &[
                (
                    "Base",
                    "Part::Feature",
                    vec![shape("Base"), base.property("Placement")],
                ),
                ("Array", "Part::FeaturePython", properties),
            ],
            &[
                (
                    "Base.Shape.brp",
                    located_vertex(&base, [1.0, 0.0, 0.0]).into_bytes(),
                ),
                ("Array.Shape.brp", LOCATED_COPIES.as_bytes().to_vec()),
                (
                    "Array.PlacementList",
                    placements(&[
                        [0.0, 5.0, 0.0, 0.0, 0.0, 0.0, 1.0],
                        [0.0, second, 0.0, 0.0, 0.0, half, half],
                    ]),
                ),
            ],
        );
        let refusals = refusals(&result);
        if stated {
            assert_eq!(refusals, Vec::<String>::new());
            assert_eq!(copies(result.ir(), "Array").len(), 2);
            assert_valid_document(result.ir());
        } else {
            assert_eq!(refusals.len(), 1);
            assert!(refusals[0].contains("place different copies"));
        }
    }
}

#[test]
fn copies_of_a_base_at_the_identity_have_any_location_factors() {
    let stored = LOCATED_COPIES
        .replace("2 1 1 2 1 3 1 0", "2 3 1 1 1 0")
        .replace("2 1 1 2 1 4 1 0", "2 3 1 0");
    let result = point_array([0.0, 0.0, 0.0], &stored);
    let ir = result.ir();
    assert_eq!(copies(ir, "Array").len(), 2);
    assert_world(
        &world_vertices(ir),
        "Base.Shape.brp",
        &[[1.0, 0.0, 0.0], [2.0, 5.0, 0.0], [1.0, 5.0, 0.0]],
    );
    assert_eq!(refusals(&result), Vec::<String>::new());
    assert_valid_document(ir);
}

#[test]
fn a_compound_that_does_not_start_from_its_base_stays_a_shape() {
    let stored = LOCATED_COPIES.replace("2 1 1 2 1 4 1 0", "2 4 1 0");
    let result = point_array([1.0, 0.0, 0.0], &stored);
    let refusals = refusals(&result);
    assert_eq!(refusals.len(), 1);
    assert!(refusals[0].contains("does not start from the placement of its Base"));
    assert!(refusals[0].contains("its stored shape stands for them"));
    assert!(result
        .ir()
        .geometry
        .bodies
        .iter()
        .any(|body| body.id.as_str().contains("Array.Shape.brp")));
}

#[test]
fn an_array_whose_copies_are_not_proved_is_reported() {
    let origin = at([0.0, 0.0, 0.0]);
    let cases = [
        (Some(flag("Fuse", true)), 2, true, "Fuse"),
        (Some(flag("ExpandArray", true)), 2, true, "ExpandArray"),
        (None, 3, true, "Count is 3 and the file places 2"),
        (None, 2, false, "no PlacementList and no shape"),
    ];
    for (extra, count, lists, reason) in cases {
        let mut properties = array(ARRAY, "Base", count, &origin);
        properties.extend(extra);
        if lists {
            properties.push(placement_list("Array"));
        }
        let result = decode_result(
            &[
                (
                    "Base",
                    "Part::Feature",
                    vec![shape("Base"), origin.property("Placement")],
                ),
                ("Array", "Part::FeaturePython", properties),
            ],
            &[
                (
                    "Base.Shape.brp",
                    located_vertex(&origin, [1.0, 0.0, 0.0]).into_bytes(),
                ),
                (
                    "Array.PlacementList",
                    translations(&[[0.0, 0.0, 0.0], [0.0, 5.0, 0.0]]),
                ),
            ],
        );
        let refusals = refusals(&result);
        assert_eq!(refusals.len(), 1, "{reason}");
        assert!(refusals[0].contains(reason), "{}", refusals[0]);
        assert!(refusals[0].contains("the file stores no shape for them"));
        assert_world(
            &world_vertices(result.ir()),
            "Base.Shape.brp",
            &[[1.0, 0.0, 0.0]],
        );
    }
}

#[test]
fn a_mirrored_part_is_a_reflected_occurrence_of_its_source() {
    let origin = at([0.0, 0.0, 0.0]);
    let result = decode_result(
        &[
            (
                "Source",
                "App::Part",
                vec![
                    link_list_property("Group", &["Base"]),
                    at([3.0, 0.0, 0.0]).property("Placement"),
                ],
            ),
            (
                "Base",
                "Part::Feature",
                vec![shape("Base"), origin.property("Placement")],
            ),
            (
                "Mirror",
                "Part::Mirroring",
                vec![
                    link("Source", "Source"),
                    vector("Base", [10.0, 0.0, 0.0]),
                    vector("Normal", [2.0, 0.0, 0.0]),
                    shape("Mirror"),
                    origin.property("Placement"),
                ],
            ),
        ],
        &[
            (
                "Base.Shape.brp",
                located_vertex(&origin, [1.0, 2.0, 3.0]).into_bytes(),
            ),
            (
                "Mirror.Shape.brp",
                located_vertex(&origin, [16.0, 2.0, 3.0]).into_bytes(),
            ),
        ],
    );
    let ir = result.ir();
    let placed = copies(ir, "Mirror");
    assert_eq!(placed.len(), 1);
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_world(
        &world_vertices(ir),
        "Base.Shape.brp",
        &[[4.0, 2.0, 3.0], [16.0, 2.0, 3.0]],
    );
    let FeatureOperation::MirrorComponents(mirror) = operation(ir, "Mirror") else {
        panic!("a mirrored part is a MirrorComponents");
    };
    assert_eq!(mirror.results.len(), 1);
    assert_eq!(mirror.results[0].occurrence, placed[0].id);
    assert_eq!(mirror.results[0].orientation, None);
    assert_valid_document(ir);
    assert!(crate::test_support::validate_native(ir).is_empty());
}

#[test]
fn mirror_rejects_non_vector_runtime_type_for_base() {
    let origin = at([0.0, 0.0, 0.0]);
    let result = decode_result(
        &[
            (
                "Source",
                "App::Part",
                vec![
                    link_list_property("Group", &["Base"]),
                    at([3.0, 0.0, 0.0]).property("Placement"),
                ],
            ),
            (
                "Base",
                "Part::Feature",
                vec![shape("Base"), origin.property("Placement")],
            ),
            (
                "Mirror",
                "Part::Mirroring",
                vec![
                    link("Source", "Source"),
                    r#"<Property name="Base" type="App::PropertyString"><PropertyVector valueX="10" valueY="0" valueZ="0"/></Property>"#.to_owned(),
                    vector("Normal", [1.0, 0.0, 0.0]),
                    shape("Mirror"),
                    origin.property("Placement"),
                ],
            ),
        ],
        &[
            (
                "Base.Shape.brp",
                located_vertex(&origin, [1.0, 2.0, 3.0]).into_bytes(),
            ),
            (
                "Mirror.Shape.brp",
                located_vertex(&origin, [16.0, 2.0, 3.0]).into_bytes(),
            ),
        ],
    );
    let ir = result.ir();
    assert!(
        !ir.design.features.iter().any(|feature| matches!(
            feature.definition.operation,
            FeatureOperation::MirrorComponents(_)
        )),
        "Part::Mirroring with App::PropertyString Base must not project MirrorComponents"
    );
}

#[test]
fn a_hidden_array_hides_its_own_occurrence_and_not_its_copies() {
    let origin = at([0.0, 0.0, 0.0]);
    let mut properties = array(ARRAY, "Base", 2, &origin);
    properties.push(placement_list("Array"));
    let gui = r#"<Document SchemaVersion="1"><ViewProviderData Count="1"><ViewProvider name="Array"><Properties Count="1"><Property name="Visibility" type="App::PropertyBool"><Bool value="false"/></Property></Properties></ViewProvider></ViewProviderData><Camera settings=""/></Document>"#;
    let result = decode_result(
        &[
            (
                "Base",
                "Part::Feature",
                vec![shape("Base"), origin.property("Placement")],
            ),
            ("Array", "Part::FeaturePython", properties),
        ],
        &[
            (
                "Base.Shape.brp",
                located_vertex(&origin, [1.0, 0.0, 0.0]).into_bytes(),
            ),
            (
                "Array.PlacementList",
                translations(&[[0.0, 0.0, 0.0], [0.0, 5.0, 0.0]]),
            ),
            ("GuiDocument.xml", gui.as_bytes().to_vec()),
        ],
    );
    let ir = result.ir();
    let placed = copies(ir, "Array");
    assert!(placed.iter().all(|copy| copy.visible.is_none()));
    let own = ir
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.id.as_str() == "fcstd:model:occurrence#Array:container")
        .expect("occurrence of the array");
    assert_eq!(own.visible, Some(false));
}

fn number(name: &str, value: u32) -> String {
    format!(
        r#"<Property name="{name}" type="App::PropertyInteger"><Integer value="{value}"/></Property>"#
    )
}

fn distances(name: &str, [x, y, z]: [f64; 3]) -> String {
    format!(
        r#"<Property name="{name}" type="App::PropertyVectorDistance"><PropertyVector valueX="{x}" valueY="{y}" valueZ="{z}"/></Property>"#
    )
}

fn array_type(index: u32) -> String {
    format!(
        r#"<Property name="ArrayType" type="App::PropertyEnumeration"><Integer value="{index}" CustomEnum="true"/><CustomEnumList count="3"><Enum value="ortho"/><Enum value="polar"/><Enum value="circular"/></CustomEnumList></Property>"#
    )
}

fn expressions(bindings: &[(&str, &str)]) -> String {
    let mut stored = String::new();
    for (path, expression) in bindings {
        write!(
            stored,
            r#"<Expression path="{path}" expression="{expression}"/>"#
        )
        .expect("expression");
    }
    format!(
        r#"<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="{}">{stored}</ExpressionEngine></Property>"#,
        bindings.len()
    )
}

fn placements(stored: &[[f64; 7]]) -> Vec<u8> {
    let mut bytes = u32::try_from(stored.len())
        .expect("placement count")
        .to_le_bytes()
        .to_vec();
    for value in stored.iter().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

fn patterned(count: usize, numbers: Vec<String>, list: Vec<u8>) -> cadmpeg_ir::DecodeResult {
    let origin = at([0.0, 0.0, 0.0]);
    let mut properties = array(ARRAY, "Base", count, &at([0.0, 0.0, 7.0]));
    properties.push(placement_list("Array"));
    properties.extend(numbers);
    decode_result(
        &[
            (
                "Base",
                "Part::Feature",
                vec![shape("Base"), origin.property("Placement")],
            ),
            ("Array", "Part::FeaturePython", properties),
        ],
        &[
            (
                "Base.Shape.brp",
                located_vertex(&origin, [1.0, 0.0, 0.0]).into_bytes(),
            ),
            ("Array.PlacementList", list),
        ],
    )
}

fn pattern(ir: &CadIr) -> &ComponentPattern {
    let FeatureOperation::ComponentPattern(pattern) = operation(ir, "Array") else {
        panic!("the numbers of the array give its copies");
    };
    pattern
}

fn losses_of(result: &cadmpeg_ir::DecodeResult, code: FreecadLossCode) -> Vec<String> {
    charged_kind(&result.report().losses, &code.note("").code)
        .into_iter()
        .map(str::to_owned)
        .collect()
}

fn assert_instances(ir: &CadIr, indices: &[&[i32]]) {
    let placed = copies(ir, "Array");
    let pattern = pattern(ir);
    let Picks::Named(seeds) = &pattern.seeds.picks else {
        panic!("the seed is a named pick");
    };
    let [seed] = seeds.as_slice() else {
        panic!("the array has one seed");
    };
    assert_eq!(seed.target, PickTarget::Component);
    let Some(PickContext::Occurrence(path)) = &seed.context else {
        panic!("the seed is picked through its occurrence");
    };
    assert_eq!(path.0.len(), 1);
    assert_eq!(
        path.0[0].occurrence,
        StepRef::Occurrence(placed[0].id.clone())
    );
    let instances = pattern
        .instances
        .iter()
        .map(|instance| (instance.index.0.as_slice(), instance.occurrences.as_slice()))
        .collect::<Vec<_>>();
    let expected = indices
        .iter()
        .zip(&placed[1..])
        .map(|(index, copy)| (*index, std::slice::from_ref(&copy.id)))
        .collect::<Vec<_>>();
    assert_eq!(instances, expected);
    assert_eq!(placed.len(), indices.len() + 1);
}

fn literal_pitch(run: &LinearRun) -> (u32, f64) {
    let Spacing::Pitch {
        count: Some(Dimension::Literal(count)),
        pitch: Some(Dimension::Literal(pitch)),
    } = &run.run.spacing
    else {
        panic!("a pitch of literal numbers: {:?}", run.run.spacing);
    };
    (*count, pitch.get())
}

fn bound<'a, T: std::fmt::Debug>(ir: &'a CadIr, dimension: Option<&Dimension<T>>) -> &'a str {
    let Some(Dimension::Parameter(id) | Dimension::Negated(id)) = dimension else {
        panic!("a bound number: {dimension:?}");
    };
    let mut parameters = ir.design.parameters.iter();
    let parameter = parameters.find(|parameter| parameter.id == *id);
    parameter
        .and_then(|parameter| parameter.name.as_ref())
        .expect("named parameter")
        .as_str()
}

fn ortho_numbers() -> Vec<String> {
    vec![
        array_type(0),
        number("NumberX", 2),
        number("NumberY", 1),
        number("NumberZ", 3),
        distances("IntervalX", [3.0, 0.0, 4.0]),
        distances("IntervalY", [0.0, 0.0, 0.0]),
        distances("IntervalZ", [0.0, 0.0, -20.0]),
    ]
}

const ORTHO_COPIES: [[f64; 3]; 6] = [
    [0.0, 0.0, 0.0],
    [0.0, 0.0, -20.0],
    [0.0, 0.0, -40.0],
    [3.0, 0.0, 4.0],
    [3.0, 0.0, -16.0],
    [3.0, 0.0, -36.0],
];

#[test]
fn an_ortho_array_in_two_directions_is_a_component_pattern() {
    let result = patterned(6, ortho_numbers(), translations(&ORTHO_COPIES));
    let ir = result.ir();
    assert_instances(ir, &[&[0, 1], &[0, 2], &[1, 0], &[1, 1], &[1, 2]]);
    let PatternLayout::Linear(layout) = &pattern(ir).layout else {
        panic!("two directions are a linear layout");
    };
    let second = layout.second.as_ref().expect("second direction");
    assert_eq!(literal_pitch(&layout.first), (2, 5.0));
    assert_eq!(literal_pitch(second), (3, 20.0));
    let direction = second.direction.resolved.as_ref().expect("direction");
    assert!((direction.as_raw().z + 1.0).abs() < 1.0e-12);
    assert_eq!(
        losses_of(&result, FreecadLossCode::FeatureArrayLayoutUnstated),
        Vec::<String>::new()
    );
    assert_valid_document(ir);
    assert!(crate::test_support::validate_native(ir).is_empty());
}

#[test]
fn an_array_in_three_directions_is_two_linear_stages() {
    let mut numbers = ortho_numbers();
    numbers[2] = number("NumberY", 2);
    numbers[3] = number("NumberZ", 2);
    numbers[5] = distances("IntervalY", [0.0, 9.0, 0.0]);
    let mut stored = Vec::new();
    for x in [0.0, 1.0] {
        for y in [0.0, 9.0] {
            for z in [0.0, -20.0] {
                stored.push([3.0 * x, y, 4.0 * x + z]);
            }
        }
    }
    let result = patterned(8, numbers, translations(&stored));
    let ir = result.ir();
    assert_instances(
        ir,
        &[
            &[0, 0, 1],
            &[0, 1, 0],
            &[0, 1, 1],
            &[1, 0, 0],
            &[1, 0, 1],
            &[1, 1, 0],
            &[1, 1, 1],
        ],
    );
    assert!(matches!(
        &pattern(ir).layout,
        PatternLayout::Composite(stages) if stages.len() == 2
    ));
    assert_valid_document(ir);
}

#[test]
fn the_numbers_of_an_array_follow_their_expressions() {
    let mut numbers = ortho_numbers();
    numbers.push(expressions(&[
        ("NumberX", "1 + 1"),
        (".IntervalZ.z", "-(10 mm + 10 mm)"),
        (".IntervalX.x", "1 mm + 2 mm"),
    ]));
    let result = patterned(6, numbers, translations(&ORTHO_COPIES));
    let ir = result.ir();
    let PatternLayout::Linear(layout) = &pattern(ir).layout else {
        panic!("two directions are a linear layout");
    };
    let Spacing::Pitch { count, .. } = &layout.first.run.spacing else {
        panic!("a pitch");
    };
    assert_eq!(bound(ir, count.as_ref()), "NumberX");
    let second = layout.second.as_ref().expect("second direction");
    let Spacing::Pitch { pitch, .. } = &second.run.spacing else {
        panic!("a pitch");
    };
    assert!(matches!(pitch, Some(Dimension::Negated(_))));
    assert_eq!(bound(ir, pitch.as_ref()), "IntervalZ.z");
    let unbound = losses_of(&result, FreecadLossCode::FeatureOperandNotTransferred);
    assert_eq!(unbound.len(), 1, "{unbound:?}");
    assert!(unbound[0].contains("IntervalX.x"));
    assert_valid_document(ir);
}

fn polar_numbers(count: u32, degrees: f64) -> Vec<String> {
    vec![
        array_type(1),
        number("NumberPolar", count),
        format!(
            r#"<Property name="Angle" type="App::PropertyAngle"><Float value="{degrees}"/></Property>"#
        ),
        vector("Axis", [0.0, 0.0, 2.0]),
        distances("Center", [0.0, 10.0, 0.0]),
        distances("IntervalAxis", [0.0, 0.0, 0.0]),
    ]
}

fn quarter_turns() -> Vec<u8> {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    placements(&[
        [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0],
        [10.0, 10.0, 0.0, 0.0, 0.0, half, half],
        [0.0, 20.0, 0.0, 0.0, 0.0, 1.0, 0.0],
    ])
}

#[test]
fn a_polar_array_is_a_component_pattern_about_its_axis() {
    let mut numbers = polar_numbers(3, 180.0);
    numbers.push(expressions(&[
        ("NumberPolar", "1 + 2"),
        (".Center.y", "5 mm * 2"),
    ]));
    let result = patterned(3, numbers, quarter_turns());
    let ir = result.ir();
    assert_instances(ir, &[&[1], &[2]]);
    let PatternLayout::Circular(layout) = &pattern(ir).layout else {
        panic!("a polar array is a circular layout");
    };
    let Spacing::Span {
        count,
        span: Some(Dimension::Literal(span)),
    } = &layout.angular.spacing
    else {
        panic!("a span with a stored angle: {:?}", layout.angular.spacing);
    };
    assert_eq!(bound(ir, count.as_ref()), "NumberPolar");
    assert!((span.get() - std::f64::consts::PI).abs() < 1.0e-12);
    assert_eq!(layout.axis.inputs.len(), 2);
    let axis = layout.axis.resolved.as_ref().expect("axis");
    assert!((axis.origin.get().y - 10.0).abs() < 1.0e-12);
    assert!((axis.direction.as_raw().z - 1.0).abs() < 1.0e-12);
    assert_eq!(
        losses_of(&result, FreecadLossCode::FeatureOperandNotTransferred),
        Vec::<String>::new()
    );
    assert_valid_document(ir);
}

#[test]
fn stored_polar_arrays_divide_their_angle_as_their_copies_stand() {
    let result = cached_full_decode(include_bytes!(
        "../../../../corpus/freecad_fcstd/fixtures/polar_arrays.FCStd"
    ))
    .expect("authored polar arrays");
    let ir = result.ir();
    assert_eq!(refusals(&result), Vec::<String>::new());

    let turn = std::f64::consts::TAU;
    for (name, copies_of, angle) in [
        ("Array", 4, turn),
        ("Array001", 3, turn),
        ("Array003", 4, turn / 2.0),
    ] {
        let placed = usize::try_from(copies_of).expect("copy count");
        assert_eq!(copies(ir, name).len(), placed, "{name}");
        let FeatureOperation::ComponentPattern(pattern) = operation(ir, name) else {
            panic!("{name} is a pattern");
        };
        assert_eq!(pattern.instances.len(), placed - 1, "{name}");
        let PatternLayout::Circular(layout) = &pattern.layout else {
            panic!("{name} is a circular layout");
        };
        let Spacing::Span {
            count: Some(Dimension::Literal(count)),
            span: Some(Dimension::Literal(span)),
        } = &layout.angular.spacing
        else {
            panic!("{name} has a span: {:?}", layout.angular.spacing);
        };
        assert_eq!(*count, copies_of, "{name}");
        assert!((span.get() - angle).abs() < 1.0e-12, "{name}");
    }

    assert_eq!(copies(ir, "Array002").len(), 4);
    assert!(matches!(
        operation(ir, "Array002"),
        FeatureOperation::PlaceSet(_)
    ));
    let unstated = losses_of(&result, FreecadLossCode::FeatureArrayLayoutUnstated);
    assert_eq!(unstated.len(), 1, "{unstated:?}");
    assert!(unstated[0].contains("Array002"), "{}", unstated[0]);
    assert!(unstated[0].contains("-360 degrees"), "{}", unstated[0]);
    assert_valid_document(ir);
}

#[test]
fn a_full_turn_whose_copies_repeat_the_first_is_not_a_pattern() {
    let third = 3.0_f64.sqrt() / 2.0;
    let repeated = [
        [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0],
        [10.0 * third, 15.0, 0.0, 0.0, 0.0, third, 0.5],
        [-10.0 * third, 15.0, 0.0, 0.0, 0.0, third, -0.5],
        [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0],
    ];
    let result = patterned(4, polar_numbers(4, 360.0), placements(&repeated));
    assert!(matches!(
        operation(result.ir(), "Array"),
        FeatureOperation::PlaceSet(_)
    ));
    let unstated = losses_of(&result, FreecadLossCode::FeatureArrayLayoutUnstated);
    assert_eq!(unstated.len(), 1, "{unstated:?}");
    assert!(unstated[0].contains("do not give"), "{}", unstated[0]);
}

#[test]
fn an_array_whose_numbers_do_not_give_its_copies_stays_a_place_set() {
    let mut moved = ORTHO_COPIES;
    moved[4][1] = 0.001;
    let mut circular = ortho_numbers();
    circular[0] = array_type(2);
    let mut fewer = ortho_numbers();
    fewer[1] = number("NumberX", 1);
    let cases = [
        (6, ortho_numbers(), translations(&moved), "copy 4"),
        (
            6,
            circular,
            translations(&ORTHO_COPIES),
            "neither ortho nor polar",
        ),
        (6, fewer, translations(&ORTHO_COPIES), "its 6 copies"),
        (3, polar_numbers(3, -180.0), quarter_turns(), "copy 1"),
    ];
    for (count, numbers, list, reason) in cases {
        let result = patterned(count, numbers, list);
        let ir = result.ir();
        let FeatureOperation::PlaceSet(set) = operation(ir, "Array") else {
            panic!("the copies stay placed: {reason}");
        };
        assert_eq!(set.occurrences.len(), count);
        let losses = losses_of(&result, FreecadLossCode::FeatureArrayLayoutUnstated);
        assert_eq!(losses.len(), 1, "{reason}");
        assert!(losses[0].contains(reason), "{}", losses[0]);
        assert_valid_document(ir);
    }
}

fn global_link(name: &str, target: &str) -> String {
    format!(
        r#"<Property name="{name}" type="App::PropertyLinkGlobal"><Link value="{target}"/></Property>"#
    )
}

fn path_array_props(base: &str, count: usize, placement: &Frame) -> Vec<String> {
    vec![
        format!(
            r#"<Property name="Proxy" type="App::PropertyPythonObject"><Python value="" encoded="yes" module="{}" class="{}"/></Property>"#,
            PATH_ARRAY.0, PATH_ARRAY.1
        ),
        global_link("Base", base),
        format!(
            r#"<Property name="Count" type="App::PropertyInteger"><Integer value="{count}"/></Property>"#
        ),
        flag("Fuse", false),
        placement.property("Placement"),
        shape("PathArray"),
    ]
}

#[test]
fn a_path_array_reads_its_copies_from_its_stored_compound() {
    let base = at([1.0, 0.0, 0.0]);
    let result = decode_result(
        &[
            (
                "Base",
                "Part::Feature",
                vec![shape("Base"), base.property("Placement")],
            ),
            (
                "PathArray",
                "Part::FeaturePython",
                path_array_props("Base", 2, &at([0.0, 0.0, 0.0])),
            ),
        ],
        &[
            (
                "Base.Shape.brp",
                located_vertex(&base, [1.0, 0.0, 0.0]).into_bytes(),
            ),
            ("PathArray.Shape.brp", LOCATED_COPIES.as_bytes().to_vec()),
        ],
    );
    let ir = result.ir();
    assert_eq!(copies(ir, "PathArray").len(), 2);
    assert!(matches!(
        operation(ir, "PathArray"),
        FeatureOperation::PlaceSet(_)
    ));
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_world(
        &world_vertices(ir),
        "Base.Shape.brp",
        &[[2.0, 0.0, 0.0], [1.0, 5.0, 0.0], [0.0, 11.0, 0.0]],
    );
    assert_eq!(refusals(&result), Vec::<String>::new());
    assert!(losses_of(&result, FreecadLossCode::FeatureNativeKindRetained).is_empty());
    assert!(losses_of(&result, FreecadLossCode::FeatureNativeValueOmitted).is_empty());
    assert_eq!(
        losses_of(&result, FreecadLossCode::FeatureArrayLayoutUnstated).len(),
        1
    );
    assert_valid_document(ir);
}

#[test]
fn a_single_copy_path_array_is_a_place_without_a_layout_loss() {
    let single = LOCATED_COPIES
        .replace("Locations 6", "Locations 5")
        .replace("2 1 1 2 1 4 1 0\n", "")
        .replace("+2 5 +2 6 *", "+2 5 *");
    let base = at([1.0, 0.0, 0.0]);
    let result = decode_result(
        &[
            (
                "Base",
                "Part::Feature",
                vec![shape("Base"), base.property("Placement")],
            ),
            (
                "PathArray",
                "Part::FeaturePython",
                path_array_props("Base", 1, &at([0.0, 0.0, 0.0])),
            ),
        ],
        &[
            (
                "Base.Shape.brp",
                located_vertex(&base, [1.0, 0.0, 0.0]).into_bytes(),
            ),
            ("PathArray.Shape.brp", single.into_bytes()),
        ],
    );
    let ir = result.ir();
    assert_eq!(copies(ir, "PathArray").len(), 1);
    assert!(matches!(
        operation(ir, "PathArray"),
        FeatureOperation::Place(_)
    ));
    assert_eq!(refusals(&result), Vec::<String>::new());
    assert!(losses_of(&result, FreecadLossCode::FeatureNativeKindRetained).is_empty());
    assert!(losses_of(&result, FreecadLossCode::FeatureArrayLayoutUnstated).is_empty());
    assert_valid_document(ir);
}

#[test]
fn a_path_array_of_a_path_array_places_the_inner_definition() {
    let base = at([0.0, 0.0, 0.0]);
    let inner_shape = LOCATED_COPIES
        .replace("2 1 1 2 1 3 1 0", "2 3 1 0")
        .replace("2 1 1 2 1 4 1 0", "2 4 1 0");
    let outer_shape = LOCATED_COPIES
        .replace("Locations 6", "Locations 5")
        .replace("2 1 1 2 1 4 1 0\n", "")
        .replace("+2 5 +2 6 *", "+2 5 *")
        .replace("2 1 1 2 1 3 1 0", "2 3 1 0");
    let outer = vec![
        format!(
            r#"<Property name="Proxy" type="App::PropertyPythonObject"><Python value="" encoded="yes" module="{}" class="{}"/></Property>"#,
            PATH_ARRAY.0, PATH_ARRAY.1
        ),
        global_link("Base", "Inner"),
        r#"<Property name="Count" type="App::PropertyInteger"><Integer value="1"/></Property>"#
            .to_owned(),
        flag("Fuse", false),
        base.property("Placement"),
        shape("Outer"),
    ];
    let inner = vec![
        format!(
            r#"<Property name="Proxy" type="App::PropertyPythonObject"><Python value="" encoded="yes" module="{}" class="{}"/></Property>"#,
            PATH_ARRAY.0, PATH_ARRAY.1
        ),
        global_link("Base", "Base"),
        r#"<Property name="Count" type="App::PropertyInteger"><Integer value="2"/></Property>"#
            .to_owned(),
        flag("Fuse", false),
        base.property("Placement"),
        shape("Inner"),
    ];
    let result = decode_result(
        &[
            (
                "Base",
                "Part::Feature",
                vec![shape("Base"), base.property("Placement")],
            ),
            ("Inner", "Part::FeaturePython", inner),
            ("Outer", "Part::FeaturePython", outer),
        ],
        &[
            (
                "Base.Shape.brp",
                located_vertex(&base, [1.0, 0.0, 0.0]).into_bytes(),
            ),
            ("Inner.Shape.brp", inner_shape.into_bytes()),
            ("Outer.Shape.brp", outer_shape.into_bytes()),
        ],
    );
    let ir = result.ir();
    assert_eq!(refusals(&result), Vec::<String>::new());
    assert_eq!(copies(ir, "Inner").len(), 2);
    assert_eq!(copies(ir, "Outer").len(), 1);
    assert_valid_document(ir);
}

#[test]
fn a_path_array_rejects_fused_taken_or_reversed_copies() {
    let base = at([0.0, 0.0, 0.0]);
    let identity_copies = LOCATED_COPIES
        .replace("2 1 1 2 1 3 1 0", "2 3 1 0")
        .replace("2 1 1 2 1 4 1 0", "2 4 1 0");
    let reversed_copies = identity_copies.replace("+2 5 +2 6 *", "-2 5 -2 6 *");

    let mut fused = path_array_props("Base", 2, &base);
    fused[3] = flag("Fuse", true);
    let fused_result = decode_result(
        &[
            (
                "Base",
                "Part::Feature",
                vec![shape("Base"), base.property("Placement")],
            ),
            ("PathArray", "Part::FeaturePython", fused),
        ],
        &[
            (
                "Base.Shape.brp",
                located_vertex(&base, [1.0, 0.0, 0.0]).into_bytes(),
            ),
            ("PathArray.Shape.brp", identity_copies.as_bytes().to_vec()),
        ],
    );
    assert_eq!(refusals(&fused_result).len(), 1);
    assert!(refusals(&fused_result)[0].contains("Fuse"));

    let taken_result = decode_result(
        &[
            (
                "Base",
                "Part::Feature",
                vec![shape("Base"), base.property("Placement")],
            ),
            (
                "PathArray",
                "Part::FeaturePython",
                path_array_props("Base", 2, &base),
            ),
            (
                "Cut",
                "Part::Cut",
                vec![link("Base", "Base"), link("Tool", "PathArray")],
            ),
        ],
        &[
            (
                "Base.Shape.brp",
                located_vertex(&base, [1.0, 0.0, 0.0]).into_bytes(),
            ),
            ("PathArray.Shape.brp", identity_copies.as_bytes().to_vec()),
        ],
    );
    assert_eq!(refusals(&taken_result).len(), 1);
    assert!(refusals(&taken_result)[0].contains("takes its shape"));

    let reversed_result = decode_result(
        &[
            (
                "Base",
                "Part::Feature",
                vec![shape("Base"), base.property("Placement")],
            ),
            (
                "PathArray",
                "Part::FeaturePython",
                path_array_props("Base", 2, &base),
            ),
        ],
        &[
            (
                "Base.Shape.brp",
                located_vertex(&base, [1.0, 0.0, 0.0]).into_bytes(),
            ),
            ("PathArray.Shape.brp", reversed_copies.into_bytes()),
        ],
    );
    assert_eq!(refusals(&reversed_result).len(), 1);
    assert!(refusals(&reversed_result)[0].contains("more than one shape"));
}

#[test]
fn a_regular_draft_array_still_requires_a_local_base_link() {
    let base = at([0.0, 0.0, 0.0]);
    let mut properties = vec![
        format!(
            r#"<Property name="Proxy" type="App::PropertyPythonObject"><Python value="" encoded="yes" module="{}" class="{}"/></Property>"#,
            ARRAY.0, ARRAY.1
        ),
        global_link("Base", "Base"),
        r#"<Property name="Count" type="App::PropertyInteger"><Integer value="2"/></Property>"#
            .to_owned(),
        base.property("Placement"),
        shape("Array"),
    ];
    let identity_copies = LOCATED_COPIES
        .replace("2 1 1 2 1 3 1 0", "2 3 1 0")
        .replace("2 1 1 2 1 4 1 0", "2 4 1 0");
    properties.push(flag("Fuse", false));
    let result = decode_result(
        &[
            (
                "Base",
                "Part::Feature",
                vec![shape("Base"), base.property("Placement")],
            ),
            ("Array", "Part::FeaturePython", properties),
        ],
        &[
            (
                "Base.Shape.brp",
                located_vertex(&base, [1.0, 0.0, 0.0]).into_bytes(),
            ),
            ("Array.Shape.brp", identity_copies.into_bytes()),
        ],
    );
    assert_eq!(refusals(&result).len(), 1);
    assert!(refusals(&result)[0].contains("App::PropertyLink"));
}

fn material_list_v2(diffuse_colors: &[u32]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&u32::try_from(diffuse_colors.len()).unwrap().to_le_bytes());
    for &diffuse in diffuse_colors {
        for packed in [0x3333_33ff_u32, diffuse, 0x0000_00ff_u32, 0x0000_00ff_u32] {
            bytes.extend_from_slice(&packed.to_le_bytes());
        }
        bytes.extend_from_slice(&0.2_f32.to_le_bytes());
        bytes.extend_from_slice(&0.0_f32.to_le_bytes());
    }
    bytes
}

#[test]
fn a_path_array_binds_a_uniform_shape_appearance_to_its_copy_occurrences() {
    use cadmpeg_core::decode::DecodeDepth;
    use cadmpeg_ir::appearance::AppearanceTarget;
    use cadmpeg_ir::design::configuration::AppearancePrecedence;
    use cadmpeg_test_support::decode::demanding;

    let base = at([0.0, 0.0, 0.0]);
    let props = path_array_props("Base", 2, &base);
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="Part::Feature" name="Base"/><Object type="Part::FeaturePython" name="PathArray"/></Objects><ObjectData Count="2"><Object name="Base"><Properties Count="2">{}{}</Properties></Object><Object name="PathArray"><Properties Count="{}">{}</Properties></Object></ObjectData></Document>"#,
        shape("Base"),
        base.property("Placement"),
        props.len(),
        props.join(""),
    );
    let gui = r#"<Document SchemaVersion="1"><ViewProviderData Count="1"><ViewProvider name="PathArray"><Properties Count="1"><Property name="ShapeAppearance" type="App::PropertyMaterialList"><MaterialList file="ShapeAppearance" version="2"/></Property></Properties></ViewProvider></ViewProviderData></Document>"#;
    let base_brep = "CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 2
1 0 0 1 0
1 1 0 -1 0
Curves 2
1 0 0 0 1 0 0
1 1 0 0 -1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
1 0 0 0 0 0 1 1 0 0 0 1 0
Triangulations 0
TShapes 9
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 2 1 1 0 0 1 0 1001000 +9 0 -8 0 *
Ed 0.001 1 1 0 1 2 0 0 1 2 2 1 0 0 1 0 1001000 +8 0 -9 0 *
Wi 1001000 +7 0 +6 0 *
Fa 0 0.001 1 0 1001000 +5 0 *
Sh 1001000 +4 0 *
So 1001000 +3 0 *
Co 1001000 +2 0 *
+1 0 *";
    let array_brep = "CASCADE Topology V1, (c) Matra-Datavision
Locations 2
1
1 0 0 0
0 1 0 0
0 0 1 0
1
1 0 0 5
0 1 0 0
0 0 1 0
Curve2ds 2
1 0 0 1 0
1 1 0 -1 0
Curves 2
1 0 0 0 1 0 0
1 1 0 0 -1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
1 0 0 0 0 0 1 1 0 0 0 1 0
Triangulations 0
TShapes 9
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 2 1 1 0 0 1 0 1001000 +9 0 -8 0 *
Ed 0.001 1 1 0 1 2 0 0 1 2 2 1 0 0 1 0 1001000 +8 0 -9 0 *
Wi 1001000 +7 0 +6 0 *
Fa 0 0.001 1 0 1001000 +5 0 *
Sh 1001000 +4 0 *
So 1001000 +3 0 *
Co 1001000 +2 1 +2 2 *
+1 0 *";
    let decode = |colors: &[u32]| {
        let materials = material_list_v2(colors);
        let archive = crate::test_support::test_archive::archive_entries(&[
            ("Document.xml", document.as_bytes()),
            ("GuiDocument.xml", gui.as_bytes()),
            ("Base.Shape.brp", base_brep.as_bytes()),
            ("PathArray.Shape.brp", array_brep.as_bytes()),
            ("ShapeAppearance", materials.as_slice()),
        ]);
        demanding(&crate::FcstdCodec, &archive, DecodeDepth::Design)
            .expect("path array with ShapeAppearance decodes cleanly")
    };

    let uniform = decode(&[0xffff_ffff_u32; 4]);
    assert_valid_document(uniform.ir());
    assert!(
        charged_kind(
            &uniform.report().losses,
            &FreecadLossCode::AppearanceTopologyColorCountMismatch
                .note("")
                .code,
        )
        .is_empty(),
        "unexpected mismatch losses: {:?}",
        uniform.report().losses
    );
    let bindings = uniform
        .ir()
        .model
        .appearance_bindings
        .iter()
        .filter(|binding| {
            binding.source_entity_id.as_deref() == Some("fcstd:native:object#PathArray")
                && matches!(binding.target.entity, AppearanceTarget::Occurrence(_))
        })
        .collect::<Vec<_>>();
    assert_eq!(bindings.len(), 2);
    for binding in bindings {
        assert_eq!(binding.precedence, Some(AppearancePrecedence::Outer));
    }

    let mixed = decode(&[
        0xffff_ffff_u32,
        0xffff_ffff_u32,
        0xff00_00ff_u32,
        0xff00_00ff_u32,
    ]);
    assert_valid_document(mixed.ir());
    assert_eq!(
        charged_kind(
            &mixed.report().losses,
            &FreecadLossCode::AppearanceTopologyColorCountMismatch
                .note("")
                .code,
        )
        .len(),
        1
    );
}

fn path_array_with_sketch(
    base_brep: &str,
    array_brep: &str,
    sketch_props: &str,
    sketch_placement: Option<&Frame>,
    extra_array_props: &[String],
) -> cadmpeg_ir::codec::DecodeResult {
    let base = at([0.0, 0.0, 0.0]);
    let mut path_props = path_array_props("Base", 2, &base);
    path_props.push(global_link("PathObject", "PathSketch"));
    path_props.extend(extra_array_props.iter().cloned());
    decode_result(
        &[
            (
                "Base",
                "Part::Feature",
                vec![shape("Base"), base.property("Placement")],
            ),
            (
                "PathSketch",
                "Sketcher::SketchObject",
                std::iter::once(sketch_props.to_owned())
                    .chain(sketch_placement.map(|frame| frame.property("Placement")))
                    .collect(),
            ),
            ("PathArray", "Part::FeaturePython", path_props),
        ],
        &[
            ("Base.Shape.brp", base_brep.as_bytes().to_vec()),
            ("PathArray.Shape.brp", array_brep.as_bytes().to_vec()),
        ],
    )
}

fn line_path_copies_brep(dx: f64, dy: f64, dz: f64, reversed: bool) -> String {
    let orient = if reversed { "-" } else { "+" };
    format!(
        "CASCADE Topology V1, (c) Matra-Datavision
Locations 2
1
1 0 0 0
0 1 0 0
0 0 1 0
1
1 0 0 {dx}
0 1 0 {dy}
0 0 1 {dz}
Curve2ds 0
Curves 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 2
Ve 0.001 0 0 0 0 0 1001000 *
Co 1001000 {orient}2 1 {orient}2 2 *
+1 0 *"
    )
}

#[test]
fn a_path_array_along_a_single_line_sketch_is_a_path_pattern() {
    use cadmpeg_ir::design::ops::shared::{InstanceOrientation, PatternLayout, Spacing};
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let base_brep = located_vertex(&at([0.0, 0.0, 0.0]), [0.0, 0.0, 0.0]);
    // Copy 0 at (0,0,0), Copy 1 at (0, 6, 0). Local line along +X rotated +90 deg about Z => +Y.
    let array_brep = line_path_copies_brep(0.0, 6.0, 0.0, false);
    let sketch_geom = r#"<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" StartZ="0" EndX="10" EndY="0" EndZ="0"/><Construction value="0"/></Geometry></GeometryList></Property>"#;
    let rotated = Frame {
        position: [0.0, 0.0, 0.0],
        quarter_turn: true,
    };
    let extra = [
        flag("Align", false),
        r#"<Property name="PathSubelements" type="App::PropertyLinkSubListGlobal"><LinkSubList count="1"><Link obj="PathSketch" sub="Edge1"/></LinkSubList></Property>"#
            .to_owned(),
        r#"<Property name="StartOffset" type="App::PropertyLength"><Float value="1"/></Property>"#
            .to_owned(),
        r#"<Property name="EndOffset" type="App::PropertyLength"><Float value="3"/></Property>"#
            .to_owned(),
    ];
    let result =
        path_array_with_sketch(&base_brep, &array_brep, sketch_geom, Some(&rotated), &extra);
    assert_valid_document(result.ir());
    assert!(
        losses_of(&result, FreecadLossCode::FeatureArrayLayoutUnstated).is_empty(),
        "unexpected layout losses: {:?}",
        losses_of(&result, FreecadLossCode::FeatureArrayLayoutUnstated)
    );
    let FeatureOperation::ComponentPattern(pattern) = operation(result.ir(), "PathArray") else {
        panic!(
            "expected ComponentPattern, got {:?}",
            operation(result.ir(), "PathArray")
        );
    };
    let PatternLayout::Path {
        path,
        run,
        orientation,
    } = &pattern.layout
    else {
        panic!("expected PatternLayout::Path, got {:?}", pattern.layout);
    };
    assert_eq!(*orientation, Some(InstanceOrientation::Fixed));
    assert!(matches!(
        &path.picks,
        Picks::Named(members)
            if matches!(members.as_slice(), [p] if matches!(&p.target, PickTarget::Sketch(id) if id.as_str() == "fcstd:design:sketch#PathSketch"))
    ));
    let Spacing::Span { count, span } = &run.spacing else {
        panic!("expected Spacing::Span, got {:?}", run.spacing);
    };
    assert_eq!(count, &Some(Dimension::Literal(2)));
    let Some(Dimension::Literal(span)) = span else {
        panic!("expected literal span, got {span:?}");
    };
    assert!((span.get() - 6.0).abs() < 1e-9, "span={}", span.get());
}

fn path_array_on_unplaced_sketch(support: &str) -> cadmpeg_ir::codec::DecodeResult {
    let base_brep = located_vertex(&at([0.0, 0.0, 0.0]), [0.0, 0.0, 0.0]);
    let array_brep = line_path_copies_brep(10.0, 0.0, 0.0, false);
    let sketch = format!(
        r#"<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" StartZ="0" EndX="10" EndY="0" EndZ="0"/><Construction value="0"/></Geometry></GeometryList></Property>{support}"#
    );
    path_array_with_sketch(
        &base_brep,
        &array_brep,
        &sketch,
        None,
        &[flag("Align", false)],
    )
}

#[test]
fn an_empty_legacy_support_leaves_an_unplaced_path_sketch_at_the_identity() {
    let result = path_array_on_unplaced_sketch(
        r#"<Property name="Support" type="App::PropertyLinkSubList"><LinkSubList count="0"/></Property>"#,
    );
    assert!(losses_of(&result, FreecadLossCode::FeatureArrayLayoutUnstated).is_empty());
    assert!(matches!(
        operation(result.ir(), "PathArray"),
        FeatureOperation::ComponentPattern(_)
    ));
}

#[test]
fn a_linked_legacy_support_refuses_an_unplaced_path_sketch() {
    let result = path_array_on_unplaced_sketch(
        r#"<Property name="Support" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Base" sub=""/></LinkSubList></Property>"#,
    );
    assert_eq!(
        losses_of(&result, FreecadLossCode::FeatureArrayLayoutUnstated).len(),
        1
    );
}

#[test]
fn an_unreadable_support_refuses_an_unplaced_path_sketch() {
    let result = path_array_on_unplaced_sketch(
        r#"<Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="2"><Link obj="Base" sub=""/></LinkSubList></Property>"#,
    );
    assert_eq!(
        losses_of(&result, FreecadLossCode::FeatureArrayLayoutUnstated).len(),
        1
    );
}

#[test]
fn a_path_array_refuses_path_pattern_on_mismatch_align_subelements_or_non_line() {
    let base_brep = located_vertex(&at([0.0, 0.0, 0.0]), [0.0, 0.0, 0.0]);
    let array_brep = line_path_copies_brep(0.0, 6.0, 0.0, false);
    let line_geom = r#"<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" StartZ="0" EndX="0" EndY="10" EndZ="0"/><Construction value="0"/></Geometry></GeometryList></Property>"#;
    let two_lines = r#"<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="2"><Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" StartZ="0" EndX="0" EndY="6" EndZ="0"/><Construction value="0"/></Geometry><Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="6" StartZ="0" EndX="0" EndY="12" EndZ="0"/><Construction value="0"/></Geometry></GeometryList></Property>"#;

    for (label, geom, extra, expected) in [
        ("align_true", line_geom, vec![flag("Align", true)], "Align"),
        (
            "mismatched_span",
            line_geom,
            vec![
                flag("Align", false),
                r#"<Property name="EndOffset" type="App::PropertyLength"><Float value="1"/></Property>"#
                    .to_owned(),
            ],
            "stored placement",
        ),
        (
            "subelements",
            line_geom,
            vec![
                flag("Align", false),
                r#"<Property name="PathSubelements" type="App::PropertyLinkSubListGlobal"><LinkSubList count="1"><Link obj="PathSketch" sub="Edge2"/></LinkSubList></Property>"#
                    .to_owned(),
            ],
            "PathSubelements",
        ),
        (
            "two_lines",
            two_lines,
            vec![flag("Align", false)],
            "more than one",
        ),
    ] {
        let result = path_array_with_sketch(
            &base_brep,
            &array_brep,
            geom,
            Some(&at([0.0, 0.0, 0.0])),
            &extra,
        );
        let losses = losses_of(&result, FreecadLossCode::FeatureArrayLayoutUnstated);
        assert_eq!(losses.len(), 1, "{label}: {losses:?}");
        assert!(losses[0].contains(expected), "{label}: {losses:?}");
    }
}

#[test]
fn a_path_array_matches_reversed_base_root_orientation_and_refuses_mismatch() {
    let base = at([0.0, 0.0, 0.0]);
    let base_reversed = located_vertex(&base, [0.0, 0.0, 0.0]).replace("+1 1", "-1 1");
    assert!(
        base_reversed.ends_with("-1 1"),
        "expected reversed root: {base_reversed}"
    );
    let array_both_reversed = line_path_copies_brep(0.0, 6.0, 0.0, true);
    let array_mixed =
        line_path_copies_brep(0.0, 6.0, 0.0, true).replace("-2 1 -2 2 *", "+2 1 -2 2 *");

    let ok = decode_result(
        &[
            (
                "Base",
                "Part::Feature",
                vec![shape("Base"), base.property("Placement")],
            ),
            (
                "PathArray",
                "Part::FeaturePython",
                path_array_props("Base", 2, &base),
            ),
        ],
        &[
            ("Base.Shape.brp", base_reversed.as_bytes().to_vec()),
            ("PathArray.Shape.brp", array_both_reversed.into_bytes()),
        ],
    );
    assert_valid_document(ok.ir());
    assert!(refusals(&ok).is_empty(), "{:?}", refusals(&ok));
    assert_eq!(copies(ok.ir(), "PathArray").len(), 2);

    let mixed = decode_result(
        &[
            (
                "Base",
                "Part::Feature",
                vec![shape("Base"), base.property("Placement")],
            ),
            (
                "PathArray",
                "Part::FeaturePython",
                path_array_props("Base", 2, &base),
            ),
        ],
        &[
            ("Base.Shape.brp", base_reversed.into_bytes()),
            ("PathArray.Shape.brp", array_mixed.into_bytes()),
        ],
    );
    assert_eq!(refusals(&mixed).len(), 1);
    assert!(refusals(&mixed)[0].contains("more than one shape"));
}

#[test]
fn section_plane_objects_list_does_not_take_an_array_shape() {
    let base = at([0.0, 0.0, 0.0]);
    let identity_copies = LOCATED_COPIES
        .replace("2 1 1 2 1 3 1 0", "2 3 1 0")
        .replace("2 1 1 2 1 4 1 0", "2 4 1 0");
    let link_list = |name: &str, target: &str| {
        format!(
            r#"<Property name="{name}" type="App::PropertyLinkList"><LinkList count="1"><Link value="{target}"/></LinkList></Property>"#
        )
    };
    let proxy = |module: &str, class: &str| {
        format!(
            r#"<Property name="Proxy" type="App::PropertyPythonObject"><Python value="" encoded="yes" module="{module}" class="{class}"/></Property>"#
        )
    };

    let section_plane = decode_result(
        &[
            (
                "Base",
                "Part::Feature",
                vec![shape("Base"), base.property("Placement")],
            ),
            (
                "PathArray",
                "Part::FeaturePython",
                path_array_props("Base", 2, &base),
            ),
            (
                "Section",
                "App::FeaturePython",
                vec![
                    proxy("ArchSectionPlane", "_SectionPlane"),
                    link_list("Objects", "PathArray"),
                ],
            ),
        ],
        &[
            (
                "Base.Shape.brp",
                located_vertex(&base, [1.0, 0.0, 0.0]).into_bytes(),
            ),
            ("PathArray.Shape.brp", identity_copies.as_bytes().to_vec()),
        ],
    );
    assert_valid_document(section_plane.ir());
    assert!(
        refusals(&section_plane).is_empty(),
        "{:?}",
        refusals(&section_plane)
    );
    assert_eq!(copies(section_plane.ir(), "PathArray").len(), 2);

    let other_python = decode_result(
        &[
            (
                "Base",
                "Part::Feature",
                vec![shape("Base"), base.property("Placement")],
            ),
            (
                "PathArray",
                "Part::FeaturePython",
                path_array_props("Base", 2, &base),
            ),
            (
                "Other",
                "App::FeaturePython",
                vec![
                    proxy("OtherModule", "OtherClass"),
                    link_list("Objects", "PathArray"),
                ],
            ),
        ],
        &[
            (
                "Base.Shape.brp",
                located_vertex(&base, [1.0, 0.0, 0.0]).into_bytes(),
            ),
            ("PathArray.Shape.brp", identity_copies.as_bytes().to_vec()),
        ],
    );
    assert_eq!(refusals(&other_python).len(), 1);
    assert!(refusals(&other_python)[0].contains("takes its shape"));
}

#[test]
fn consumed_path_array_along_line_sketch_projects_as_design_path_pattern_for_boolean() {
    use cadmpeg_ir::design::ops::body::PatternSeeds;
    use cadmpeg_ir::design::ops::shared::{InstanceOrientation, PatternLayout, Spacing};
    use cadmpeg_ir::design::selection::{PickTarget, Picks};

    let base_frame = at([0.0, 0.0, 0.0]);
    let base_brep = located_vertex(&base_frame, [0.0, 0.0, 0.0]);
    let sketch_geom = r#"<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" StartZ="0" EndX="954" EndY="0" EndZ="0"/><Construction value="0"/></Geometry></GeometryList></Property>"#;
    let two_copies = line_path_copies_brep(477.0, 0.0, 0.0, false);
    let one_copy = "CASCADE Topology V1, (c) Matra-Datavision
Locations 1
1
1 0 0 0
0 1 0 0
0 0 1 0
Curve2ds 0
Curves 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 2
Ve 0.001 0 0 0 0 0 1001000 *
Co 1001000 +2 1 *
+1 0 *";

    for (count, end_offset, array_brep, expected_span) in [
        (2, 477.0, two_copies.as_str(), 477.0),
        (1, 954.0, one_copy, 0.0),
    ] {
        let mut path_props = path_array_props("ToolBase", count, &base_frame);
        path_props.push(global_link("PathObject", "PathSketch"));
        path_props.push(flag("Align", false));
        path_props.push(
            r#"<Property name="StartOffset" type="App::PropertyLength"><Float value="0"/></Property>"#
                .to_owned(),
        );
        path_props.push(format!(
            r#"<Property name="EndOffset" type="App::PropertyLength"><Float value="{end_offset}"/></Property>"#
        ));
        path_props.push(
            r#"<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="Count" expression="Sheet.A1"/></ExpressionEngine></Property>"#
                .to_owned(),
        );
        let result = decode_result(
            &[
                (
                    "Sheet",
                    "Spreadsheet::Sheet",
                    vec![format!(
                        r#"<Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="1"><Cell address="A1" content="{count}"/></Cells></Property>"#
                    )],
                ),
                (
                    "Target",
                    "Part::Box",
                    vec![
                        shape("Target"),
                        r#"<Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>"#
                            .to_owned(),
                        r#"<Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>"#
                            .to_owned(),
                        r#"<Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>"#
                            .to_owned(),
                        base_frame.property("Placement"),
                    ],
                ),
                (
                    "ToolBase",
                    "Part::Box",
                    vec![
                        shape("ToolBase"),
                        r#"<Property name="Length" type="App::PropertyLength"><Float value="2"/></Property>"#
                            .to_owned(),
                        r#"<Property name="Width" type="App::PropertyLength"><Float value="2"/></Property>"#
                            .to_owned(),
                        r#"<Property name="Height" type="App::PropertyLength"><Float value="2"/></Property>"#
                            .to_owned(),
                        base_frame.property("Placement"),
                    ],
                ),
                (
                    "PathSketch",
                    "Sketcher::SketchObject",
                    vec![sketch_geom.to_owned(), base_frame.property("Placement")],
                ),
                ("PathArray", "Part::FeaturePython", path_props),
                (
                    "Cut",
                    "Part::Cut",
                    vec![
                        shape("Cut"),
                        link("Base", "Target"),
                        link("Tool", "PathArray"),
                    ],
                ),
            ],
            &[
                ("Target.Shape.brp", base_brep.as_bytes().to_vec()),
                ("ToolBase.Shape.brp", base_brep.as_bytes().to_vec()),
                ("PathArray.Shape.brp", array_brep.as_bytes().to_vec()),
                ("Cut.Shape.brp", base_brep.as_bytes().to_vec()),
            ],
        );
        assert_valid_document(result.ir());
        assert!(
            refusals(&result).is_empty(),
            "count={count}: {:?}",
            refusals(&result)
        );
        assert!(
            losses_of(&result, FreecadLossCode::FeatureOperandNotTransferred).is_empty(),
            "count={count}: {:?}",
            losses_of(&result, FreecadLossCode::FeatureOperandNotTransferred)
        );
        let FeatureOperation::Pattern(pattern) = operation(result.ir(), "PathArray") else {
            panic!(
                "expected Pattern, got {:?}",
                operation(result.ir(), "PathArray")
            );
        };
        assert!(matches!(
            pattern.seeds,
            PatternSeeds::Bodies {
                join: Some(false),
                ..
            }
        ));
        let PatternLayout::Path {
            path,
            run,
            orientation,
        } = &pattern.layout
        else {
            panic!("expected PatternLayout::Path, got {:?}", pattern.layout);
        };
        assert_eq!(*orientation, Some(InstanceOrientation::Fixed));
        assert!(matches!(
            &path.picks,
            Picks::Named(members)
                if matches!(members.as_slice(), [p] if matches!(&p.target, PickTarget::Sketch(id) if id.as_str() == "fcstd:design:sketch#PathSketch"))
        ));
        let Spacing::Span {
            count: stated_count,
            span,
        } = &run.spacing
        else {
            panic!("expected Spacing::Span, got {:?}", run.spacing);
        };
        assert!(
            matches!(stated_count, Some(Dimension::Parameter(id)) if id.as_str() == "fcstd:design:parameter#PathArray:Count"),
            "count={count}: {stated_count:?}"
        );
        let Some(Dimension::Literal(span)) = span else {
            panic!("expected literal span, got {span:?}");
        };
        assert!(
            (span.get() - expected_span).abs() < 1e-9,
            "span={}",
            span.get()
        );
        let FeatureOperation::Combine(combine) = operation(result.ir(), "Cut") else {
            panic!("expected Combine");
        };
        assert!(matches!(
            &combine.tools.picks,
            Picks::Named(members)
                if matches!(members.as_slice(), [p] if matches!(&p.target, PickTarget::FeatureResult(id) if id.as_str() == "fcstd:design:feature#PathArray"))
        ));
    }

    // Mismatched copy offset still refuses honestly.
    let bad_copies = line_path_copies_brep(123.0, 0.0, 0.0, false);
    let mut bad_props = path_array_props("ToolBase", 2, &base_frame);
    bad_props.push(global_link("PathObject", "PathSketch"));
    bad_props.push(flag("Align", false));
    bad_props.push(
        r#"<Property name="EndOffset" type="App::PropertyLength"><Float value="477"/></Property>"#
            .to_owned(),
    );
    let bad = decode_result(
        &[
            (
                "Target",
                "Part::Box",
                vec![shape("Target"), base_frame.property("Placement")],
            ),
            (
                "ToolBase",
                "Part::Box",
                vec![shape("ToolBase"), base_frame.property("Placement")],
            ),
            (
                "PathSketch",
                "Sketcher::SketchObject",
                vec![sketch_geom.to_owned(), base_frame.property("Placement")],
            ),
            ("PathArray", "Part::FeaturePython", bad_props),
            (
                "Cut",
                "Part::Cut",
                vec![
                    shape("Cut"),
                    link("Base", "Target"),
                    link("Tool", "PathArray"),
                ],
            ),
        ],
        &[
            ("Target.Shape.brp", base_brep.as_bytes().to_vec()),
            ("ToolBase.Shape.brp", base_brep.as_bytes().to_vec()),
            ("PathArray.Shape.brp", bad_copies.as_bytes().to_vec()),
            ("Cut.Shape.brp", base_brep.as_bytes().to_vec()),
        ],
    );
    assert_eq!(refusals(&bad).len(), 1);
    assert!(refusals(&bad)[0].contains("takes its shape"));
}
