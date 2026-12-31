// SPDX-License-Identifier: Apache-2.0
//! The losses that name a Loft, a Revolve or a Sweep whose profile depends on
//! an edge of coincident curves.

use super::super::{
    bind_loft_and_revolve_sketch_selections, bind_scope_sketch_profiles, BoundSketchSelections,
    EntitySelectionPathResolution, ProfileGeometryWork, ScopeProfile, SketchProfileResolution,
};
use super::{group, loop_selection};
use crate::design::decode::operands::face_sources::indexed_operand_headers;
use crate::design::decode::operands::sketch_profiles::parse_sketch_profile;
use crate::design::geometry::profile_notes::ProfileNotes;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::revolutions::Revolution;
use crate::design::sketches::{Sketch, SketchEntity, SketchGeometry};
use crate::loss::F3dLossCode;
use crate::record_ids::{neutral_feature_id, neutral_sketch_id};
use crate::test_support::multiple_profiles::fixture_with_member_ring;
use crate::test_support::stream_sketch_curve;
use crate::test_support::zip_fixture::with_scan;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use cadmpeg_f3d_native::records::identity::{DesignEntityId, Located};
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, Length};

pub(super) const STREAM: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";
pub(super) const OWNER: u32 = 172;

pub(super) fn line(start: (f64, f64), end: (f64, f64)) -> SketchGeometry {
    SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1)).unwrap()
}

pub(super) fn sketch_of(
    shapes: Vec<SketchGeometry>,
) -> (
    [DesignSketchPlacement; 1],
    [Sketch; 1],
    Vec<SketchEntity>,
    Vec<SketchCurveIdentity>,
) {
    let mut placement = super::placement();
    placement.id = format!("{STREAM}:placement#20");
    placement.entity_id = DesignEntityId::try_from(format!("0_{OWNER}")).unwrap();
    let id = neutral_sketch_id(&placement);
    let (entities, curves) = (1u32..)
        .zip(shapes)
        .map(|(primary, shape)| {
            let mut curve = stream_sketch_curve(30 + primary, u64::from(primary), 0);
            curve.id = format!("{STREAM}:curve-{primary}");
            curve.owner_reference = Some(OWNER);
            let entity = SketchEntity::new(
                cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&id, u64::from(primary), 0),
                id.clone(),
                shape,
            );
            (entity, curve)
        })
        .unzip();
    let sketch = crate::design::test_support::sketch_of_loops(id, Vec::new());
    ([placement], [sketch], entities, curves)
}

pub(super) fn profile_group(
    scope: u32,
    record: u32,
    member: u32,
) -> DesignConstructionOperandGroup {
    let mut group = group();
    group.id = format!("{STREAM}:construction-group#{record}");
    group.scope_record_index = scope;
    group.record_index = record;
    group.operand_role = DesignConstructionOperandRole::Other(DesignOperandRole::PROFILE);
    group
        .try_set_members(vec![Located {
            value: member,
            offset: 0,
        }])
        .unwrap();
    group
}

fn half_disc(group: &DesignConstructionOperandGroup) -> DesignProfileCurveSelection {
    let member = group.members()[0].value;
    let mut selection = loop_selection(member, 0, &[1, 2, 3], true);
    selection.id = format!("{STREAM}:profile-{member}");
    selection.scope_record_index = group.scope_record_index;
    selection.group_record_index = group.record_index;
    selection.owner_text = OWNER.to_string();
    for entry in &mut selection.groups[0].region[0].entries {
        entry.entry_fields = [0, 1, 1];
    }
    selection
}

