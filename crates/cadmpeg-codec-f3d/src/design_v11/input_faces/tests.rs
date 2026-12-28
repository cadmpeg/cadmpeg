// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::{Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{FaceId, RegionId, ShellId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Body, BodyKind, Face, FaceLoops, Region, Sense, Shell};

fn cylinder(radius: f64) -> CylinderSurface {
    CylinderSurface::try_new(
        Point3::new(0.0, 0.0, 12.0),
        Vector3::new(0.0, 0.0, -1.0),
        Vector3::new(1.0, 0.0, 0.0),
        radius,
    )
    .unwrap()
}

fn state(count: usize) -> (Topology, BodyId) {
    let body = BodyId::mint("f3d:test:body#1").unwrap();
    let region = RegionId::mint("f3d:test:region#1").unwrap();
    let shell = ShellId::mint("f3d:test:shell#1").unwrap();
    let surface = SurfaceId::mint("f3d:test:surface#1").unwrap();
    let mut state = Topology::default();
    state.bodies.push(Body::new(body.clone(), BodyKind::Solid));
    state.regions.push(Region::new(
        region.clone(),
        body.clone(),
        vec![shell.clone()],
    ));
    state
        .shells
        .push(Shell::with_members(shell.clone(), region, vec![], vec![]));
    state.surfaces.push(Surface::new(
        surface.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder(4.0))),
    ));
    for i in 0..count {
        state.faces.push(Face::new(
            FaceId::mint(format!("f3d:test:face#{i}")).unwrap(),
            shell.clone(),
            surface.clone(),
            Sense::Forward,
            FaceLoops::unspecified(vec![]),
        ));
    }
    (state, body)
}

fn pick() -> Picked {
    let witness = CylinderSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        4.000_000_1,
    )
    .unwrap();
    Picked {
        witness: Some(cadmpeg_ir::design::selection::Witness {
            surface: Some(InlineSurface::Cylinder(witness)),
            ..Default::default()
        }),
        ..Picked::new(PickTarget::Native { within: None })
    }
}

fn resolve_in_state(pick: &mut Picked, state: &Topology, body: BodyId, losses: &mut Vec<LossNote>) {
    resolve_pick(
        pick,
        Some(state),
        &[body],
        &Tolerances::new(1e-6, 1e-9).unwrap(),
        &FeatureId::mint("f3d:test:feature#2").unwrap(),
        losses,
    );
}

#[test]
fn one_face_of_the_input_body_resolves_without_changing_the_witness() {
    let (state, body) = state(1);
    let mut pick = pick();
    let witness = pick.witness.clone();
    let mut losses = Vec::new();
    resolve_in_state(&mut pick, &state, body, &mut losses);
    assert_eq!(
        pick.resolved,
        Some(vec![EntityRef::Face(state.faces[0].id.clone())])
    );
    assert_eq!(pick.witness, witness);
    assert!(losses.is_empty());
}

#[test]
fn a_face_outside_the_base_body_does_not_resolve() {
    let (state, _) = state(1);
    let mut pick = pick();
    let mut losses = Vec::new();
    resolve_pick(
        &mut pick,
        Some(&state),
        &[BodyId::mint("f3d:test:body#9").unwrap()],
        &Tolerances::default(),
        &FeatureId::compose(
            &cadmpeg_ir::identity_namespace!("f3d", "test", "feature"),
            cadmpeg_ir::ids::IdentityKey::from(2usize),
        ),
        &mut losses,
    );
    assert!(pick.resolved.is_none());
    assert_eq!(losses.len(), 1);
}

