// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design_v11::body::tests::{group, names, scope, Document, SCOPE, STREAM};
use crate::design_v11::parameters::OwnerPlace;
use crate::records::feature::scope::DesignScopePayload;
use crate::records::identity::Located;
use crate::test_support::real;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::Picks;

/// `document` with a parameter of `role` that owner record `record` holds.
fn placed(mut document: Document, role: &str, record: u32, value: f64) -> Document {
    document = document.parameter(
        role,
        ValueKind::Quantity(Quantity::LENGTH),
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
        first_curve: at(99),
        profile_groups: vec![at(100)],
        flipped: at(false),
        symmetric: at(true),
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
        Some(&NativeOption::Angle(Dimension::Literal(
            Angle::new(0.0).unwrap()
        )))
    );
    assert_eq!(
        rib.native_options
            .get(&cadmpeg_ir::codec_name!("f3d:root_fillet_radius")),
        Some(&NativeOption::Length(length(0.0)))
    );
    assert!(stated.noted(F3dLossCode::FeatureRibWallFinishNative));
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
    let stated = placed(document(payload(), 0.0, 0.0), "Thickness", 120, 2.0).stated();
    let FeatureOperation::Rib(rib) = &stated.operation else {
        panic!("expected a rib")
    };
    assert!(matches!(
        rib.thickness,
        Some(Thickness::Symmetric(Dimension::Parameter(_)))
    ));
    let stated = placed(document(payload(), 0.0, 0.0), "FilletRadius", 120, 2.0).stated();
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