#[test]
fn each_loft_that_reads_a_coincident_edge_has_one_loss_with_its_id() {
    let (placements, sketches, entities, curves) = sketch_of(vec![
        SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(5.0).unwrap()).unwrap(),
        line((0.0, -6.0), (0.0, 6.0)),
        line((0.0, -6.0), (0.0, 6.0)),
    ]);
    let mut groups = [
        profile_group(7, 9, 500),
        profile_group(7, 19, 501),
        profile_group(8, 29, 502),
    ];
    let selections = groups.each_ref().map(half_disc);
    let scopes = [7, 8].map(|record| {
        DesignParameterScope::try_empty(
            &format!("{STREAM}:scope#{record}"),
            DesignScopePayload::Loft(None),
            record,
        )
        .unwrap()
    });
    let resolution = SketchProfileResolution {
        paths: EntitySelectionPathResolution {
            profile_curves: &selections,
            ..super::planar_resolution(&[], &placements, &curves, &sketches, &entities).paths
        },
        ..super::planar_resolution(&[], &placements, &curves, &sketches, &entities)
    };
    let work = ProfileGeometryWork::new();
    let (archive, ..) = fixture_with_member_ring(&[1], [0, 1, 1]);
    let bound = with_scan(&archive, |scan| {
        bind_loft_and_revolve_sketch_selections(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &work,
            scan,
            &mut groups,
            &indexed_operand_headers(&[]),
            &resolution,
            (&scopes, &mut []),
        )
        .unwrap()
    });
    assert_eq!(bound.loft_sections.len(), 3);
    assert!(
        bound
            .losses
            .iter()
            .all(|loss| loss.code == F3dLossCode::FeatureProfileCoincidentDirectionAssumed.kind()),
        "{:?}",
        bound.losses
    );
    let named = bound
        .losses
        .iter()
        .map(|loss| loss.message.split(' ').nth(1).unwrap_or_default())
        .collect::<Vec<_>>();
    let features = scopes
        .each_ref()
        .map(|scope| neutral_feature_id(scope).to_string());
    assert_eq!(named, features);
    assert_eq!(work.assumed(), ProfileNotes::NONE);
}

#[test]
fn a_revolve_that_reads_a_coincident_edge_has_a_loss_with_its_id() {
    let (placements, sketches, sketch_entities, curves) = sketch_of(vec![
        line((0.0, 0.0), (2.0, 0.0)),
        line((2.0, 0.0), (2.0, 1.0)),
        line((1.0, 2.0), (0.0, 2.0)),
        line((0.0, 2.0), (0.0, 0.0)),
        line((0.0, 0.0), (2.0, 0.0)),
        SketchGeometry::arc(
            Point2::new(1.0, 1.0),
            Length::new(1.0).unwrap(),
            Angle::new(0.0).unwrap(),
            Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
        )
        .unwrap(),
    ]);
    let (archive, _, headers, entities) = fixture_with_member_ring(&[1, 2, 3, 4, 5], [0, 1, 1]);
    let mut groups = [profile_group(8, 9, 100)];
    let scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:scope#8"),
        DesignScopePayload::Revolve(None),
        8,
    )
    .unwrap();
    let stored = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "operation": "new_body", "operation_offset": 1,
        "angle": 1.2, "angle_record_index": 20, "angle_offset": 2
    }))
    .unwrap();
    let mut revolutions = [Revolution {
        scope: &scope,
        stored: &stored,
        group: groups[0].id.clone(),
        profile: None,
        inferred: false,
        axis_stored: false,
        axis: None,
        axis_sense: None,
        face_against: None,
        side_faces: None,
        elsewhere: false,
    }];
    let resolution = SketchProfileResolution {
        entities: &entities,
        ..super::planar_resolution(&[], &placements, &curves, &sketches, &sketch_entities)
    };
    let losses = with_scan(&archive, |scan| {
        bind_loft_and_revolve_sketch_selections(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &ProfileGeometryWork::new(),
            scan,
            &mut groups,
            &indexed_operand_headers(&headers),
            &resolution,
            (std::slice::from_ref(&scope), &mut revolutions),
        )
        .unwrap()
        .losses
    });
    assert!(matches!(
        revolutions[0].profile,
        Some(ProfileRef::Planar(PlanarProfileRef::SketchRegions { .. }))
    ));
    assert!(revolutions[0].inferred);
    let [bridge, direction] = losses.as_slice() else {
        panic!("expected two losses, got {losses:?}");
    };
    assert_eq!(
        bridge.code,
        F3dLossCode::FeatureProfileArcBridgeAssumed.kind()
    );
    assert!(
        bridge.message.contains(&format!(
            "{STREAM} record {}:",
            groups.first().unwrap().members().first().unwrap().value
        )),
        "{}",
        bridge.message
    );
    assert_eq!(
        direction.code,
        F3dLossCode::FeatureProfileCoincidentDirectionAssumed.kind()
    );
    let feature = neutral_feature_id(&scope);
    assert!(direction
        .message
        .starts_with(&format!("Feature {feature} selects a profile ")));
}

