// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn a_wall_with_an_unread_attachment_keeps_its_dimensions() {
    let (ir, losses) = projected(&operation::Operation::WallWithUnreadAttachment {
        profile: native_profile(PROFILE_NAME),
        thickness: positive(2.0),
        side: Some(operands::PlateSide::Reverse),
        attachment: SELECTION.to_owned(),
        selection: Some(edges(SELECTION)),
    });
    assert!(losses.is_empty());
    let feature = &ir.design.features[0];
    assert_eq!(
        feature.unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    let FeatureOperation::SheetMetal(sheet) = &feature.definition.operation else {
        panic!("sheet metal");
    };
    let SheetMetalKind::Wall {
        thickness, side, ..
    } = &sheet.kind
    else {
        panic!("wall");
    };
    assert_eq!(*thickness, Some(Dimension::Literal(positive(2.0))));
    assert_eq!(*side, Some(NormalSide::Against));
    assert!(matches!(
        sheet
            .native_options
            .get(&cadmpeg_ir::codec_name!("inventor:attachment_edges")),
        Some(cadmpeg_ir::design::options::NativeOption::OrderedSelection(
            _
        ))
    ));
}

#[test]
fn a_wall_with_an_unread_side_keeps_its_thickness_without_a_direction() {
    let (ir, losses) = projected(&operation::Operation::WallWithUnreadAttachment {
        profile: native_profile(PROFILE_NAME),
        thickness: positive(2.0),
        side: None,
        attachment: SELECTION.to_owned(),
        selection: None,
    });
    assert!(losses.is_empty());
    let FeatureOperation::SheetMetal(sheet) = &ir.design.features[0].definition.operation else {
        panic!("sheet metal");
    };
    let SheetMetalKind::Wall {
        thickness, side, ..
    } = &sheet.kind
    else {
        panic!("wall");
    };
    assert_eq!(*thickness, Some(Dimension::Literal(positive(2.0))));
    assert_eq!(*side, None);
}

