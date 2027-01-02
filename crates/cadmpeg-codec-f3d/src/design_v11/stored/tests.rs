// SPDX-License-Identifier: Apache-2.0

use super::super::body::tests::{picks, scope, scope_at, Document, Stated, SCOPE, STREAM};
use super::*;
use crate::loss::F3dLossCode;
use crate::test_support::mesh_feature::mesh_feature_fixture;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::base_feature::{
    DesignBaseFeatureEntry, DesignMovePlacements, DesignMovedBody, DesignPasteSource,
};
use cadmpeg_f3d_native::records::feature::derived_base::DesignDerivedBaseOwner;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_ir::ids::SubdId;
use cadmpeg_ir::subd::SubdSurface;
use cadmpeg_ir::topology::Body;

const OWNER: u32 = 40;

fn body(key: &str) -> BodyId {
    BodyId::mint(format!("f3d:brep:entity#{key}")).unwrap()
}

fn bound(mut document: Document, keys: &[&str], pairs: &[(u64, &str)]) -> Document {
    document.ir.geometry.bodies = keys
        .iter()
        .map(|key| Body::new(body(key), cadmpeg_ir::topology::BodyKind::Solid))
        .collect();
    document.records.design_body_bindings = pairs
        .iter()
        .enumerate()
        .map(|(ordinal, (suffix, key))| {
            json::from_value(cadmpeg_core::json!({
                "id": format!("{STREAM}:design-body-binding#{ordinal}"),
                "stream": "Design/BulkStream.dat", "pair_count": pairs.len(),
                "pair_ordinal": ordinal, "asm_body_key": ordinal,
                "asm_body_key_offset": ordinal, "entity_suffix": suffix,
                "entity_suffix_offset": ordinal + 8, "blob_name": "BREP.one.smb",
                "blob_name_offset": ordinal + 32, "body": body(key)
            }))
            .unwrap()
        })
        .collect();
    document
}

fn base(suffixes: &[u64], sources: &[u64]) -> Document {
    let mut scope = scope(DesignFeatureKind::BaseFeature);
    let DesignScopePayloadMut::BaseFeature(stored) = scope.payload_mut() else {
        panic!("expected a base feature")
    };
    *stored = Some(DesignBaseFeatureConstruction::TimelineOwnedBodies {
        parameter_bodies: Vec::new(),
        bodies: suffixes
            .iter()
            .map(|suffix| DesignBaseFeatureEntry {
                value: *suffix,
                offset: 0,
                field: [0; 6],
            })
            .collect(),
        owner_record: OWNER,
        owner_reference_offset: 0,
        copy_sources: sources
            .iter()
            .map(|suffix| DesignPasteSource {
                entity_suffix: *suffix,
                node_guid_offset: 0,
            })
            .collect(),
        owner_timeline_name: None,
        moved_bodies: Vec::new(),
    });
    Document::new([scope])
}

fn contributed(stated: &Stated) -> Option<&[BodyId]> {
    match &stated.operation {
        FeatureOperation::Stored {
            bodies,
            tessellations,
            origin: StoredOrigin::Base {},
            ..
        } => {
            assert!(tessellations.is_empty());
            bodies.as_deref()
        }
        _ => None,
    }
}

fn unresolved(stated: &Stated) -> bool {
    matches!(stated.operation, FeatureOperation::Unresolved { .. })
}

#[test]
fn a_base_feature_whose_bodies_are_not_current_retains_their_suffixes_and_loss() {
    for (keys, pairs) in [
        (&[][..], &[(7, "a")][..]),
        (&["a"][..], &[][..]),
        (&["a", "b"][..], &[(7, "a"), (7, "b")][..]),
    ] {
        let stated = bound(base(&[7], &[]), keys, pairs).stated();
        assert!(stated.lost("the bodies of the base feature"));
        let FeatureOperation::Native { native_options, .. } = stated.operation else {
            panic!("expected native base feature")
        };
        assert_eq!(
            native_options.get(&cadmpeg_ir::codec_name!("f3d:body_entity_suffixes")),
            Some(&NativeOption::List(vec![NativeOption::Integer(
                Dimension::Literal(7)
            )]))
        );
    }
    let stated = base(&[u64::MAX], &[]).stated();
    let FeatureOperation::Native { native_options, .. } = stated.operation else {
        panic!("expected native base feature")
    };
    assert_eq!(
        native_options.get(&cadmpeg_ir::codec_name!("f3d:body_entity_suffixes")),
        Some(&NativeOption::List(vec![NativeOption::Text(
            Dimension::Literal(
                cadmpeg_core::text::NonBlankString::new(u64::MAX.to_string()).unwrap()
            )
        )]))
    );
}

