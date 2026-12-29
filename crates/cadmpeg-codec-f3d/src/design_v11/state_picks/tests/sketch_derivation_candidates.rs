// SPDX-License-Identifier: Apache-2.0
//! Sibling-history sketch derivation candidates bind only when exactly one
//! candidate entity is uniquely live in the sketch's entering stored state.

use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm, Planar, Sketch, SketchEntity};
use cadmpeg_ir::design::selection::{Members, PickContext, Picks};

use super::super::{assumed_source_losses, ScopePickRequest, ASSUMED_SOURCE_NOTES};
use super::*;
use cadmpeg_f3d_native::records::sketch_geometry::{
    SketchDerivation, SketchDerivationAssumedSource, SketchDerivationEntityKind,
    SketchDerivationPlaces, SketchDerivationResolvedSource,
};

fn candidate(brep: &str, slot: i64) -> SketchDerivationResolvedSource {
    SketchDerivationResolvedSource {
        member_record_index: 201,
        state_id: 1,
        brep_source: Some(brep.to_owned()),
        entity_kind: SketchDerivationEntityKind::Face,
        slot,
        history_assumed: false,
        every_name: false,
    }
}

fn run_resolve_with_model(
    live_faces: &[&str],
    candidates: Vec<SketchDerivationResolvedSource>,
    occurrence_records: Vec<u32>,
    transform: Option<cadmpeg_ir::transform::Transform>,
) -> Option<Vec<EntityRef>> {
    resolve_with_losses(
        live_faces,
        (None, candidates),
        occurrence_records,
        transform,
    )
    .0
}

fn resolve_with_losses(
    live_faces: &[&str],
    (resolved_source, candidates): (
        Option<SketchDerivationResolvedSource>,
        Vec<SketchDerivationResolvedSource>,
    ),
    occurrence_records: Vec<u32>,
    transform: Option<cadmpeg_ir::transform::Transform>,
) -> (Option<Vec<EntityRef>>, Vec<LossNote>) {
    let occurrences = occurrence_records.clone();
    let bound = bind(
        live_faces,
        &occurrences,
        transform,
        (201, 1),
        |derivation| {
            derivation.resolved_source = resolved_source;
            derivation.sibling_candidates = candidates;
            derivation.sibling_occurrence_records = occurrence_records;
        },
    );
    (bound.resolved, bound.losses)
}

struct Bound {
    resolved: Option<Vec<EntityRef>>,
    marks: Vec<Mark>,
    losses: Vec<LossNote>,
}

fn bind(
    live_faces: &[&str],
    occurrence_records: &[u32],
    transform: Option<cadmpeg_ir::transform::Transform>,
    pick: (u32, usize),
    fill: impl FnOnce(&mut SketchDerivation),
) -> Bound {
    bind_in_context(
        live_faces,
        (occurrence_records, transform),
        pick,
        (None, false),
        fill,
    )
}

