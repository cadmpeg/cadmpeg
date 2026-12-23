// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design_v11::body::tests::{group, names, scope, Document, SCOPE, STREAM};
use crate::design_v11::parameters::OwnerPlace;
use crate::records::feature::rib::DesignRibCurve;
use crate::records::feature::scope::DesignScopePayload;
use crate::records::identity::Located;
use crate::test_support::real;
use cadmpeg_ir::design::expr::{Expression, Neutral};
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::selection::Picks;

/// `document` with a parameter of `role` and `quantity` that owner record
/// `record` holds.
fn placed(
    mut document: Document,
    role: &str,
    quantity: Quantity,
    record: u32,
    value: f64,
) -> Document {
    document = document.parameter(
        role,
        ValueKind::Quantity(quantity),
        ParameterValue::Number(real(value)),
    );
    let ordinal = document.parameters.len() - 1;
    let native = format!("{STREAM}:design-parameter#{ordinal}");
    document.parameters[ordinal].native_ref = cadmpeg_ir::native::native_record_id(native.clone());
    document.places.insert(
        native,
        OwnerPlace {
            list: (STREAM.to_owned(), SCOPE),
            ordinal: u32::try_from(ordinal).unwrap(),
            owner_index: record,
            evaluated: real(value),
        },
    );
    document
}

fn at<T>(value: T) -> Located<T> {
    Located { value, offset: 0 }
}

fn stored() -> DesignRibOperation {
    DesignRibOperation {
        curves: vec![DesignRibCurve {
            curve: at(99),
            flag: at(true),
        }],
        profile_groups: vec![at(100)],
        flipped: at(false),
        symmetric: at(true),
        wall_controls: [at(false), at(false), at(false)],
        extended: None,
        depth_owner: None,
        draft_owner: at(121),
        fillet_owner: at(122),
        thickness_owner: at(120),
        body_group: at(110),
    }
}

fn document(payload: DesignScopePayload, depth: f64, fillet: f64) -> Document {
    Document::new([scope(payload)])
        .groups([
            group(0, 100, &[101], DesignOperandRole::ROLE_0X21),
            group(2, 110, &[111], DesignOperandRole::BODIES_A),
        ])
        .owners([(120, 0.2), (121, 0.0), (122, fillet), (123, depth)])
}

fn length(mm: f64) -> Dimension<Length> {
    Dimension::Literal(Length::new(mm).unwrap())
}

fn positive_length(mm: f64) -> Dimension<PositiveLength> {
    Dimension::Literal(PositiveLength::new(mm).unwrap())
}

#[test]
fn a_symmetric_rib_grows_in_its_plane_to_the_next_material() {
    let stated = document(DesignScopePayload::Rib(Some(stored())), 0.0, 0.0).stated();
    assert!(stated.complete());
    let FeatureOperation::Rib(rib) = &stated.operation else {
        panic!("expected a rib")
    };
    assert_eq!(names(&rib.profile), [101]);
    assert_eq!(
        rib.thickness,
        Some(Thickness::Symmetric(positive_length(2.0)))
    );
    assert_eq!(rib.growth, Some(RibGrowth::InPlane));
    assert_eq!(rib.flipped, Some(Dimension::Literal(false)));
    assert_eq!(rib.extent, Some(Limit::Next));
    assert_eq!(rib.draft, None);
    assert_eq!(rib.root_fillet, None);
    assert_eq!(
        rib.native_options
            .get(&cadmpeg_ir::codec_name!("f3d:draft_angle")),
        None
    );
    assert_eq!(
        rib.native_options
            .get(&cadmpeg_ir::codec_name!("f3d:root_fillet_radius")),
        None
    );
    assert!(!stated.noted(F3dLossCode::FeatureRibWallFinishNative));
    assert_eq!(rib.extend_profile, None);
    let Some(Boolean::Apply {
        op: BooleanOp::Join,
        targets: Some(Targets::Selected(targets)),
    }) = &rib.boolean
    else {
        panic!("expected a join")
    };
    assert_eq!(names(targets), [111]);
}

