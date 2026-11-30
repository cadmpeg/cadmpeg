// SPDX-License-Identifier: Apache-2.0

use super::{bind_sketch_text_extrude_profiles, SketchTextExtrudeCandidate, SketchTextPick};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use crate::records::sketch_geometry::SketchText;
use cadmpeg_ir::features::profiles::{PlanarProfileRef, ProfileRef};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::sketches::{
    SketchEntity, SketchEntityId, SketchGeometry, SketchGeometryDefinition, SketchId,
};

const STREAM: &str = "f3d:Design/BulkStream.dat";
const SCOPE: &str = "f3d:Design/BulkStream.dat:scope#12";

fn code(code: F3dLossCode) -> String {
    code.note("").code.local_code().to_owned()
}

fn sketch(name: &str) -> SketchId {
    SketchId::mint(format!("synthetic:test:id#f3d:sketch:{name}")).unwrap()
}

fn text(stream: &str, record_index: u32, owner: u32) -> SketchText {
    let mut text = crate::test_support::sketch_text::neutral_text_record();
    text.id = format!("{stream}:sketch-text#{record_index}");
    text.record_index = record_index;
    text.owner_reference = owner;
    text
}

fn entity(sketch_name: &str, text: &SketchText) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(format!("synthetic:test:id#f3d:text:{}", text.record_index)).unwrap(),
        sketch(sketch_name),
        SketchGeometry::try_from(SketchGeometryDefinition::Point {
            position: Point2::new(0.0, 0.0),
        })
        .unwrap(),
    )
    .with_native_ref(Some(text.id.clone()))
}

fn candidate(picks: &[(u64, u32)]) -> SketchTextExtrudeCandidate {
    SketchTextExtrudeCandidate {
        scope_id: SCOPE.to_owned(),
        picks: picks
            .iter()
            .map(|&(sketch_entity, text_record)| SketchTextPick {
                sketch_entity,
                text_record,
            })
            .collect(),
    }
}

fn plate() -> ProfileRef {
    ProfileRef::Planar(PlanarProfileRef::Sketch(sketch("plate")))
}

/// The profile that the extrusion of the picks binds, and its losses.
fn bind(
    picks: &[(u64, u32)],
    texts: &[SketchText],
    entities: &[SketchEntity],
) -> (ProfileRef, Vec<String>) {
    let scope = DesignParameterScope::empty(SCOPE, DesignScopePayload::Extrude(None), 12);
    let mut extrusion = crate::test_support::extrusion::new_body(&scope, plate());
    let extrusions = std::slice::from_mut(&mut extrusion);
    let losses =
        bind_sketch_text_extrude_profiles(extrusions, &[candidate(picks)], texts, entities);
    (
        extrusion.profile,
        losses
            .iter()
            .map(|loss| loss.code.local_code().to_owned())
            .collect(),
    )
}

#[test]
fn text_picks_become_a_profile_of_their_text_entities_in_pick_order() {
    let texts = [text(STREAM, 900, 172), text(STREAM, 901, 172)];
    let entities = [entity("letters", &texts[0]), entity("letters", &texts[1])];
    let (profile, losses) = bind(&[(172, 901), (172, 900)], &texts, &entities);
    assert!(losses.is_empty());
    assert_eq!(
        &profile,
        &ProfileRef::Planar(
            PlanarProfileRef::sketch_entities(
                sketch("letters"),
                vec![entities[1].id().clone(), entities[0].id().clone()],
            )
            .unwrap()
        )
    );
}

#[test]
fn picks_that_name_no_text_of_the_operand_sketch_keep_the_profile() {
    let cases = [
        ("owner", text(STREAM, 900, 173)),
        ("stream", text("f3d:Other/BulkStream.dat", 900, 172)),
        ("record", text(STREAM, 901, 172)),
    ];
    for (label, text) in cases {
        let entities = [entity("letters", &text)];
        let texts = [text];
        let (profile, losses) = bind(&[(172, 900)], &texts, &entities);
        assert_eq!(profile, plate(), "{label}");
        assert!(losses.is_empty(), "{label}");
        let (profile, losses) = bind(&[(172, 900), (172, 900)], &texts, &entities);
        assert_eq!(profile, plate(), "{label}");
        assert_eq!(
            losses,
            [code(F3dLossCode::FeatureExtrudeProfileGroupNative)],
            "{label}"
        );
    }
}

#[test]
fn text_without_one_entity_on_one_sketch_leaves_a_native_profile() {
    let texts = [text(STREAM, 900, 172), text(STREAM, 901, 172)];
    let cases = [
        ("unprojected", vec![entity("letters", &texts[0])]),
        (
            "two sketches",
            vec![entity("letters", &texts[0]), entity("other", &texts[1])],
        ),
        (
            "duplicate",
            vec![
                entity("letters", &texts[0]),
                entity("letters", &texts[1]),
                entity("letters", &texts[1]),
            ],
        ),
    ];
    for (label, entities) in cases {
        let (profile, losses) = bind(&[(172, 900), (172, 901)], &texts, &entities);
        assert_eq!(
            &profile,
            &ProfileRef::Planar(PlanarProfileRef::Native(SCOPE.to_owned())),
            "{label}"
        );
        assert_eq!(
            losses,
            [code(F3dLossCode::FeatureExtrudeSketchTextSkipped)],
            "{label}"
        );
    }
}

#[test]
fn a_text_extrude_that_no_extrusion_states_has_a_loss() {
    let texts = [text(STREAM, 900, 172)];
    let entities = [entity("letters", &texts[0])];
    let losses =
        bind_sketch_text_extrude_profiles(&mut [], &[candidate(&[(172, 900)])], &texts, &entities)
            .iter()
            .map(|loss| loss.code.local_code().to_owned())
            .collect::<Vec<_>>();
    assert_eq!(losses, [code(F3dLossCode::FeatureExtrudeSketchTextSkipped)]);
}
