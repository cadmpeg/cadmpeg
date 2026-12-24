// SPDX-License-Identifier: Apache-2.0
//! The losses that name a Loft or a Revolve whose profile depends on an edge
//! of coincident curves.

use super::super::{
    bind_loft_and_revolve_sketch_selections, ProfileGeometryWork, SketchProfileResolution,
};
use super::{group, loop_selection};
use crate::design::profiles::PlanarProfileRef;
use crate::design::revolutions::Revolution;
use crate::design::sketches::{Sketch, SketchEntity, SketchGeometry};
use crate::loss::F3dLossCode;
use crate::record_ids::{neutral_feature_id, neutral_sketch_id};
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use crate::records::identity::{DesignEntityId, Located};
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::records::sketch_placement::DesignSketchPlacement;
use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use crate::records::topology::entity_selection::DesignProfileCurveSelection;
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::test_support::multiple_profiles::fixture_with_member_ring;
use crate::test_support::stream_sketch_curve;
use crate::test_support::zip_fixture::with_scan;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, Length};

const STREAM: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";
/// The entity suffix of the Sketch.
const OWNER: u32 = 172;

fn line(start: (f64, f64), end: (f64, f64)) -> SketchGeometry {
    SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1)).unwrap()
}

/// A Sketch of `shapes` with the curve identities 1, 2, ... and no profile
/// loop.
fn sketch_of(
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
                crate::ids::neutral_sketch_curve_id(&id, u64::from(primary), 0),
                id.clone(),
                shape,
            );
            (entity, curve)
        })
        .unzip();
    let sketch = crate::design::test_support::sketch_of_loops(id, Vec::new());
    ([placement], [sketch], entities, curves)
}

/// The profile group `record` of the scope `scope` with the one member
/// `member`.
fn profile_group(scope: u32, record: u32, member: u32) -> DesignConstructionOperandGroup {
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

/// The selection of `group` of the half of a disc that the circle 1 and the
/// coincident lines 2 and 3 bound.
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

/// Both halves of the disc have the curves of the selection, so its traversal
/// flags decide. The assumption stays with the Loft: no flag is left open for
/// the selection that a later binder closes.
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
        DesignParameterScope::empty(
            &format!("{STREAM}:scope#{record}"),
            DesignScopePayload::Loft(None),
            record,
        )
    });
    let resolution = SketchProfileResolution {
        profile_curves: &selections,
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
            &[],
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
    assert!(!work.assumed_flags().contains(&true));
}

/// A rectangle with one rounded corner. The ring lists its four lines and a
/// second line along the first, and leaves the corner arc out.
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
    let scope = DesignParameterScope::empty(
        &format!("{STREAM}:scope#8"),
        DesignScopePayload::Revolve(None),
        8,
    );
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
        axis: None,
        axis_sense: None,
        face_against: None,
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
            &headers,
            &resolution,
            (std::slice::from_ref(&scope), &mut revolutions),
        )
        .unwrap()
        .losses
    });
    assert!(matches!(
        revolutions[0].profile,
        Some(PlanarProfileRef::SketchRegions { .. })
    ));
    assert!(revolutions[0].inferred);
    let [bridge, direction] = losses.as_slice() else {
        panic!("expected two losses, got {losses:?}");
    };
    assert_eq!(
        bridge.code,
        F3dLossCode::FeatureProfileArcBridgeAssumed.kind()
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
