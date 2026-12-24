// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition};
use cadmpeg_ir::design::ops::swept::{Rib, RibGrowth};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};

/// A Rib or Web wall the decoder states, which the writer writes as no
/// geometry item.
fn rib(growth: RibGrowth) -> FeatureOperation {
    FeatureOperation::Rib(Box::new(Rib {
        profile: Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: None,
        },
        thickness: None,
        growth: Some(growth),
        flipped: None,
        extent: None,
        draft: None,
        thickness_at: None,
        root_fillet: None,
        extend_profile: None,
        boolean: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

#[test]
fn the_writer_carries_no_rib_or_web_as_a_geometry_item() {
    for growth in [RibGrowth::InPlane, RibGrowth::Normal] {
        let mut target = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
        let id = FeatureId::mint("test:design:feature#rib").expect("identity grammar");
        target.design.features.push(Feature {
            unstated: None,
            id: id.clone(),
            name: None,
            suppressed: None,
            definition: FeatureDefinition {
                operation: rib(growth),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            native_ref: None,
        });
        assert_eq!(carries(&target, &id, true), Err(OTHER_FAMILY));
    }
}
