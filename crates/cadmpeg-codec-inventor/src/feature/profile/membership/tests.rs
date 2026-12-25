// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::feature::maps::BoundaryPiece;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_test_support::ids::mint;

fn id() -> SketchId {
    mint::<SketchId>("test:model:sketch#section")
}

fn entity(name: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("test:model:sketch-entity#{name}")).expect("entity")
}

fn profile(region: RegionRead) -> ProfileRead {
    ProfileRead::Regions {
        sketch: id(),
        regions: vec![region],
    }
}

#[test]
fn whole_region_curve_membership_checks_the_selected_outer_and_hole_loops() {
    let profile = profile(RegionRead::Loops {
        outer: vec![entity("outer")],
        holes: vec![vec![entity("hole")]],
    });
    let contains =
        |sketch: &SketchId, name| contains_entity(&profile, sketch, entity(name).as_str());
    assert!(contains(&id(), "outer"));
    assert!(contains(&id(), "hole"));
    assert!(!contains(&id(), "other"));
    let other = mint::<SketchId>("test:model:sketch#other");
    assert!(!contains(&other, "outer"));
    assert!(!contains_entity(
        &ProfileRead::Native("opaque".into()),
        &id(),
        entity("outer").as_str()
    ));
}

#[test]
fn trimmed_region_curve_membership_uses_each_boundary_entity_identity() {
    let boundary = |name| BoundaryPiece {
        entity: entity(name),
        parameter_range: DirectedParameterRange::new([0.0, 1.0]).expect("range"),
        reversed: false,
    };
    let profile = profile(RegionRead::Trimmed {
        outer: vec![boundary("outer")],
        holes: vec![vec![boundary("hole")]],
    });
    for name in ["outer", "hole"] {
        assert!(contains_entity(&profile, &id(), entity(name).as_str()));
    }
    assert!(!contains_entity(&profile, &id(), entity("other").as_str()));
}
