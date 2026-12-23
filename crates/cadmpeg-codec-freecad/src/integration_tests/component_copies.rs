// SPDX-License-Identifier: Apache-2.0
//! `Draft` arrays and mirrored products, decoded as occurrences of the object
//! they copy.

use std::fmt::Write;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::feature::FeatureOperation;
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
