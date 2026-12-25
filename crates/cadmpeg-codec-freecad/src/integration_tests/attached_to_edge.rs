// SPDX-License-Identifier: Apache-2.0
//! Datum planes of CC0 recipes that are attached to stored geometry, and
//! copies that each change one stored fact. In `F16h` the plane is normal to
//! the edge from (10, 15, 0) to (10, 15, 10), at half its length. In `F16f`
//! the plane is tangent to a cylinder of radius 10 about Z, at (0, -10, 0).

use std::io::Cursor;
use std::path::Path;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, FrameAxis, InputReference, PostStep, Relation,
    ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{NativeOwner, PickTarget, Picked, Picks};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::feature_of;
use crate::test_support::test_archive::{assert_valid_document, rewrite_entry};
use crate::FcstdCodec;

const EPS: f64 = 1.0e-12;
const UNREAD: &str = "feature.operand-not-transferred";
const VERSIONS: [&str; 3] = ["0.21.2", "1.0.2", "1.1.4"];

/// A turn about an axis: the angle in degrees, and the axis.
type Turn = (f64, [f64; 3]);
const NO_TURN: Turn = (0.0, [0.0, 0.0, 1.0]);
/// The turn that `F16h` stores, which gives the normal -Z.
const DOWN: Turn = (180.0, [0.0, 1.0, 0.0]);

fn recipe(file: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/freecad_fcstd/fixtures/recipes")
        .join(format!("{file}.FCStd"));
    std::fs::read(path).expect("CC0 recipe")
}

fn placement(at: [f64; 3], (degrees, axis): Turn) -> String {
    format!(
        r#"<PropertyPlacement Px="{}" Py="{}" Pz="{}" A="{}" Ox="{}" Oy="{}" Oz="{}"/>"#,
        at[0],
        at[1],
        at[2],
        degrees.to_radians(),
        axis[0],
        axis[1],
        axis[2]
    )
}