/// The derive record `OWNER` with the scope rows `scopes`.
fn derive_record(
    scopes: &[serde_json::Value],
) -> cadmpeg_f3d_native::records::feature::derived_context::DesignDerivedContext {
    json::from_value(cadmpeg_core::json!({
        "id": format!("{STREAM}:design-derived-context#900"), "byte_offset": 900,
        "record_index": OWNER, "ordinal": 1, "source_name": "Source v17", "scopes": scopes
    }))
    .unwrap()
}

/// A derived base feature whose owner is the derive record `context`, given
/// by the source body of each scope that the record names.
fn derived_from(context: Option<&[(u32, serde_json::Value)]>) -> Stated {
    let mut scope = scope_at(DesignFeatureKind::native("Derived Base Feature"), SCOPE);
    scope.derived_base_owner = Some(DesignDerivedBaseOwner {
        record_index: Located {
            value: OWNER,
            offset: 0,
        },
        repeat_offset: 0,
        result_body: Some(Located {
            value: 7,
            offset: 0,
        }),
    });
    let mut document = bound(Document::new([scope]), &["a"], &[(7, "a")]);
    if let Some(scopes) = context {
        let scopes = scopes
            .iter()
            .map(|(record, body)| {
                let mut scope = cadmpeg_core::json!({ "scope_record_index": record });
                if !body.is_null() {
                    scope["sources"] = cadmpeg_core::json!([body.clone()]);
                }
                scope
            })
            .collect::<Vec<_>>();
        document.records.design_derived_contexts = vec![derive_record(&scopes)];
    }
    document.stated()
}

/// The bodies and the link of a derived base feature, whose losses and mark
/// name the assumed source.
fn linked(stated: &Stated) -> (&[BodyId], &cadmpeg_ir::design::feature::Link) {
    let FeatureOperation::Stored {
        bodies: Some(bodies),
        origin: StoredOrigin::Linked(link),
        ..
    } = &stated.operation
    else {
        panic!("a link: {:#?}", stated.operation);
    };
    assert!(link.transform.is_none() && link.associative.is_none());
    let selected = link
        .source
        .as_ref()
        .is_some_and(|source| source.picks != cadmpeg_ir::design::selection::Picks::Unread);
    assert_ne!(selected, link.document.is_some());
    assert!(stated.noted(F3dLossCode::FeatureDerivedSourceAssumed));
    let [mark] = stated.marks.as_slice() else {
        panic!("one mark: {:#?}", stated.marks);
    };
    let field = if selected {
        "value.origin.source"
    } else {
        "value.origin.document"
    };
    assert_eq!(mark.field, field);
    assert_eq!(mark.exactness, cadmpeg_ir::Exactness::Inferred);
    (bodies, link)
}

#[test]
fn a_derived_base_links_the_source_document_that_its_derive_record_names() {
    let body_of = |stated: Option<bool>| {
        let mut body = cadmpeg_core::json!({ "kind": "body", "record_index": 855 });
        if let Some(stated) = stated {
            body["matches_source_identity"] = cadmpeg_core::json!(stated);
        }
        body
    };
    for (body_of, has_source, unread) in [
        (
            serde_json::Value::Null,
            false,
            "does not state the source bodies (the derive record names none for the feature), the frame of the derived bodies, the associativity of the link.",
        ),
        (
            body_of(Some(true)),
            true,
            "does not state the frame of the derived bodies, the associativity of the link.",
        ),
        (
            body_of(Some(false)),
            true,
            "does not state a source body with another source identity, the frame",
        ),
        (
            body_of(None),
            true,
            "does not state a source body whose document the derive record does not settle, the frame",
        ),
    ] {
        let stated = derived_from(Some(&[(SCOPE, body_of)]));
        assert!(stated.lost(unread), "{:#?}", stated.losses);
        let (bodies, link) = linked(&stated);
        assert_eq!(bodies, [body("a")]);
        assert_eq!(link.source.is_some(), has_source);
        assert!(!stated.marked);
    }
}

