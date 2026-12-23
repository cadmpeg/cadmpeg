// SPDX-License-Identifier: Apache-2.0
//! `Draft` arrays and mirrored products, decoded as occurrences of the object
//! they copy.

use std::fmt::Write;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::assembly::ComponentPattern;
use cadmpeg_ir::design::ops::shared::{LinearRun, PatternLayout, Spacing};
use cadmpeg_ir::design::selection::{PickContext, PickTarget, Picks, StepRef};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::products::{Occurrence, ProductDefinitionKind};

use super::shape_placement::{assert_world, group, located_vertex, shape, world_vertices, Frame};
use crate::loss::FreecadLossCode;
use crate::test_support::test_archive::{archive_entries, assert_valid_document};
use crate::FcstdCodec;

type Object<'a> = (&'a str, &'a str, Vec<String>);

const ARRAY: (&str, &str) = ("draftobjects.array", "Array");
const POINT_ARRAY: (&str, &str) = ("draftobjects.pointarray", "PointArray");

/// Two copies, at (0, 5, 0) and at (0, 10, 0) after a quarter turn, of a
/// vertex whose object is at (1, 0, 0). Each copy first removes that
/// placement.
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

/// The properties of an array of `count` copies of `base`, at `placement`.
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

/// The side entry of a `PlacementList` of translations.
fn translations(positions: &[[f64; 3]]) -> Vec<u8> {
    let mut bytes = u32::try_from(positions.len())
        .expect("placement count")
        .to_le_bytes()
        .to_vec();
    for [x, y, z] in positions {
        for value in [*x, *y, *z, 0.0, 0.0, 0.0, 1.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes
}

fn decode(objects: &[Object<'_>], payloads: &[(&str, Vec<u8>)]) -> cadmpeg_ir::DecodeResult {
    let mut declarations = String::new();
    let mut data = String::new();
    for (name, kind, properties) in objects {
        write!(declarations, r#"<Object name="{name}" type="{kind}"/>"#).expect("declaration");
        write!(
            data,
            r#"<Object name="{name}"><Properties Count="{}">{}</Properties></Object>"#,
            properties.len(),
            properties.concat()
        )
        .expect("object data");
    }
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="{0}">{declarations}</Objects><ObjectData Count="{0}">{data}</ObjectData></Document>"#,
        objects.len()
    );
    let mut entries = vec![("Document.xml", document.as_bytes())];
    entries.extend(
        payloads
            .iter()
            .map(|(name, bytes)| (*name, bytes.as_slice())),
    );
    FcstdCodec
        .decode(
            &mut Cursor::new(archive_entries(&entries)),
            &DecodeOptions::default(),
        )
        .expect("archive of copies")
}

fn object_id(name: &str) -> String {
    format!("fcstd:native:object#{name}")
}

/// The occurrences that the definition of object `name` places.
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
    let result = decode(
        &[
            (
                "Outer",
                "App::Part",
                vec![
                    group("Group", &["Base", "Array"]),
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
    // Outer turns each point a quarter about z, then moves it by 10 along x.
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
    let result = decode(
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
            // The first placement is the inner array's own.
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

/// A point array of two copies of a base at `base`, with the shape `stored`.
fn point_array(base: [f64; 3], stored: &str) -> cadmpeg_ir::DecodeResult {
    let base = at(base);
    let mut properties = array(POINT_ARRAY, "Base", 2, &at([0.0, 0.0, 0.0]));
    properties.push(shape("Array"));
    decode(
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
        let result = decode(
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
    // The first copy moves by (0, 5, 0) and then by (1, 0, 0): two factors that
    // are not a placement and its inverse. The second moves by (0, 5, 0) alone.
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
        let result = decode(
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
    let result = decode(
        &[
            (
                "Source",
                "App::Part",
                vec![
                    group("Group", &["Base"]),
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
fn a_hidden_array_hides_its_own_occurrence_and_not_its_copies() {
    let origin = at([0.0, 0.0, 0.0]);
    let mut properties = array(ARRAY, "Base", 2, &origin);
    properties.push(placement_list("Array"));
    let gui = r#"<Document SchemaVersion="1"><ViewProviderData Count="1"><ViewProvider name="Array"><Properties Count="1"><Property name="Visibility" type="App::PropertyBool"><Bool value="false"/></Property></Properties></ViewProvider></ViewProviderData><Camera settings=""/></Document>"#;
    let result = decode(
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

/// The side entry of a `PlacementList` of positions and quaternions.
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

/// A document with an array of `count` copies, stored at `list`, of a vertex.
fn patterned(count: usize, numbers: Vec<String>, list: Vec<u8>) -> cadmpeg_ir::DecodeResult {
    let origin = at([0.0, 0.0, 0.0]);
    let mut properties = array(ARRAY, "Base", count, &at([0.0, 0.0, 7.0]));
    properties.push(placement_list("Array"));
    properties.extend(numbers);
    decode(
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
    let code = code.note("").code;
    let losses = &result.report().losses;
    losses
        .iter()
        .filter(|loss| loss.code == code)
        .map(|loss| loss.message.clone())
        .collect()
}

/// The seed is the first copy, and the instances are the others at `indices`.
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
    // The direction points along the negative interval.
    assert!(matches!(pitch, Some(Dimension::Negated(_))));
    assert_eq!(bound(ir, pitch.as_ref()), "IntervalZ.z");
    // The length of an oblique interval is no one number of the array.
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

/// Copies turned about z through (0, 10, 0) by 0, 90, and 180 degrees.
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
    // The axis passes through a point whose coordinates the array binds.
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

/// The arrays of the fixture: `Array` (4 copies at 360), `Array001` (3 linked
/// copies at 360), `Array002` (4 at -360), and `Array003` (4 at 180).
#[test]
fn stored_polar_arrays_divide_their_angle_as_their_copies_stand() {
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(include_bytes!(
                "../../../../corpus/freecad_fcstd/fixtures/polar_arrays.FCStd"
            )),
            &DecodeOptions::default(),
        )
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

    // A span of -360 would read as equal steps, which these copies are not.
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
    // A step of 360 / 3 degrees places the last copy on the first. An Angle of
    // 360 does not give such copies.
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
        // A left-handed quarter turn.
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
