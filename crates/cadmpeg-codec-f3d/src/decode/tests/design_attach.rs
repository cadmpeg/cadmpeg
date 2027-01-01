// SPDX-License-Identifier: Apache-2.0
//! The passes that bind a stored design to its product definitions and
//! configurations.

use std::collections::HashMap;

use crate::decode::design_intent::{settle_features, DesignGeometry, DesignPath};
use crate::design::feature_project::paste_copy::tests::component_body;
use crate::design::made::{Made, ScopeOutputs};
use crate::design::scope_histories::{HistoryDraft, ScopeHistories};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json as json_wire;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::Tolerances;
use cadmpeg_ir::CadIr;

use crate::design::test_support::component_naming_space;
use crate::loss::F3dLossCode;
use crate::test_support::configuration_table::{bool_cell, object_target, table_document};
use crate::test_support::reverse_normal::timeline_in;
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::configuration::{
    DesignConfiguration, DesignConfigurationActiveRow, DesignConfigurationKind,
};
use cadmpeg_f3d_native::records::feature::derived_base::DesignDerivedBaseOwner;
use cadmpeg_f3d_native::records::feature::owner::DesignScopeOwner;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::Located;

const STREAM: &str = "f3d:Design/BulkStream.dat";

/// A table whose active row suppresses the feature of one scope record.
fn suppressing_table(record: u32) -> DesignConfiguration {
    let mut table = DesignConfiguration::try_new(
        "FusionAssetName[Active]/DesignConfigurationTable.BlobParts/DesignConfigurationTable.o.dsgcfg"
            .into(),
        DesignConfigurationKind::Table,
        table_document(
            "1",
            &[("F", object_target(&record.to_string(), "DcFeature"))],
            &[("a", "A", vec![("F", bool_cell(false))])],
            &["a"],
        )
        .as_object()
        .unwrap()
        .clone(),
    )
    .unwrap();
    table
        .set_active_row(DesignConfigurationActiveRow {
            record_index: 349,
            table_id: "1".into(),
            row_id: "a".into(),
        })
        .unwrap();
    table
}

fn changing_scope(
    record: u32,
    kind: DesignFeatureKind,
    (previous, state): (i64, i64),
) -> DesignParameterScope {
    let id = format!("{STREAM}:design-parameter-scope#{record}");
    let mut scope = DesignParameterScope::try_empty(&id, kind, record).unwrap();
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(state);
            draft.previous_history_state_id = Some(previous);
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

/// Attaches the design to two components, the second of which holds `bodies`.
/// A scope between records 10 and 30 lies in the first by its position.
fn attach_to_components(
    native: &mut F3dNative,
    scope_histories: &ScopeHistories,
    outputs: &ScopeOutputs,
    bodies: &[BodyId],
) -> Vec<LossNote> {
    native.design_component_naming_spaces = vec![
        component_naming_space(10, FIRST_COMPONENT),
        component_naming_space(30, SECOND_COMPONENT),
    ];
    let mut ir = CadIr::empty();
    for (component, bodies) in [(FIRST_COMPONENT, &[][..]), (SECOND_COMPONENT, bodies)] {
        ir.model.product_definitions.push(
            json_wire::from_value(json!({
                "id": component_id(component), "kind": "part",
                "bom_properties": {}, "storage": {"kind": "embedded"}, "occurrences": [],
                "instance_bodies": [], "bodies": bodies
            }))
            .unwrap(),
        );
    }
    let mut losses = Vec::new();
    let archive = crate::test_support::zip_fixture::f3d_with_configurations(
        &crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh(),
        &[],
    );
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        crate::decode::attach_design(
            scan,
            native,
            &crate::history::owners::AttachInputs {
                sketches: &crate::design::sketches::Sketches::default(),
                parameters: &[],
                scope_histories,
                outputs,
                history_owners: &HashMap::new(),
            },
            &ir,
            &mut losses,
        )
    })
    .unwrap();
    losses
}

const FIRST_COMPONENT: &str = "11111111-1111-1111-1111-111111111111";
const SECOND_COMPONENT: &str = "22222222-2222-2222-2222-222222222222";

fn component_id(uuid: &str) -> ProductDefinitionId {
    crate::record_ids::neutral_component_id(&uuid.to_owned().try_into().unwrap())
}

#[test]
fn a_feature_whose_output_the_owner_pass_drops_keeps_its_state_under_a_suppressing_row() {
    let scope = changing_scope(40, DesignFeatureKind::Extrude, (7, 8));
    let changed = HashMap::from([(
        scope.id.clone(),
        vec![BodyId::mint("test:model:body#unowned").unwrap()],
    )]);
    let mut native = F3dNative {
        design_feature_timelines: crate::design::test_support::synthetic_feature_timelines(
            std::slice::from_ref(&scope),
        ),
        design_parameter_scopes: vec![scope],
        design_configurations: vec![suppressing_table(40)],
        ..F3dNative::default()
    };
    let outputs = ScopeOutputs {
        made: crate::test_support::producers::made_bodies(&native, &changed),
        ..ScopeOutputs::default()
    };
    let losses = attach_to_components(&mut native, &ScopeHistories::default(), &outputs, &[]);

    assert!(
        losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::ScopeOutputOwnerMismatch.kind()),
        "{losses:#?}"
    );
    let attached = &native.design_parameter_scopes[0];
    assert!(attached.output_bodies.is_empty());
    assert!(attached.configured_suppression.is_none());
}