/// The feature of two chained derived base scopes of the derive record
/// `OWNER`, which has the rows `rows`.
fn chained(rows: &[serde_json::Value]) -> Stated {
    let scopes = [(SCOPE, 7), (SCOPE + 1, 8)].map(|(record, body)| {
        let mut scope = scope_at(DesignFeatureKind::native("Derived Base Feature"), record);
        let state = i64::from(record - SCOPE + 1);
        scope
            .try_edit(|draft| {
                draft.byte_offset = 100;
                draft.history_state_id = Some(state + 1);
                draft.previous_history_state_id = Some(state);
                draft.reference_count_offset = draft.byte_offset + 9;
                draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
                draft.layout_fixture_references();
                draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
                draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
                draft.layout_fixture_tail();
            })
            .unwrap();
        scope.derived_base_owner = Some(DesignDerivedBaseOwner {
            record_index: Located {
                value: OWNER,
                offset: 0,
            },
            repeat_offset: 0,
            result_body: Some(Located {
                value: body,
                offset: 0,
            }),
        });
        scope
    });
    let mut document = bound(Document::new(scopes), &["a", "b"], &[(7, "a"), (8, "b")]);
    document.outside_design = vec![SCOPE + 1];
    document.records.design_derived_contexts = vec![derive_record(rows)];
    document.stated()
}

#[test]
fn the_link_of_chained_scopes_selects_the_bodies_of_each_that_the_record_names() {
    let row = |record: u32, source: u64, settled: bool| {
        cadmpeg_core::json!({ "scope_record_index": record, "sources": [
            { "kind": "body", "record_index": source, "matches_source_identity": settled }
        ] })
    };
    let rows = [row(SCOPE, 855, true), row(SCOPE + 1, 856, true)];
    let both = chained(&rows);
    let (bodies, link) = linked(&both);
    assert_eq!(bodies, [body("a"), body("b")]);
    assert_eq!(picks(link.source.as_ref().unwrap()).len(), 2);
    assert!(!both.marked);

    // The record names one of the two scopes.
    let one = chained(&rows[..1]);
    assert_eq!(contributed(&one), Some(&[body("a"), body("b")][..]));
    assert!(one.lost("the source and the frame of the derived bodies"));

    // The selection leaves out a body of another document.
    let part = chained(&[rows[0].clone(), row(SCOPE + 1, 856, false)]);
    assert_eq!(picks(linked(&part).1.source.as_ref().unwrap()).len(), 1);
    assert!(part.lost("a source body with another source identity"));
    assert!(part.marked);
}

#[test]
fn a_derived_base_that_its_record_does_not_name_keeps_its_base_origin_and_loss() {
    for context in [
        None,
        Some(vec![(SCOPE + 1, serde_json::Value::Null)]),
        Some(Vec::new()),
    ] {
        let stated = derived_from(context.as_deref());
        assert!(stated.lost("the source and the frame of the derived bodies"));
        assert!(!stated.noted(F3dLossCode::FeatureDerivedSourceAssumed));
        assert_eq!(contributed(&stated), Some(&[body("a")][..]), "{context:?}");
    }
}

#[test]
fn a_derived_base_whose_frame_states_no_body_is_stored_geometry_without_one() {
    let mut scope = scope_at(DesignFeatureKind::native("Derived Base Feature"), SCOPE);
    assert!(contributed(&Document::new([scope.clone()]).stated()).is_none());
    scope.derived_base_without_bodies = true;
    let stated = Document::new([scope]).stated();
    assert_eq!(contributed(&stated), Some(&[][..]));
    assert!(stated.lost("the source of the derive"));
    assert!(!stated.lost("the frame"));
}

#[test]
fn a_scope_that_only_the_record_names_leaves_the_link_and_a_loss() {
    let source = cadmpeg_core::json!({ "kind": "body", "record_index": 855, "matches_source_identity": true });
    let stated = derived_from(Some(&[
        (SCOPE, source),
        (SCOPE + 1, serde_json::Value::Null),
    ]));
    let (bodies, link) = linked(&stated);
    assert_eq!(bodies, [body("a")]);
    assert!(link.source.is_some());
    assert!(stated
        .lost("does not state the sources of the other scopes of the derive record, the frame"));
}

