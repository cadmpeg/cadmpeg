// SPDX-License-Identifier: Apache-2.0
//! Distance joints between elements of the decoded shapes of an authored
//! assembly, restated in the form the assembly solver gives them.

use cadmpeg_ir::design::construction::{FrameAxis, InputReference};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::shared::{Alignment, Joint, JointConnector, JointKind, JointMotion};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{PickContext, Picks, StepRef};

use super::*;
use crate::loss::FreecadLossCode;
use crate::test_support::test_archive::rewrite_entry;

const PRODUCT_ASSEMBLY: &[u8] =
    include_bytes!("../../../../corpus/freecad_fcstd/fixtures/product_assembly.FCStd");

/// The authored assembly with its joint changed to a Distance joint of
/// distance `distance` between the references `first` and `second`, each the
/// `XLink` element of the reference. The joint detaches its first connector,
/// whose pick names the occurrence and no element.
fn distance_joint(first: &str, second: &str, distance: f64) -> Vec<u8> {
    rewrite_entry(PRODUCT_ASSEMBLY, "Document.xml", |data| {
        let text = std::str::from_utf8(data).expect("Document.xml is UTF-8");
        let start = text
            .find("<Object name=\"RevoluteJoint\">")
            .expect("joint record");
        let end = start + text[start..].find("</Object>").expect("joint end");
        let mut joint = text[start..end]
            .replacen(
                "<Enum value=\"Revolute\"/>",
                "<Enum value=\"Distance\"/>",
                1,
            )
            .replacen("Properties Count=\"19\"", "Properties Count=\"20\"", 1);
        for (index, reference) in [("1", first), ("2", second)] {
            let property = format!("<Property name=\"Reference{index}\"");
            let at = joint.find(&property).expect("reference property");
            let open = at + joint[at..].find("<XLink").expect("reference link");
            let close = open + joint[open..].find("</XLink>").expect("link end") + "</XLink>".len();
            joint.replace_range(open..close, reference);
        }
        let at = joint
            .find("<Property name=\"Reference1\"")
            .expect("reference property");
        joint.insert_str(
            at,
            &format!(
                "<Property name=\"Distance\" type=\"App::PropertyLength\">\
                 <Float value=\"{distance}\"/></Property>"
            ),
        );
        format!("{}{joint}{}", &text[..start], &text[end..]).into_bytes()
    })
}

fn link(object: &str, sub: &str) -> String {
    format!("<XLink file=\"\" name=\"{object}\" sub=\"{sub}\"/>")
}

struct Decoded {
    joint: Joint,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

fn decode(first: &str, second: &str, distance: f64) -> Decoded {
    decode_archive(distance_joint(first, second, distance))
}

fn decode_archive(archive: Vec<u8>) -> Decoded {
    decode_joint(archive, "RevoluteJoint")
}

/// The joint feature of object `name` in `archive`.
fn decode_joint(archive: Vec<u8>, name: &str) -> Decoded {
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(archive), &DecodeOptions::default())
        .unwrap();
    assert_valid_document(decoded.ir());
    let joint = decoded
        .ir()
        .design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            FeatureOperation::Joint(joint) if crate::test_support::of_object(feature, name) => {
                Some(joint.as_ref().clone())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{:?}", decoded.report().losses));
    Decoded {
        joint,
        losses: decoded.report().losses.clone(),
    }
}

/// The shape of connector `connector`, the element its pick names, and the
/// last occurrence of the pick's path.
fn connector(connector: &JointConnector) -> (&'static str, Option<String>, Option<String>) {
    let (shape, inputs) = match connector {
        JointConnector::Frame(construction) => ("frame", &construction.inputs),
        JointConnector::Plane(construction) => ("plane", &construction.inputs),
        JointConnector::Axis(construction) => ("axis", &construction.inputs),
        JointConnector::Direction(construction) => ("direction", &construction.inputs),
        JointConnector::Point(construction) => ("point", &construction.inputs),
        JointConnector::Entity(selection) => panic!("{selection:?}"),
    };
    let [input] = inputs.as_slice() else {
        panic!("{inputs:?}");
    };
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("{input:?}");
    };
    let Picks::Named(members) = &selection.picks else {
        panic!("{selection:?}");
    };
    let [pick] = members.as_slice() else {
        panic!("{members:?}");
    };
    let element = pick.native.as_ref().map(|name| match &name.value {
        NativeNameValue::Text(text) => text.as_str().to_owned(),
        other => panic!("{other:?}"),
    });
    let occurrence = match &pick.context {
        Some(PickContext::Occurrence(path)) => path.0.last().map(|step| match &step.occurrence {
            StepRef::Occurrence(id) => id.as_str().to_owned(),
            StepRef::Native(name) => panic!("{name:?}"),
        }),
        None => None,
        Some(other) => panic!("{other:?}"),
    };
    (shape, element, occurrence)
}

