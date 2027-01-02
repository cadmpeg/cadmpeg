// SPDX-License-Identifier: Apache-2.0

use super::{group, scope, Document, Stated};
use crate::design::scope_histories::ScopeHistories;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::path_features::{
    DesignStoredFlag, DesignSweepConstruction, DesignSweepOrientation,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignScopePayloadMut, DesignSweepScope,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::{BodyForm, NativeOption};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::topology::BodyKind;

#[derive(Clone, Copy, Debug)]
enum Made {
    Nothing,
    Solid,
    Sheet,
    Mixed,
    General,
}

fn swept(operation: DesignExtrudeOperation, flag: Option<u8>, made: Made) -> Stated {
    swept_document(operation, flag, made).stated()
}

fn swept_document(operation: DesignExtrudeOperation, flag: Option<u8>, made: Made) -> Document {
    let mut scope = scope(DesignFeatureKind::Sweep);
    let DesignScopePayloadMut::Sweep(slot) = scope.payload_mut() else {
        panic!("sweep scope")
    };
    *slot = Some(DesignSweepScope {
        construction: Some(DesignSweepConstruction {
            profile_scaling: None,
            guide_faces: None,
            operation,
            operation_offset: 25,
            values: crate::test_support::reals([1.0, 0.0, 1.0, 1.0, 0.0, 0.0]).to_vec(),
            record_indexes: (30..36).collect(),
            value_offsets: Vec::new(),
            orientation: Some(DesignSweepOrientation {
                value: 1,
                offset: 153,
            }),
            chain_selection: None,
            solid_flag: flag.map(|value| DesignStoredFlag { value, offset: 36 }),
        }),
        sweep_profile: None,
    });
    let mut document = Document::new([scope]).groups([
        group(0, 100, &[101], DesignOperandRole::PROFILE),
        group(1, 102, &[103], DesignOperandRole::ROLE_0X5),
    ]);
    let kinds: &[&str] = match made {
        Made::Nothing => &[],
        Made::Solid => &["solid"],
        Made::Sheet => &["sheet"],
        Made::Mixed => &["solid", "sheet"],
        Made::General => &["general"],
    };
    for (ordinal, kind) in kinds.iter().enumerate() {
        let body: cadmpeg_ir::topology::Body =
            cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "id": format!("f3d:model:body#{ordinal}"), "kind": kind
            }))
            .unwrap();
        document.records.design_parameter_scopes[0]
            .output_bodies
            .push(body.id.clone());
        document.ir.geometry.bodies.push(body);
    }
    document
}

fn body(stated: &Stated) -> Option<BodyForm> {
    let FeatureOperation::Sweep(sweep) = &stated.operation else {
        panic!("expected a sweep")
    };
    sweep.output.body.clone()
}

#[test]
fn a_sweep_states_a_chain_selection_that_is_off() {
    for (stored, expected) in [(None, None), (Some(1), None), (Some(0), Some(false))] {
        let mut document = swept_document(DesignExtrudeOperation::NewBody, Some(1), Made::Solid);
        let DesignScopePayloadMut::Sweep(Some(scope)) =
            document.records.design_parameter_scopes[0].payload_mut()
        else {
            panic!("sweep scope")
        };
        scope.construction.as_mut().unwrap().chain_selection =
            stored.map(|value| DesignStoredFlag { value, offset: 29 });
        let FeatureOperation::Sweep(sweep) = document.stated().operation else {
            panic!("expected a sweep")
        };
        assert_eq!(
            sweep
                .native_options
                .get(&cadmpeg_ir::codec_name!("f3d:is_chain_selection")),
            expected
                .map(|on| NativeOption::Bool(Dimension::Literal(on)))
                .as_ref(),
            "{stored:?}"
        );
    }
}

fn inferred(stated: &Stated) -> Option<&str> {
    stated
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::FeatureSweepResultModeInferred.kind())
        .map(|loss| loss.message.as_str())
}

fn projected(mut document: Document, scope_histories: &ScopeHistories) -> Document {
    let scopes = &document.records.design_parameter_scopes;
    let made = scopes.iter().map(|scope| {
        let changed = crate::design::made::Made::Changed {
            bodies: scope.output_bodies.clone(),
            unbound: Vec::new(),
            inactive: false,
        };
        (scope.id.clone(), changed)
    });
    let kinds = crate::history::feature_outputs::inserted_body_kinds(
        scopes,
        &document.records.histories,
        scope_histories,
        &made.collect(),
    );
    for scope in &mut document.records.design_parameter_scopes {
        scope.inserted_body_kind = kinds.get(&scope.id).copied();
    }
    crate::history::discard_projection_caches(&mut document.records.histories);
    document
}