fn fraction(value: f64) -> String {
    format!(r#"<Float value="{value}"/>"#)
}

fn support(links: &[(&str, &str)]) -> String {
    let children = links
        .iter()
        .map(|(object, sub)| format!(r#"<Link obj="{object}" sub="{sub}"/>"#))
        .collect::<Vec<_>>()
        .concat();
    format!(
        r#"<LinkSubList count="{}">{children}</LinkSubList>"#,
        links.len()
    )
}

/// `file` with the values of the properties `changes` of its datum plane
/// replaced.
fn changed(file: &str, changes: &[(&str, String)]) -> Vec<u8> {
    rewrite_entry(&recipe(file), "Document.xml", |document| {
        let mut document = String::from_utf8(document.to_vec()).expect("UTF-8 document");
        for (property, value) in changes {
            let object = document
                .rfind(r#"<Object name="DatumPlane""#)
                .expect("stored datum plane");
            let name = format!(r#"<Property name="{property}""#);
            let start = object + document[object..].find(&name).expect("stored property");
            let start = start + document[start..].find('>').expect("property tag") + 1;
            let end = start
                + document[start..]
                    .find("</Property>")
                    .expect("end of property");
            document.replace_range(start..end, value);
        }
        document.into_bytes()
    })
}

struct Decoded {
    ir: CadIr,
    /// The messages of the losses of unread operands of the datum plane.
    refused: Vec<String>,
}

impl Decoded {
    fn of(bytes: Vec<u8>) -> Self {
        let decoded = FcstdCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("recipe decode");
        assert_valid_document(decoded.ir());
        let refused = decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code.local_code() == UNREAD && loss.message.contains("DatumPlane"))
            .map(|loss| loss.message.clone())
            .collect();
        Self {
            ir: decoded.ir().clone(),
            refused,
        }
    }

    fn plane(&self) -> &Construction<kinds::Plane> {
        let feature = feature_of(&self.ir, "DatumPlane");
        let FeatureOperation::Datum(datum) = &feature.definition.operation else {
            panic!("datum feature")
        };
        let DatumElement::Plane(plane) = &datum.element else {
            panic!("datum plane")
        };
        plane
    }

    /// The relation and the sense of each input of the plane.
    fn roles(&self) -> Vec<Option<(Relation, Option<bool>)>> {
        self.plane()
            .inputs
            .iter()
            .map(|input| {
                let role = input.role.as_ref()?;
                assert_eq!(role.subject, Subject::Whole);
                Some((role.relation.clone(), input.reversed))
            })
            .collect()
    }

    /// The value of the parameter that the ratio of `input` names.
    fn ratio(&self, input: &ConstructionInput) -> f64 {
        let Some(ScalarDimension::Ratio(Dimension::Parameter(id))) = &input.value else {
            panic!("ratio of a parameter: {:?}", input.value)
        };
        let parameter = self
            .ir
            .design
            .parameters
            .iter()
            .find(|parameter| &parameter.id == id)
            .expect("ratio parameter");
        assert_eq!(
            parameter.name.as_ref().map(NonBlankString::as_str),
            Some("MapPathParameter")
        );
        let Some(ParameterValue::Number(value)) = &parameter.value else {
            panic!("number parameter")
        };
        value.get()
    }

    /// Asserts that the plane is at `origin` with `normal`.
    #[track_caller]
    fn assert_frame(&self, origin: [f64; 3], normal: [f64; 3]) {
        let resolved = self.plane().resolved.as_ref().expect("resolved plane");
        let at = resolved.origin.get();
        let along = resolved.normal.as_raw();
        for (found, expected) in [at.x, at.y, at.z, along.x, along.y, along.z]
            .into_iter()
            .zip(origin.into_iter().chain(normal))
        {
            assert!((found - expected).abs() < EPS, "{found} for {expected}");
        }
    }

    /// Asserts that the plane is normal to an edge at `ratio` from its start.
    #[track_caller]
    fn assert_normal_to_edge(&self, ratio: f64, against: bool) {
        assert_eq!(
            self.roles(),
            [
                Some((Relation::AtParameter, Some(false))),
                Some((Relation::Perpendicular, Some(against))),
            ],
            "{:?}",
            self.refused
        );
        assert!((self.ratio(&self.plane().inputs[0]) - ratio).abs() < EPS);
        assert_eq!(self.plane().inputs[1].value, None);
        assert!(self.refused.is_empty(), "{:?}", self.refused);
    }

    /// Asserts that `input` picks the element `name` of the feature `owner`.
    #[track_caller]
    fn assert_element(&self, input: &ConstructionInput, owner: &str, name: &str) {
        let [picked] = picks(input) else {
            panic!("one element")
        };
        let PickTarget::Native {
            within: Some(NativeOwner::Feature(feature)),
        } = &picked.target
        else {
            panic!("an element of a feature: {:?}", picked.target)
        };
        assert_eq!(feature, &feature_of(&self.ir, owner).id);
        let Some(NativeNameValue::Text(stored)) = picked.native.as_ref().map(|name| &name.value)
        else {
            panic!("native name")
        };
        assert_eq!(stored.as_str(), name);
    }

    /// Asserts that the plane has no role, for `reason`.
    #[track_caller]
    fn assert_unproven(&self, reason: &str) {
        assert_eq!(self.roles(), [None]);
        assert!(
            self.refused.iter().any(|message| message.contains(reason)),
            "{reason}: {:?}",
            self.refused
        );
    }
}

fn picks(input: &ConstructionInput) -> &[Picked] {
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("picks")
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("named picks")
    };
    picks.as_slice()
}

/// `F16h` with `changes`.
fn edge(changes: &[(&str, String)]) -> Decoded {
    Decoded::of(changed("1.1.4-F16h", changes))
}

/// `F16f` with `changes`.
fn cylinder(changes: &[(&str, String)]) -> Decoded {
    Decoded::of(changed("1.1.4-F16f", changes))
}

#[test]
fn a_plane_normal_to_an_edge_states_its_place_and_direction() {
    for version in VERSIONS {
        let decoded = Decoded::of(recipe(&format!("{version}-F16h")));
        decoded.assert_normal_to_edge(0.5, true);
        decoded.assert_frame([10.0, 15.0, 5.0], [0.0, 0.0, -1.0]);
        let plane = decoded.plane();
        assert!(plane.after.is_empty());
        for input in &plane.inputs {
            decoded.assert_element(input, "Pad", "Edge5");
        }
    }
}

#[test]
fn a_fraction_is_measured_from_the_start_of_the_edge() {
    let decoded = edge(&[
        ("MapPathParameter", fraction(0.25)),
        ("Placement", placement([10.0, 15.0, 2.5], DOWN)),
    ]);
    decoded.assert_normal_to_edge(0.25, true);
}

/// Each curve has a plane at 0.3 and a turned one at 0.6. The edges of the box
/// run with and against its faces.
#[test]
fn a_fraction_is_of_the_parameter_range_from_the_start_of_each_curve() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/freecad_fcstd/fixtures/normal_planes.FCStd");
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(std::fs::read(path).expect("CC0 fixture")),
            &DecodeOptions::default(),
        )
        .expect("fixture decode");
    let ir = decoded.ir();
    assert_valid_document(ir);
    let curves = [
        ("Arc", true),
        ("Ellipse", false),
        ("Parabola", false),
        ("Hyperbola", false),
        ("Spline", false),
    ];
    let planes = curves
        .into_iter()
        .flat_map(|(curve, by_length)| {
            [("Plane", 0.3), ("PlaneTurned", 0.6)]
                .map(|(plane, fraction)| (format!("{curve}{plane}"), by_length, fraction))
        })
        .chain(["AlongPlane", "AgainstPlane"].map(|plane| (plane.to_owned(), true, 0.3)));
    for (name, by_length, fraction) in planes {
        let FeatureOperation::Datum(datum) = &feature_of(ir, &name).definition.operation else {
            panic!("{name}")
        };
        let DatumElement::Plane(plane) = &datum.element else {
            panic!("{name}")
        };
        let [at, normal] = plane.inputs.as_slice() else {
            panic!("{name}: {:?}", plane.inputs)
        };
        let relation = |input: &ConstructionInput| {
            (
                input.role.as_ref().expect("role").relation.clone(),
                input.reversed,
            )
        };
        assert_eq!(relation(at), (Relation::AtParameter, Some(false)), "{name}");
        // The turn is a step after the attachment.
        assert_eq!(relation(normal), (Relation::Perpendicular, Some(true)));
        let id = match &at.value {
            Some(ScalarDimension::Ratio(Dimension::Parameter(id))) if by_length => id,
            Some(ScalarDimension::ParameterRatio(Dimension::Parameter(id))) if !by_length => id,
            value => panic!("{name}: {value:?}"),
        };
        let parameter = ir.design.parameters.iter().find(|row| &row.id == id);
        let Some(ParameterValue::Number(value)) = &parameter.expect("parameter").value else {
            panic!("{name}")
        };
        assert!((value.get() - fraction).abs() < EPS, "{name}");
    }
    let unread = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == UNREAD)
        .map(|loss| &loss.message)
        .collect::<Vec<_>>();
    assert!(unread.is_empty(), "{unread:?}");
}