fn instance(name: &str) -> String {
    format!("fcstd:model:occurrence#{name}:instance")
}

fn length(dimension: Option<&Dimension<cadmpeg_ir::scalar::Length>>) -> Option<f64> {
    match dimension {
        Some(Dimension::Literal(length)) => Some(length.get()),
        _ => None,
    }
}

fn native(joint: &Joint, name: &str) -> Option<NativeOption> {
    joint
        .native_options
        .iter()
        .find(|(key, _)| key.as_str() == format!("fcstd:{name}"))
        .map(|(_, option)| option.clone())
}

fn charged(decoded: &Decoded, code: FreecadLossCode) -> bool {
    let code = code.note("").code;
    decoded.losses.iter().any(|loss| loss.code == code)
}

#[test]
fn two_planar_faces_are_a_planar_joint_offset_by_the_distance() {
    let decoded = decode(
        &link("BracketOccurrence", "Face1"),
        &link("PinOccurrence", "Face2"),
        4.0,
    );
    let JointKind::Motion {
        motion: JointMotion::Planar { axis: FrameAxis::Z },
        offset,
        ..
    } = &decoded.joint.kind
    else {
        panic!("{:?}", decoded.joint.kind);
    };
    assert_eq!(length(offset.z.as_ref()), Some(4.0));
    assert_eq!(decoded.joint.alignment, Some(Alignment::Nearest));
    assert_eq!(
        decoded.joint.connectors.each_ref().map(connector),
        [
            ("frame", None, Some(instance("BracketOccurrence"))),
            (
                "frame",
                Some("Face2".to_owned()),
                Some(instance("PinOccurrence"))
            ),
        ]
    );
    assert_eq!(native(&decoded.joint, "Distance"), None);
}

#[test]
fn a_line_and_a_circle_hold_parallel_axes_apart_by_the_distance_and_radius() {
    // The pin's first edge is a circle of radius 3.
    let decoded = decode(
        &link("BracketOccurrence", "Edge1"),
        &link("PinOccurrence", "Edge1"),
        2.0,
    );
    let JointKind::Distance { distance, .. } = &decoded.joint.kind else {
        panic!("{:?}", decoded.joint.kind);
    };
    assert_eq!(length(distance.as_ref()), Some(5.0));
    assert_eq!(decoded.joint.alignment, Some(Alignment::Nearest));
    assert_eq!(
        decoded.joint.connectors.each_ref().map(connector),
        [
            ("axis", None, Some(instance("BracketOccurrence"))),
            (
                "axis",
                Some("Edge1".to_owned()),
                Some(instance("PinOccurrence"))
            ),
        ]
    );
    assert_eq!(
        native(&decoded.joint, "parallelAxes"),
        Some(NativeOption::Bool(Dimension::Literal(true)))
    );
}

#[test]
fn a_cylinder_and_a_plane_put_the_plane_first_and_keep_the_axis_in_it() {
    // The pin's first face is a cylinder of radius 3. The swap exchanges the
    // references; the first slot stays detached.
    let decoded = decode(
        &link("PinOccurrence", "Face1"),
        &link("BracketOccurrence", "Face1"),
        1.0,
    );
    let JointKind::Coincident { offset } = &decoded.joint.kind else {
        panic!("{:?}", decoded.joint.kind);
    };
    assert_eq!(length(offset.as_ref()), Some(4.0));
    assert_eq!(
        decoded.joint.connectors.each_ref().map(connector),
        [
            ("plane", None, Some(instance("BracketOccurrence"))),
            (
                "axis",
                Some("Face1".to_owned()),
                Some(instance("PinOccurrence"))
            ),
        ]
    );
}