fn inserted_form(operation: DesignExtrudeOperation, closed: bool, read: bool) -> Option<BodyForm> {
    let document = inserting_document(operation, closed, read);
    let stated = projected(document, &ScopeHistories::default()).stated();
    assert_eq!(
        inferred(&stated).is_some(),
        operation != DesignExtrudeOperation::NewBody
    );
    body(&stated)
}

fn inserting_document(operation: DesignExtrudeOperation, closed: bool, read: bool) -> Document {
    use crate::test_support::history::edit;

    let mut document = swept_document(operation, None, Made::Nothing);
    let mut history = super::combine_transition(
        &mut document.records.design_parameter_scopes[0],
        true,
        !read,
    );
    let before = history
        .topology(&history.states()[1])
        .expect("the topology before the transition");
    edit(&mut history, 0, |topology, _| {
        *topology = (*before).clone();
        if !closed {
            topology.edges.push(15);
            let mut coedges = topology.coedge_topology.iter().cloned().collect::<Vec<_>>();
            coedges[1].edge = 15;
            topology.coedge_topology = coedges.into();
        }
    });
    edit(&mut history, 1, |topology, _| {
        *topology = cadmpeg_f3d_native::history_records::AsmHistoricalTopology::default();
    });
    document.records.histories.push(history);
    document
}

#[test]
fn a_state_pair_of_two_histories_gives_a_form_only_where_the_scope_binds_one() {
    let form = |bound: bool| {
        let mut document = inserting_document(DesignExtrudeOperation::NewBody, true, true);
        let first = document.records.histories[0].id.clone();
        let mut second = document.records.histories[0].clone();
        second.id = "f3d:asm-history#2".into();
        document.records.histories.push(second);
        let scope = document.records.design_parameter_scopes[0].id.clone();
        let scope_histories =
            crate::test_support::history::settled_histories(bound.then_some((scope, first)));
        projected(document, &scope_histories).stated()
    };
    let bound = form(true);
    assert_eq!(body(&bound), Some(BodyForm::Solid));
    assert_eq!(inferred(&bound), None);
    let ambiguous = form(false);
    assert_eq!(body(&ambiguous), None);
    assert_eq!(inferred(&ambiguous), None);
}

#[test]
fn a_sweep_without_a_current_body_takes_the_form_of_the_bodies_it_inserts() {
    use DesignExtrudeOperation::{Cut, NewBody};
    assert_eq!(inserted_form(NewBody, true, true), Some(BodyForm::Solid));
    assert_eq!(inserted_form(NewBody, false, true), Some(BodyForm::Sheet));
    assert_eq!(inserted_form(NewBody, true, false), None);
    assert_eq!(inserted_form(Cut, false, true), Some(BodyForm::Solid));
}

fn with_wire_body(mut document: Document, alone: bool) -> Document {
    use cadmpeg_f3d_native::history_records::{AsmHistoricalRelation, AsmHistoricalTopology};

    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    crate::test_support::history::edit(&mut document.records.histories[0], 0, |topology, _| {
        if alone {
            *topology = AsmHistoricalTopology::default();
        }
        topology.bodies.push(40);
        topology.regions.push(41);
        topology.shells.push(42);
        topology.edges.push(43);
        for (rows, row) in [
            (&mut topology.body_regions, relation(40, vec![41])),
            (&mut topology.region_shells, relation(41, vec![42])),
            (&mut topology.shell_wire_edges, relation(42, vec![43])),
        ] {
            *rows = rows.iter().cloned().chain([row]).collect::<Vec<_>>().into();
        }
    });
    document
}

#[test]
fn an_inserted_wire_body_leaves_the_form_to_the_bodies_with_faces() {
    let form = |closed, read, alone| {
        let document = inserting_document(DesignExtrudeOperation::NewBody, closed, read);
        body(&projected(with_wire_body(document, alone), &ScopeHistories::default()).stated())
    };
    assert_eq!(form(true, true, false), Some(BodyForm::Solid));
    assert_eq!(form(false, true, false), Some(BodyForm::Sheet));
    assert_eq!(form(true, false, false), None);
    assert_eq!(form(true, true, true), None);
}