/// Bind the pick with the context `context`, where the projection states the
/// place of the source if `placed`.
fn bind_in_context(
    live_faces: &[&str],
    (occurrence_records, transform): (&[u32], Option<cadmpeg_ir::transform::Transform>),
    (picked, count): (u32, usize),
    (context, placed): (Option<PickContext>, bool),
    fill: impl FnOnce(&mut SketchDerivation),
) -> Bound {
    let sketch_id = SketchId::mint("f3d:model:sketch#1").unwrap();
    let f1 = FeatureId::mint("f3d:model:feature#1").unwrap();
    let f2 = FeatureId::mint("f3d:model:feature#2").unwrap();
    let feat1 = feature(
        f1.as_str(),
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let feat2 = feature(
        f2.as_str(),
        Some(&format!("{STREAM}:design-parameter-scope#{SCOPE}")),
        FeatureOperation::Sketch(sketch_id.clone()),
    );
    let mut topology = Topology::default();
    for fid in live_faces {
        topology.faces.push(bare_face(fid));
    }
    let (mut ir, def_id) = base_ir(vec![feat1, feat2], Some((&f1, topology)));
    ir.geometry.faces = live_faces.iter().copied().map(bare_face).collect();
    let mut records = Records::default();
    if !occurrence_records.is_empty() {
        let proto_id = ProductDefinitionId::mint("f3d:model:component#proto-a").unwrap();
        let mut proto = ir.model.product_definitions[0].clone();
        proto.id = proto_id.clone();
        proto.bodies =
            vec![cadmpeg_ir::ids::BodyId::mint("f3d:brep/live.smbh/brep:entity#1").unwrap()];
        proto.occurrences.clear();
        ir.model.product_definitions.push(proto);
        let occ_native = format!("{STREAM}:design-component-occurrence#300");
        let mut occ = cadmpeg_ir::products::Occurrence::new(
            cadmpeg_ir::ids::OccurrenceId::mint("f3d:model:occurrence#occ-a").unwrap(),
            proto_id,
            transform,
        );
        occ.native_ref = Some(cadmpeg_ir::ids::Identity::new(occ_native.clone()).unwrap());
        ir.model.occurrences.push(occ);
        records.design_component_occurrences.push(
            cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence::try_new(
                cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrenceDraft {
                    id: occ_native,
                    class_tag: "323".to_owned().try_into().unwrap(),
                    record_index: 300,
                    byte_offset: 300,
                    component_record_index: 299,
                    component_guid: "00000000-0000-0000-0000-000000000000"
                        .to_owned()
                        .try_into()
                        .unwrap(),
                    occurrence_guid: "1".to_owned().try_into().unwrap(),
                    placement:
                        cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrencePlacement::Base,
                    owner_entity: 3,
                },
            )
            .unwrap(),
        );
    }
    let sketch: Sketch = json::from_value(cadmpeg_core::json!({
        "id": sketch_id,
        "owner": f2,
        "plane": {
            "kind": "placed",
            "inputs": [{"reference": {"kind": "picks", "value": {"at": {"kind": "input"}, "picks": {"kind": "unread"}}}}],
            "after": [],
            "resolved": {
                "origin": {"x": 0.0, "y": 0.0, "z": 0.0},
                "x_axis": {"x": 1.0, "y": 0.0, "z": 0.0},
                "y_axis": {"x": 0.0, "y": 1.0, "z": 0.0},
                "z_axis": {"x": 0.0, "y": 0.0, "z": 1.0}
            },
            "resolved_in": {}
        },
        "origin": "stored",
        "solve": {"status": "current"},
        "loops": [],
        "native_options": {},
        "source_settings": {}
    }))
    .unwrap();
    ir.design.sketches.push(sketch);
    let entity: SketchEntity<Planar> = json::from_value(cadmpeg_core::json!({
        "id": "f3d:model:sketch-entity#1",
        "sketch": sketch_id,
        "definition": {
            "kind": "defined",
            "value": {
                "form": {
                    "kind": "derived",
                    "value": {
                        "mode": {"kind": "project"},
                        "source": {
                            "at": {"kind": "input"},
                            "picks": {
                                "kind": "named",
                                "value": [{
                                    "target": {"kind": "native", "value": {}},
                                    "native": {
                                        "codec": "f3d",
                                        "value": {"kind": "integers", "value": [picked]}
                                    }
                                }]
                            }
                        },
                        "piece": 0
                    }
                },
                "solved": {
                    "kind": "point",
                    "value": {"u": 0.0, "v": 0.0}
                }
            }
        },
        "roles": [],
        "native_options": {},
        "source_settings": {}
    }))
    .unwrap();
    ir.design.sketch_entities.push(entity);

    records
        .design_parameter_scopes
        .push(scope_at(DesignFeatureKind::Sketch, SCOPE));
    let mut derivation = SketchDerivation {
        id: format!("{STREAM}:sketch-derivation#100"),
        record_index: 100,
        byte_offset: 100,
        version: 1,
        projected: true,
        kind: 1,
        sketch_reference: SCOPE,
        source_reference: 200,
        results: vec![Some(1)],
        resolved_source: None,
        resolved_sketch_source: None,
        datum_source: None,
        sibling_candidates: Vec::new(),
        sibling_occurrence_records: Vec::new(),
        assumed_source: None,
        source_places: None,
    };
    fill(&mut derivation);
    if let Some(context) = context {
        let EntityDefinition::Defined { form, .. } = &mut ir.design.sketch_entities[0].definition
        else {
            panic!("expected defined");
        };
        let EntityForm::Derived(derived) = form.as_mut() else {
            panic!("expected derived");
        };
        let Picks::Named(members) = &mut derived.source.picks else {
            panic!("expected named");
        };
        let mut pick = members.as_slice()[0].clone();
        pick.context = Some(context);
        *members = Members::new(vec![pick]).unwrap();
    }
    let placed_sources = placed.then(|| derivation.id.clone()).into_iter().collect();
    records.sketch_derivations = vec![derivation; count];
    let mut marks = Vec::new();
    let mut losses = Vec::new();
    super::super::resolve(
        &mut ir,
        &records,
        &ScopePickRequest {
            scope_definition: &def_id,
            inputs: Inputs {
                scope_histories: &HashMap::new(),
                body_tails: &[],
                bound_move_faces: &BTreeSet::new(),
            },
            head_consumed: &BTreeMap::new(),
            placed_sources: &placed_sources,
        },
        &cadmpeg_core::decode::ResourceLimits::default(),
        &mut marks,
        &mut losses,
    )
    .unwrap();
    let EntityDefinition::Defined { form, .. } = &ir.design.sketch_entities[0].definition else {
        panic!("expected defined");
    };
    let EntityForm::Derived(drv) = form.as_ref() else {
        panic!("expected derived");
    };
    let Picks::Named(members) = &drv.source.picks else {
        panic!("expected named");
    };
    Bound {
        resolved: members.as_slice()[0].resolved.clone(),
        marks,
        losses,
    }
}

fn run_resolve(
    live_faces: &[&str],
    candidates: Vec<SketchDerivationResolvedSource>,
) -> Option<Vec<EntityRef>> {
    run_resolve_with_model(live_faces, candidates, Vec::new(), None)
}

#[test]
fn sibling_candidates_bind_unique_live_and_reject_ambiguous_or_dead() {
    let c_live = "f3d:brep/live.smbh/brep:entity#448";
    let c_dead = "f3d:brep/dead.smbh/brep:entity#1062";
    let cands = vec![candidate("live.smbh", 448), candidate("dead.smbh", 1062)];

    assert_eq!(
        run_resolve(&[c_live], cands.clone()),
        Some(vec![EntityRef::Face(FaceId::mint(c_live).unwrap())])
    );
    assert_eq!(run_resolve(&[c_live, c_dead], cands.clone()), None);
    assert_eq!(run_resolve(&[], cands.clone()), None);

    let id_tx = cadmpeg_ir::transform::Transform::identity();
    let rot_tx = cadmpeg_ir::transform::Transform::affine([
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0, 0.0],
    ])
    .unwrap();
    assert_eq!(
        run_resolve_with_model(&[c_live, c_dead], cands.clone(), vec![300], Some(id_tx)),
        Some(vec![EntityRef::Face(FaceId::mint(c_live).unwrap())])
    );
    assert_eq!(
        run_resolve_with_model(&[c_live, c_dead], cands, vec![300], Some(rot_tx)),
        None
    );
}

