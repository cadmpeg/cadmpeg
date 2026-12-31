// SPDX-License-Identifier: Apache-2.0
//! Corpus tests for binding resolved Fusion B-rep picks to stored state
//! entities in `.f3d` and `.f3z` designs.

use std::io::Cursor;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::{SplitMode, SplitTool};
use cadmpeg_ir::design::ops::dressup::FilletSet;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeOrigin};
use cadmpeg_ir::design::options::{Boolean, Targets};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{MemberOrder, Members, Picked, Picks, Selection};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::loss::F3dLossCode;
use crate::F3dCodec;

fn decode_clean(bytes: &[u8]) -> cadmpeg_ir::DecodeResult {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode fixture");
    let report = validate_neutral(result.ir()).expect("validate document");
    let errors: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.severity == Severity::Error)
        .collect();
    assert!(errors.is_empty(), "validation errors: {errors:#?}");
    result
}

fn resolved_entities<O: MemberOrder>(selection: &Selection<O>) -> Vec<&EntityRef> {
    match &selection.picks {
        Picks::Unread => Vec::new(),
        Picks::Named(members) => members
            .as_slice()
            .iter()
            .flat_map(|pick| pick.resolved.iter().flatten())
            .collect(),
        Picks::Rule {
            terms,
            excluded,
            resolved,
        } => terms
            .iter()
            .chain(excluded)
            .flat_map(|term| term.seeds.as_slice())
            .chain(resolved.iter().flat_map(Members::as_slice))
            .flat_map(|pick| pick.resolved.iter().flatten())
            .collect(),
    }
}

#[test]
fn combine_join_control_resolves_target_and_tool_bodies() {
    let result = decode_clean(include_bytes!(
        "../../../../corpus/f3d/combine_join_control.f3d"
    ));
    let mut combine_count = 0usize;
    for feature in &result.ir().design.features {
        if let FeatureOperation::Combine(combine) = &feature.definition.operation {
            combine_count += 1;
            let targets = resolved_entities(combine.target.as_ref().expect("combine target"));
            let tools = resolved_entities(&combine.tools);
            assert!(
                !targets.is_empty()
                    && targets
                        .iter()
                        .all(|entity| matches!(entity, EntityRef::Body(_))),
                "combine target not resolved to body: {targets:?}"
            );
            assert!(
                !tools.is_empty()
                    && tools
                        .iter()
                        .all(|entity| matches!(entity, EntityRef::Body(_))),
                "combine tools not resolved to body: {tools:?}"
            );
        }
    }
    assert!(combine_count > 0);
}

