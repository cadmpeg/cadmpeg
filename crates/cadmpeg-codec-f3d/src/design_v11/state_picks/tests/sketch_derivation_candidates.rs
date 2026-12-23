// SPDX-License-Identifier: Apache-2.0
//! Sibling-history sketch derivation candidates bind only when exactly one
//! candidate entity is uniquely live in the sketch's entering stored state.

use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm, Planar, Sketch, SketchEntity};
use cadmpeg_ir::design::selection::Picks;

use super::*;
use crate::records::sketch_geometry::{
    SketchDerivation, SketchDerivationEntityKind, SketchDerivationResolvedSource,
};

fn candidate(brep: &str, slot: i64) -> SketchDerivationResolvedSource {
    SketchDerivationResolvedSource {
        member_record_index: 201,
        state_id: 1,
        brep_source: Some(brep.to_owned()),
        entity_kind: SketchDerivationEntityKind::Face,
        slot,
        history_assumed: false,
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
            crate::records::feature::assembly_features::DesignComponentOccurrence::try_new(
                crate::records::feature::assembly_features::DesignComponentOccurrenceDraft {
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
                        crate::records::feature::assembly_features::DesignComponentOccurrencePlacement::Base,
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
                                        "value": {"kind": "integers", "value": [201]}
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
    records.sketch_derivations.push(SketchDerivation {
        id: format!("{STREAM}:sketch-derivation#100"),
        record_index: 100,
        byte_offset: 100,
        version: 1,
        projected: true,
        kind: 1,
        sketch_reference: SCOPE,
        source_reference: 200,
        results: vec![Some(1)],
        resolved_source,
        resolved_sketch_source: None,
        sibling_candidates: candidates,
        sibling_occurrence_records: occurrence_records,
    });
    let mut marks = Vec::new();
    let mut losses = Vec::new();
    resolve(
        &mut ir,
        &records,
        &def_id,
        &Inputs {
            scope_histories: &HashMap::new(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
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
    (members.as_slice()[0].resolved.clone(), losses)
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

    // When both sibling faces are live, an identity occurrence record naming
    // live.smbh's prototype disambiguates cleanly; a non-identity transform
    // rejects without Pick.context.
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