const LIVE: &str = "f3d:brep/live.smbh/brep:entity#448";

fn bind_assumed(
    live_faces: &[&str],
    occurrence_records: &[u32],
    transform: Option<cadmpeg_ir::transform::Transform>,
    brep: &str,
) -> Bound {
    bind_shared(live_faces, occurrence_records, transform, brep, 1)
}

fn bind_shared(
    live_faces: &[&str],
    occurrence_records: &[u32],
    transform: Option<cadmpeg_ir::transform::Transform>,
    brep: &str,
    count: usize,
) -> Bound {
    let pick = (200, count);
    bind(
        live_faces,
        occurrence_records,
        transform,
        pick,
        |derivation| {
            derivation.assumed_source = Some(SketchDerivationAssumedSource {
                source: candidate(brep, 448),
                occurrence_records: occurrence_records.to_vec(),
                of_first_operand: false,
            });
        },
    )
}

fn assumed_notes(losses: &[LossNote]) -> usize {
    notes(losses, F3dLossCode::DesignSketchDerivationSourceAssumed)
}

fn notes(losses: &[LossNote], code: F3dLossCode) -> usize {
    let code = code.kind();
    losses.iter().filter(|loss| loss.code == code).count()
}

#[test]
fn an_assumed_source_binds_as_inferred_with_a_note_that_names_its_derivation() {
    let bound = bind_assumed(&[LIVE], &[], None, "live.smbh");
    assert_eq!(
        bound.resolved,
        Some(vec![EntityRef::Face(FaceId::mint(LIVE).unwrap())])
    );
    assert_eq!(
        bound
            .marks
            .iter()
            .map(|mark| mark.exactness)
            .collect::<Vec<_>>(),
        [Exactness::Inferred]
    );
    assert_eq!(assumed_notes(&bound.losses), 1);
    assert!(bound.losses.iter().any(|loss| {
        loss.message
            .contains(&format!("{STREAM}:sketch-derivation#100 "))
    }));
}