#[test]
fn planes_match_by_normal_and_offset_and_cylinders_require_the_same_radius() {
    let plane = |z| {
        PlaneSurface::try_new(
            Point3::new(3.0, 4.0, z),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap()
    };
    let tolerances = Tolerances::new(1e-6, 1e-9).unwrap();
    assert!(same_surface(
        &InlineSurface::Plane(plane(0.0)),
        &SolvedSurfaceGeometry::Plane(plane(0.000_000_1)),
        &tolerances
    ));
    assert!(!same_surface(
        &InlineSurface::Plane(plane(0.0)),
        &SolvedSurfaceGeometry::Plane(plane(1.0)),
        &tolerances
    ));
    assert!(!same_surface(
        &InlineSurface::Cylinder(cylinder(4.0)),
        &SolvedSurfaceGeometry::Cylinder(cylinder(5.0)),
        &tolerances
    ));
}

#[test]
fn equal_carriers_in_distinct_records_keep_the_faces_ambiguous() {
    let (mut state, body) = state(2);
    let mut other = state.surfaces[0].clone();
    other.id = SurfaceId::mint("f3d:test:surface#2").unwrap();
    state.faces[1].surface = other.id.clone();
    state.surfaces.push(other);
    let mut pick = pick();
    let mut losses = Vec::new();
    resolve_in_state(&mut pick, &state, body, &mut losses);
    assert!(pick.resolved.is_none());
    assert!(losses[0]
        .message
        .ends_with("2 matching; 2 faces share the witness carrier."));
}

#[test]
fn an_explicit_identity_body_transform_allows_a_unique_match() {
    let (mut state, body) = state(1);
    state.bodies[0].transform = Some(cadmpeg_ir::transform::Transform::identity());
    let mut pick = pick();
    let mut losses = Vec::new();
    resolve_in_state(&mut pick, &state, body, &mut losses);
    assert_eq!(
        pick.resolved,
        Some(vec![EntityRef::Face(state.faces[0].id.clone())])
    );
    assert!(losses.is_empty());
}

#[test]
fn resolved_thread_pick_keeps_the_input_cylinder_in_millimetres() {
    let (mut input, body) = state(1);
    input.faces[0].id = FaceId::mint("f3d:brep:entity#9").unwrap();
    let face = input.faces[0].id.clone();
    let mut pick = super::super::read::named(PickTarget::Native { within: None }, 8);
    pick.resolved = Some(vec![EntityRef::Face(face.clone())]);
    let feature = FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "test", "feature"),
        cadmpeg_ir::ids::IdentityKey::from(2usize),
    );
    let mut losses = Vec::new();
    resolve_pick(
        &mut pick,
        Some(&input),
        std::slice::from_ref(&body),
        &Tolerances::default(),
        &feature,
        &mut losses,
    );
    assert!(losses.is_empty());
    assert!(matches!(pick.target, PickTarget::Native { within: None }));
    assert_eq!(pick.resolved, Some(vec![EntityRef::Face(face)]));
    assert_eq!(
        pick.witness.as_ref().unwrap().surface,
        Some(InlineSurface::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 12.0),
                Vector3::new(0.0, 0.0, -1.0),
                Vector3::new(1.0, 0.0, 0.0),
                4.0,
            )
            .unwrap()
        ))
    );
    pick.witness = None;
    let before = pick.clone();
    input.surfaces.clear();
    retain_resolved_witness(&mut pick, &input, &[body]);
    assert_eq!(pick, before);
}

mod validated {
    use std::collections::{BTreeMap, BTreeSet};

    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::design::container::Container;
    use cadmpeg_ir::design::evaluation::{
        Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
    };
    use cadmpeg_ir::design::feature::{Feature, OperationFamily};
    use cadmpeg_ir::design::ids::{ContainerId, EvaluationId};
    use cadmpeg_ir::design::ops::dressup::{Thread, ThreadSpec};
    use cadmpeg_ir::design::options::NativeOptions;
    use cadmpeg_ir::design::refs::{Member, RecordRef};
    use cadmpeg_ir::design::scope::DesignScope;
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::products::{ProductDefinition, Storage};

    use super::*;
    use crate::design_v11::states::Scope;

