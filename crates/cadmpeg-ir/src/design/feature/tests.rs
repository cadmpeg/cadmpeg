// SPDX-License-Identifier: Apache-2.0
//! The native geometry statement on the wire.

use super::{FeatureOperation, NativeGeometry};
use cadmpeg_core::serde_erase::json;

#[test]
fn native_geometry_round_trips_with_unknown_absent() {
    for (geometry, wire) in [
        (None, None),
        (Some(NativeGeometry::None), Some("none")),
        (Some(NativeGeometry::Unread), Some("unread")),
    ] {
        let mut operation = FeatureOperation::native(crate::codec_name!("test:object"));
        let FeatureOperation::Native {
            geometry: field, ..
        } = &mut operation
        else {
            panic!("native operation");
        };
        *field = geometry;
        let value = json::to_value(&operation).unwrap();
        match wire {
            Some(wire) => assert_eq!(value["value"]["geometry"].as_str(), Some(wire)),
            None => assert!(value["value"].get("geometry").is_none()),
        }
        assert_eq!(
            json::from_value::<FeatureOperation>(value).unwrap(),
            operation
        );
    }
}

#[test]
fn promote_leading_new_body_promotes_join_on_solid_rib_and_boundary_fill() {
    use crate::design::ids::SketchId;
    use crate::design::ops::surface::BoundaryFill;
    use crate::design::ops::swept::{Extrude, Rib};
    use crate::design::options::{Boolean, BooleanOp, SolidOutput};
    use crate::design::selection::{Anchor, OrderedSelection, PickTarget, Picked, SetSelection};

    let join = || {
        Some(Boolean::Apply {
            op: BooleanOp::Join,
            targets: None,
        })
    };
    let cut = || {
        Some(Boolean::Apply {
            op: BooleanOp::Cut,
            targets: None,
        })
    };
    let sketch = SketchId::mint("test:design:sketch#1").unwrap();
    let profile = OrderedSelection::one(Anchor::Input, Picked::new(PickTarget::Sketch(sketch)));
    let mut extrude = FeatureOperation::Extrude(Box::new(Extrude::new(
        profile.clone(),
        SolidOutput {
            boolean: join(),
            ..SolidOutput::new()
        },
    )));
    assert_eq!(
        extrude.promote_leading_new_body(),
        Some("definition.operation.value.output.boolean")
    );
    assert_eq!(
        extrude.solid_output().unwrap().boolean,
        Some(Boolean::NewBody)
    );
    assert_eq!(extrude.promote_leading_new_body(), None);

    let mut cut_extrude = FeatureOperation::Extrude(Box::new(Extrude::new(
        profile.clone(),
        SolidOutput {
            boolean: cut(),
            ..SolidOutput::new()
        },
    )));
    assert_eq!(cut_extrude.promote_leading_new_body(), None);
    assert_eq!(cut_extrude.solid_output().unwrap().boolean, cut());

    let mut rib = FeatureOperation::Rib(Box::new(Rib {
        boolean: join(),
        ..Rib::new(profile)
    }));
    assert_eq!(
        rib.promote_leading_new_body(),
        Some("definition.operation.value.boolean")
    );
    let FeatureOperation::Rib(rib) = rib else {
        panic!("expected rib");
    };
    assert_eq!(rib.boolean, Some(Boolean::NewBody));

    let mut fill = FeatureOperation::BoundaryFill(Box::new(BoundaryFill {
        boolean: join(),
        ..BoundaryFill::new(
            SetSelection::one(
                Anchor::Input,
                Picked::new(PickTarget::Native { within: None }),
            ),
            vec![],
        )
    }));
    assert_eq!(
        fill.promote_leading_new_body(),
        Some("definition.operation.value.boolean")
    );
    let FeatureOperation::BoundaryFill(fill) = fill else {
        panic!("expected boundary fill");
    };
    assert_eq!(fill.boolean, Some(Boolean::NewBody));
}
