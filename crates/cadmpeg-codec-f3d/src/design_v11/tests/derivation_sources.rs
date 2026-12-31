// SPDX-License-Identifier: Apache-2.0
//! What the source of a projected sketch curve states in the design of a whole
//! document.

use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm};
use cadmpeg_ir::design::selection::{PickContext, PickTarget, Picked, Picks};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{CadIr, Exactness, ExternalDocument};

use super::timeline;
use crate::design_v11::body::tests::mirror_plane_placement::{placed_at, with_part};
use crate::design_v11::body::tests::{scope_at, work_plane, Document, SCOPE, STREAM};
use crate::design_v11::exactness::{Mark, MarkOwner};
use crate::design_v11::extrude::tests::profile_place::place;
use crate::design_v11::Projected;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::derived_base::FAMILY;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::sketch_geometry::{
    SketchCurveGeometry, SketchCurveIdentity, SketchDerivation, SketchDerivationDatumSource,
    SketchDerivationEntityKind, SketchDerivationPlaces, SketchDerivationResolvedSource,
};

const DERIVE: u32 = 31;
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
        recipe_search_exhausted: false,
        sibling_occurrence_records: Vec::new(),
        assumed_source: None,
        source_places: None,
    }
}

/// The design, the losses and the projection, where the timeline has the records `items` and the
/// root component holds one occurrence `1` of a part.
fn design(items: &[u32], derivations: &[SketchDerivation]) -> (CadIr, Vec<LossNote>, Projected) {
    let scopes = [
        scope_at(DesignFeatureKind::native(FAMILY), DERIVE),
        work_plane(PLANE),
        scope_at(DesignFeatureKind::Sketch, SCOPE),
    ]
    .into_iter()
    .filter(|scope| items.contains(&scope.record_index))
    .collect::<Vec<_>>();
    let items = items.iter().copied().map(u64::from).collect::<Vec<_>>();
    let (mut placement, _) = crate::design::test_support::placed_sketch(2, SCOPE, u64::from(OWNER));
    placement.id = format!("{STREAM}:design-sketch-placement#2");
    let mut ir = CadIr::empty();
    let product = with_part(Document::new([]), false, &["1"]);
    let [root, part] = product.definitions.as_slice() else {
        panic!("the root component and the part");
    };
    let mut file = ProductDefinition::root(root.id.clone(), ExternalDocument::default());
    file.occurrences.clone_from(&root.occurrences);
    ir.model.product_definitions = vec![file, part.clone()];
    ir.model.occurrences.clone_from(&product.occurrences);
    let mut losses = Vec::new();
    let mut projected = Projected::default();
    crate::test_support::with_decode_context(|ctx| {
        let native = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d"));
        cadmpeg_f3d_native::native::set_parameter_scopes_arena(ctx, native, &scopes).unwrap();
        native
            .set_arena(
                ctx,
                "design_feature_timelines",
                &[timeline(STREAM, 0, &items)],
            )
            .unwrap();
        native
            .set_arena(ctx, "design_sketch_placements", &[placement])
            .unwrap();
        native
            .set_arena(ctx, "sketch_curve_identities", &[curve()])
            .unwrap();
        native
            .set_arena(ctx, "sketch_derivations", derivations)
            .unwrap();
        projected = crate::design_v11::project(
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
    (ir, losses, projected)
}

/// The source of the projected curve and the losses.
fn source(items: [u32; 2], derivation: SketchDerivation) -> (Picked, Vec<LossNote>) {
    let (ir, losses, _) = design(&items, &[derivation]);
    (picked(&ir), losses)
}

/// What `marks` state of the field `field` of the source.
fn exactness_of(marks: &[Mark], field: &str) -> Vec<Exactness> {
    let field = format!("source.picks.value.0.{field}");
    marks
        .iter()
        .filter(|mark| {
            matches!(mark.owner, MarkOwner::SketchEntity(_)) && mark.field.ends_with(&field)
        })
        .map(|mark| mark.exactness)
        .collect()
}

fn picked(ir: &CadIr) -> Picked {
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
    pick.clone()
}

fn count(losses: &[LossNote], code: F3dLossCode) -> usize {
    let code = code.kind();
    losses.iter().filter(|loss| loss.code == code).count()
}

#[test]
fn a_work_plane_source_is_stated_without_a_native_loss_only_before_the_sketch() {
    let plane = crate::record_ids::neutral_feature_id(&work_plane(PLANE));
    let stated = PickTarget::Datum {
        feature: plane,
        part: None,
    };
    for (items, target, native) in [
        ([PLANE, SCOPE], stated, 0),
        ([SCOPE, PLANE], PickTarget::Native { within: None }, 1),
    ] {
        let (pick, losses) = source(items, derivation());
        assert_eq!(pick.target, target);
        assert_eq!(
            count(&losses, F3dLossCode::DesignSketchDerivationSourceNative),
            native
        );
        assert_eq!(
            count(&losses, F3dLossCode::DesignSketchDerivationSourceAssumed),
            1 - native
        );
    }
}

#[test]
fn a_work_plane_source_is_marked_as_inferred() {
    let inferred = |items: &[u32]| {
        let (.., projected) = design(items, &[derivation()]);
        exactness_of(&projected.marks, "target")
    };
    assert_eq!(inferred(&[PLANE, SCOPE]), [Exactness::Inferred]);
    assert_eq!(inferred(&[SCOPE, PLANE]), []);
}

#[test]
fn a_sketch_derivation_names_no_source_for_a_derived_base_feature() {
    let items = [DERIVE, PLANE, SCOPE];
    let derive = |derivations: &[SketchDerivation]| {
        let (ir, losses, _) = design(&items, derivations);
        let id = crate::record_ids::neutral_feature_id(&scope_at(
            DesignFeatureKind::native(FAMILY),
            DERIVE,
        ));
        let mut features = ir.design.features.iter();
        let feature = features.find(|feature| feature.id == id).cloned();
        let codes = [
            F3dLossCode::FeatureNativeValueOmitted,
            F3dLossCode::FeatureDesignOperandOmitted,
        ];
        (feature.unwrap(), codes.map(|code| count(&losses, code)))
    };
    assert_eq!(derive(&[derivation()]), derive(&[]));
    let (ir, ..) = design(&items, &[derivation()]);
    assert!(matches!(picked(&ir).target, PickTarget::Datum { .. }));
}

/// cadir-v11.md §5.8: a pick resolves in the component of its feature unless its
/// context names another one.
#[test]
fn a_source_in_the_component_of_the_second_locator_states_its_occurrence_and_a_loss() {
    let placed = Some(PickContext::Occurrence(placed_at("1")));
    for (own, assumed, context) in [
        (&[][..], true, placed.clone()),
        (&[], false, placed),
        (&["1"], true, None),
    ] {
        let (ir, losses, projected) = design(
            &[PLANE, SCOPE],
            &[SketchDerivation {
                datum_source: None,
                resolved_source: Some(SketchDerivationResolvedSource {
                    member_record_index: MEMBER,
                    state_id: 1,
                    brep_source: Some("BREP.b.smbh".to_owned()),
                    entity_kind: SketchDerivationEntityKind::Face,
                    slot: 10,
                    history_assumed: false,
                    every_name: false,
                }),
                source_places: Some(SketchDerivationPlaces {
                    own: place(own, 0.0),
                    source: place(&["1"], 0.0),
                    assumed,
                }),
                ..derivation()
            }],
        );
        let pick = picked(&ir);
        let inferred = if assumed && context.is_some() {
            vec![Exactness::Inferred]
        } else {
            Vec::new()
        };
        assert_eq!(exactness_of(&projected.marks, "context"), inferred);
        let placed = projected.placed_sources.contains(&derivation().id);
        assert_eq!(placed, context.is_some());
        assert_eq!(
            count(&losses, F3dLossCode::DesignSketchDerivationComponentAssumed),
            usize::from(assumed && context.is_some())
        );
        assert_eq!(pick.context, context);
    }
}