#[test]
fn two_vertices_at_no_distance_coincide() {
    let decoded = decode(
        &link("BracketOccurrence", "Vertex1"),
        &link("PinOccurrence", "Vertex1"),
        0.0,
    );
    assert_eq!(decoded.joint.kind, JointKind::Coincident { offset: None });
    assert_eq!(
        decoded
            .joint
            .connectors
            .each_ref()
            .map(|item| connector(item).0),
        ["point", "point"]
    );
}

#[test]
fn an_axis_separation_below_the_radius_is_its_magnitude() {
    // The pin's first edge is a circle of radius 3; the solver squares the
    // separation of the axes.
    let decoded = decode(
        &link("BracketOccurrence", "Edge1"),
        &link("PinOccurrence", "Edge1"),
        -5.0,
    );
    let JointKind::Distance { distance, .. } = &decoded.joint.kind else {
        panic!("{:?}", decoded.joint.kind);
    };
    assert_eq!(length(distance.as_ref()), Some(2.0));
    assert_eq!(native(&decoded.joint, "Distance"), None);
    // The stored signed distance differs from the stated one: it is a
    // source setting.
    assert!(matches!(
        decoded
            .joint
            .source_settings
            .iter()
            .find(|(key, _)| key.as_str() == "fcstd:Distance")
            .map(|(_, option)| option),
        Some(NativeOption::Length(Dimension::Literal(length))) if length.get() == -5.0
    ));
    assert!(!charged(
        &decoded,
        FreecadLossCode::FeatureJointDistanceUnsatisfiable
    ));
}

#[test]
fn a_swapped_attached_slot_takes_the_frame_of_its_own_offset() {
    // The joint stores the first reference's frame (20, 6, 3) built with
    // offset +0.5 along z; the swap moves that reference to the attached
    // second slot, whose offset is -0.5 along z.
    let decoded = decode(
        &link("PinOccurrence", "Face1"),
        &link("BracketOccurrence", "Face1"),
        1.0,
    );
    let JointConnector::Axis(second) = &decoded.joint.connectors[1] else {
        panic!("{:?}", decoded.joint.connectors[1]);
    };
    let origin = second.resolved.as_ref().unwrap().origin.get();
    assert_eq!([origin.x, origin.y, origin.z], [20.0, 6.0, 2.0]);
}

#[test]
fn an_element_of_another_document_stays_native() {
    let decoded = decode(
        "<XLink file=\"Other.FCStd\" name=\"Part\" sub=\"Face1\"/>",
        &link("PinOccurrence", "Face2"),
        3.0,
    );
    assert_eq!(
        decoded.joint.kind,
        JointKind::Distance {
            distance: None,
            limits: None
        }
    );
    assert!(matches!(
        native(&decoded.joint, "Distance"),
        Some(NativeOption::Length(Dimension::Literal(length))) if length.get() == 3.0
    ));
    assert!(charged(
        &decoded,
        FreecadLossCode::FeatureJointDistanceUnresolved
    ));
}

/// Assemblies of two linked files, each with one Distance joint between the
/// end face of a pad and a face of a revolution, and the distance it stores.
const LINKED: [(&[u8], f64); 5] = [
    (
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/recipes/1.0.2-A02a.FCStd"),
        0.0,
    ),
    (
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/recipes/1.0.2-A02b.FCStd"),
        5.0,
    ),
    (
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/recipes/1.1.4-A02a.FCStd"),
        0.0,
    ),
    (LINKED_APART, 5.0),
    (
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/recipes/1.1.4-A03b.FCStd"),
        5.0,
    ),
];

const LINKED_APART: &[u8] =
    include_bytes!("../../../../corpus/freecad_fcstd/fixtures/recipes/1.1.4-A02b.FCStd");

/// [`LINKED_APART`] with each `from` of its document replaced by `to`.
fn linked_with(from: &str, to: &str) -> Decoded {
    let archive = rewrite_entry(LINKED_APART, "Document.xml", |data| {
        let text = std::str::from_utf8(data).expect("Document.xml is UTF-8");
        assert!(text.contains(from), "{from}");
        text.replace(from, to).into_bytes()
    });
    decode_joint(archive, "Joint")
}

