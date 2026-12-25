// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn bind_extrude_profile_selections_lpt_matches_single_thread_order() {
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};
    use crate::design::sketches::SketchFrame;

    crate::test_support::with_decode_context(|ctx| {
        let mut sketches = Vec::new();
        let mut entities = Vec::new();
        let mut curves = Vec::new();
        let mut scopes = Vec::new();
        let mut extrusions = Vec::new();

        // Varying entity counts per sketch force LPT reordering relative to input order,
        // plus two intentionally unresolved items to assert deterministic loss commit order.
        for sketch_idx in 0..8_u32 {
            let sketch_id = SketchId::mint(format!("f3d:model:sketch#lpt_{sketch_idx}")).unwrap();
            let mut profile_uses = Vec::new();
            let extra = if sketch_idx % 2 == 0 {
                usize::try_from(sketch_idx).unwrap_or(0) * 3
            } else {
                0
            };
            for k in 0..=extra {
                let e_id = SketchEntityId::mint(format!("f3d:sketch:entity#lpt_{sketch_idx}_{k}"))
                    .unwrap();
                entities.push(SketchEntity::new(
                    e_id.clone(),
                    sketch_id.clone(),
                    SketchGeometry::circle(
                        Point2::new(f64::from(u32::try_from(k).unwrap_or(0)) * 10.0, 0.0),
                        Length::new(1.5).unwrap(),
                    )
                    .unwrap(),
                ));
                if k == 0 {
                    profile_uses.push(SketchEntityUse {
                        entity: e_id,
                        reversed: false,
                    });
                }
            }
            sketches.push(Sketch {
                id: sketch_id,
                name: None,
                visible: None,
                frame: SketchFrame::new(
                    Point3::new(0.0, 0.0, f64::from(sketch_idx)),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
                origin: None,
                profiles: vec![profile_uses],
                native_ref: None,
            });
            let scope_idx = 10 + sketch_idx * 10;
            let op_idx = 200 + sketch_idx * 10;
            let region_idx = 300 + sketch_idx * 10;
            let missing_primary = if sketch_idx == 2 || sketch_idx == 5 {
                9999 + sketch_idx
            } else {
                100 + sketch_idx
            };
            if missing_primary < 9000 {
                curves.push(stream_sketch_curve(
                    20 + sketch_idx,
                    u64::from(100 + sketch_idx),
                    0,
                ));
            }
            scopes.push(circle_region_scope(
                scope_idx,
                op_idx,
                region_idx,
                missing_primary,
            ));
        }
        for (sketch_idx, scope) in scopes.iter().enumerate() {
            extrusions.push(crate::test_support::extrusion::new_body(
                scope,
                ProfileRef::Planar(PlanarProfileRef::Sketch(
                    SketchId::mint(format!("f3d:model:sketch#lpt_{sketch_idx}")).unwrap(),
                )),
            ));
        }

        let work_batch = ProfileGeometryWork::new();
        let mut batch_extrusions = extrusions.clone();
        let batch_losses = bind_sketch_profiles(
            ctx,
            &mut batch_extrusions,
            &sketches,
            &entities,
            &curves,
            &work_batch,
        );

        let mut serial_losses = Vec::new();
        let mut serial_extrusions = extrusions;
        for ext in &mut serial_extrusions {
            let work_single = ProfileGeometryWork::new();
            let losses = bind_sketch_profiles(
                ctx,
                std::slice::from_mut(ext),
                &sketches,
                &entities,
                &curves,
                &work_single,
            );
            serial_losses.extend(losses);
        }

        let batch_profiles: Vec<_> = batch_extrusions.into_iter().map(|e| e.profile).collect();
        let serial_profiles: Vec<_> = serial_extrusions.into_iter().map(|e| e.profile).collect();
        assert_eq!(batch_profiles, serial_profiles);
        assert_eq!(batch_losses, serial_losses);
    });
}
