// SPDX-License-Identifier: Apache-2.0

use crate::design::profiles::PlanarProfileRef;

use super::*;
use crate::design::extrude_travel::TravelSides;
use crate::test_support::extrusion::{distance, owner, parameter, profile_group, prologue};
use cadmpeg_f3d_native::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudeStart};
use cadmpeg_f3d_native::records::feature::scope::{DesignExtrudeScope, DesignScopePayload};

#[test]
fn an_extrusion_states_its_profile_and_its_travel_beside_an_unplaced_parameter() {
    let scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#7",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_prologue: Some(prologue(
                DesignExtrudeExtent::OneSidedDistance,
                DesignExtrudeStart::ProfilePlane,
            )),
            ..DesignExtrudeScope::default()
        })),
        7,
    )
    .unwrap();
    let scopes = [scope];
    let groups = [profile_group(7, 100)];
    let parameters = [
        parameter(31, "AlongDistance", "mm", 0.5),
        parameter(41, "UnplacedControl", "mm", 0.1),
    ];
    let owners = [owner(7, 30), owner(7, 40)];
    let sources = Sources {
        order: crate::design::test_support::order_of(&[]),
        groups: &groups,
        faces: &[],
        placements: &[],
        owners: &owners,
        parameters: &parameters,
    };
    crate::test_support::with_decode_context(|ctx| {
        let extrusions = read(ctx, &scopes, &sources).unwrap();
        let [extrusion] = extrusions.as_slice() else {
            panic!("expected one extrusion")
        };
        assert_eq!(
            extrusion.profile,
            ProfileRef::Planar(PlanarProfileRef::Native(groups[0].id.clone()))
        );
        assert_eq!(extrusion.travel.sides, TravelSides::One(distance(5.0)));
        assert_eq!(extrusion.travel.reversed, Some(false));
    });
}

#[test]
fn extrusions_keep_intact_streams_when_another_stream_lacks_timeline_order() {
    let mut intact = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#1",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_prologue: Some(prologue(
                DesignExtrudeExtent::OneSidedDistance,
                DesignExtrudeStart::ProfilePlane,
            )),
            ..DesignExtrudeScope::default()
        })),
        1,
    )
    .unwrap();
    intact.feature_ordinal = std::num::NonZeroU32::new(1).expect("non-zero");
    let mut broken_first = DesignParameterScope::try_empty(
        "f3d:Other/BulkStream.dat:scope#1",
        DesignScopePayload::Extrude(None),
        1,
    )
    .unwrap();
    broken_first.feature_ordinal = std::num::NonZeroU32::new(1).expect("non-zero");
    let mut broken_gap = DesignParameterScope::try_empty(
        "f3d:Other/BulkStream.dat:scope#2",
        DesignScopePayload::Extrude(None),
        2,
    )
    .unwrap();
    broken_gap.feature_ordinal = std::num::NonZeroU32::new(3).expect("non-zero");
    let scopes = [intact, broken_first, broken_gap];
    let groups = [profile_group(1, 100)];
    let parameters = [parameter(31, "AlongDistance", "mm", 0.5)];
    let owners = [owner(1, 30)];
    let sources = Sources {
        order: crate::design::test_support::order_of(&[]),
        groups: &groups,
        faces: &[],
        placements: &[],
        owners: &owners,
        parameters: &parameters,
    };
    crate::test_support::with_decode_context(|ctx| {
        let extrusions = read(ctx, &scopes, &sources).unwrap();
        assert_eq!(extrusions.len(), 1);
        assert_eq!(
            extrusions[0].profile,
            ProfileRef::Planar(PlanarProfileRef::Native(groups[0].id.clone()))
        );
    });
}