fn assert_unresolved(decoded: &Decoded, stored: f64, reason: &str) {
    assert_eq!(
        decoded.joint.kind,
        JointKind::Distance {
            distance: None,
            limits: None
        }
    );
    assert!(matches!(
        native(&decoded.joint, "Distance"),
        Some(NativeOption::Length(Dimension::Literal(length))) if length.get() == stored
    ));
    let code = FreecadLossCode::FeatureJointDistanceUnresolved
        .note("")
        .code;
    assert!(
        decoded
            .losses
            .iter()
            .any(|loss| loss.code == code && loss.message.contains(reason)),
        "{:?}",
        decoded.losses
    );
    assert!(!charged(
        decoded,
        FreecadLossCode::FeatureJointDistanceFormAssumed
    ));
}

#[test]
fn an_extrusion_end_in_another_file_makes_a_planar_joint() {
    for (archive, distance) in LINKED {
        let decoded = decode_joint(archive.to_vec(), "Joint");
        let JointKind::Motion {
            motion: JointMotion::Planar { axis: FrameAxis::Z },
            offset,
            ..
        } = &decoded.joint.kind
        else {
            panic!("{:?}", decoded.joint.kind);
        };
        assert_eq!(length(offset.z.as_ref()), Some(distance));
        assert_eq!(decoded.joint.alignment, Some(Alignment::Nearest));
        assert_eq!(
            decoded.joint.connectors.each_ref().map(connector),
            [
                ("frame", None, Some(instance("P01a"))),
                ("frame", None, Some(instance("P02a"))),
            ]
        );
        assert_eq!(native(&decoded.joint, "Distance"), None);
        assert!(charged(
            &decoded,
            FreecadLossCode::FeatureJointDistanceFormAssumed
        ));
        assert!(!charged(
            &decoded,
            FreecadLossCode::FeatureJointDistanceUnresolved
        ));
    }
}

#[test]
fn a_side_face_in_another_file_across_a_plane_is_a_cylinder() {
    for archive in [
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/recipes/1.0.2-A06a.FCStd")
            .as_slice(),
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/recipes/1.1.4-A06b.FCStd"),
    ] {
        let decoded = decode_joint(archive.to_vec(), "Joint");
        let JointKind::Coincident { offset } = &decoded.joint.kind else {
            panic!("{:?}", decoded.joint.kind);
        };
        // The distance is zero and the cylinder has radius 2.5.
        let offset = length(offset.as_ref()).expect("literal offset");
        assert!((offset - 2.5).abs() < 1e-9, "{offset}");
        assert_eq!(
            decoded.joint.connectors.each_ref().map(connector),
            [
                ("plane", None, Some(instance("P01a"))),
                ("axis", None, Some(instance("P16a"))),
            ]
        );
        // The stated offset holds the radius, so the stored distance stays a
        // source setting.
        assert!(decoded
            .joint
            .source_settings
            .iter()
            .any(|(key, _)| key.as_str() == "fcstd:Distance"));
        assert_eq!(native(&decoded.joint, "Distance"), None);
        assert!(charged(
            &decoded,
            FreecadLossCode::FeatureJointDistanceFormAssumed
        ));
        assert!(!charged(
            &decoded,
            FreecadLossCode::FeatureJointDistanceUnresolved
        ));
    }
}

#[test]
fn a_face_across_a_plane_with_no_operation_in_its_name_stays_native() {
    // A sphere of the same radius fits as the cylinder does.
    let archive =
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/recipes/1.0.2-A06b.FCStd");
    let decoded = decode_joint(archive.to_vec(), "Joint");
    assert_unresolved(&decoded, 0.0, "fit more than one form");
}

#[test]
fn a_distance_the_saved_positions_contradict_stays_native() {
    let stored = |distance: &str| {
        linked_with(
            "<Float value=\"5.0000000000000000\"/>",
            &format!("<Float value=\"{distance}.0000000000000000\"/>"),
        )
    };
    assert_unresolved(
        &stored("6"),
        6.0,
        "no form that its element types allow holds",
    );
    // A sphere of radius 1 beside the plane fits the gap of 5 mm.
    assert_unresolved(&stored("4"), 4.0, "fit more than one form");
}