#[test]
fn a_contradicted_or_unknown_solid_flag_keeps_the_inferred_form_and_names_the_flag() {
    use DesignExtrudeOperation::{Join, NewBody};
    for (operation, flag, made, expected, named) in [
        (
            NewBody,
            1,
            Made::Sheet,
            BodyForm::Sheet,
            "its solid flag at offset 36 names a solid body, and a body that the feature makes is not a resolved solid",
        ),
        (
            NewBody,
            0,
            Made::Solid,
            BodyForm::Solid,
            "its solid flag at offset 36 names a surface body, and a body that the feature makes is not a resolved sheet",
        ),
        (
            Join,
            0,
            Made::Nothing,
            BodyForm::Solid,
            "its solid flag at offset 36 names a surface body, which the result operation contradicts",
        ),
        (
            Join,
            0,
            Made::Sheet,
            BodyForm::Sheet,
            "its solid flag at offset 36 names a surface body, which the result operation contradicts",
        ),
        (
            NewBody,
            2,
            Made::Sheet,
            BodyForm::Sheet,
            "its solid flag at offset 36 stores 2",
        ),
    ] {
        let stated = swept(operation, Some(flag), made);
        assert_eq!(body(&stated), Some(expected), "{operation:?} {flag} {made:?}");
        let note = inferred(&stated).expect("the inferred body form");
        assert!(note.ends_with(&format!("; {named}.")), "{note}");
    }
}

#[test]
fn a_solid_flag_states_the_form_where_the_made_bodies_state_none() {
    use DesignExtrudeOperation::NewBody;
    let solid = "its solid flag at offset 36 names a solid body, and a body that the feature makes is not a resolved solid";
    let sheet = "its solid flag at offset 36 names a surface body, and a body that the feature makes is not a resolved sheet";
    for (flag, made, expected, named) in [
        (1, Made::Nothing, BodyForm::Solid, solid),
        (1, Made::Mixed, BodyForm::Solid, solid),
        (0, Made::Nothing, BodyForm::Sheet, sheet),
        (0, Made::Mixed, BodyForm::Sheet, sheet),
        (0, Made::General, BodyForm::Sheet, sheet),
    ] {
        let stated = swept(NewBody, Some(flag), made);
        assert_eq!(body(&stated), Some(expected), "{flag} {made:?}");
        let note = inferred(&stated).expect("the assumed body form");
        assert!(
            note.ends_with(&format!("the body form follows its solid flag; {named}.")),
            "{note}"
        );
    }
}

#[test]
fn an_unknown_solid_flag_over_mixed_bodies_leaves_the_body_form_unstated() {
    let stated = swept(DesignExtrudeOperation::NewBody, Some(7), Made::Mixed);
    assert_eq!(body(&stated), None);
    assert_eq!(inferred(&stated), None);
    assert!(stated.marked);
    assert!(stated.lost("the body form (its solid flag at offset 36 stores 7)"));
}

#[test]
fn a_solid_flag_that_the_inserted_bodies_repeat_charges_no_assumption() {
    for (flag, closed, expected) in [(1, true, BodyForm::Solid), (0, false, BodyForm::Sheet)] {
        let mut document = inserting_document(DesignExtrudeOperation::NewBody, closed, true);
        let DesignScopePayloadMut::Sweep(Some(scope)) =
            document.records.design_parameter_scopes[0].payload_mut()
        else {
            panic!("sweep scope")
        };
        scope.construction.as_mut().unwrap().solid_flag = Some(DesignStoredFlag {
            value: flag,
            offset: 36,
        });
        let stated = projected(document, &ScopeHistories::default()).stated();
        assert_eq!(body(&stated), Some(expected));
        assert_eq!(inferred(&stated), None);
    }
}

#[test]
fn a_scope_with_a_solid_flag_and_a_made_body_states_no_inserted_kind() {
    for (bodies, expected) in [
        (Vec::new(), Some(BodyKind::Solid)),
        (vec![BodyId::mint("test:model:body#1").unwrap()], None),
    ] {
        let mut document = inserting_document(DesignExtrudeOperation::NewBody, true, true);
        let scope = &mut document.records.design_parameter_scopes[0];
        scope.output_bodies = bodies;
        let DesignScopePayloadMut::Sweep(Some(sweep)) = scope.payload_mut() else {
            panic!("sweep scope")
        };
        sweep.construction.as_mut().unwrap().solid_flag = Some(DesignStoredFlag {
            value: 1,
            offset: 36,
        });
        let document = projected(document, &ScopeHistories::default());
        let scope = &document.records.design_parameter_scopes[0];
        assert_eq!(scope.inserted_body_kind, expected);
    }
}
