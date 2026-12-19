// SPDX-License-Identifier: Apache-2.0

use crate::native::attach::feature_projection::{label_definition, LabelSources};
use crate::native::operation::Definition;
use std::collections::BTreeMap;

#[test]
fn sweep_preserves_native_parameters_without_defaulting_unproved_policies() {
    let parameters = BTreeMap::from([(cadmpeg_core::nonblank_literal!("p7"), "23".to_string())]);
    let sources = LabelSources {
        native_parameters: parameters.clone(),
        ..LabelSources::default()
    };
    assert_eq!(
        label_definition("SWP104", sources),
        Definition::Native { parameters }
    );
}

#[test]
fn nx_swp104_family_follows_its_parameter_class() {
    let sweep = |class| {
        label_definition(
            "SWP104",
            LabelSources {
                sweep_class: class,
                ..LabelSources::default()
            },
        )
    };
    assert_eq!(
        sweep(Some("UGS::SWEEP_revolved_parms_mbf")),
        Definition::Revolve
    );
    assert_eq!(sweep(Some("UGS::SWEEP_swept_parms")), Definition::Sweep);
    for class in [
        Some("UGS::SWEEP_cable_parms"),
        Some("UGS::CM_profile"),
        None,
    ] {
        assert!(
            matches!(sweep(class), Definition::Native { .. }),
            "{class:?}"
        );
    }
}

#[test]
fn nx_skin_definition_follows_its_parameter_class() {
    let skin = |class| {
        label_definition(
            "SKIN",
            LabelSources {
                skin_class: class,
                ..LabelSources::default()
            },
        )
    };
    assert_eq!(skin(Some("UGS::FF_SWEPT_PARMS")), Definition::Sweep);
    assert_eq!(skin(Some("UGS::FF_RULED_PARMS")), Definition::RuledSurface);
    assert_eq!(
        skin(Some("UGS::FF_BOUNDED_PLANE_PARMS")),
        Definition::BoundedPlane
    );
    for class in [Some("UGS::SKIN_PARMS"), Some("UGS::OTHER"), None] {
        assert!(
            matches!(skin(class), Definition::Native { .. }),
            "{class:?}"
        );
    }
}