#[test]
fn unnamed_faces_beside_each_other_in_other_files_stay_native() {
    // Two cylinders whose radii add up to the gap between the axes fit the
    // saved positions as two planes do.
    let decoded = linked_with(" shadow=\"Pad.;#14:1;:G0;XTR;:Hdf7:8,F.Face6\"", "");
    assert_unresolved(&decoded, 5.0, "fit more than one form");
}

fn driven_distance() -> Vec<u8> {
    let archive = distance_joint(
        "<XLink file=\"Other.FCStd\" name=\"Part\" sub=\"Face1\"/>",
        &link("PinOccurrence", "Face2"),
        3.0,
    );
    rewrite_entry(&archive, "Document.xml", |data| {
        let text = std::str::from_utf8(data).expect("Document.xml is UTF-8");
        let start = text
            .find("<Object name=\"RevoluteJoint\">")
            .expect("joint record");
        let open = start
            + text[start..]
                .find("<ExpressionEngine count=\"0\">")
                .expect("expression engine");
        let close = open
            + text[open..]
                .find("</ExpressionEngine>")
                .expect("expression engine end");
        format!(
            "{}<ExpressionEngine count=\"1\"><Expression path=\"Distance\" \
             expression=\"1 mm + 2 mm\"/>{}",
            &text[..open],
            &text[close..]
        )
        .into_bytes()
    })
}

#[test]
fn a_driven_distance_that_stays_native_is_its_parameter() {
    let decoded = decode_archive(driven_distance());
    assert_eq!(
        decoded.joint.kind,
        JointKind::Distance {
            distance: None,
            limits: None
        }
    );
    assert!(
        matches!(
            native(&decoded.joint, "Distance"),
            Some(NativeOption::Length(Dimension::Parameter(id)))
                if id.as_str() == "fcstd:design:parameter#RevoluteJoint:Distance"
        ),
        "{:?}",
        decoded.joint.native_options
    );
    assert!(charged(
        &decoded,
        FreecadLossCode::FeatureJointDistanceUnresolved
    ));
    assert!(!charged(
        &decoded,
        FreecadLossCode::FeatureJointValueUnbound
    ));
}