#[test]
fn controller_design_resolves_brep_picks_across_feature_families() {
    let result = decode_clean(include_bytes!(
        "../../../../corpus/f3d/1WireRGBWController.f3d"
    ));
    let mut chamfer_edges = 0usize;
    let mut fillet_edges = 0usize;
    let mut extrude_target_bodies = 0usize;
    let mut shell_bodies = 0usize;
    let mut split_bodies = 0usize;
    let mut extent_picks = Vec::new();

    for feature in &result.ir().design.features {
        match &feature.definition.operation {
            FeatureOperation::Chamfer(chamfer) => {
                for set in &chamfer.sets {
                    chamfer_edges += resolved_entities(&set.edges)
                        .into_iter()
                        .filter(|entity| matches!(entity, EntityRef::Edge(_)))
                        .count();
                }
            }
            FeatureOperation::Fillet(fillet) => {
                for set in &fillet.sets {
                    if let FilletSet::Edges { edges, .. } = set {
                        fillet_edges += resolved_entities(edges)
                            .into_iter()
                            .filter(|entity| matches!(entity, EntityRef::Edge(_)))
                            .count();
                    }
                }
            }
            FeatureOperation::Extrude(extrude) => {
                extent_picks.extend(extrude_extent_picks(extrude));
                if let Some(Boolean::Apply {
                    targets: Some(Targets::Selected(selection)),
                    ..
                }) = &extrude.output.boolean
                {
                    extrude_target_bodies += resolved_entities(selection)
                        .into_iter()
                        .filter(|entity| matches!(entity, EntityRef::Body(_)))
                        .count();
                }
            }
            FeatureOperation::Shell(shell) => {
                if let Some(bodies) = &shell.bodies {
                    shell_bodies += resolved_entities(bodies)
                        .into_iter()
                        .filter(|entity| matches!(entity, EntityRef::Body(_)))
                        .count();
                }
            }
            FeatureOperation::Split(split) => {
                if let SplitMode::ByTools {
                    targets: Some(targets),
                    tools: SplitTool::Plane(_),
                    ..
                } = &split.mode
                {
                    split_bodies += resolved_entities(targets)
                        .into_iter()
                        .filter(|entity| matches!(entity, EntityRef::Body(_)))
                        .count();
                }
            }
            _ => {}
        }
    }

    assert!(chamfer_edges >= 40, "chamfer_edges={chamfer_edges}");
    assert!(fillet_edges >= 10, "fillet_edges={fillet_edges}");
    assert!(
        extrude_target_bodies >= 30,
        "extrude_target_bodies={extrude_target_bodies}"
    );
    assert!(shell_bodies >= 1, "shell_bodies={shell_bodies}");
    assert!(split_bodies >= 1, "split_bodies={split_bodies}");

    assert_eq!(extent_picks.len(), 7, "{extent_picks:#?}");
    for pick in &extent_picks {
        let resolved = pick.resolved.as_deref().unwrap_or_default();
        assert!(
            matches!(resolved, [EntityRef::Face(_) | EntityRef::Body(_)]),
            "{pick:#?}"
        );
        if matches!(resolved, [EntityRef::Face(_)]) {
            assert!(pick.witness.is_some(), "{pick:#?}");
        }
    }
    let losses = &result.report().losses;
    let count = |code: F3dLossCode| {
        losses
            .iter()
            .filter(|loss| loss.code == code.kind())
            .count()
    };
    assert_eq!(count(F3dLossCode::FeatureExtrudeLimitFaceUnresolved), 0);
    assert_eq!(
        count(F3dLossCode::FeatureExtrudeFaceRecipeEveryNameAssumed),
        2
    );
    // Each face target stores the face-extend option 2.
    assert_eq!(count(F3dLossCode::FeatureExtrudeFaceExtendAssumed), 6);
}

fn extrude_extent_picks(extrude: &Extrude) -> Vec<&Picked> {
    let mut selections = Vec::new();
    if let Some(ExtrudeOrigin::Faces { faces, .. }) = &extrude.origin {
        selections.push(faces);
    }
    if let Some(Span::Between { start, end }) = &extrude.span {
        for limit in [start, end] {
            if let Limit::ToGeometry { target, .. } = limit.as_ref() {
                selections.push(target);
            }
        }
    }
    selections
        .into_iter()
        .flat_map(|selection| match &selection.picks {
            Picks::Named(members) => members.as_slice().iter().collect::<Vec<_>>(),
            Picks::Rule { terms, .. } => terms
                .iter()
                .flat_map(|term| term.seeds.as_slice())
                .collect(),
            Picks::Unread => Vec::new(),
        })
        .collect()
}