    const RULE: &str = "design.resolved-without-stored-state";

    fn feature(id: &str, operation: FeatureOperation) -> Feature {
        let mut feature: Feature = json::from_value(cadmpeg_core::json!({
            "id": id,
            "definition": {"operation": FeatureOperation::unresolved(OperationFamily::Extrude)}
        }))
        .unwrap();
        feature.definition.operation = operation;
        feature
    }

    fn document(stored: Option<bool>) -> (CadIr, Scope) {
        let (topology, body) = state(1);
        let base = FeatureId::mint("f3d:model:feature#base").unwrap();
        let thread = FeatureId::mint("f3d:model:feature#thread").unwrap();
        let definition = ProductDefinitionId::mint("f3d:model:product-definition#root").unwrap();
        let container = ContainerId::mint("f3d:design:timeline#root").unwrap();
        let members = vec![
            Member::Feature(base.clone()),
            Member::Feature(thread.clone()),
        ];
        let mut ir = CadIr::empty();
        ir.model.product_definitions.push(ProductDefinition::new(
            definition.clone(),
            Storage::Embedded,
        ));
        ir.design.containers.push(
            json::from_value(cadmpeg_core::json!({
                "kind": "ordered",
                "value": {
                    "id": container,
                    "kind": "timeline",
                    "members": members,
                    "folders": [],
                    "rollback": {"kind": "end"}
                }
            }))
            .map(|container: Container| container)
            .unwrap(),
        );
        ir.design.scopes.push(DesignScope {
            definition: definition.clone(),
            roots: vec![container],
            active_configuration: None,
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: Vec::new(),
            unproduced: BTreeSet::new(),
            unstated: None,
        });
        ir.design.features.push(feature(
            base.as_str(),
            FeatureOperation::Stored {
                bodies: Some(vec![body]),
                tessellations: Vec::new(),
                origin: StoredOrigin::Base {},
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            },
        ));
        ir.design.features.push(feature(
            thread.as_str(),
            FeatureOperation::Thread(Box::new(Thread::new(
                super::super::super::selections::selection(vec![pick()]).unwrap(),
                json::from_value::<ThreadSpec>(cadmpeg_core::json!({})).unwrap(),
            ))),
        ));
        if let Some(stored) = stored {
            ir.design.evaluations.push(Evaluation {
                content: stored.then(|| StateContent {
                    base: StateBase::Empty,
                    delta: StateDelta {
                        records: topology,
                        ..StateDelta::default()
                    },
                }),
                ..Evaluation::new(
                    EvaluationId::mint("f3d:eval:evaluation#after-base").unwrap(),
                    definition.clone(),
                    Evaluated::State(Position::After(Member::Feature(base))),
                    EvaluationStatus::Current,
                )
            });
        }
        let scope = Scope {
            definition,
            at: Position::After(Member::Feature(thread)),
            bodies: BTreeSet::new(),
            members,
            items: BTreeMap::new(),
        };
        (ir, scope)
    }

    fn picks(ir: &CadIr) -> Vec<Picked> {
        let FeatureOperation::Thread(thread) = &ir.design.features[1].definition.operation else {
            panic!("expected a thread");
        };
        let Picks::Named(picks) = &thread.face.picks else {
            panic!("expected named picks");
        };
        picks.clone().into_vec()
    }

    fn resolve_and_validate(stored: Option<bool>) -> (CadIr, Vec<LossNote>, usize) {
        let (ir, losses, findings, _) = resolve_marked(stored);
        (ir, losses, findings)
    }

    fn resolve_marked(
        stored: Option<bool>,
    ) -> (
        CadIr,
        Vec<LossNote>,
        usize,
        Vec<crate::design_v11::exactness::Mark>,
    ) {
        let (mut ir, scope) = document(stored);
        let mut losses = Vec::new();
        let mut marks = Vec::new();
        crate::test_support::with_decode_context(|ctx| {
            resolve(ctx, &mut ir, &scope, &mut marks, &mut losses).unwrap();
        });
        let findings = cadmpeg_check::validate::validate_neutral(&ir)
            .unwrap()
            .findings
            .iter()
            .filter(|finding| finding.rule.as_str() == RULE)
            .count();
        (ir, losses, findings, marks)
    }