#[test]
fn an_assumed_face_of_the_first_operand_binds_with_one_note() {
    let bound = bind(&[LIVE], &[], None, (200, 1), |derivation| {
        derivation.assumed_source = Some(SketchDerivationAssumedSource {
            source: candidate("live.smbh", 448),
            occurrence_records: Vec::new(),
            of_first_operand: true,
        });
    });
    assert_eq!(
        bound.resolved,
        Some(vec![EntityRef::Face(FaceId::mint(LIVE).unwrap())])
    );
    assert_eq!(assumed_notes(&bound.losses), 0);
    let code = F3dLossCode::DesignSketchDerivationOperandAssumed.kind();
    let operand = bound.losses.iter().filter(|loss| loss.code == code);
    assert_eq!(operand.count(), 1);
}

#[test]
fn a_selection_that_two_derivations_use_gives_no_assumed_source() {
    let bound = bind_shared(&[LIVE], &[], None, "live.smbh", 2);
    assert_eq!(bound.resolved, None);
    assert_eq!(assumed_notes(&bound.losses), 0);
}

#[test]
fn an_assumed_source_of_an_occurrence_needs_its_component_in_place() {
    let identity = cadmpeg_ir::transform::Transform::identity();
    let moved = cadmpeg_ir::transform::Transform::affine([
        [1.0, 0.0, 0.0, 40.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    assert!(bind_assumed(&[LIVE], &[300], Some(identity), "live.smbh")
        .resolved
        .is_some());
    for (occurrences, transform, brep) in [
        (vec![300], moved, "live.smbh"),
        (vec![300, 301], identity, "live.smbh"),
        (vec![300], identity, "other.smbh"),
    ] {
        let live = LIVE.replace("live.smbh", brep);
        let bound = bind_assumed(&[&live], &occurrences, Some(transform), brep);
        assert_eq!(bound.resolved, None, "{occurrences:?} {brep}");
        assert_eq!(assumed_notes(&bound.losses), 0);
    }
}

#[test]
fn assumed_sources_past_the_limit_share_one_note() {
    let names = (0..ASSUMED_SOURCE_NOTES + 3)
        .map(|index| format!("derivation-{index:02}"))
        .collect::<Vec<_>>();
    let losses = |count: usize| {
        assumed_source_losses(
            F3dLossCode::DesignSketchDerivationSourceAssumed,
            &names.iter().take(count).map(String::as_str).collect(),
            "rule",
            "evidence",
        )
    };
    assert!(losses(0).is_empty());
    assert_eq!(losses(2).len(), 2);
    assert_eq!(losses(ASSUMED_SOURCE_NOTES).len(), ASSUMED_SOURCE_NOTES);
    let all = losses(names.len());
    assert_eq!(all.len(), ASSUMED_SOURCE_NOTES + 1);
    assert!(all.last().unwrap().message.starts_with("3 further"));
}

#[test]
fn an_assumed_history_keeps_the_source_and_reports_it() {
    let live = "f3d:brep/live.smbh/brep:entity#448";
    let expected = Some(vec![EntityRef::Face(FaceId::mint(live).unwrap())]);
    for history_assumed in [false, true] {
        let source = |brep, slot| SketchDerivationResolvedSource {
            history_assumed,
            ..candidate(brep, slot)
        };
        let one = (Some(source("live.smbh", 448)), Vec::new());
        let several = (
            None,
            vec![source("live.smbh", 448), source("dead.smbh", 1062)],
        );
        for sources in [one, several] {
            let (resolved, losses) = resolve_with_losses(&[live], sources, Vec::new(), None);
            assert_eq!(resolved, expected);
            let code = F3dLossCode::DesignSketchDerivationHistoryAssumed.kind();
            let assumed: Vec<_> = losses.iter().filter(|loss| loss.code == code).collect();
            assert_eq!(assumed.len(), usize::from(history_assumed));
            assert!(assumed
                .iter()
                .all(|loss| loss.message.starts_with("sketch f3d:model:sketch#1: ")));
        }
        let dead = (Some(source("dead.smbh", 1062)), Vec::new());
        let (resolved, losses) = resolve_with_losses(&[live], dead, Vec::new(), None);
        assert_eq!(resolved, None);
        assert!(losses
            .iter()
            .all(|loss| loss.code != F3dLossCode::DesignSketchDerivationHistoryAssumed.kind()));
    }
}

#[test]
fn a_source_that_every_name_selects_keeps_its_face_and_reports_it() {
    let live = "f3d:brep/live.smbh/brep:entity#448";
    for every_name in [false, true] {
        let source = SketchDerivationResolvedSource {
            every_name,
            ..candidate("live.smbh", 448)
        };
        let (resolved, losses) =
            resolve_with_losses(&[live], (Some(source), Vec::new()), Vec::new(), None);
        assert_eq!(
            resolved,
            Some(vec![EntityRef::Face(FaceId::mint(live).unwrap())])
        );
        assert_eq!(assumed_notes(&losses), usize::from(every_name));
    }
}

/// DR-4369: a source at another occurrence path binds where the projection
/// states its place, or where each occurrence is in place and owns the state.
#[test]
fn an_assumed_source_in_another_occurrence_needs_a_place() {
    use crate::design_v11::body::tests::mirror_plane_placement::placed_at;
    use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace;
    use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
    let place = |keys: &[&str]| DesignOccurrencePlace {
        keys: keys
            .iter()
            .map(|key| (*key).to_owned().try_into().unwrap())
            .collect(),
        placement: SketchPlacementMatrix::IDENTITY,
    };
    let identity = Some(cadmpeg_ir::transform::Transform::identity());
    let occurrence = || Some(PickContext::Occurrence(placed_at("7")));
    for (source, occurrences, context, placed, bound) in [
        (&["7"][..], &[][..], occurrence(), true, true),
        (&["7"], &[], None, true, true),
        (&["7"], &[], None, false, false),
        (&["7"], &[300], None, false, true),
        (&["7"], &[300, 301], None, false, false),
        (&[], &[], None, false, true),
        (&[], &[300, 301], None, false, true),
        (&[], &[], occurrence(), false, false),
    ] {
        let place_of = (context, placed);
        let found = bind_in_context(
            &[LIVE],
            (occurrences, identity),
            (200, 1),
            place_of,
            |derivation| {
                derivation.assumed_source = Some(SketchDerivationAssumedSource {
                    source: candidate("live.smbh", 448),
                    occurrence_records: occurrences.to_vec(),
                    of_first_operand: false,
                });
                derivation.source_places = Some(SketchDerivationPlaces {
                    own: place(&[]),
                    source: place(source),
                    assumed: false,
                });
            },
        );
        let case = format!("{source:?} {occurrences:?} {placed}");
        assert_eq!(found.resolved.is_some(), bound, "{case}");
        assert_eq!(assumed_notes(&found.losses), usize::from(bound), "{case}");
    }
}

/// DR-4369: a source that is compared in an assumed component reports this
/// assumption, also where its pick states no context.
#[test]
fn a_source_of_an_assumed_component_reports_the_component() {
    for (assumed, live) in [(true, true), (true, false), (false, true)] {
        let live_faces = live.then_some(LIVE);
        let found = bind(live_faces.as_slice(), &[], None, (200, 1), |derivation| {
            derivation.assumed_source = Some(SketchDerivationAssumedSource {
                source: candidate("live.smbh", 448),
                occurrence_records: Vec::new(),
                of_first_operand: false,
            });
            derivation.source_places = Some(SketchDerivationPlaces {
                own: place(&["1"]),
                source: place(&["1"]),
                assumed,
            });
        });
        assert_eq!(found.resolved.is_some(), live);
        let code = F3dLossCode::DesignSketchDerivationComponentAssumed;
        let expected = usize::from(assumed && live);
        assert_eq!(notes(&found.losses, code), expected, "{assumed} {live}");
    }
}

/// cadir-v11.md §5.8: the context of a pick names the component that holds the
/// entity, and a named entity binds with it.
#[test]
fn a_source_that_the_recipe_names_binds_with_the_context_of_its_pick() {
    let context = Some(PickContext::Occurrence(placed_at("7")));
    for context in [None, context] {
        let place_of = (context, false);
        let found = bind_in_context(&[LIVE], (&[], None), (201, 1), place_of, |derivation| {
            derivation.resolved_source = Some(candidate("live.smbh", 448));
        });
        assert_eq!(
            found.resolved,
            Some(vec![EntityRef::Face(FaceId::mint(LIVE).unwrap())])
        );
        assert_eq!(assumed_notes(&found.losses), 0);
    }
}