#[test]
fn a_one_side_rib_by_a_depth_states_no_side() {
    let one_side = DesignRibOperation {
        flipped: at(true),
        symmetric: at(false),
        depth_owner: Some(at(123)),
        ..stored()
    };
    let stated = document(DesignScopePayload::Rib(Some(one_side)), 0.5, 0.1).stated();
    assert!(stated.lost("the side of the wall"));
    let FeatureOperation::Rib(rib) = &stated.operation else {
        panic!("expected a rib")
    };
    assert_eq!(
        rib.thickness,
        Some(Thickness::OneSide {
            value: Some(positive_length(2.0)),
            side: None,
        })
    );
    assert_eq!(rib.flipped, Some(Dimension::Literal(true)));
    assert_eq!(rib.extent, Some(Limit::Amount(length(5.0))));
    assert_eq!(rib.root_fillet, None);
    assert_eq!(
        rib.native_options
            .get(&cadmpeg_ir::codec_name!("f3d:root_fillet_radius")),
        Some(&NativeOption::Length(length(1.0)))
    );
}

#[test]
fn a_parameter_of_its_role_states_the_thickness_and_another_role_leaves_it_unstated() {
    let payload = || DesignScopePayload::Rib(Some(stored()));
    let stated = placed(
        document(payload(), 0.0, 0.0),
        "Thickness",
        Quantity::LENGTH,
        120,
        2.0,
    )
    .stated();
    let FeatureOperation::Rib(rib) = &stated.operation else {
        panic!("expected a rib")
    };
    assert!(matches!(
        rib.thickness,
        Some(Thickness::Symmetric(Dimension::Parameter(_)))
    ));
    let stated = placed(
        document(payload(), 0.0, 0.0),
        "FilletRadius",
        Quantity::LENGTH,
        120,
        2.0,
    )
    .stated();
    assert!(stated.lost("the thickness"));
    let FeatureOperation::Rib(rib) = &stated.operation else {
        panic!("expected a rib")
    };
    assert_eq!(rib.thickness, None);
}

#[test]
fn a_group_of_another_role_leaves_the_curves_and_the_body_unread() {
    let stated = Document::new([scope(DesignScopePayload::Rib(Some(stored())))])
        .groups([
            group(0, 100, &[101], DesignOperandRole::BODIES_A),
            group(2, 110, &[111], DesignOperandRole::ROLE_0X21),
        ])
        .owners([(120, 0.2), (121, 0.0), (122, 0.0)])
        .stated();
    assert!(stated.lost("the curves of the wall"));
    assert!(stated.lost("the body that the wall joins"));
    let FeatureOperation::Rib(rib) = &stated.operation else {
        panic!("expected a rib")
    };
    assert!(matches!(rib.profile.picks, Picks::Unread));
}

#[test]
fn a_nonzero_root_fillet_is_unstated() {
    let stated = document(DesignScopePayload::Rib(Some(stored())), 0.0, 0.1).stated();
    assert!(stated.lost("the root fillet"));
    let stated = document(DesignScopePayload::Rib(Some(stored())), 0.0, 0.0).stated();
    assert!(!stated.lost("the root fillet"));
}

/// A Rib whose draft-angle and root-fillet owners store `draft` and
/// `fillet`, where `None` leaves the owner out.
fn finished(draft: Option<f64>, fillet: Option<f64>) -> Document {
    let owners = [(120, Some(0.2)), (121, draft), (122, fillet)]
        .into_iter()
        .filter_map(|(record, value)| Some((record, value?)));
    Document::new([scope(DesignScopePayload::Rib(Some(stored())))])
        .groups([
            group(0, 100, &[101], DesignOperandRole::ROLE_0X21),
            group(2, 110, &[111], DesignOperandRole::BODIES_A),
        ])
        .owners(owners)
}

/// The note of the wall finish that the native options keep.
fn finish_note(stated: &crate::design_v11::body::tests::Stated) -> Option<&str> {
    let code = F3dLossCode::FeatureRibWallFinishNative.kind();
    stated
        .losses
        .iter()
        .find(|loss| loss.code == code)
        .map(|loss| loss.message.as_str())
}

const DRAFT_NOTE: &str = "the draft angle of owner record 121";
const FILLET_NOTE: &str = "the root fillet radius of owner record 122";

#[test]
fn a_zero_draft_angle_and_root_fillet_radius_keep_no_wall_finish_note() {
    let stated = finished(Some(0.0), Some(0.0)).stated();
    assert!(stated.complete());
    assert_eq!(finish_note(&stated), None);
    let FeatureOperation::Rib(rib) = &stated.operation else {
        panic!("expected a rib")
    };
    assert_eq!((rib.draft.as_ref(), rib.root_fillet.as_ref()), (None, None));
    assert!(!rib
        .native_options
        .contains_key(&cadmpeg_ir::codec_name!("f3d:draft_angle")));
    assert!(!rib
        .native_options
        .contains_key(&cadmpeg_ir::codec_name!("f3d:root_fillet_radius")));
}

