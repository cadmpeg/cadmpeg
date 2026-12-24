// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{CornerStyle, FilletProfile, FilletSet};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_measure::{MeasureInput, MeasureOptions, Measurer, Selection};

use crate::loss::F3dLossCode;
use crate::F3dCodec;

/// The checks read one decode of the 1.28 MB controller.
#[test]
fn controller_1wire_rgbw_corpus_decode() {
    let bytes = include_bytes!("../../../../corpus/f3d/1WireRGBWController.f3d");
    let decoded = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    controller_manifest_feature_families_and_closed_bodies(&decoded);
    controller_1wire_rgbw_corpus_decodes_display_names(&decoded);
    compact_angle_planes_turn_about_their_sketch_lines(&decoded);
    controller_fillets_state_the_settings_of_padded_flag_runs(&decoded);
}

/// Three angle planes store one selection, which names a sketch line. The
/// lines run along -y, +x, and +z.
fn compact_angle_planes_turn_about_their_sketch_lines(decoded: &DecodeResult) {
    use cadmpeg_ir::design::construction::{InputReference, Relation};
    use cadmpeg_ir::design::ops::datum::DatumElement;
    use cadmpeg_ir::geometry::InlineSurface;
    use cadmpeg_ir::math::Vector3;

    let mut references = Vec::new();
    for feature in &decoded.ir().design.features {
        let FeatureOperation::Datum(datum) = &feature.definition.operation else {
            continue;
        };
        let DatumElement::Plane(plane) = &datum.element else {
            continue;
        };
        let [axis, parent] = plane.inputs.as_slice() else {
            continue;
        };
        if parent
            .role
            .as_ref()
            .is_none_or(|role| role.relation != Relation::Angle)
        {
            continue;
        }
        let [axis, parent] = [axis, parent].map(|input| {
            let Some(InputReference::Picks(selection)) = &input.reference else {
                panic!("an angle plane input without picks")
            };
            let Picks::Named(picks) = &selection.picks else {
                panic!("an unread angle plane input")
            };
            let [pick] = picks.as_slice() else {
                panic!("one pick for each input")
            };
            pick
        });
        assert!(matches!(axis.target, PickTarget::SketchEntity(_)));
        let Some(InlineSurface::Plane(surface)) = parent
            .witness
            .as_ref()
            .and_then(|witness| witness.surface.as_ref())
        else {
            panic!("a witness plane")
        };
        references.push(*surface.frame().axis());
    }
    let expected = [
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(0.0, 1.0, 0.0),
    ];
    assert_eq!(references.len(), expected.len());
    for (reference, expected) in references.into_iter().zip(expected) {
        assert!(
            (Vector3::from(reference) - expected).norm() < 1e-9,
            "{reference:?}"
        );
    }
    let assumed = decoded.report().losses.iter().filter(|loss| {
        loss.code == crate::loss::F3dLossCode::WorkPlaneInputRolesUnchecked.kind()
            && loss
                .message
                .contains("the decoder assumed (open item DR-12)")
    });
    assert_eq!(assumed.count(), expected.len());
}

/// Every Fillet of the controller stores nonzero padding in its current flag
/// run, and one set of tangent-continuous edges with rolling-ball corners.
fn controller_fillets_state_the_settings_of_padded_flag_runs(decoded: &DecodeResult) {
    let mut fillets = 0;
    for feature in &decoded.ir().design.features {
        let FeatureOperation::Fillet(fillet) = &feature.definition.operation else {
            continue;
        };
        fillets += 1;
        assert_eq!(
            fillet.controls.corner_style,
            Some(CornerStyle::RollingBall),
            "{:?}",
            feature.name
        );
        let [FilletSet::Edges { section, .. }] = fillet.sets.as_slice() else {
            panic!("{:?}: {:?}", feature.name, fillet.sets);
        };
        assert_eq!(section.profile, Some(FilletProfile::Circular));
    }
    assert_eq!(fillets, 5);
    let padding = F3dLossCode::FeatureFilletPaddingAssumed.kind();
    assert_eq!(
        decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == padding)
            .count(),
        fillets
    );
}