#[test]
fn a_mesh_import_leaves_the_mesh_of_a_later_operation_to_that_operation() {
    let import = |changed: &[usize]| {
        let mut document = Document::new([scope(DesignFeatureKind::BaseMeshFeature)]);
        let mut feature = mesh_feature_fixture(
            &format!("{STREAM}:design-mesh-feature#{SCOPE}"),
            SCOPE,
            &[
                Some("f3d:model:tessellation#1"),
                Some("f3d:model:tessellation#2"),
            ],
        );
        for ordinal in changed {
            let body = feature.body_at_mut(*ordinal).expect("mesh body");
            body.geometry_scope_record_index = Some(SCOPE + 1);
        }
        document.records.design_mesh_features.push(feature);
        document.stated()
    };
    let stated = import(&[1]);
    assert!(stated.marked && stated.lost("a mesh"));
    let FeatureOperation::Stored { tessellations, .. } = &stated.operation else {
        panic!("expected stored geometry")
    };
    assert_eq!(tessellations.len(), 1);
    assert_eq!(tessellations[0].as_str(), "f3d:model:tessellation#1");
    assert!(unresolved(&import(&[0, 1])));
}

#[test]
fn a_mesh_import_that_lists_an_absent_body_is_partial() {
    let import = |absent: &[u32]| {
        let mut document = Document::new([scope(DesignFeatureKind::BaseMeshFeature)]);
        let feature = mesh_feature_fixture(
            &format!("{STREAM}:design-mesh-feature#{SCOPE}"),
            SCOPE,
            &[Some("f3d:model:tessellation#1")],
        );
        let mut wire = json::to_value(&feature).unwrap();
        if !absent.is_empty() {
            wire["scopes"][0]["scope_absent_body_records"] = cadmpeg_core::json!(absent);
        }
        let feature: cadmpeg_f3d_native::records::mesh::DesignMeshFeature =
            json::from_value(wire.clone()).unwrap();
        assert_eq!(json::to_value(&feature).unwrap(), wire);
        document.records.design_mesh_features.push(feature);
        document.stated()
    };
    let partial = import(&[105]);
    assert!(partial.marked && partial.lost("a mesh"));
    let FeatureOperation::Stored { tessellations, .. } = &partial.operation else {
        panic!("expected stored geometry")
    };
    assert_eq!(tessellations.len(), 1);
    assert!(import(&[]).complete());
}

#[test]
fn a_mesh_import_assumes_the_state_that_an_unsettled_scope_names() {
    let import = |changed: Option<usize>, unsettled: &[usize]| {
        let mut document = Document::new([scope(DesignFeatureKind::BaseMeshFeature)]);
        let mut feature = mesh_feature_fixture(
            &format!("{STREAM}:design-mesh-feature#{SCOPE}"),
            SCOPE,
            &[
                Some("f3d:model:tessellation#1"),
                Some("f3d:model:tessellation#2"),
            ],
        );
        if let Some(ordinal) = changed {
            let body = feature.body_at_mut(ordinal).expect("mesh body");
            body.geometry_scope_record_index = Some(SCOPE + 1);
        }
        for ordinal in unsettled {
            let body = feature.body_at_mut(*ordinal).expect("mesh body");
            body.unsettled_scope_record_index = Some(SCOPE + 2);
        }
        document.records.design_mesh_features.push(feature);
        let stated = document.stated();
        let FeatureOperation::Stored { tessellations, .. } = &stated.operation else {
            panic!("expected stored geometry")
        };
        let charged = stated
            .losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::FeatureMeshImportStateAssumed.kind())
            .count();
        (tessellations.len(), charged)
    };
    assert_eq!(import(None, &[]), (2, 0));
    assert_eq!(import(None, &[1]), (2, 1));
    assert_eq!(import(None, &[0, 1]), (2, 2));
    assert_eq!(import(Some(0), &[0]), (1, 0));
    assert_eq!(import(Some(0), &[1]), (1, 1));
}