/// `document` with a parameter of `role` that owner record `record` holds,
/// defined by the literal `text` and caching `value`.
fn literal_placed(
    document: Document,
    role: &str,
    quantity: Quantity,
    record: u32,
    text: &str,
    value: f64,
) -> Document {
    let mut document = placed(document, role, quantity, record, value);
    let node = crate::design_v11::parameters::literal(text, Some(&ValueKind::Quantity(quantity)))
        .expect("a literal");
    let last = document.parameters.len() - 1;
    document.parameters[last].definition =
        ParameterDefinition::Expression(Expression::Neutral(Neutral(node)));
    document
}

#[test]
fn a_literal_zero_parameter_keeps_its_link_and_no_wall_finish_note() {
    let stated = literal_placed(
        literal_placed(
            finished(Some(0.0), Some(0.0)),
            "DraftAngle",
            Quantity::ANGLE,
            121,
            "0 deg",
            0.0,
        ),
        "FilletRadius",
        Quantity::LENGTH,
        122,
        "0 mm",
        0.0,
    )
    .stated();
    assert!(stated.complete());
    assert_eq!(finish_note(&stated), None);
    let FeatureOperation::Rib(rib) = &stated.operation else {
        panic!("expected a rib")
    };
    assert_eq!((rib.draft.as_ref(), rib.root_fillet.as_ref()), (None, None));
    assert!(matches!(
        rib.native_options
            .get(&cadmpeg_ir::codec_name!("f3d:draft_angle")),
        Some(NativeOption::Angle(Dimension::Parameter(_)))
    ));
    assert!(matches!(
        rib.native_options
            .get(&cadmpeg_ir::codec_name!("f3d:root_fillet_radius")),
        Some(NativeOption::Length(Dimension::Parameter(_)))
    ));
}

#[test]
fn a_parameter_that_is_not_the_literal_zero_stays_in_the_wall_finish_note() {
    for (role, quantity, record, text, note) in [
        ("DraftAngle", Quantity::ANGLE, 121, "3 deg", DRAFT_NOTE),
        ("FilletRadius", Quantity::LENGTH, 122, "1 mm", FILLET_NOTE),
    ] {
        let nonzero = literal_placed(
            finished(Some(0.0), Some(0.0)),
            role,
            quantity,
            record,
            text,
            0.05,
        )
        .stated();
        let note_text = finish_note(&nonzero).expect("the wall finish note");
        assert!(note_text.contains(note), "{note_text}");
        let unset = placed(finished(Some(0.0), Some(0.0)), role, quantity, record, 0.0).stated();
        let note_text = finish_note(&unset).expect("the wall finish note");
        assert!(note_text.contains(note), "{note_text}");
    }
}

/// The note of the operands that the operation leaves unstated.
fn unstated_note(stated: &crate::design_v11::body::tests::Stated) -> Option<&str> {
    let code = F3dLossCode::FeatureDesignOperandOmitted.kind();
    stated
        .losses
        .iter()
        .find(|loss| loss.code == code)
        .map(|loss| loss.message.as_str())
}

#[test]
fn a_draft_or_root_fillet_that_is_not_zero_is_unstated() {
    let unset = |document: Document, role, quantity, record| {
        placed(document, role, quantity, record, 0.0).stated()
    };
    for (stated, operand, other) in [
        (
            finished(Some(0.05), Some(0.0)).stated(),
            "the draft",
            "the root fillet",
        ),
        (
            finished(Some(0.0), Some(0.1)).stated(),
            "the root fillet",
            "the draft",
        ),
        (
            finished(Some(0.0), Some(-0.1)).stated(),
            "the root fillet",
            "the draft",
        ),
        (
            unset(
                finished(Some(0.0), Some(0.0)),
                "DraftAngle",
                Quantity::ANGLE,
                121,
            ),
            "the draft",
            "the root fillet",
        ),
        (
            unset(
                finished(Some(0.0), Some(0.0)),
                "FilletRadius",
                Quantity::LENGTH,
                122,
            ),
            "the root fillet",
            "the draft",
        ),
    ] {
        let note = unstated_note(&stated).expect("the unstated note");
        assert!(note.contains(operand), "{note}");
        assert!(!note.contains(other), "{note}");
    }
    let zero = finished(Some(0.0), Some(0.0)).stated();
    assert_eq!(unstated_note(&zero), None);
}