fn controller_manifest_feature_families_and_closed_bodies(decoded: &DecodeResult) {
    let ir = decoded.ir();
    let validation = cadmpeg_ir::validate_neutral(ir).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    assert!(ir.design.features.len() > 1);
    let operations = ir
        .design
        .features
        .iter()
        .map(|feature| &feature.definition.operation)
        .collect::<Vec<_>>();
    assert!(operations.iter().any(|op| match op {
        FeatureOperation::Extrude(extrude) => match &extrude.profile.picks {
            Picks::Named(picks) => {
                !picks.as_slice().is_empty()
                    && picks
                        .as_slice()
                        .iter()
                        .all(|pick| matches!(pick.target, PickTarget::SketchRegion { .. }))
            }
            _ => false,
        },
        _ => false,
    }));
    assert!(operations
        .iter()
        .any(|op| matches!(op, FeatureOperation::Fillet(_))));
    assert!(operations
        .iter()
        .any(|op| matches!(op, FeatureOperation::Chamfer(_))));
    assert!(ir
        .design
        .sketch_entities
        .iter()
        .any(|entity| entity.construction == Some(true)));

    let bodies = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Solid)
        .map(|body| body.id.clone())
        .collect::<Vec<_>>();
    assert!(!bodies.is_empty());
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
    let report = Measurer::new(
        MeasureInput {
            ir,
            fidelity: None,
            geometry_transferred: true,
        },
        MeasureOptions::default(),
    )
    .measure(
        &ctx,
        &Selection {
            bodies: bodies.clone(),
            ..Selection::default()
        },
    )
    .unwrap();
    assert_eq!(report.bodies().len(), bodies.len());
    for body in report.bodies() {
        assert!(!body.shells().is_empty());
        assert!(body.shells().iter().all(|shell| *shell.closed()));
    }
    ctx.finish_session().unwrap();
}

fn controller_1wire_rgbw_corpus_decodes_display_names(decoded: &DecodeResult) {
    let ir = decoded.ir();

    let body_names: Vec<&str> = ir
        .geometry
        .bodies
        .iter()
        .filter_map(|b| b.name.as_deref())
        .collect();
    assert!(
        body_names.contains(&"Bottom"),
        "Bottom body name expected in {body_names:?}"
    );
    assert!(
        body_names.contains(&"Top"),
        "Top body name expected in {body_names:?}"
    );

    let sketch_names: Vec<&str> = ir
        .design
        .features
        .iter()
        .filter(|feature| matches!(feature.definition.operation, FeatureOperation::Sketch(_)))
        .filter_map(|feature| feature.name.as_deref())
        .collect();
    for name in ["DJ Jack", "InnerLip", "ClipesLeft"] {
        assert!(
            sketch_names.contains(&name),
            "{name} sketch expected in {sketch_names:?}"
        );
    }

    let feature_names: Vec<&str> = ir
        .design
        .features
        .iter()
        .filter_map(|f| f.name.as_deref())
        .collect();
    assert!(
        feature_names.contains(&"DJ Jack"),
        "DJ Jack feature expected in {feature_names:?}"
    );
    assert!(
        feature_names.contains(&"InnerLip"),
        "InnerLip feature expected in {feature_names:?}"
    );
    assert!(
        feature_names.contains(&"ClipesLeft"),
        "ClipesLeft feature expected in {feature_names:?}"
    );

    let losses = &decoded.report().losses;
    let composed_losses: Vec<_> = losses
        .iter()
        .filter(|loss| {
            loss.code
                == crate::loss::F3dLossCode::SketchNameComposedFromFeatureOrdinal
                    .note("")
                    .code
        })
        .collect();
    assert_eq!(
        composed_losses.len(),
        1,
        "expected exactly one composed sketch name loss note for the remaining 5 default-named sketches"
    );
    assert!(
        composed_losses[0].message.contains("5 sketch name(s)"),
        "composed sketch names loss note must report exactly 5 default sketches, got: {:?}",
        composed_losses[0].message
    );
}