/// Item 20 links scope 22, whose record names entity 89 as its result body, and
/// both change one history. The scope keeps its place in the feature order only
/// where its states follow those of the item. The second component holds the
/// body in either case, and the scope before the linked one in the history has
/// no evidence of its component but its position and that consumer.
#[test]
fn a_linked_derived_base_makes_the_body_that_its_record_names_off_the_feature_order_too() {
    let body = BodyId::mint("f3d:brep:entity#1").unwrap();
    let component = |uuid| Some(DesignScopeOwner::Component(component_id(uuid)));
    let (first, second) = (component(FIRST_COMPONENT), component(SECOND_COMPONENT));
    for (item, linked, before, ordered) in [
        ((1, 2), (3, 4), &first, &[12, 20, 22][..]),
        ((5, 6), (1, 2), &second, &[12, 20]),
    ] {
        let derived = |record, states| {
            let kind = DesignFeatureKind::native("Derived Base Feature");
            changing_scope(record, kind, states)
        };
        let mut scopes = vec![
            changing_scope(12, DesignFeatureKind::Extrude, (0, 1)),
            derived(20, item),
            derived(22, linked),
        ];
        scopes[1].linked_scopes = vec![20, 22];
        scopes[2].derived_base_owner = Some(DesignDerivedBaseOwner {
            record_index: Located {
                value: 50,
                offset: 0,
            },
            repeat_offset: 0,
            result_body: Some(Located {
                value: 89,
                offset: 0,
            }),
        });
        let mut native = F3dNative {
            design_feature_timelines: vec![timeline_in(STREAM, &[12, 20, 50])],
            design_body_bindings: vec![component_body(89, body.as_str(), 30)],
            design_parameter_scopes: scopes.clone(),
            design_configurations: vec![suppressing_table(22)],
            ..F3dNative::default()
        };
        let mut draft = HistoryDraft::default();
        for scope in &scopes {
            draft.bind(
                &scope.id,
                "f3d:asset/Breps.BlobParts/BREP.a.smbh:asm-history#1",
            );
        }
        let settled = settle_features(
            &scopes,
            native.order_records(),
            draft,
            &mut [],
            &DesignGeometry {
                body_keys: &[],
                primary_brep: None,
                bodies: &[],
                faces: &[],
                surfaces: &[],
                subds: &[],
                assets: &[],
                tolerances: &Tolerances::default(),
                persistent_subentity_tags: &[],
                replaced_subentity_tags: &[],
                path: DesignPath::Bodyless,
            },
        )
        .unwrap();
        let scope_histories = settled.scope_histories;
        assert_eq!(
            settled
                .producers
                .iter()
                .map(|producer| producer.scope.record_index)
                .collect::<Vec<_>>(),
            ordered
        );
        let outputs = ScopeOutputs {
            made: settled.outputs.made,
            inferred: settled.inferred,
            ..ScopeOutputs::default()
        };
        attach_to_components(
            &mut native,
            &scope_histories,
            &outputs,
            std::slice::from_ref(&body),
        );
        let attached = &native.design_parameter_scopes;
        let owners = attached.iter().map(|scope| &scope.product_owner);
        assert_eq!(
            owners.collect::<Vec<_>>(),
            [before, &first, &second],
            "{item:?} {linked:?}"
        );
        assert_eq!(attached[2].configured_suppression, None);
        let made = outputs.made.of(&scopes[2].id);
        assert_eq!(*made, Made::Named(vec![body.clone()]));
        assert_eq!(made.published(), (vec![], vec![]));
    }
}

#[test]
fn non_history_intent_keeps_embedded_canvas_and_decal_assets() {
    use crate::design::decode::{canvas, decal};
    use crate::test_support::{body_map_fixture, reverse_normal, streams_fixture, zip_fixture};
    use cadmpeg_f3d_native::records::decal::DesignDecalScopeLayout;

    let (mut mark, offset) = decal::tests::fixture(DesignDecalScopeLayout::Compact, 0x60);
    mark.rotate_left(offset);
    crate::test_support::indexed_header(&mut mark, *b"303", 24);
    let (plane, canvas) = canvas::tests::fixture();
    let stream =
        cadmpeg_f3d_native::ids::native_scope("FusionAssetName[Active]/Design1/BulkStream.dat");
    for (bulk, mut scope, name) in [
        (mark, decal::tests::scope(), "mark.png"),
        (plane, canvas, "a.png"),
    ] {
        let path = format!("FusionAssetName[Active]/Design1/Images.BlobParts/{name}");
        let bytes = body_map_fixture::f3d_with_breps_design_and_assets(
            &[],
            &bulk,
            &streams_fixture::design_metastream(&[]),
            &[(&path, b"PNG")],
        );
        let item = scope.record_index;
        scope.id = format!("{stream}:scope#{item}");
        zip_fixture::with_scan(&bytes, |scan| {
            let ctx = cadmpeg_core::decode::test_support::service_decode_context();
            let mut prereqs = super::super::prereqs::decode(&ctx, scan).unwrap();
            prereqs.design_parameter_scopes = vec![scope];
            prereqs.design_feature_timelines = Ok(vec![reverse_normal::timeline_in(
                &stream,
                &[u64::from(item)],
            )]);
            let outputs = super::super::design_intent::decode_non_history_design_intent(
                &ctx,
                scan,
                &prereqs,
                &[],
            )
            .unwrap();
            assert_eq!(outputs.assets.len(), 1, "{name}");
            assert_eq!(
                outputs.assets[0]
                    .name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str),
                Some(name)
            );
        });
    }
}
