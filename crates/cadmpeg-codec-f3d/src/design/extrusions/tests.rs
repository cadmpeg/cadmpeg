// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::features::profiles::PlanarProfileRef;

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