    #[test]
    fn a_pick_resolved_by_its_witness_is_marked_inferred() {
        let (ir, _, _, marks) = resolve_marked(Some(true));
        assert_eq!(marks.len(), 1);
        assert_eq!(
            marks[0].owner,
            crate::design_v11::exactness::MarkOwner::Feature(ir.design.features[1].id.clone())
        );
        assert_eq!(marks[0].field, "value.face.picks.value.0.resolved");
        assert_eq!(marks[0].exactness, cadmpeg_ir::Exactness::Inferred);
        assert!(resolve_marked(Some(false)).3.is_empty());
        assert!(resolve_marked(None).3.is_empty());
    }

    #[test]
    fn a_pick_resolved_from_the_stored_state_after_the_base_feature_validates() {
        let (ir, losses, findings) = resolve_and_validate(Some(true));
        assert_eq!(findings, 0);
        assert!(losses.is_empty());
        let face = FaceId::mint("f3d:test:face#0").unwrap();
        assert_eq!(picks(&ir)[0].resolved, Some(vec![EntityRef::Face(face)]));
    }

    #[test]
    fn a_pick_of_a_linked_base_resolves_as_one_of_a_base_without_a_link() {
        use crate::design_v11::derived_context::{derived_origin, LinkSource};
        let (mut ir, scope) = document(Some(true));
        let FeatureOperation::Stored { origin, .. } =
            &mut ir.design.features[0].definition.operation
        else {
            panic!("a stored base");
        };
        *origin = derived_origin(LinkSource::Document(scope.definition.clone()), None, None);
        crate::test_support::with_decode_context(|ctx| {
            resolve(ctx, &mut ir, &scope, &mut Vec::new(), &mut Vec::new()).unwrap();
        });
        assert_eq!(picks(&ir), picks(&resolve_and_validate(Some(true)).0));
        assert!(picks(&ir)[0].resolved.is_some());
    }

    #[test]
    fn a_link_whose_result_bodies_are_unread_or_inferred_is_no_input_of_a_pick() {
        use crate::design_v11::derived_context::{derived_origin, LinkSource};
        use crate::design_v11::exactness::{Mark, MarkOwner};
        use crate::design_v11::stored::consumed::{suffix_list, suffix_option};
        let (mut ir, scope) = document(Some(true));
        let before = picks(&ir);
        let mut marks = vec![Mark {
            owner: MarkOwner::Feature(ir.design.features[0].id.clone()),
            field: "value.bodies".to_owned(),
            exactness: cadmpeg_ir::Exactness::Inferred,
        }];
        let mut losses = Vec::new();
        crate::test_support::with_decode_context(|ctx| {
            resolve(ctx, &mut ir, &scope, &mut marks, &mut losses).unwrap();
        });
        assert_eq!((picks(&ir), marks.len(), losses), (before, 1, vec![]));
        for (named, charged) in [(true, false), (false, true)] {
            let (mut ir, scope) = document(Some(true));
            let FeatureOperation::Stored {
                bodies,
                origin,
                native_options,
                ..
            } = &mut ir.design.features[0].definition.operation
            else {
                panic!("a stored base");
            };
            *bodies = Some(Vec::new());
            *origin = derived_origin(LinkSource::Document(scope.definition.clone()), None, None);
            if named {
                native_options.insert(suffix_option(), suffix_list([7]).expect("one body"));
            }
            let mut losses = Vec::new();
            crate::test_support::with_decode_context(|ctx| {
                resolve(ctx, &mut ir, &scope, &mut Vec::new(), &mut losses).unwrap();
            });
            assert_eq!(losses.len(), usize::from(charged));
            assert!(picks(&ir)[0].resolved.is_none());
        }
    }