#[test]
fn a_nonzero_draft_angle_stays_in_the_wall_finish_note() {
    let stated = finished(Some(0.05), Some(0.0)).stated();
    let note = finish_note(&stated).expect("the wall finish note");
    assert!(note.contains(DRAFT_NOTE), "{note}");
    assert!(!note.contains(FILLET_NOTE), "{note}");
}

#[test]
fn a_nonzero_root_fillet_radius_stays_in_the_wall_finish_note() {
    let stated = finished(Some(0.0), Some(0.1)).stated();
    assert!(stated.lost("the root fillet"));
    let note = finish_note(&stated).expect("the wall finish note");
    assert!(note.contains(FILLET_NOTE), "{note}");
    assert!(!note.contains(DRAFT_NOTE), "{note}");
}

#[test]
fn a_wall_finish_without_a_stored_owner_value_is_not_zero() {
    let stated = finished(None, Some(0.0)).stated();
    assert!(stated.lost("the draft angle"));
    assert_eq!(finish_note(&stated), None);
    let stated = finished(Some(0.0), None).stated();
    assert!(stated.lost("the root fillet radius"));
    assert_eq!(finish_note(&stated), None);
    for (role, quantity, record, note) in [
        ("DraftAngle", Quantity::ANGLE, 121, DRAFT_NOTE),
        ("FilletRadius", Quantity::LENGTH, 122, FILLET_NOTE),
    ] {
        let draft = (record != 121).then_some(0.0);
        let fillet = (record != 122).then_some(0.0);
        let stated = placed(finished(draft, fillet), role, quantity, record, 0.0).stated();
        let note_text = finish_note(&stated).expect("the wall finish note");
        assert!(note_text.contains(note), "{note_text}");
    }
}

#[test]
fn a_web_grows_normal_to_its_plane_and_states_its_extension() {
    for extended in [true, false] {
        let web = DesignRibOperation {
            extended: Some(at(extended)),
            ..stored()
        };
        let stated = document(DesignScopePayload::Web(Some(web)), 0.0, 0.0).stated();
        assert!(stated.complete());
        let FeatureOperation::Rib(rib) = &stated.operation else {
            panic!("expected a web")
        };
        assert_eq!(rib.growth, Some(RibGrowth::Normal));
        assert_eq!(rib.extend_profile, Some(Dimension::Literal(extended)));
    }
}

#[test]
fn a_set_wall_control_byte_keeps_the_wall_and_is_reported() {
    let names = [
        cadmpeg_ir::codec_name!("f3d:wall_control_0"),
        cadmpeg_ir::codec_name!("f3d:wall_control_2"),
        cadmpeg_ir::codec_name!("f3d:wall_control_4"),
    ];
    let plain = document(DesignScopePayload::Rib(Some(stored())), 0.0, 0.0).stated();
    assert!(!plain.noted(F3dLossCode::FeatureRibWallControlAssumed));
    for set in [
        [true, false, false],
        [false, true, false],
        [false, false, true],
        [false, true, true],
    ] {
        let operation = DesignRibOperation {
            wall_controls: set.map(at),
            ..stored()
        };
        let stated = document(DesignScopePayload::Rib(Some(operation)), 0.0, 0.0).stated();
        assert!(stated.noted(F3dLossCode::FeatureRibWallControlAssumed));
        let (FeatureOperation::Rib(rib), FeatureOperation::Rib(base)) =
            (&stated.operation, &plain.operation)
        else {
            panic!("expected two ribs")
        };
        for (name, set) in names.iter().zip(set) {
            assert_eq!(
                rib.native_options.get(name),
                set.then_some(&NativeOption::Bool(Dimension::Literal(true)))
            );
        }
        let mut without = rib.clone();
        without.native_options = base.native_options.clone();
        assert_eq!(&without, base);
    }
}

#[test]
fn a_curve_entry_with_flag_zero_keeps_the_wall_and_is_reported() {
    let flagged = |flags: [bool; 2]| {
        let curves = flags.map(|flag| DesignRibCurve {
            curve: at(99),
            flag: at(flag),
        });
        let operation = DesignRibOperation {
            curves: curves.into(),
            ..stored()
        };
        document(DesignScopePayload::Rib(Some(operation)), 0.0, 0.0).stated()
    };
    let plain = flagged([true, true]);
    assert!(!plain.noted(F3dLossCode::FeatureRibWallControlAssumed));
    let stated = flagged([true, false]);
    assert!(stated.noted(F3dLossCode::FeatureRibWallControlAssumed));
    assert_eq!(stated.operation, plain.operation);
}