#[test]
fn f3z_archive_member_features_emit_states_and_resolve_brep_picks() {
    let result = decode_clean(include_bytes!(
        "../../../../corpus/f3d/component_insert_moved_by_joint.f3z"
    ));
    let ir = result.ir();
    assert!(
        ir.design.evaluations.len() >= 9,
        "expected member evaluations, got {}",
        ir.design.evaluations.len()
    );

    let mut member_resolved_faces = 0usize;
    let mut member_resolved_edges = 0usize;
    let mut member_resolved_bodies = 0usize;

    for feature in &ir.design.features {
        if !feature.id.as_str().contains('@') {
            continue;
        }
        match &feature.definition.operation {
            FeatureOperation::Thread(thread) => {
                member_resolved_faces += resolved_entities(&thread.face)
                    .into_iter()
                    .filter(|entity| matches!(entity, EntityRef::Face(_)))
                    .count();
            }
            FeatureOperation::Fillet(fillet) => {
                for set in &fillet.sets {
                    if let FilletSet::Edges { edges, .. } = set {
                        member_resolved_edges += resolved_entities(edges)
                            .into_iter()
                            .filter(|entity| matches!(entity, EntityRef::Edge(_)))
                            .count();
                    }
                }
            }
            FeatureOperation::Extrude(extrude) => {
                if let Some(Boolean::Apply {
                    targets: Some(Targets::Selected(selection)),
                    ..
                }) = &extrude.output.boolean
                {
                    member_resolved_bodies += resolved_entities(selection)
                        .into_iter()
                        .filter(|entity| matches!(entity, EntityRef::Body(_)))
                        .count();
                }
            }
            _ => {}
        }
    }

    assert!(
        member_resolved_faces >= 1,
        "member_resolved_faces={member_resolved_faces}"
    );
    assert!(
        member_resolved_edges >= 1,
        "member_resolved_edges={member_resolved_edges}"
    );
    assert!(
        member_resolved_bodies >= 1,
        "member_resolved_bodies={member_resolved_bodies}"
    );
}

#[test]
fn without_stored_states_emits_no_resolved_historical_picks_and_validates() {
    use cadmpeg_check::validate::validate_neutral_for_decode;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDemand, DecodePolicy, Product};

    let options = DecodeOptions {
        demand: DecodeDemand::everything().without(Product::StoredStates),
        ..DecodeOptions::default()
    };
    let fixtures: [&[u8]; 4] = [
        include_bytes!("../../../../corpus/f3d/1WireRGBWController.f3d"),
        include_bytes!("../../../../corpus/f3d/combine_join_control.f3d"),
        include_bytes!("../../../../corpus/f3d/extrude_from_face_bottom_minus5.f3d"),
        include_bytes!("../../../../corpus/f3d/extrude_from_face_top_minus5.f3d"),
    ];
    for bytes in fixtures {
        let result = F3dCodec
            .decode(&mut Cursor::new(bytes), &options)
            .expect("decode fixture without stored states");
        let ir = result.ir();
        assert!(ir.design.evaluations.is_empty());
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let ctx = DecodeContext::new(&arena, &policy, DecodeDemand::everything());
        let report = validate_neutral_for_decode(&ctx, ir).expect("validate document");
        let errors: Vec<_> = report
            .findings
            .iter()
            .filter(|finding| finding.severity == Severity::Error)
            .collect();
        assert!(errors.is_empty(), "validation errors: {errors:#?}");
    }
}

struct LivePickAudit<'a> {
    live: (
        &'a std::collections::BTreeSet<&'a str>,
        &'a std::collections::BTreeSet<&'a str>,
        &'a std::collections::BTreeSet<&'a str>,
        &'a std::collections::BTreeSet<&'a str>,
    ),
    live_resolved: usize,
    generated_targets: usize,
}

impl<'a> cadmpeg_ir::design::walk::Visit<'a> for LivePickAudit<'a> {
    fn selection<O: MemberOrder>(
        &mut self,
        selection: &'a Selection<O>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        use cadmpeg_ir::design::names::TopoName;
        use cadmpeg_ir::design::selection::PickTarget;

        let (live_bodies, live_faces, live_edges, live_vertices) = self.live;
        let mut check_pick = |pick: &Picked| {
            if matches!(&pick.target, PickTarget::Entity(TopoName::Generated { .. })) {
                self.generated_targets += 1;
            }
            for entity in pick.resolved.iter().flatten() {
                let present = match entity {
                    EntityRef::Body(id) => live_bodies.contains(id.as_str()),
                    EntityRef::Face(id) => live_faces.contains(id.as_str()),
                    EntityRef::Edge(id) => live_edges.contains(id.as_str()),
                    EntityRef::Vertex(id) => live_vertices.contains(id.as_str()),
                    EntityRef::Surface(_) | EntityRef::Curve(_) | EntityRef::Subd(_) => false,
                };
                assert!(
                    present,
                    "resolved pick {entity:?} is absent from live geometry without stored states"
                );
                self.live_resolved += 1;
            }
        };
        match &selection.picks {
            Picks::Unread => {}
            Picks::Named(members) => {
                for pick in members.as_slice() {
                    check_pick(pick);
                }
            }
            Picks::Rule {
                terms,
                excluded,
                resolved,
            } => {
                for pick in terms
                    .iter()
                    .chain(excluded)
                    .flat_map(|term| term.seeds.as_slice())
                    .chain(resolved.iter().flat_map(Members::as_slice))
                {
                    check_pick(pick);
                }
            }
        }
        Ok(())
    }
}