#[test]
fn demand_keeps_current_shapes_and_driven_joints_in_usda() {
    use cadmpeg_core::decode::{DecodeDemand, NativeDemand, Product};
    use cadmpeg_ir::codec::write::target::TargetRequest;
    use cadmpeg_ir::design::parameter::ParameterOwner;
    use cadmpeg_ir::CadIr;

    let history = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/design_history.FCStd");
    let styled = rewrite_entry(history, "GuiDocument.xml", |_| {
        br#"<Document SchemaVersion="1">
    <ViewProviderData Count="1"><ViewProvider name="Pad"><Properties Count="5">
    <Property name="LineColor" type="App::PropertyColor"><PropertyColor value="3424269311"/></Property>
    <Property name="LineWidth" type="App::PropertyFloatConstraint"><Float value="3"/></Property>
    <Property name="PointColor" type="App::PropertyColor"><PropertyColor value="65535"/></Property>
    <Property name="LineColorArray" type="App::PropertyColorList"><ColorList file="style.bin"/></Property>
    <Property name="DiffuseColor" type="App::PropertyColorList"><ColorList file="faces.bin"/></Property>
    </Properties></ViewProvider></ViewProviderData><Camera settings=""/></Document>"#.to_vec()
    });
    let styled = rewrite_entry(&styled, "style.bin", |_| vec![1, 0, 0, 0, 0, 255, 0, 0]);
    let styled = rewrite_entry(&styled, "faces.bin", |_| vec![1, 0, 0, 0, 0, 0, 255, 0]);
    // A face reused at another placement has its own color index.
    let indexed = rewrite_entry(&styled, "faces.bin", |_| {
        let mut colors = 6_u32.to_le_bytes().to_vec();
        colors.extend((0_u32..6).flat_map(u32::to_le_bytes));
        colors
    });
    let assembly = driven_distance();
    let usd = |ir: &CadIr| {
        let plan = cadmpeg_codec_usd::UsdCodec
            .plan(EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("usda-1.0")))
            .unwrap();
        let mut bytes = Vec::new();
        plan.write_to(&mut bytes).unwrap();
        bytes
    };
    let joints = |ir: &CadIr| {
        ir.design
            .features
            .iter()
            .filter(|feature| matches!(feature.definition.operation, FeatureOperation::Joint(_)))
            .cloned()
            .collect::<Vec<_>>()
    };
    let joint_parameters = |ir: &CadIr| {
        let joints = joints(ir);
        ir.design
            .parameters
            .iter()
            .filter(|parameter| {
                matches!(&parameter.owner,
            Some(ParameterOwner::Feature(owner)) if joints.iter().any(|joint| &joint.id == owner))
            })
            .cloned()
            .collect::<Vec<_>>()
    };
    for (bytes, states) in [
        (history.as_slice(), true),
        (styled.as_slice(), true),
        (indexed.as_slice(), true),
        (assembly.as_slice(), false),
    ] {
        let decode = |demand| {
            FcstdCodec
                .decode(
                    &mut Cursor::new(bytes),
                    &DecodeOptions {
                        demand,
                        ..DecodeOptions::default()
                    },
                )
                .unwrap()
        };
        let all = DecodeDemand::everything();
        let full = decode(all);
        let original = full.ir();
        assert!(original.omitted().is_empty());
        assert_eq!(!original.design.evaluations.is_empty(), states);
        if bytes == indexed {
            assert!(original
                .model
                .appearances
                .iter()
                .any(|appearance| appearance.id.as_str() == "fcstd:appearance:face#Pad:6"));
        }
        if bytes == styled {
            assert!(original
                .model
                .appearances
                .iter()
                .any(|appearance| appearance.id.as_str() == "fcstd:appearance:edge#Pad:1"));
        }
        if !states {
            assert!(!joints(original).is_empty());
            assert!(!joint_parameters(original).is_empty());
        }
        let expected = usd(original);
        let no_history = all.without(Product::ModelingHistory);
        for demand in [
            all.without(Product::StoredStates),
            no_history,
            no_history.with_native(NativeDemand::None),
            all.with_native(NativeDemand::None),
        ] {
            let result = decode(demand);
            let ir = result.ir();
            let validation =
                cadmpeg_ir::validate_neutral_with_source_fidelity(ir, result.source_fidelity())
                    .unwrap();
            assert!(validation.is_ok(), "{demand:?} {:#?}", validation.findings);
            assert_eq!(ir.geometry, original.geometry);
            // A binding that names a stored state needs that state: a decode
            // that does not deliver the states carries no such binding.
            let mut expected_model = original.model.clone();
            if !demand.wants(Product::StoredStates) {
                expected_model
                    .appearance_bindings
                    .retain(|binding| binding.target.state.is_none());
            }
            assert_eq!(ir.model, expected_model);
            assert_eq!(joints(ir), joints(original));
            assert_eq!(joint_parameters(ir), joint_parameters(original));
            assert_eq!(
                ir.omitted().contains(Product::StoredStates),
                states && !demand.wants(Product::StoredStates)
            );
            assert_eq!(
                ir.omitted().contains(Product::ModelingHistory),
                !demand.wants(Product::ModelingHistory)
            );
            if !demand.wants(Product::StoredStates) {
                assert!(ir.design.evaluations.is_empty());
            }
            if !demand.wants(Product::ModelingHistory) {
                assert!(ir.design.sketches.is_empty());
            }
            if !demand.wants_native("fcstd") {
                let arenas = ir.native.namespace_any("fcstd").unwrap().arenas();
                assert!(!arenas.contains_key("entries"));
                assert!(!arenas.contains_key("logical_ledger"));
            }
            if demand.wants(Product::StoredStates) {
                assert_eq!(result.report().losses, full.report().losses);
            }
            for loss in &result.report().losses {
                assert!(
                    loss.code.local_code() == "demand.not-delivered"
                        || full.report().losses.contains(loss),
                    "{demand:?} {loss:?}"
                );
            }
            assert!(usd(ir) == expected, "{demand:?}");
        }
    }
}