#[test]
fn a_form_states_its_cages_where_every_one_is_read() {
    let cage = |key: u32| {
        SubdSurface::new(
            SubdId::mint(format!("f3d:form:subd#{key}")).unwrap(),
            cadmpeg_ir::subd::SubdScheme::TSpline,
            cadmpeg_ir::subd::SubdCage::default(),
        )
    };
    let form = |named: &[u32]| {
        let mut scope = scope(DesignFeatureKind::Form);
        scope.form_cages = named.iter().map(|key| cage(*key).id).collect();
        let mut document = Document::new([scope]);
        document.ir.geometry.subds = vec![cage(1), cage(2)];
        document.stated()
    };
    let stated = form(&[2]);
    assert!(stated.complete());
    let FeatureOperation::Form(stated) = stated.operation else {
        panic!("expected a form")
    };
    assert_eq!(stated.cage.subds, [cage(2)]);
    assert!(unresolved(&form(&[])) && unresolved(&form(&[1, 3])));
}

#[test]
fn a_derived_base_snapshot_still_reports_the_omitted_source() {
    use cadmpeg_f3d_native::records::feature::derived_base::{
        DesignDerivedBaseSnapshot, DesignDerivedBaseSource,
    };
    let located32 = |value| Located { value, offset: 0 };
    let located64 = |value| Located { value, offset: 0 };
    let mut scope = scope_at(DesignFeatureKind::native("Derived Base Feature"), SCOPE);
    scope.derived_base_owner = Some(DesignDerivedBaseOwner {
        record_index: located32(OWNER),
        repeat_offset: 0,
        result_body: Some(located32(7)),
    });
    scope.derived_base_source = Some(DesignDerivedBaseSource {
        parameter_body: located64(1),
        result_body: located64(7),
        owner_record: located64(u64::from(OWNER)),
        source_body: located64(2),
        result_repeat_offset: 0,
        snapshot: Some(DesignDerivedBaseSnapshot { body_slot: 1 }),
    });
    let mut document = bound(Document::new([scope]), &["a"], &[(7, "a")]);
    let stated = document.stated();
    assert_eq!(contributed(&stated), Some(&[body("a")][..]));
    assert!(stated.lost("the source of the derived bodies"));
    assert!(!stated.lost("the frame"));

    let source = cadmpeg_core::json!({ "kind": "body", "record_index": 855, "matches_source_identity": true });
    for (sources, picks) in [(Vec::new(), false), (vec![source], true)] {
        let row = cadmpeg_core::json!({ "scope_record_index": SCOPE, "sources": sources });
        document.records.design_derived_contexts = vec![derive_record(&[row])];
        let stated = document.stated();
        let (bodies, link) = linked(&stated);
        assert_eq!(bodies, [body("a")]);
        assert_eq!(link.source.is_some(), picks);
        assert_eq!(
            stated.lost("the source bodies (the derive record names none for the feature)"),
            !picks
        );
        assert!(stated.lost("the associativity of the link") && !stated.lost("the frame"));
    }
}

