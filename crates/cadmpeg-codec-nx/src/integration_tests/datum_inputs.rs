// SPDX-License-Identifier: Apache-2.0
//! End-to-end contract for the inputs of coordinate systems.

use cadmpeg_ir::design::construction::{
    AnyConstruction, Construction, ConstructionInput, ConstructionKind, InputReference,
    ScalarDimension,
};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::TopoName;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::selection::{DatumPart, PickTarget, Picks};
use cadmpeg_ir::document::Design;
use cadmpeg_test_support::losses::charged_kind;

use crate::loss::NxLossCode;
use crate::test_support::decode_prt;

const CTC_03: &[u8] =
    include_bytes!("../../../../corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt");

fn label(design: &Design, feature: &FeatureId) -> String {
    let feature = design.features.iter().find(|other| other.id == *feature);
    let name = feature.and_then(|feature| feature.name.clone());
    name.expect("a labeled feature")
}

fn entity(design: &Design, name: &TopoName) -> String {
    match name {
        TopoName::Generated {
            feature,
            index: Some(index),
            ..
        } => format!("{} {index}", label(design, feature)),
        TopoName::Bounded { faces, .. } => {
            let mut faces = faces
                .iter()
                .map(|face| entity(design, face))
                .collect::<Vec<_>>();
            faces.sort();
            format!("edge {}", faces.join(" "))
        }
        other => panic!("a generated face or an edge: {other:?}"),
    }
}

fn reference(design: &Design, reference: &InputReference) -> String {
    match reference {
        InputReference::Picks(selection) => {
            let Picks::Named(picks) = &selection.picks else {
                return "unread".to_owned();
            };
            let [pick] = picks.as_slice() else {
                panic!("one pick");
            };
            match &pick.target {
                PickTarget::Entity(name) => entity(design, name),
                PickTarget::Datum { feature, part } => {
                    let label = label(design, feature);
                    match part {
                        Some(DatumPart::Principal(part)) => format!("{label} {part:?}"),
                        None => label,
                        other => panic!("a principal part: {other:?}"),
                    }
                }
                other => panic!("an entity or a datum: {other:?}"),
            }
        }
        InputReference::Built(built) => {
            let inputs = built.view().inputs();
            let kind = match built.as_ref() {
                AnyConstruction::Point(_) => "point",
                AnyConstruction::Direction(_) => "direction",
                other => panic!("a point or a direction: {other:?}"),
            };
            let inputs = inputs.iter().map(|input| input_text(design, input));
            [kind.to_owned()]
                .into_iter()
                .chain(inputs)
                .collect::<Vec<_>>()
                .join(" ")
        }
    }
}

fn input_text(design: &Design, input: &ConstructionInput) -> String {
    let Some(role) = &input.role else {
        return "unread".to_owned();
    };
    let mut text = format!("{:?} {:?}", role.subject, role.relation);
    if let Some(to) = &input.reference {
        text = format!("{text} {}", reference(design, to));
    }
    match &input.value {
        None => {}
        Some(ScalarDimension::Position { .. }) => text.push_str(" position"),
        other => panic!("a position: {other:?}"),
    }
    match input.reversed {
        Some(true) => text.push_str(" reversed"),
        Some(false) => text.push_str(" along"),
        None => {}
    }
    text
}

fn construction_text<K: ConstructionKind>(
    design: &Design,
    construction: &Construction<K>,
) -> String {
    let inputs = construction.inputs.iter();
    let inputs = inputs
        .map(|input| input_text(design, input))
        .collect::<Vec<_>>();
    if inputs.is_empty() {
        "fixed".to_owned()
    } else {
        inputs.join(" | ")
    }
}

/// The label of each `DATUM_CSYS` and `DATUM_PLANE` and its inputs, sorted.
fn datums(design: &Design) -> Vec<String> {
    let text = |feature: &Feature| {
        let label = feature.name.as_deref()?;
        if !matches!(label, "DATUM_CSYS" | "DATUM_PLANE") {
            return None;
        }
        let FeatureOperation::Datum(datum) = &feature.definition.operation else {
            panic!("a datum");
        };
        let inputs = match &datum.element {
            DatumElement::Plane(plane) => construction_text(design, plane),
            DatumElement::Frame(frame) => construction_text(design, frame),
            other => panic!("a plane or a frame: {other:?}"),
        };
        Some(format!("{label}: {inputs}"))
    };
    let mut datums = design.features.iter().filter_map(text).collect::<Vec<_>>();
    datums.sort();
    datums
}

/// A system on a face, with its X axis along an edge and its origin on one.
fn on_body(maker: &str, face: u32, along: [u32; 2], on: [u32; 2]) -> String {
    let edge = |[first, second]: [u32; 2]| format!("edge {maker} {first} {maker} {second}");
    format!(
        "DATUM_CSYS: Whole Coincident {maker} {face} | XAxis Parallel {} | \
         Origin Projection point Whole Coincident {}",
        edge(along),
        edge(on)
    )
}

#[test]
fn ctc_03_states_the_inputs_of_each_datum() {
    let result = decode_prt(CTC_03.to_vec());
    let on_plane = "DATUM_CSYS: Whole Coincident DATUM_PLANE | \
                    Whole Parallel DATUM_PLANE reversed | \
                    XAxis Parallel DATUM_CSYS XAxis along | Origin Projection point"
        .to_owned();
    let base = "DATUM_CSYS: Whole Coincident DATUM_CSYS YzPlane | \
                XAxis Parallel DATUM_CSYS YAxis along | Origin Projection DATUM_CSYS Origin"
        .to_owned();
    let directions = "DATUM_CSYS: Origin Coincident point Whole Coordinates position | \
                      Whole Perpendicular direction | XAxis Parallel direction"
        .to_owned();
    let mut expected = vec![base, directions];
    expected.extend(std::iter::repeat_n("DATUM_PLANE: unread".to_owned(), 2));
    expected.extend([on_plane.clone(), on_plane]);
    expected.extend(std::iter::repeat_n("DATUM_CSYS: fixed".to_owned(), 4));
    let extract = "EXTRACT_FACE";
    expected.extend(std::iter::repeat_n(on_body(extract, 2, [2, 3], [1, 2]), 6));
    expected.extend(std::iter::repeat_n(on_body(extract, 1, [1, 3], [1, 2]), 3));
    expected.extend([
        on_body("EXTRUDE", 200, [190, 200], [130, 200]),
        on_body("EXTRUDE", 200, [190, 200], [130, 200]),
        on_body("EXTRUDE", 280, [270, 280], [120, 280]),
        on_body("EXTRUDE", 140, [140, 150], [120, 140]),
        on_body("EXTRUDE", 240, [240, 250], [120, 240]),
        on_body("EXTRUDE", 240, [230, 240], [120, 240]),
        on_body("EXTRUDE", 240, [230, 240], [120, 300]),
        on_body("EXTRUDE", 280, [240, 280], [280, 290]),
    ]);
    expected.sort();
    assert_eq!(datums(&result.ir().design), expected);
    let losses = &result.report().losses;
    assert_eq!(
        charged_kind(losses, &NxLossCode::FeatureDatumInputUnread.kind()).len(),
        1
    );
}
