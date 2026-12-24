// SPDX-License-Identifier: Apache-2.0

use super::super::body::tests::{picks, scope, scope_at, Document, Stated, SCOPE, STREAM};
use super::*;
use crate::loss::F3dLossCode;
use crate::records::feature::base_feature::{
    DesignBaseFeatureEntry, DesignMovedBody, DesignPasteSource,
};
use crate::records::feature::derived_base::DesignDerivedBaseOwner;
use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use crate::records::identity::Located;
use crate::test_support::mesh_feature::mesh_feature_fixture;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::ids::SubdId;
use cadmpeg_ir::subd::SubdSurface;
use cadmpeg_ir::topology::Body;

const OWNER: u32 = 40;

fn body(key: &str) -> BodyId {
    BodyId::mint(format!("f3d:brep:entity#{key}")).unwrap()
}

/// `document` with the bodies `keys` in the current geometry, and a body map
/// that binds the entity `suffix` of each pair to the body of its key.
fn bound(mut document: Document, keys: &[&str], pairs: &[(u64, &str)]) -> Document {
    document.ir.geometry.bodies = keys
        .iter()
        .map(|key| Body {
            id: body(key),
            kind: cadmpeg_ir::topology::BodyKind::Solid,
            transform: None,
            name: None,
            color: None,
            visible: None,
            unstated: None,
        })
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
fn a_base_feature_contributes_the_bodies_that_its_entities_bind() {
    let document = bound(
        base(&[8, 7], &[]),
        &["a", "b", "c"],
        &[(7, "a"), (8, "b"), (9, "c")],
    );
    let stated = document.stated();
    assert!(stated.complete());
    assert_eq!(contributed(&stated), Some(&[body("b"), body("a")][..]));
}

#[test]
fn a_base_feature_with_no_body_contributes_none() {
    assert_eq!(contributed(&base(&[], &[]).stated()), Some(&[][..]));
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

#[test]
fn a_paste_is_a_copy_of_the_bodies_that_it_names() {
    let stated = base(&[7, 8], &[4, 5]).stated();
    assert!(stated.complete());
    let FeatureOperation::Extract(copy) = stated.operation else {
        panic!("expected a copy")
    };
    assert_eq!(picks(&copy.source).len(), 2);
}

#[test]
fn the_derived_bases_of_one_owner_contribute_the_result_body_of_each() {
    let derived = |record: u32, result: Option<u32>| {
        let mut scope = scope_at(DesignFeatureKind::native("Derived Base Feature"), record);
        scope.derived_base_owner = Some(DesignDerivedBaseOwner {
            record_index: Located {
                value: OWNER,
                offset: 0,
            },
            repeat_offset: 0,
            result_body: result.map(|value| Located { value, offset: 0 }),
        });
        scope
    };
    let one = |result| bound(Document::new([derived(SCOPE, result)]), &["a"], &[(7, "a")]).stated();
    let stated = one(Some(7));
    assert!(stated.lost("the source and the frame of the derived bodies"));
    assert_eq!(contributed(&stated), Some(&[body("a")][..]));
    assert!(unresolved(&one(None)));
}

#[test]
fn a_mesh_import_contributes_the_mesh_of_each_of_its_bodies() {
    let import = |meshes: &[Option<&str>]| {
        let mut document = Document::new([scope(DesignFeatureKind::BaseMeshFeature)]);
        document
            .records
            .design_mesh_features
            .push(mesh_feature_fixture(
                &format!("{STREAM}:design-mesh-feature#{SCOPE}"),
                SCOPE,
                meshes,
            ));
        document.stated()
    };
    let [one, two] = ["f3d:model:tessellation#1", "f3d:model:tessellation#2"];
    let names = |stated: &Stated| {
        let FeatureOperation::Stored {
            bodies,
            tessellations,
            origin: StoredOrigin::Base {},
            ..
        } = &stated.operation
        else {
            panic!("expected stored geometry")
        };
        assert_eq!(*bodies, Some(Vec::new()));
        tessellations
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    let read = import(&[Some(two), Some(one)]);
    assert!(read.complete());
    assert_eq!(names(&read), [two, one]);
    let partial = import(&[Some(one), None]);
    assert!(partial.marked && partial.lost("a mesh"));
    assert_eq!(names(&partial), [one]);
    assert!(unresolved(&import(&[None])));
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

/// A listed body that joins no mesh leaves the import partial.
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
        let feature: crate::records::mesh::DesignMeshFeature =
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

/// The import charges an assumption for the mesh that it states, and none for
/// the mesh that it leaves to a later operation.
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
    let cage = |key: u32| SubdSurface {
        id: SubdId::mint(format!("f3d:form:subd#{key}")).unwrap(),
        scheme: cadmpeg_ir::subd::SubdScheme::TSpline,
        source_object: None,
        cage: cadmpeg_ir::subd::SubdCage::default(),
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
fn a_base_feature_notes_its_null_flag_and_the_order_of_its_runs() {
    let mut scope = scope(DesignFeatureKind::BaseFeature);
    let DesignScopePayloadMut::BaseFeature(stored) = scope.payload_mut() else {
        panic!("expected a base feature")
    };
    let entry = |value| DesignBaseFeatureEntry {
        value,
        offset: 0,
        field: [0; 6],
    };
    *stored = Some(DesignBaseFeatureConstruction::SuffixResultBodies {
        bodies: [7, 8].map(entry).to_vec(),
        repeated_fields: vec![[0; 6].into(), [0; 6].into()],
        results: [1, 2]
            .map(|value| DesignBaseFeatureEntry {
                value,
                offset: 0,
                field: [0; 6],
            })
            .to_vec(),
        metadata_record: 5,
        metadata_record_offset: 0,
        metadata_field: Vec::new().into(),
        null_reference_flag_offset: Some(90),
    });
    let stated = bound(Document::new([scope]), &["a", "b"], &[(7, "a"), (8, "b")]).stated();
    assert!(stated.noted(F3dLossCode::FeatureBaseFeatureNullFlagAssumed));
    assert!(stated.noted(F3dLossCode::FeatureBaseFeatureSuffixRunOrderAssumed));
}

#[test]
fn a_derived_base_snapshot_still_reports_the_omitted_source() {
    use crate::records::feature::derived_base::{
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
    let stated = bound(Document::new([scope]), &["a"], &[(7, "a")]).stated();
    assert_eq!(contributed(&stated), Some(&[body("a")][..]));
    assert!(stated.lost("the source of the derived bodies"));
    assert!(!stated.lost("the frame"));
}

#[test]
fn a_captured_source_pair_beside_a_current_one_reports_the_other_components() {
    use crate::records::feature::derived_base::{
        DesignDerivedBaseSnapshot, DesignDerivedBaseSource,
    };
    let located = |value| Located { value, offset: 0 };
    let pair = |record, body, captured: bool| {
        let mut scope = scope_at(DesignFeatureKind::native("Derived Base Feature"), record);
        scope.derived_base_source = Some(DesignDerivedBaseSource {
            parameter_body: located(1),
            result_body: located(body),
            owner_record: located(u64::from(OWNER)),
            source_body: located(2),
            result_repeat_offset: 0,
            snapshot: captured.then_some(DesignDerivedBaseSnapshot { body_slot: 1 }),
        });
        scope
    };
    let stated = |scopes: &[(u32, u64, bool)]| {
        let mut scopes = scopes
            .iter()
            .map(|&(record, body, captured)| pair(record, body, captured))
            .collect::<Vec<_>>();
        scopes[0].output_bodies = vec![body("a")];
        bound(Document::new(scopes), &["a"], &[(7, "a")]).stated()
    };
    let alone = stated(&[(SCOPE, 7, true)]);
    assert_eq!(contributed(&alone), Some(&[body("a")][..]));
    assert!(!alone.lost("the bodies of the other components"));
    let beside = stated(&[(SCOPE, 7, true), (SCOPE + 1, 8, false)]);
    assert_eq!(contributed(&beside), Some(&[body("a")][..]));
    assert!(beside.lost("the source of the derived bodies"));
    assert!(beside.lost("the bodies of the other components"));
}

/// A paste that moves the bodies `sources` with these maps to `suffixes`.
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
        .map(|(suffix, map)| DesignMovedBody {
            source: Located {
                value: *suffix,
                offset: 0,
            },
            transform: map.map(|map| Located {
                value: map.try_into().unwrap(),
                offset: 0,
            }),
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
    assert_eq!(link.transform, Some(Transform::identity()));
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
fn a_moved_body_without_a_current_result_keeps_its_source_as_native_options() {
    let stated = moving(&[8], &[(7, None)]).stated();
    let FeatureOperation::Native { native_options, .. } = &stated.operation else {
        panic!("expected a native operation")
    };
    assert_eq!(
        native_options.get(&cadmpeg_ir::codec_name!("f3d:moved_body_suffixes")),
        Some(&NativeOption::List(vec![NativeOption::Integer(
            Dimension::Literal(7)
        )]))
    );
    assert!(native_options.contains_key(&cadmpeg_ir::codec_name!("f3d:moved_body_transforms_cm")));
    assert!(native_options.contains_key(&consumed::suffix_option()));
}