/// A rectangle whose first side has a second line along it.
fn rectangle_with_a_twin_side() -> Vec<SketchGeometry> {
    vec![
        line((0.0, 0.0), (2.0, 0.0)),
        line((2.0, 0.0), (2.0, 1.0)),
        line((2.0, 1.0), (0.0, 1.0)),
        line((0.0, 1.0), (0.0, 0.0)),
        line((0.0, 0.0), (2.0, 0.0)),
    ]
}

/// The losses that `bind` reports. The curves of its profile name one ring, so
/// that ring assumes nothing at its coincident edge and has no loss. An
/// assumption that the selection closes has one loss with the id of `scope`.
fn assert_direction_losses(
    scope: &DesignParameterScope,
    bind: impl Fn(&ProfileGeometryWork) -> BoundSketchSelections,
) {
    let work = ProfileGeometryWork::new();
    let bound = bind(&work);
    assert!(bound.losses.is_empty(), "{:?}", bound.losses);
    assert_eq!(work.assumed(), ProfileNotes::NONE);

    let work = ProfileGeometryWork::new();
    work.note(ProfileNotes::COINCIDENT);
    let bound = bind(&work);
    let [loss] = bound.losses.as_slice() else {
        panic!("expected one loss, got {:?}", bound.losses);
    };
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureProfileCoincidentDirectionAssumed.kind()
    );
    let feature = neutral_feature_id(scope);
    assert!(
        loss.message
            .starts_with(&format!("Feature {feature} selects a profile ")),
        "{}",
        loss.message
    );
    assert_eq!(work.assumed(), ProfileNotes::NONE);
}

/// Bind the profile group 9 of the Revolve scope 8, whose Sketch has
/// `shapes`, from the member ring `ring` or, where `curves_of` gives one, the
/// curve selection of the group. Check that it states a region and its losses.
fn assert_revolve_losses(
    shapes: Vec<SketchGeometry>,
    ring: &[u64],
    curves_of: Option<fn(&DesignConstructionOperandGroup) -> DesignProfileCurveSelection>,
) {
    let (placements, sketches, sketch_entities, curves) = sketch_of(shapes);
    let (archive, _, headers, entities) = fixture_with_member_ring(ring, [0, 1, 1]);
    let group = profile_group(8, 9, 100);
    let selections = curves_of
        .map(|selection| selection(&group))
        .into_iter()
        .collect::<Vec<_>>();
    let scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:scope#8"),
        DesignScopePayload::Revolve(None),
        8,
    )
    .unwrap();
    let stored = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "operation": "new_body", "operation_offset": 1,
        "angle": 1.2, "angle_record_index": 20, "angle_offset": 2
    }))
    .unwrap();
    let resolution = SketchProfileResolution {
        entities: &entities,
        paths: EntitySelectionPathResolution {
            profile_curves: &selections,
            ..super::planar_resolution(&[], &placements, &curves, &sketches, &sketch_entities).paths
        },
        ..super::planar_resolution(&[], &placements, &curves, &sketches, &sketch_entities)
    };
    assert_direction_losses(&scope, |work| {
        let mut revolutions = [Revolution {
            scope: &scope,
            stored: &stored,
            group: group.id.clone(),
            profile: None,
            inferred: false,
            axis_stored: false,
            axis: None,
            axis_sense: None,
            face_against: None,
            side_faces: None,
            elsewhere: false,
        }];
        let mut groups = [group.clone()];
        let bound = with_scan(&archive, |scan| {
            bind_loft_and_revolve_sketch_selections(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                work,
                scan,
                &mut groups,
                &indexed_operand_headers(&headers),
                &resolution,
                (std::slice::from_ref(&scope), &mut revolutions),
            )
            .unwrap()
        });
        assert!(matches!(
            revolutions[0].profile,
            Some(ProfileRef::Planar(PlanarProfileRef::SketchRegions { .. }))
        ));
        bound
    });
}