#[test]
fn a_frame_at_the_fraction_from_the_end_states_no_role() {
    let decoded = edge(&[
        ("MapPathParameter", fraction(0.25)),
        ("Placement", placement([10.0, 15.0, 7.5], DOWN)),
    ]);
    decoded.assert_unproven("its frame is not at MapPathParameter");
    decoded.assert_frame([10.0, 15.0, 7.5], [0.0, 0.0, -1.0]);
}

#[test]
fn a_changed_fraction_alone_states_no_role() {
    let decoded = edge(&[("MapPathParameter", fraction(0.25))]);
    decoded.assert_unproven("its frame is not at MapPathParameter");
    decoded.assert_frame([10.0, 15.0, 5.0], [0.0, 0.0, -1.0]);
}

#[test]
fn a_fraction_outside_the_edge_states_no_role() {
    edge(&[("MapPathParameter", fraction(1.5))]).assert_unproven("not from 0 to 1");
}

#[test]
fn the_stored_normal_gives_the_direction() {
    let decoded = edge(&[("Placement", placement([10.0, 15.0, 5.0], NO_TURN))]);
    decoded.assert_normal_to_edge(0.5, false);
}

#[test]
fn a_normal_across_the_edge_states_no_role() {
    let across = (90.0, [1.0, 0.0, 0.0]);
    let decoded = edge(&[("Placement", placement([10.0, 15.0, 5.0], across))]);
    decoded.assert_unproven("is not along the picked edge");
    decoded.assert_frame([10.0, 15.0, 5.0], [0.0, -1.0, 0.0]);
}