fn audit_live_picks(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &cadmpeg_ir::CadIr,
    members_only: bool,
) -> (usize, usize) {
    use std::collections::BTreeSet;

    let live_bodies: BTreeSet<&str> = ir.geometry.bodies.iter().map(|b| b.id.as_str()).collect();
    let live_faces: BTreeSet<&str> = ir.geometry.faces.iter().map(|f| f.id.as_str()).collect();
    let live_edges: BTreeSet<&str> = ir.geometry.edges.iter().map(|e| e.id.as_str()).collect();
    let live_vertices: BTreeSet<&str> =
        ir.geometry.vertices.iter().map(|v| v.id.as_str()).collect();
    let mut audit = LivePickAudit {
        live: (&live_bodies, &live_faces, &live_edges, &live_vertices),
        live_resolved: 0,
        generated_targets: 0,
    };
    for feature in &ir.design.features {
        if members_only && !feature.id.as_str().contains('@') {
            continue;
        }
        cadmpeg_ir::design::walk::Walk::walk(&feature.definition.operation, ctx, &mut audit)
            .expect("walk feature operation");
    }
    (audit.live_resolved, audit.generated_targets)
}

#[test]
fn without_stored_states_preserves_live_picks_and_restating() {
    use std::collections::{BTreeMap, BTreeSet};

    use cadmpeg_check::validate::validate_neutral_for_decode;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDemand, DecodePolicy, Product};
    use cadmpeg_ir::design::ids::FeatureId;

    let options = DecodeOptions {
        demand: DecodeDemand::everything().without(Product::StoredStates),
        ..DecodeOptions::default()
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDemand::everything());

    let bytes = include_bytes!("../../../../corpus/f3d/1WireRGBWController.f3d");
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("decode controller without stored states");
    let ir = result.ir();
    assert!(ir.design.evaluations.is_empty());
    assert!(ir.omitted().contains(Product::StoredStates));
    let (_, generated_targets) = audit_live_picks(&ctx, ir, false);
    assert!(
        generated_targets > 0,
        "expected generated body targets without StoredStates (generated_targets={generated_targets})"
    );
    let report = validate_neutral_for_decode(&ctx, ir).expect("validate document");
    let errors: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.severity == Severity::Error)
        .collect();
    assert!(errors.is_empty(), "validation errors: {errors:#?}");

    // Verify live pick resolution against scope.current when StoredStates is omitted.
    let live_bytes = include_bytes!("../../../../corpus/f3d/timeline_combine_suppressed.f3d");
    let live_result = F3dCodec
        .decode(&mut Cursor::new(live_bytes), &options)
        .expect("decode timeline fixture without stored states");
    let live_ir = live_result.ir();
    assert!(live_ir.design.evaluations.is_empty());
    assert!(live_ir.omitted().contains(Product::StoredStates));
    let (live_resolved, _) = audit_live_picks(&ctx, live_ir, false);
    assert!(
        live_resolved > 0,
        "expected live resolved picks without StoredStates (live_resolved={live_resolved})"
    );
    let live_report =
        validate_neutral_for_decode(&ctx, live_ir).expect("validate live pick document");
    let live_errors: Vec<_> = live_report
        .findings
        .iter()
        .filter(|finding| finding.severity == Severity::Error)
        .collect();
    assert!(
        live_errors.is_empty(),
        "live pick validation errors: {live_errors:#?}"
    );

    // Verify `finish_restating` works cleanly with `restated: None`.
    let records = crate::design_v11::records::Records::default();
    let mut restated_ir = cadmpeg_ir::CadIr::empty();
    let mut absent_limits = BTreeMap::new();
    let mut marks = Vec::new();
    let cleared_id = FeatureId::mint("f3d:model:feature#cleared").unwrap();
    let mut incomplete = BTreeSet::new();
    let mut native_incomplete = BTreeSet::from([cleared_id.clone()]);
    let mut cleared = BTreeSet::from([cleared_id]);
    let mut losses = Vec::new();
    crate::design_v11::finish_restating(
        &records,
        &mut restated_ir,
        &mut crate::design_v11::RestateState {
            absent_limits: &mut absent_limits,
            marks: &mut marks,
            incomplete: &mut incomplete,
            native_incomplete: &mut native_incomplete,
            cleared: &mut cleared,
        },
        None,
        true,
        (None, &cadmpeg_core::decode::ResourceLimits::desktop()),
        &mut losses,
    );
    assert!(native_incomplete.is_empty());

    // Verify symmetric extrude fixtures decode and validate cleanly without StoredStates.
    let sym = include_bytes!("../../../../corpus/f3d/thin_extrude_symmetric.f3d");
    let sym_full = decode_clean(sym);
    let sym_stateless = F3dCodec
        .decode(&mut Cursor::new(sym), &options)
        .expect("decode symmetric extrude without stored states");
    assert!(sym_stateless.ir().design.evaluations.is_empty());
    let sym_measures = |ir: &cadmpeg_ir::CadIr| {
        ir.design
            .features
            .iter()
            .filter_map(|feature| match &feature.definition.operation {
                FeatureOperation::Extrude(extrude) => match &extrude.span {
                    Some(Span::Symmetric { measure, .. }) => Some((feature.id.clone(), *measure)),
                    _ => None,
                },
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let full_sym_measures = sym_measures(sym_full.ir());
    let stateless_sym_measures = sym_measures(sym_stateless.ir());
    assert!(!full_sym_measures.is_empty());
    assert!(
        stateless_sym_measures
            .iter()
            .any(|(_, measure)| measure.is_some()),
        "expected at least one resolved symmetric measure without StoredStates: {stateless_sym_measures:?}"
    );
    assert_eq!(stateless_sym_measures, full_sym_measures);
    let sym_report =
        validate_neutral_for_decode(&ctx, sym_stateless.ir()).expect("validate symmetric document");
    let sym_errors: Vec<_> = sym_report
        .findings
        .iter()
        .filter(|finding| finding.severity == Severity::Error)
        .collect();
    assert!(
        sym_errors.is_empty(),
        "symmetric validation errors: {sym_errors:#?}"
    );
}

#[test]
fn without_stored_states_resolves_f3z_member_scopes_and_validates() {
    use cadmpeg_check::validate::validate_neutral_for_decode;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDemand, DecodePolicy, Product};

    let options = DecodeOptions {
        demand: DecodeDemand::everything().without(Product::StoredStates),
        ..DecodeOptions::default()
    };
    let bytes = include_bytes!("../../../../corpus/f3d/component_insert_moved_by_joint.f3z");
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("decode f3z without stored states");
    let ir = result.ir();
    assert!(ir.design.evaluations.is_empty());
    assert!(ir.omitted().contains(Product::StoredStates));

    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDemand::everything());
    let (_, member_generated_targets) = audit_live_picks(&ctx, ir, true);
    assert!(
        member_generated_targets > 0,
        "expected member scope generated targets without StoredStates (member_generated_targets={member_generated_targets})"
    );
    let report = validate_neutral_for_decode(&ctx, ir).expect("validate f3z document");
    let errors: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.severity == Severity::Error)
        .collect();
    assert!(errors.is_empty(), "f3z validation errors: {errors:#?}");
}