#[test]
fn a_source_pair_that_is_left_out_of_its_group_is_named_with_its_body() {
    use cadmpeg_f3d_native::records::feature::derived_base::DesignDerivedBaseSource;
    const LEFT_OUT: &str = "the body 8 of the scope at record 11,";
    let located = |value| Located { value, offset: 0 };
    let pair = |record, body| {
        let mut scope = scope_at(DesignFeatureKind::native("Derived Base Feature"), record);
        scope
            .try_edit(|draft| {
                draft.history_state_id = Some(2);
                draft.previous_history_state_id = Some(1);
                draft.layout_fixture_tail();
            })
            .unwrap();
        scope.derived_base_source = Some(DesignDerivedBaseSource {
            parameter_body: located(1),
            result_body: located(body),
            owner_record: located(u64::from(OWNER)),
            source_body: located(2),
            result_repeat_offset: 0,
            snapshot: None,
        });
        scope
    };
    let document = |mut scopes: Vec<DesignParameterScope>, history_only: &[(u64, bool)]| {
        scopes[0].output_bodies = vec![body("a")];
        let rows = history_only
            .iter()
            .map(|(suffix, _)| (*suffix, "a"))
            .collect::<Vec<_>>();
        let mut document = bound(Document::new(scopes), &["a"], &rows);
        let bindings = &mut document.records.design_body_bindings;
        for (binding, (_, only)) in bindings.iter_mut().zip(history_only) {
            binding.history_only = *only;
        }
        document
    };
    let assumed = |stated: &Stated| {
        let code = F3dLossCode::FeatureDerivedBaseGroupAssumed.kind();
        stated
            .losses
            .iter()
            .filter(|loss| loss.code == code)
            .count()
    };
    let alone = document(vec![pair(SCOPE, 7)], &[(7, true)]).stated();
    assert_eq!(contributed(&alone), Some(&[body("a")][..]));
    assert!(!alone.lost(LEFT_OUT));
    assert_eq!(assumed(&alone), 0);

    let mut repeated = scope_at(DesignFeatureKind::native("Derived Base Feature"), SCOPE);
    repeated.derived_base_owner = Some(DesignDerivedBaseOwner {
        record_index: Located {
            value: OWNER,
            offset: 0,
        },
        repeat_offset: 0,
        result_body: None,
    });
    for (first, rows, count) in [
        (pair(SCOPE, 7), &[(7, true), (8, false)][..], 0),
        (pair(SCOPE, 7), &[(7, true)], 1),
        (repeated, &[(7, false), (8, true)], 1),
    ] {
        let beside = document(vec![first, pair(SCOPE + 1, 8)], rows).stated();
        assert_eq!(contributed(&beside), Some(&[body("a")][..]), "{rows:?}");
        assert!(beside.lost(LEFT_OUT), "{rows:?}");
        assert_eq!(assumed(&beside), count, "{rows:?}");
    }

    let mut unbound = document(vec![pair(SCOPE, 7), pair(SCOPE + 1, 8)], &[(7, true)]);
    unbound.records.design_parameter_scopes[0]
        .output_bodies
        .clear();
    let unbound = unbound.stated();
    assert!(unresolved(&unbound));
    assert!(unbound.lost(LEFT_OUT));
    assert_eq!(assumed(&unbound), 1);
    let omitted = F3dLossCode::FeatureNativeValueOmitted.kind();
    assert!(unbound.losses.iter().any(|loss| loss.code == omitted));

    let mut document = document(
        vec![pair(SCOPE, 7), pair(SCOPE + 1, 8)],
        &[(7, true), (8, false)],
    );
    let row = |record: u32, source: u64| {
        cadmpeg_core::json!({ "scope_record_index": record, "sources": [
            { "kind": "body", "record_index": source, "matches_source_identity": true }
        ] })
    };
    // The record names both scopes, and the feature holds the first one.
    let rows = [row(SCOPE, 855), row(SCOPE + 1, 856)];
    document.records.design_derived_contexts = vec![derive_record(&rows)];
    let part = document.stated();
    let (bodies, link) = linked(&part);
    assert_eq!(bodies, [body("a")]);
    let source = link.source.as_ref().expect("source picks");
    let [pick] = picks(source) else {
        panic!("one pick: {source:#?}");
    };
    assert_eq!(
        pick.native.as_ref().unwrap().value,
        cadmpeg_ir::design::names::NativeNameValue::Integers(vec![855])
    );
    assert!(part.lost("the sources of the other scopes of the derive record"));
    assert!(part.lost(LEFT_OUT));

    // The record leaves out the other scope, which names it as its owner.
    document.records.design_derived_contexts = vec![derive_record(&rows[..1])];
    let own = document.stated();
    assert!(linked(&own).1.source.is_some());
    assert!(!own.lost("the sources of the other scopes of the derive record"));
    assert!(own.lost(LEFT_OUT));
}