#[test]
fn a_bend_with_an_unread_line_keeps_its_inside_radius() {
    let (ir, losses) = projected(&operation::Operation::BendWithUnreadLine {
        native: SELECTION.to_owned(),
        inside_radius: cadmpeg_ir::scalar::NonNegativeLength::new(2.0).expect("radius"),
        plate: None,
        controls: None,
    });
    assert!(losses.is_empty());
    let feature = &ir.design.features[0];
    assert_eq!(
        feature.unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    let FeatureOperation::SheetMetal(sheet) = &feature.definition.operation else {
        panic!("sheet metal");
    };
    let SheetMetalKind::Bend {
        line,
        radius,
        radius_side,
        angle,
        zone,
        ..
    } = &sheet.kind
    else {
        panic!("bend");
    };
    assert!(matches!(line.picks, Picks::Unread));
    assert!(line.native.is_some());
    assert_eq!(
        *radius,
        Some(Dimension::Literal(
            cadmpeg_ir::scalar::NonNegativeLength::new(2.0).expect("radius")
        ))
    );
    assert_eq!(
        *radius_side,
        Some(cadmpeg_ir::design::ops::sheet_metal::RadiusSide::Inside)
    );
    assert!(angle.is_none());
    assert!(zone.is_none());
}

#[test]
fn a_partial_bend_binds_its_radius_parameter() {
    let recorded = operation::Operation::BendWithUnreadLine {
        native: SELECTION.to_owned(),
        inside_radius: cadmpeg_ir::scalar::NonNegativeLength::new(2.0).expect("radius"),
        plate: None,
        controls: None,
    };
    let (mut stated, _, _) = recorded::stated(&recorded, selections::SketchData::default());
    let parameter = cadmpeg_ir::design::ids::ParameterId::mint("inventor:design:parameter#radius")
        .expect("parameter");
    bind_operands(&mut stated, &recorded, &|slot| {
        (slot == 1).then(|| parameter.clone())
    });
    let FeatureOperation::SheetMetal(sheet) = stated else {
        panic!("sheet metal");
    };
    let SheetMetalKind::Bend { radius, .. } = sheet.kind else {
        panic!("bend");
    };
    assert_eq!(radius, Some(Dimension::Parameter(parameter)));
}

#[test]
fn a_bend_with_an_unread_line_can_state_a_sharp_radius() {
    let radius = cadmpeg_ir::scalar::NonNegativeLength::new(0.0).expect("radius");
    let (ir, _) = projected(&operation::Operation::BendWithUnreadLine {
        native: SELECTION.to_owned(),
        inside_radius: radius,
        plate: None,
        controls: None,
    });
    let FeatureOperation::SheetMetal(sheet) = &ir.design.features[0].definition.operation else {
        panic!("sheet metal");
    };
    let SheetMetalKind::Bend { radius: stated, .. } = &sheet.kind else {
        panic!("bend");
    };
    assert_eq!(*stated, Some(Dimension::Literal(radius)));
}

#[test]
fn an_attached_contour_keeps_selector_order_without_a_setback() {
    let (mut recorded, sketch) = contour_fixture(false);
    let operation::Operation::Contour { attachment, .. } = &mut recorded else {
        panic!("contour");
    };
    *attachment = Some(operands::ContourAttachment {
        native: SELECTION.to_owned(),
        selectors: vec![903, 901],
    });
    let mut ir = part(&recorded);
    assert!(project_sketched(&mut ir, recorded, vec![sketch]).is_empty());
    let feature = &ir.design.features[0];
    assert_eq!(
        feature.unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    let FeatureOperation::SheetMetal(sheet) = &feature.definition.operation else {
        panic!("sheet metal");
    };
    let SheetMetalKind::ContourFlange {
        edges: Some(edges),
        width,
        extent,
        bend,
        ..
    } = &sheet.kind
    else {
        panic!("attached contour");
    };
    assert!(width.is_none());
    assert!(extent.is_none());
    assert!(bend.radius.is_some());
    let Picks::Named(members) = &edges.picks else {
        panic!("selector picks");
    };
    let sources = members
        .as_slice()
        .iter()
        .map(
            |pick| match &pick.native.as_ref().expect("native name").value {
                cadmpeg_ir::design::names::NativeNameValue::Integers(values) => values.clone(),
                _ => panic!("selector source"),
            },
        )
        .collect::<Vec<_>>();
    assert_eq!(sources, vec![vec![903], vec![901]]);
}

#[test]
fn an_attached_contour_with_a_native_profile_keeps_its_dimensions() {
    let (mut operation, _) = contour_fixture(false);
    let operation::Operation::Contour {
        profile,
        attachment,
        ..
    } = &mut operation
    else {
        panic!("contour");
    };
    *profile = native_profile(PROFILE_NAME);
    *attachment = Some(operands::ContourAttachment {
        native: SELECTION.to_owned(),
        selectors: vec![903],
    });
    let (stated, reason, partial) = recorded::stated(&operation, selections::SketchData::default());
    assert!(reason.is_none());
    assert!(partial);
    let FeatureOperation::SheetMetal(sheet) = stated else {
        panic!("sheet metal");
    };
    let SheetMetalKind::ContourFlange {
        profile,
        edges,
        extent,
        thickness,
        bend,
        ..
    } = sheet.kind
    else {
        panic!("contour flange");
    };
    assert!(matches!(profile.picks, Picks::Unread));
    assert!(profile.native.is_some());
    assert!(edges.is_some());
    assert!(extent.is_none());
    assert!(thickness.is_some());
    assert_eq!(
        bend.radius,
        Some(Dimension::Literal(
            cadmpeg_ir::scalar::NonNegativeLength::new(1.5).expect("radius")
        ))
    );
}

/// A bend whose line is unread names the plate it joins to the sheet and
/// states its own relief and transition lengths.
#[test]
fn a_bend_with_an_unread_line_names_its_plate_and_its_own_relief() {
    let nonnegative = |value| cadmpeg_ir::scalar::NonNegativeLength::new(value).expect("length");
    let (ir, _) = projected(&operation::Operation::BendWithUnreadLine {
        native: SELECTION.to_owned(),
        inside_radius: nonnegative(2.0),
        plate: None,
        controls: Some(operands::BendControls {
            relief: operands::BendRelief {
                width: positive(3.0),
                depth: positive(4.0),
                minimum_remnant: nonnegative(5.0),
                seam_gap: nonnegative(6.0),
            },
            transition: nonnegative(7.0),
        }),
    });
    let FeatureOperation::SheetMetal(sheet) = &ir.design.features[0].definition.operation else {
        panic!("sheet metal");
    };
    for (key, value) in [
        (cadmpeg_ir::codec_name!("inventor:relief_width"), 3.0),
        (cadmpeg_ir::codec_name!("inventor:relief_depth"), 4.0),
        (cadmpeg_ir::codec_name!("inventor:minimum_remnant"), 5.0),
        (cadmpeg_ir::codec_name!("inventor:seam_gap"), 6.0),
        (cadmpeg_ir::codec_name!("inventor:transition_radius"), 7.0),
    ] {
        assert_eq!(
            sheet.native_options.get(&key),
            Some(&cadmpeg_ir::design::options::NativeOption::Length(
                Dimension::Literal(length(value))
            ))
        );
    }
}
