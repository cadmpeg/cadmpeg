// SPDX-License-Identifier: Apache-2.0

use crate::design::profiles::PlanarProfileRef;

use super::*;
use crate::design::extrude_travel::TravelSides;
use crate::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudeStart};
use crate::records::feature::scope::{DesignExtrudeScope, DesignScopePayload};
use crate::test_support::extrusion::{distance, owner, parameter, profile_group, prologue};

/// The resolvers read the profile and the travel of an extrusion that holds a
/// parameter beside them.
#[test]
fn an_extrusion_states_its_profile_and_its_travel_beside_an_unplaced_parameter() {
    let scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:scope#7",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_prologue: Some(prologue(
                DesignExtrudeExtent::OneSidedDistance,
                DesignExtrudeStart::ProfilePlane,
            )),
            ..DesignExtrudeScope::default()
        })),
        7,
    );
    let scopes = [scope];
    let groups = [profile_group(7, 100)];
    let parameters = [
        parameter(31, "AlongDistance", "mm", 0.5),
        parameter(41, "UnplacedControl", "mm", 0.1),
    ];
    let owners = [owner(7, 30), owner(7, 40)];
    let sources = Sources {
        timelines: &[],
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

/// An incomplete authored timeline order in one Design stream keeps extrusions
/// resolved in an intact sibling stream.
#[test]
fn extrusions_keep_intact_streams_when_another_stream_lacks_timeline_order() {
    let mut intact = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:scope#1",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_prologue: Some(prologue(
                DesignExtrudeExtent::OneSidedDistance,
                DesignExtrudeStart::ProfilePlane,
            )),
            ..DesignExtrudeScope::default()
        })),
        1,
    );
    intact.feature_ordinal = std::num::NonZeroU32::new(1).expect("non-zero");
    let mut broken_first = DesignParameterScope::empty(
        "f3d:Other/BulkStream.dat:scope#1",
        DesignScopePayload::Extrude(None),
        1,
    );
    broken_first.feature_ordinal = std::num::NonZeroU32::new(1).expect("non-zero");
    let mut broken_gap = DesignParameterScope::empty(
        "f3d:Other/BulkStream.dat:scope#2",
        DesignScopePayload::Extrude(None),
        2,
    );
    broken_gap.feature_ordinal = std::num::NonZeroU32::new(3).expect("non-zero");
    let scopes = [intact, broken_first, broken_gap];
    let groups = [profile_group(1, 100)];
    let parameters = [parameter(31, "AlongDistance", "mm", 0.5)];
    let owners = [owner(1, 30)];
    let sources = Sources {
        timelines: &[],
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