#[test]
fn a_derived_base_outside_a_group_links_the_record_that_names_it() {
    use cadmpeg_f3d_native::records::feature::derived_base::DesignDerivedBaseSource;
    let row = |record: u32, source: u64| {
        cadmpeg_core::json!({ "scope_record_index": record, "sources": [
            { "kind": "body", "record_index": source, "matches_source_identity": true }
        ] })
    };
    let located = |value| Located { value, offset: 0 };
    let scope = |record: u32, body: u32, pair: bool| {
        let mut scope = scope_at(DesignFeatureKind::native("Derived Base Feature"), record);
        if pair {
            // The scope stores no history state.
            scope.derived_base_source = Some(DesignDerivedBaseSource {
                parameter_body: located(1),
                result_body: located(u64::from(body)),
                owner_record: located(u64::from(OWNER)),
                source_body: located(2),
                result_repeat_offset: 0,
                snapshot: None,
            });
        } else {
            scope.derived_base_owner = Some(DesignDerivedBaseOwner {
                record_index: Located {
                    value: OWNER,
                    offset: 0,
                },
                repeat_offset: 0,
                result_body: Some(Located {
                    value: body,
                    offset: 0,
                }),
            });
        }
        scope
    };
    for pair in [false, true] {
        // The history states of the two scopes do not chain.
        let mut scopes = [scope(SCOPE, 7, pair), scope(SCOPE + 1, 8, pair)];
        scopes[0].output_bodies = vec![body("a")];
        let mut document = bound(Document::new(scopes), &["a", "b"], &[(7, "a"), (8, "b")]);
        let rows = [row(SCOPE, 855), row(SCOPE + 1, 856)];
        document.records.design_derived_contexts = vec![derive_record(&rows)];
        let stated = document.stated();
        let (bodies, link) = linked(&stated);
        assert_eq!(bodies, [body("a")]);
        let [pick] = picks(link.source.as_ref().unwrap()) else {
            panic!("one pick: {link:#?}");
        };
        assert_eq!(
            pick.native.as_ref().unwrap().value,
            cadmpeg_ir::design::names::NativeNameValue::Integers(vec![855])
        );
        assert!(stated.lost("the sources of the other scopes of the derive record"));
        // The record does not name the scope.
        document.records.design_derived_contexts = vec![derive_record(&rows[1..])];
        assert!(document
            .stated()
            .lost("the source and the frame of the derived bodies"));
    }
}

fn moving(suffixes: &[u64], sources: &[(u64, Option<[[f64; 4]; 4]>)]) -> Document {
    let mut document = base(suffixes, &[]);
    let DesignScopePayloadMut::BaseFeature(Some(
        DesignBaseFeatureConstruction::TimelineOwnedBodies { moved_bodies, .. },
    )) = document.records.design_parameter_scopes[0].payload_mut()
    else {
        panic!("expected an owned base feature")
    };
    *moved_bodies = sources
        .iter()
        .map(|(suffix, map)| {
            let source = Located {
                value: *suffix,
                offset: 0,
            };
            let transform = map.map(|map| Located {
                value: map.try_into().unwrap(),
                offset: 0,
            });
            DesignMovedBody::placed(source, transform)
        })
        .collect();
    document
}

#[test]
fn a_moved_body_links_its_result_to_its_source_and_keeps_the_result() {
    let map = crate::test_support::translation(0.0, -4.0, 0.0);
    let stated = bound(moving(&[8], &[(7, Some(map))]), &["b"], &[(8, "b")]).stated();
    let FeatureOperation::Stored {
        bodies: Some(bodies),
        origin: StoredOrigin::Linked(link),
        native_options,
        ..
    } = &stated.operation
    else {
        panic!("expected linked bodies")
    };
    assert_eq!(bodies, &[body("b")]);
    let source = link.source.as_ref().expect("a source");
    assert_eq!(
        picks(source),
        [read::named(PickTarget::Native { within: None }, 7)]
    );
    let rows = link.transform.expect("a transform").rows();
    assert_eq!([rows[0][3], rows[1][3], rows[2][3]], [0.0, -40.0, 0.0]);
    assert_eq!(link.associative, None);
    assert!(native_options.contains_key(&cadmpeg_ir::codec_name!("f3d:source_removed")));

    let stated = bound(moving(&[8], &[(7, None)]), &["b"], &[(8, "b")]).stated();
    let FeatureOperation::Stored {
        origin: StoredOrigin::Linked(link),
        ..
    } = &stated.operation
    else {
        panic!("expected linked bodies")
    };
    assert_eq!(
        link.transform,
        Some(cadmpeg_ir::transform::Transform::identity())
    );
}

#[test]
fn bodies_that_move_by_different_maps_leave_the_placement_unstated() {
    let map = crate::test_support::translation(1.0, 0.0, 0.0);
    let sources = [(6, Some(map)), (7, None)];
    let document = moving(&[8, 9], &sources);
    let stated = bound(document, &["b", "c"], &[(8, "b"), (9, "c")]).stated();
    let FeatureOperation::Stored {
        origin: StoredOrigin::Linked(link),
        ..
    } = &stated.operation
    else {
        panic!("expected linked bodies")
    };
    assert_eq!(link.transform, None);
    assert!(stated.lost("the placement of the moved bodies"));
}