#[test]
fn a_reversed_map_is_a_flip_after_the_attachment() {
    let decoded = edge(&[("MapReversed", r#"<Bool value="true"/>"#.to_owned())]);
    decoded.assert_normal_to_edge(0.5, false);
    assert_eq!(
        decoded.plane().after,
        [PostStep::Flip(Dimension::Literal(true))]
    );
}

#[test]
fn an_offset_is_a_step_after_the_attachment() {
    let offset = || ("AttachmentOffset", placement([0.0, 0.0, 1.0], NO_TURN));
    let decoded = edge(&[offset(), ("Placement", placement([10.0, 15.0, 4.0], DOWN))]);
    decoded.assert_normal_to_edge(0.5, true);
    assert!(matches!(
        decoded.plane().after[..],
        [PostStep::Translate {
            axis: FrameAxis::Z,
            ..
        }]
    ));
    edge(&[offset()]).assert_unproven("its frame is not at MapPathParameter");
}

#[test]
fn a_frame_within_the_document_tolerance_agrees() {
    let at = |z| edge(&[("Placement", placement([10.0, 15.0, z], DOWN))]);
    at(5.000_000_5).assert_normal_to_edge(0.5, true);
    at(5.000_01).assert_unproven("its frame is not at MapPathParameter");
}

#[test]
fn an_edge_that_is_not_stored_states_no_role() {
    let decoded = Decoded::of(changed(
        "0.21.2-F16h",
        &[("Support", support(&[("Pad", "Edge99")]))],
    ));
    decoded.assert_unproven("no stored edge of that name");
}

#[test]
fn a_second_reference_of_a_normal_plane_states_no_role() {
    let decoded = edge(&[(
        "AttachmentSupport",
        support(&[("Pad", "Edge5"), ("Pad", "Vertex1")]),
    )]);
    decoded.assert_unproven("its references are not one edge");
}

#[test]
fn a_plane_normal_to_a_circle_is_at_its_fraction_of_the_turn() {
    // A quarter of the turn is at +Y, where the circle runs towards -X.
    let decoded = cylinder(&[
        ("MapMode", r#"<Integer value="7"/>"#.to_owned()),
        ("MapPathParameter", fraction(0.25)),
        ("AttachmentSupport", support(&[("Pad", "Edge2")])),
        (
            "Placement",
            placement([0.0, 10.0, 0.0], (-90.0, [0.0, 1.0, 0.0])),
        ),
    ]);
    decoded.assert_normal_to_edge(0.25, false);
}

#[test]
fn a_tangent_plane_states_its_face_and_its_vertex() {
    for (version, owner) in VERSIONS
        .into_iter()
        .zip(["SketchDatumPoint", "Sketch001", "Sketch001"])
    {
        let decoded = Decoded::of(recipe(&format!("{version}-F16f")));
        assert_eq!(
            decoded.roles(),
            [
                Some((Relation::Tangent, Some(false))),
                Some((Relation::Coincident, None)),
            ],
            "{version}: {:?}",
            decoded.refused
        );
        decoded.assert_frame([0.0, -10.0, 0.0], [0.0, -1.0, 0.0]);
        decoded.assert_element(&decoded.plane().inputs[0], "Pad", "Face1");
        // The owner of the vertex comes after the plane in the Body. It has
        // its own geometry, so the pick needs no state that holds it.
        decoded.assert_element(&decoded.plane().inputs[1], owner, "Vertex1");
        assert!(
            decoded.refused.is_empty(),
            "{version}: {:?}",
            decoded.refused
        );
    }
}

#[test]
fn a_tangent_plane_with_its_normal_inwards_is_reversed() {
    let inwards = (-90.0, [1.0, 0.0, 0.0]);
    let decoded = cylinder(&[("Placement", placement([0.0, -10.0, 0.0], inwards))]);
    assert_eq!(
        decoded.roles(),
        [
            Some((Relation::Tangent, Some(true))),
            Some((Relation::Coincident, None)),
        ]
    );
}

#[test]
fn a_tangent_frame_that_misses_its_references_states_no_role() {
    let outwards = (90.0, [1.0, 0.0, 0.0]);
    cylinder(&[("Placement", placement([0.0, -10.0, 1.0], outwards))])
        .assert_unproven("its frame is not at the picked vertex");
    cylinder(&[("Placement", placement([0.0, -10.0, 0.0], NO_TURN))])
        .assert_unproven("its frame is not tangent to the picked face");
}