/// The ring closes without an assumed boundary.
#[test]
fn a_revolve_of_a_closed_ring_reports_the_coincident_direction_that_it_assumes() {
    assert_revolve_losses(rectangle_with_a_twin_side(), &[1, 2, 3, 4, 5], None);
}

#[test]
fn a_revolve_of_selected_curves_reports_the_coincident_direction_that_it_assumes() {
    let shapes = vec![
        SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(5.0).unwrap()).unwrap(),
        line((0.0, -6.0), (0.0, 6.0)),
        line((0.0, -6.0), (0.0, 6.0)),
    ];
    assert_revolve_losses(shapes, &[1], Some(half_disc));
}

#[test]
fn a_loft_section_of_a_ring_reports_the_coincident_direction_that_it_assumes() {
    let (placements, sketches, sketch_entities, curves) = sketch_of(rectangle_with_a_twin_side());
    let (archive, _, headers, entities) = fixture_with_member_ring(&[1, 2, 3, 4, 5], [0, 1, 1]);
    let scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:scope#7"),
        DesignScopePayload::Loft(None),
        7,
    )
    .unwrap();
    let resolution = SketchProfileResolution {
        entities: &entities,
        ..super::planar_resolution(&[], &placements, &curves, &sketches, &sketch_entities)
    };
    assert_direction_losses(&scope, |work| {
        let mut groups = [profile_group(7, 9, 100)];
        let bound = with_scan(&archive, |scan| {
            bind_loft_and_revolve_sketch_selections(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                work,
                scan,
                &mut groups,
                &indexed_operand_headers(&headers),
                &resolution,
                (std::slice::from_ref(&scope), &mut []),
            )
            .unwrap()
        });
        assert_eq!(bound.loft_sections.len(), 1);
        bound
    });
}

#[test]
fn a_sweep_of_a_ring_reports_the_coincident_direction_that_it_assumes() {
    let (placements, sketches, sketch_entities, curves) = sketch_of(rectangle_with_a_twin_side());
    let (archive, _, headers, entities) = fixture_with_member_ring(&[1, 2, 3, 4, 5], [0, 1, 1]);
    let mut groups = [profile_group(8, 9, 100)];
    groups[0].sketch_profile = with_scan(&archive, |scan| {
        let entry = scan
            .design_stream_entry_for_scope(ContainerRole::Bulkstream, STREAM)
            .unwrap();
        let bytes = scan.entry_bytes(&entry.name).unwrap();
        let header = headers
            .iter()
            .find(|header| header.record_index == 100)
            .unwrap();
        parse_sketch_profile(bytes, STREAM, 1, header, &entities)
    });
    assert!(groups[0].sketch_profile.is_some());
    let scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:scope#8"),
        DesignScopePayload::Sweep(None),
        8,
    )
    .unwrap();
    let resolution = SketchProfileResolution {
        entities: &entities,
        ..super::planar_resolution(&[], &placements, &curves, &sketches, &sketch_entities)
    };
    assert_direction_losses(&scope, |work| {
        let bound = bind_scope_sketch_profiles(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            work,
            (std::slice::from_ref(&scope), &groups),
            &resolution,
            ScopeProfile::Sweep,
        )
        .unwrap();
        assert_eq!(bound.profiles.len(), 1);
        bound
    });
}