    #[test]
    fn a_state_without_stored_content_leaves_the_pick_unresolved() {
        let (ir, losses, findings) = resolve_and_validate(Some(false));
        assert_eq!(findings, 0);
        assert!(picks(&ir)[0].resolved.is_none());
        assert_eq!(losses.len(), 1);
    }

    #[test]
    fn a_face_that_a_state_removes_and_adds_again_counts_once() {
        let (mut ir, _) = document(Some(true));
        let body = ir.design.evaluations[0]
            .content
            .as_ref()
            .unwrap()
            .delta
            .records
            .bodies[0]
            .id
            .clone();
        let mut again = ir.design.evaluations[0].clone();
        again.id = EvaluationId::mint("f3d:eval:evaluation#again").unwrap();
        let faces = std::mem::take(&mut again.content.as_mut().unwrap().delta.records.faces);
        again.content = Some(StateContent {
            base: StateBase::Evaluation(ir.design.evaluations[0].id.clone()),
            delta: StateDelta {
                removed: vec![RecordRef::Face(faces[0].id.clone())],
                records: Topology {
                    faces,
                    ..Topology::default()
                },
                ..StateDelta::default()
            },
        });
        ir.design.evaluations.push(again);

        let mut states = FaceStates::new(&ir);
        let state = states.resolve(1, &ResourceLimits::default()).unwrap();
        assert_eq!(state.faces.len(), 1);
        let mut pick = pick();
        let mut losses = Vec::new();
        let feature = FeatureId::mint("f3d:model:feature#thread").unwrap();
        assert!(resolve_pick_indexed(
            &mut pick,
            Some(&state),
            &[body],
            &ir.tolerances,
            &feature,
            &mut losses,
        ));
        assert_eq!(
            pick.resolved,
            Some(vec![EntityRef::Face(
                FaceId::mint("f3d:test:face#0").unwrap()
            )])
        );
        assert!(losses.is_empty());
    }
}

#[test]
fn transformed_plane_surface_retains_flattened_witness() {
    let (mut input, body) = state(1);
    let plane = PlaneSurface::try_new(
        Point3::new(0.0, 0.0, 1.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let placed = SolvedSurfaceGeometry::Transformed(
        cadmpeg_ir::geometry::PlacedSurface::try_new(
            Box::new(SolvedSurfaceGeometry::Plane(plane)),
            cadmpeg_ir::transform::Transform::from_matrix([
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 4.0],
                [0.0, 0.0, 0.0, 1.0],
            ])
            .unwrap(),
        )
        .unwrap(),
    );
    input.surfaces[0].geometry = SurfaceGeometry::Solved(placed);
    let mut pick = super::super::read::named(PickTarget::Native { within: None }, 8);
    pick.resolved = Some(vec![EntityRef::Face(input.faces[0].id.clone())]);
    retain_resolved_witness(&mut pick, &input, std::slice::from_ref(&body));
    assert_eq!(
        pick.witness.as_ref().and_then(|w| w.surface.as_ref()),
        Some(&InlineSurface::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 5.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap()
        ))
    );

    let expected_plane = PlaneSurface::try_new(
        Point3::new(0.0, 0.0, 5.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let mut unresolved = Picked {
        witness: Some(cadmpeg_ir::design::selection::Witness {
            surface: Some(InlineSurface::Plane(expected_plane)),
            ..Default::default()
        }),
        ..Picked::new(PickTarget::Native { within: None })
    };
    let mut losses = Vec::new();
    resolve_in_state(&mut unresolved, &input, body, &mut losses);
    assert_eq!(
        unresolved.resolved,
        Some(vec![EntityRef::Face(input.faces[0].id.clone())])
    );
    assert!(losses.is_empty());
}
