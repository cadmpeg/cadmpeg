// SPDX-License-Identifier: Apache-2.0
//! The construction entity that a projected sketch curve takes as its source in
//! the design of a whole document.

use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::math::{Point3, Vector3};

use super::timeline;
use crate::design_v11::body::tests::{scope_at, work_plane, SCOPE, STREAM};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::sketch_geometry::{
    SketchCurveGeometry, SketchCurveIdentity, SketchDerivation, SketchDerivationDatumSource,
};

const PLANE: u32 = 41;
const OWNER: u32 = 9;
const CURVE: u32 = 30;
const MEMBER: u32 = 201;

fn curve() -> SketchCurveIdentity {
    SketchCurveIdentity {
        id: format!("{STREAM}:sketch-curve#{CURVE}"),
        record_index: CURVE,
        owner_reference: Some(OWNER),
        geometry_group: None,
        class_tag: "375".to_owned().try_into().unwrap(),
        byte_offset: 0,
        geometry_offset: 0,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(1).unwrap(),
        secondary_id: 0,
        geometry: Some(
            SketchCurveGeometry::line(
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(10.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0).unit().unwrap(),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        ),
        planar_z_noise: None,
        tail_marker: Some(0),
        construction: Some(false),
        fixed: Some(false),
    }
}

fn derivation() -> SketchDerivation {
    SketchDerivation {
        id: format!("{STREAM}:sketch-derivation#100"),
        record_index: 100,
        byte_offset: 100,
        version: 1,
        projected: true,
        kind: 3,
        sketch_reference: SCOPE,
        source_reference: 200,
        results: vec![Some(CURVE)],
        resolved_source: None,
        resolved_sketch_source: None,
        datum_source: Some(SketchDerivationDatumSource {
            member_record_index: MEMBER,
            entity_record_index: PLANE - 1,
        }),
        sibling_candidates: Vec::new(),
        sibling_occurrence_records: Vec::new(),
        assumed_source: None,
        source_places: None,
    }
}

/// The target of the source of the projected curve, and the number of losses of
/// a native source, where the timeline has the records `items`.
fn source(items: [u32; 2]) -> (PickTarget, usize) {
    let scopes = [
        work_plane(PLANE),
        scope_at(DesignFeatureKind::Sketch, SCOPE),
    ];
    let (mut placement, _) = crate::design::test_support::placed_sketch(2, SCOPE, u64::from(OWNER));
    placement.id = format!("{STREAM}:design-sketch-placement#2");
    let mut ir = cadmpeg_ir::CadIr::empty();
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let mut losses = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        let native = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d"));
        cadmpeg_f3d_native::native::set_parameter_scopes_arena(ctx, native, &scopes).unwrap();
        native
            .set_arena(
                ctx,
                "design_feature_timelines",
                &[timeline(STREAM, 0, &items.map(u64::from))],
            )
            .unwrap();
        native
            .set_arena(ctx, "design_sketch_placements", &[placement])
            .unwrap();
        native
            .set_arena(ctx, "sketch_curve_identities", &[curve()])
            .unwrap();
        native
            .set_arena(ctx, "sketch_derivations", &[derivation()])
            .unwrap();
        crate::design_v11::project(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            cadmpeg_core::decode::DecodeDepth::Design,
            &std::collections::HashMap::new(),
            crate::design_v11::Reads::default(),
            &mut losses,
        )
        .unwrap();
    });
    let picks = ir
        .design
        .sketch_entities
        .iter()
        .filter_map(|entity| {
            let EntityDefinition::Defined { form, .. } = &entity.definition else {
                return None;
            };
            let EntityForm::Derived(derivation) = form.as_ref() else {
                return None;
            };
            let Picks::Named(picks) = &derivation.source.picks else {
                return None;
            };
            Some(picks.as_slice().to_vec())
        })
        .flatten()
        .collect::<Vec<_>>();
    let [pick] = picks.as_slice() else {
        panic!("one source: {picks:#?}");
    };
    assert_eq!(
        pick.native.as_ref().map(|native| &native.value),
        Some(&NativeNameValue::Integers(vec![i64::from(MEMBER)]))
    );
    let native = F3dLossCode::DesignSketchDerivationSourceNative.kind();
    let native = losses.iter().filter(|loss| loss.code == native).count();
    (pick.target.clone(), native)
}

#[test]
fn a_work_plane_source_is_stated_without_a_native_loss_only_before_the_sketch() {
    let plane = crate::record_ids::neutral_feature_id(&work_plane(PLANE));
    let stated = PickTarget::Datum {
        feature: plane,
        part: None,
    };
    assert_eq!(source([PLANE, SCOPE]), (stated, 0));
    assert_eq!(
        source([SCOPE, PLANE]),
        (PickTarget::Native { within: None }, 1)
    );
}