#[test]
fn maps_that_differ_in_the_last_places_are_one_placement() {
    let shift = crate::test_support::translation;
    for (second, stated_transform) in [(3.0 + 1.0e-12, true), (3.0 + 1.0e-6, false)] {
        let sources = [
            (6, Some(shift(3.0, 0.0, 0.0))),
            (7, Some(shift(second, 0.0, 0.0))),
        ];
        let document = moving(&[8, 9], &sources);
        let stated = bound(document, &["b", "c"], &[(8, "b"), (9, "c")]).stated();
        let FeatureOperation::Stored {
            origin: StoredOrigin::Linked(link),
            ..
        } = &stated.operation
        else {
            panic!("expected linked bodies")
        };
        assert_eq!(link.transform.is_some(), stated_transform, "{second}");
        assert_eq!(
            stated.lost("the placement of the moved bodies"),
            !stated_transform,
            "{second}"
        );
    }
}

#[test]
fn a_body_that_moves_between_two_occurrences_keeps_its_place_in_the_root() {
    let shift = crate::test_support::translation;
    let turn = [
        [0.0, -1.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    for (target, source, map) in [
        (
            shift(3.0, 0.0, 0.0),
            shift(0.0, 0.0, 1.0),
            shift(-30.0, 0.0, 10.0),
        ),
        (
            turn,
            shift(0.0, 2.0, 0.0),
            [
                [0.0, 1.0, 0.0, 20.0],
                [-1.0, 0.0, 0.0, 10.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        ),
    ] {
        let mut document = moving(&[8], &[(7, None)]);
        let DesignScopePayloadMut::BaseFeature(Some(
            DesignBaseFeatureConstruction::TimelineOwnedBodies { moved_bodies, .. },
        )) = document.records.design_parameter_scopes[0].payload_mut()
        else {
            panic!("expected an owned base feature")
        };
        let place = |rows: [[f64; 4]; 4]| Located {
            value: rows.try_into().unwrap(),
            offset: 0,
        };
        moved_bodies[0] = DesignMovedBody::between(
            moved_bodies[0].source,
            DesignMovePlacements {
                target: place(target),
                source: place(source),
            },
        );
        let unbound = document.stated();
        let FeatureOperation::Native { native_options, .. } = &unbound.operation else {
            panic!("expected a native feature")
        };
        assert!(
            native_options.contains_key(&cadmpeg_ir::codec_name!("f3d:moved_body_transforms_cm"))
        );
        assert!(!unbound.lost("the placement of the moved bodies"));

        let stated = bound(document, &["b"], &[(8, "b")]).stated();
        let FeatureOperation::Stored {
            origin: StoredOrigin::Linked(link),
            ..
        } = &stated.operation
        else {
            panic!("expected linked bodies")
        };
        assert_eq!(link.transform.expect("a transform").rows(), map);
        assert!(!stated.lost("the placement of the moved bodies"));
    }
}

#[test]
fn a_moved_body_without_a_placement_keeps_its_source() {
    let mut document = moving(&[8], &[(7, None)]);
    let DesignScopePayloadMut::BaseFeature(Some(
        DesignBaseFeatureConstruction::TimelineOwnedBodies { moved_bodies, .. },
    )) = document.records.design_parameter_scopes[0].payload_mut()
    else {
        panic!("expected an owned base feature")
    };
    let source = moved_bodies[0].source;
    moved_bodies[0] = DesignMovedBody::unplaced(source);
    let unbound = document.stated();
    let FeatureOperation::Native { native_options, .. } = &unbound.operation else {
        panic!("expected a native feature")
    };
    assert!(native_options.contains_key(&cadmpeg_ir::codec_name!("f3d:moved_body_suffixes")));
    assert!(!native_options.contains_key(&cadmpeg_ir::codec_name!("f3d:moved_body_transforms_cm")));
    assert!(unbound.lost("the placement of the moved bodies"));

    let stated = bound(document, &["b"], &[(8, "b")]).stated();
    let FeatureOperation::Stored {
        origin: StoredOrigin::Linked(link),
        ..
    } = &stated.operation
    else {
        panic!("expected linked bodies")
    };
    assert_eq!(
        picks(link.source.as_ref().expect("a source")),
        [read::named(PickTarget::Native { within: None }, 7)]
    );
    assert_eq!(link.transform, None);
    assert!(stated.lost("the placement of the moved bodies"));
}

mod copied_components;
