// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::test_support::{
    component_naming_space, placed_sketch, synthetic_feature_timelines,
};
use crate::records::feature::scope::DesignScopePayloadMut;
use crate::records::feature::swept_selection::{DesignSelectedProfile, DesignSweptSelection};
use crate::records::recipes::DesignComponentNamingSpace;
use cadmpeg_core::serde_erase::json;
mod inputs;
mod stored_owner;
fn scope(record: u32, kind: DesignFeatureKind) -> DesignParameterScope {
    let id = format!("f3d:Design/BulkStream.dat:design-parameter-scope#{record}");
    DesignParameterScope::empty(&id, kind, record)
}
fn body(id: &str) -> BodyId {
    BodyId::mint(format!("test:model:body#{id}")).unwrap()
}
/// A document of two components, whose naming spaces begin at the records 10
/// and 30.
struct Document {
    native: F3dNative,
    definitions: Vec<ProductDefinition>,
    sketches: Sketches,
    listed: BTreeMap<SketchId, ProductDefinitionId>,
    implicit_roots: BTreeSet<ProductDefinitionId>,
    components: HashMap<String, StoredOwner>,
    changed: BTreeMap<String, HistoryOwner>,
}
impl Document {
    fn new(scopes: impl IntoIterator<Item = (u32, DesignFeatureKind)>) -> Self {
        let scopes = scopes
            .into_iter()
            .map(|(record, kind)| scope(record, kind))
            .collect::<Vec<_>>();
        let native = F3dNative {
            design_component_naming_spaces: vec![
                component_naming_space(10, "11111111-1111-1111-1111-111111111111"),
                component_naming_space(30, "22222222-2222-2222-2222-222222222222"),
            ],
            design_feature_timelines: synthetic_feature_timelines(&scopes),
            design_parameter_scopes: scopes,
            ..F3dNative::default()
        };
        let definitions = native
            .design_component_naming_spaces
            .iter()
            .map(definition)
            .collect();
        Self {
            native,
            definitions,
            sketches: Sketches::default(),
            listed: BTreeMap::new(),
            implicit_roots: BTreeSet::new(),
            components: HashMap::new(),
            changed: BTreeMap::new(),
        }
    }

    /// An extrusion in each component.
    fn extrusions() -> Self {
        Self::new([20, 40].map(|record| (record, DesignFeatureKind::Extrude)))
    }

    /// The sketch that the Sketch scope `scope` places, whose entity is
    /// `suffix`.
    fn place(&mut self, scope: u32, suffix: u64) -> SketchId {
        let (placement, sketch) = placed_sketch(scope + 1000, scope, suffix);
        let id = sketch.id.clone();
        self.native.design_sketch_placements.push(placement);
        if !self.sketches.planar.contains(&sketch) {
            self.sketches.planar.push(sketch);
        }
        id
    }

    fn scope(&mut self, record: u32) -> &mut DesignParameterScope {
        self.native
            .design_parameter_scopes
            .iter_mut()
            .find(|scope| scope.record_index == record)
            .unwrap()
    }

    /// Make the extrusion `record` one of a profile of `sketch`.
    fn extrude(&mut self, record: u32, sketch: &SketchId) {
        self.scope(record).swept_selection = Some(DesignSweptSelection {
            profile: Some(DesignSelectedProfile::Sketch(sketch.clone())),
            ..Default::default()
        });
    }

    /// Give the feature `record` a result body of the component at `definition`.
    fn result(&mut self, record: u32, definition: usize) {
        let body = body(&record.to_string());
        self.definitions[definition].bodies.push(body.clone());
        self.scope(record).output_bodies.push(body);
    }

    fn read(&self) -> (Vec<Owned>, Vec<LossNote>) {
        let mut losses = Vec::new();
        let sources = Sources {
            sketches: &self.sketches,
            definitions: &self.definitions,
            bodies: &[],
            listed: &self.listed,
            implicit_roots: &self.implicit_roots,
            components: &self.components,
            changed: &self.changed,
        };
        let native = &self.native;
        let parameters = crate::design::parameters::read(
            &crate::design::parameters::Inputs {
                parameters: &native.design_parameters,
                owners: &native.design_parameter_owners,
                companions: &native.design_parameter_companions,
                scopes: &native.design_parameter_scopes,
                ordinals: crate::design::features::ordinals(
                    &native.design_parameter_scopes,
                    &native.design_feature_timelines,
                ),
                annotation_frames: &native.design_dimension_annotation_frames,
                presentation_frames: &native.design_dimension_presentation_frames,
            },
            &mut Vec::new(),
        );
        let scope_histories = crate::history::scope_histories::bind_scope_histories(
            &native.design_parameter_scopes,
            &native.design_body_bindings,
            &native.design_body_recipe_operands,
            crate::history::edge_recipe_scope::Sources {
                operands: &native.design_edge_operands,
                recipes: &native.construction_recipes,
                tags: &native.persistent_subentity_tags,
            },
            &native.asm_histories,
            &native.design_feature_timelines,
            &mut Vec::new(),
        );
        let owned =
            super::read(native, &sources, &parameters, &scope_histories, &mut losses).unwrap();
        (owned, losses)
    }

    /// The position of the component that owns the feature `record`.
    fn owner(&self, record: u32) -> Option<usize> {
        let (owned, _) = self.read();
        let owner = self.feature(&owned, record).owner.clone()?;
        self.definitions
            .iter()
            .position(|definition| definition.id == owner)
    }

    fn feature<'a>(&self, owned: &'a [Owned], record: u32) -> &'a Owned {
        owned
            .iter()
            .find(|row| self.native.design_parameter_scopes[row.scope].record_index == record)
            .unwrap()
    }
}
fn definition(space: &DesignComponentNamingSpace) -> ProductDefinition {
    json::from_value(cadmpeg_core::json!({
        "id": crate::record_ids::neutral_component_id(&space.context_uuid), "kind": "part",
        "bom_properties": {}, "storage": {"kind": "embedded"}, "occurrences": [], "instance_bodies": [], "bodies": []
    }))
    .unwrap()
}
/// The stream registers the component naming spaces 10 and 30 and binds the
/// first, that of the document.
fn partly_bound(kind: DesignFeatureKind) -> Document {
    let mut document = Document::new([(20, kind)]);
    document.native.design_component_naming_spaces.truncate(1);
    document
        .native
        .design_types
        .push(crate::test_support::origin_types::component_row(
            "f3d:Design/MetaStream.dat",
            [10, 30],
        ));
    let root = document.definitions.remove(0).id;
    document.definitions.clear();
    document.implicit_roots.insert(root);
    document
}
/// A joint that names a component without a naming space takes the definition of
/// that component's record, or none. It does not take the one component that has
/// a naming space, and neither does a joint that names no component.
#[test]
fn a_joint_of_a_component_without_a_naming_space_does_not_take_the_bound_one() {
    let archive = crate::ids::archive_product_definition_id();
    let record = crate::ids::neutral_component_record_id("f3d:Design/BulkStream.dat", 31);
    let unresolved = F3dLossCode::ScopeOwnerUnresolved;
    for (stored, defined, owner, code) in [
        (StoredOwner::Component(10), false, Some(&archive), None),
        (StoredOwner::Unbound(31), true, Some(&record), None),
        (StoredOwner::Unbound(31), false, None, Some(unresolved)),
        (
            StoredOwner::Unnamed,
            false,
            None,
            Some(F3dLossCode::AssemblyJointOwnerUnread),
        ),
    ] {
        let mut document = partly_bound(DesignFeatureKind::Assemble);
        if defined {
            let mut definition = definition(&component_naming_space(
                30,
                "22222222-2222-2222-2222-222222222222",
            ));
            definition.id = record.clone();
            document.definitions.push(definition);
        }
        let id = document.scope(20).id.clone();
        document.components.insert(id, stored);
        let (owned, losses) = document.read();
        assert_eq!(owned[0].owner.as_ref(), owner, "{stored:?}");
        assert_eq!(
            losses
                .iter()
                .map(|loss| loss.code.clone())
                .collect::<Vec<_>>(),
            code.map(F3dLossCode::kind).into_iter().collect::<Vec<_>>(),
            "{stored:?}"
        );
    }
}
/// A feature that names a component without a naming space takes the definition
/// of that component's record, or none, and that of the document where the record
/// is the one of the root component. A sketch collection outranks the scope, and a kind without a settled owner charges the record's definition.
#[test]
fn a_feature_of_a_component_without_a_naming_space_does_not_take_the_bound_one() {
    let archive = crate::ids::archive_product_definition_id();
    let record = crate::ids::neutral_component_record_id("f3d:Design/BulkStream.dat", 31);
    let unresolved = F3dLossCode::ScopeOwnerUnresolved;
    for (kind, stored, defined, owner, code) in [
        (
            DesignFeatureKind::Extrude,
            StoredOwner::Component(10),
            false,
            Some(&archive),
            None,
        ),
        (
            DesignFeatureKind::Extrude,
            StoredOwner::Root(31),
            false,
            Some(&archive),
            None,
        ),
        (
            DesignFeatureKind::Extrude,
            StoredOwner::Root(31),
            true,
            Some(&record),
            None,
        ),
        (
            DesignFeatureKind::Extrude,
            StoredOwner::Unbound(31),
            true,
            Some(&record),
            None,
        ),
        (
            DesignFeatureKind::Web,
            StoredOwner::Unbound(31),
            true,
            Some(&record),
            Some(F3dLossCode::ScopeOwnerKindAssumed),
        ),
        (
            DesignFeatureKind::Extrude,
            StoredOwner::Unbound(31),
            false,
            None,
            Some(unresolved),
        ),
        (
            DesignFeatureKind::Sketch,
            StoredOwner::Unbound(31),
            false,
            Some(&archive),
            Some(unresolved),
        ),
        (
            DesignFeatureKind::Extrude,
            StoredOwner::Unnamed,
            false,
            Some(&archive),
            Some(F3dLossCode::ScopeOwnerPositionAssumed),
        ),
    ] {
        let mut document = partly_bound(kind.clone());
        if defined {
            let mut definition = definition(&component_naming_space(
                30,
                "22222222-2222-2222-2222-222222222222",
            ));
            definition.id = record.clone();
            document.definitions.push(definition);
        }
        if kind == DesignFeatureKind::Sketch {
            let sketch = document.place(20, 7);
            document.listed.insert(sketch, archive.clone());
        }
        let id = document.scope(20).id.clone();
        document.components.insert(id, stored);
        let (owned, losses) = document.read();
        assert_eq!(owned[0].owner.as_ref(), owner, "{kind:?} {stored:?}");
        assert_eq!(
            crate::test_support::loss_codes(&losses),
            code.map(F3dLossCode::kind).into_iter().collect::<Vec<_>>(),
            "{kind:?} {stored:?}"
        );
    }
}
#[test]
fn a_feature_keeps_the_outputs_that_its_definition_owns() {
    let mut document = Document::extrusions();
    document.result(20, 0);
    let foreign = body("foreign");
    document.definitions[1].bodies = vec![foreign.clone()];
    document.scope(20).output_bodies.push(foreign);
    let (owned, losses) = document.read();
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, F3dLossCode::ScopeOutputOwnerMismatch.kind());
    super::state(&owned, &mut document.native.design_parameter_scopes);
    assert_eq!(document.scope(20).output_bodies, [body("20")]);
}
#[test]
fn unadmitted_output_membership_retains_every_output_and_releases_the_owner() {
    let mut document = Document::extrusions();
    let owned: BodyId = "f3d:brep/owned.smbh/brep:entity#1".try_into().unwrap();
    let unadmitted: BodyId = "f3d:brep/unadmitted.smbh/brep:entity#1".try_into().unwrap();
    document.definitions[0].bodies = vec![owned.clone()];
    document.definitions[1].bodies = vec![unadmitted.clone()];
    document.native.design_body_bindings.push(
        json::from_value(cadmpeg_core::json!({
            "id": "f3d:Design/BulkStream.dat:design-body-binding#1000",
            "stream": "Design/BulkStream.dat",
            "pair_count": 1, "pair_ordinal": 0,
            "asm_body_key": 11, "asm_body_key_offset": 1000,
            "entity_suffix": 900, "entity_suffix_offset": 1008,
            "blob_name": "BREP.", "blob_name_offset": 1032,
            "body": unadmitted,
        }))
        .unwrap(),
    );
    let outputs = vec![owned, unadmitted];
    document.scope(20).output_bodies.clone_from(&outputs);
    let (rows, losses) = document.read();
    let row = document.feature(&rows, 20);
    assert_eq!(row.outputs, outputs);
    assert!(row.owner.is_none());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        F3dLossCode::ScopeOutputOwnerUnresolved.kind()
    );
    assert!(!losses[0].message.contains("assumed"));
}
/// A membership that a roster joins to component definition 40.
fn roster_owner() -> crate::records::body_ownership::BodyOwnership {
    use crate::records::body_ownership::{roster::OwnerRoster, BodyOwnership};
    let reference = |target: u8| {
        cadmpeg_ir::native::bytes::NativeBytes::new([1, target, 0, 0, 0, 0, 0, 0, 0, 0, 0])
    };
    BodyOwnership {
        container_record_index: 60,
        byte_offset: 0,
        byte_end: 26,
        body_count: 1,
        body_ordinal: 0,
        references: crate::records::body_ownership::BodyOwnershipReferences::LocalSingle {
            body: reference(200),
            owner: reference(70),
        },
        roster: Some(OwnerRoster {
            record_index: 80,
            owner: reference(70),
            component: reference(40),
        }),
    }
}
/// A design body binding of `body`, which [`roster_owner`] owns.
fn assumed_binding(body: &BodyId) -> crate::records::bodies::DesignBodyBinding {
    json::from_value(cadmpeg_core::json!({
        "id": "f3d:Design/BulkStream.dat:design-body-binding#1000",
        "stream": "Design/BulkStream.dat",
        "pair_count": 1, "pair_ordinal": 0,
        "asm_body_key": 11, "asm_body_key_offset": 1000,
        "entity_suffix": 200, "entity_suffix_offset": 1008,
        "blob_name": "BREP.", "blob_name_offset": 1032,
        "body": body,
        "component_owner": roster_owner(),
    }))
    .unwrap()
}
/// A design body binding at `offset` of `body`, which no component owns.
fn unadmitted_binding(body: &BodyId, offset: u64) -> crate::records::bodies::DesignBodyBinding {
    json::from_value(cadmpeg_core::json!({
        "id": format!("f3d:Design/BulkStream.dat:design-body-binding#{offset}"),
        "stream": "Design/BulkStream.dat",
        "pair_count": 2, "pair_ordinal": 0,
        "asm_body_key": 10, "asm_body_key_offset": offset,
        "entity_suffix": 275, "entity_suffix_offset": offset + 8,
        "blob_name": "BREP.", "blob_name_offset": offset + 32,
        "body": body,
    }))
    .unwrap()
}
/// A visibility of `stream` that binds the browser node `node` to `body`.
fn visibility(
    body: &BodyId,
    stream: &str,
    node: u64,
    visible: bool,
) -> crate::records::bodies::BodyVisibility {
    use crate::records::bodies::{BodyVisibility, BodyVisibilityWire};
    BodyVisibility::try_from(BodyVisibilityWire {
        id: format!("f3d:Breps/BREP.owned.smbh:body-visibility#{node}"),
        body: body.clone(),
        stream: stream.into(),
        byte_offset: node,
        asm_body_key_offset: 1000,
        asm_body_key: node,
        entity_suffix: 275,
        browser_node_entity: node,
        visible,
        display: None,
    })
    .unwrap()
}
/// Set the ordered-reference table of scope 20 to `table`.
fn tabulate(document: &mut Document, table: Vec<u32>) {
    document
        .scope(20)
        .try_edit(|draft| {
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(table);
            draft.layout_fixture_frame();
        })
        .unwrap();
}
/// A document whose `UnStitch` scope 20 separates face 1001 of face group 329
/// into the surface body of record 467, and whose source run holds `source`.
/// A hidden visibility of `stream` binds the browser node `node` to an
/// unadmitted body, and the history outputs are that body and a body of the
/// first component.
fn unstitch(stream: &str, node: u64, source: &[u32]) -> (Document, BodyId, BodyId) {
    unstitched(stream, node, source, vec![329, 1001], &[467])
}
/// The document of [`unstitch`] with the ordered-reference table `table` and
/// the separated bodies `separated`.
fn unstitched(
    stream: &str,
    node: u64,
    source: &[u32],
    table: Vec<u32>,
    separated: &[u32],
) -> (Document, BodyId, BodyId) {
    use crate::records::feature::scope::DesignScopePayloadMut;
    use crate::records::feature::unstitch::DesignUnstitchOperation;
    use crate::records::identity::Located;
    let mut document = Document::new([(20, DesignFeatureKind::UnStitch)]);
    let owned: BodyId = "f3d:brep/owned.smbh/brep:entity#2".try_into().unwrap();
    let consumed: BodyId = "f3d:brep/owned.smbh/brep:entity#1".try_into().unwrap();
    document.definitions[0].bodies = vec![owned.clone()];
    document
        .native
        .design_body_bindings
        .push(unadmitted_binding(&consumed, 1000));
    document
        .native
        .body_visibilities
        .push(visibility(&consumed, stream, node, false));
    tabulate(&mut document, table);
    let located = |value| Located { value, offset: 0 };
    let scope = document.scope(20);
    if let DesignScopePayloadMut::UnStitch(slot) = scope.payload_mut() {
        *slot = Some(DesignUnstitchOperation {
            chain_selection: Located {
                value: true,
                offset: 0,
            },
            separated_bodies: separated.iter().copied().map(located).collect(),
            consumed_bodies: source.iter().copied().map(located).collect(),
            face_group: located(329),
        });
    }
    scope.output_bodies = vec![consumed.clone(), owned.clone()];
    (document, owned, consumed)
}
/// Assert that feature 20 of `document` keeps both outputs and reports its
/// owner unresolved.
fn assert_unresolved(document: &Document, owned: BodyId, consumed: BodyId, case: &str) {
    let (rows, losses) = document.read();
    let row = document.feature(&rows, 20);
    assert_eq!(row.outputs, [consumed, owned], "{case}");
    assert!(row.owner.is_none(), "{case}");
    assert_eq!(losses.len(), 1, "{case}");
    assert_eq!(
        losses[0].code,
        F3dLossCode::ScopeOutputOwnerUnresolved.kind(),
        "{case}"
    );
}
#[test]
fn an_unstitch_feature_takes_its_owner_from_the_bodies_it_keeps() {
    let (mut document, owned, consumed) = unstitch("Design/BulkStream.dat", 281, &[281]);
    let (rows, losses) = document.read();
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(
        document.feature(&rows, 20).outputs,
        [consumed.clone(), owned.clone()]
    );
    assert_eq!(document.owner(20), Some(0));
    super::state(&rows, &mut document.native.design_parameter_scopes);
    assert_eq!(document.scope(20).output_bodies, [consumed, owned]);
}
#[test]
fn an_unstitch_feature_counts_a_source_body_that_stays_in_the_product() {
    let (mut visible, owned, consumed) = unstitch("Design/BulkStream.dat", 281, &[281]);
    visible.native.body_visibilities[0] = visibility(&consumed, "Design/BulkStream.dat", 281, true);
    assert_unresolved(&visible, owned.clone(), consumed.clone(), "visible");

    let (mut shared, ..) = unstitch("Design/BulkStream.dat", 281, &[281]);
    shared
        .native
        .body_visibilities
        .push(visibility(&owned, "Design/BulkStream.dat", 281, false));
    assert_unresolved(&shared, owned.clone(), consumed.clone(), "shared node");

    let (mut admitted, ..) = unstitch("Design/BulkStream.dat", 281, &[281]);
    admitted.native.design_body_bindings.push(
        crate::design::feature_project::paste_copy::tests::component_body(
            276,
            "f3d:brep/owned.smbh/brep:entity#1",
            3,
        ),
    );
    assert_unresolved(&admitted, owned.clone(), consumed.clone(), "admitted");

    let (mut ambiguous, ..) = unstitch("Design/BulkStream.dat", 281, &[281]);
    ambiguous.native.design_body_bindings[0].component_owner_unresolved = true;
    assert_unresolved(&ambiguous, owned.clone(), consumed.clone(), "ambiguous");

    let (mut unbound, ..) = unstitch("Design/BulkStream.dat", 281, &[281]);
    unbound.native.design_body_bindings.clear();
    let (rows, losses) = unbound.read();
    assert_eq!(
        unbound.feature(&rows, 20).outputs,
        std::slice::from_ref(&owned)
    );
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, F3dLossCode::ScopeOutputOwnerMismatch.kind());

    let (mut held, ..) = unstitch("Design/BulkStream.dat", 281, &[281]);
    held.native.design_body_bindings.clear();
    held.definitions[0].bodies.push(consumed.clone());
    let (rows, losses) = held.read();
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(held.feature(&rows, 20).outputs, [consumed, owned]);
    assert_eq!(held.owner(20), Some(0));
}
/// Put the feature `record` at `state` of the history, after `before`.
fn history(document: &mut Document, record: u32, state: i64, before: i64) {
    document
        .scope(record)
        .try_edit(|draft| {
            draft.history_state_id = Some(state);
            draft.previous_history_state_id = Some(before);
            draft.layout_fixture_tail();
        })
        .unwrap();
}
/// As [`pair_of`], in `BREP.a.smbh`.
fn blob_pair(body: Option<&BodyId>, offset: u64) -> crate::records::bodies::DesignBodyBinding {
    pair_of("BREP.a.smbh", body, offset)
}
/// A body-map pair of `blob` at `offset`: a current `body`, or a body outside
/// the current model.
fn pair_of(
    blob: &str,
    body: Option<&BodyId>,
    offset: u64,
) -> crate::records::bodies::DesignBodyBinding {
    let mut pair = cadmpeg_core::json!({
        "id": format!("f3d:Design/BulkStream.dat:design-body-binding#{offset}"),
        "stream": "Design/BulkStream.dat",
        "pair_count": 9, "pair_ordinal": 0,
        "asm_body_key": offset, "asm_body_key_offset": offset,
        "entity_suffix": offset, "entity_suffix_offset": offset + 8,
        "blob_name": blob, "blob_name_offset": offset + 200,
    });
    match body {
        Some(body) => pair["body"] = cadmpeg_core::json!(body),
        None => pair["history_only"] = cadmpeg_core::json!(true),
    }
    json::from_value(pair).unwrap()
}
/// The container owner of the history-only pair at an offset.
#[derive(Clone, Copy)]
enum PairOwner {
    Container(u64, usize),
}
/// The owners of the changed histories of `document`, whose scopes `inactive`
/// change no active body.
fn changed(
    document: &Document,
    bound: &[u32],
    inactive: &[u32],
    owners: &[PairOwner],
) -> BTreeMap<String, HistoryOwner> {
    let scope_histories = document
        .native
        .design_parameter_scopes
        .iter()
        .filter(|scope| bound.contains(&scope.record_index))
        .map(|scope| {
            (
                scope.id.clone(),
                "f3d:asset/Breps.BlobParts/BREP.a.smbh:asm-history#1".to_owned(),
            )
        })
        .collect();
    let history_owners = owners
        .iter()
        .map(|owner| {
            let definition = |at: usize| Some(document.definitions[at].id.clone());
            let (offset, owner) = match *owner {
                PairOwner::Container(offset, at) => (
                    offset,
                    HistoryPairOwner {
                        container_owner: definition(at),
                        ..HistoryPairOwner::default()
                    },
                ),
            };
            (
                format!("f3d:Design/BulkStream.dat:design-body-binding#{offset}"),
                owner,
            )
        })
        .collect();
    let inactive_outputs = document
        .native
        .design_parameter_scopes
        .iter()
        .filter(|scope| inactive.contains(&scope.record_index))
        .map(|scope| scope.id.clone())
        .collect();
    changed_histories(
        &document.native,
        &document.definitions,
        &document.implicit_roots,
        &AttachInputs {
            sketches: &document.sketches,
            parameters: &[],
            scope_histories: &scope_histories,
            inactive_outputs: &inactive_outputs,
            history_owners: &history_owners,
        },
    )
}
#[test]
fn a_feature_of_consumed_bodies_belongs_to_the_definition_that_owns_their_history() {
    const HOLDER: &[PairOwner] = &[PairOwner::Container(1000, 1)];
    let mut document = Document::extrusions();
    history(&mut document, 20, 9, 8);
    document.native.design_body_bindings = vec![blob_pair(None, 1000)];
    let id = document.scope(20).id.clone();
    let owned = BTreeMap::from([(
        id,
        HistoryOwner {
            definition: document.definitions[1].id.clone(),
            clustered: false,
        },
    )]);
    assert_eq!(document.owner(20), Some(0));
    document.changed = changed(&document, &[20], &[20], HOLDER);
    assert_eq!(document.changed, owned);
    assert_eq!(document.owner(20), Some(1));
    assert!(document.read().1.is_empty());

    // A pair without an owner, a history that no scope binds, a scope that
    // the body history gives no inactive body, and a body of another
    // definition leave the naming space in force.
    assert!(changed(&document, &[20], &[20], &[]).is_empty());
    assert!(changed(&document, &[], &[20], HOLDER).is_empty());
    assert!(changed(&document, &[20], &[], HOLDER).is_empty());
    let current = body("current");
    document
        .native
        .design_body_bindings
        .push(blob_pair(Some(&current), 2000));
    assert!(changed(&document, &[20], &[20], HOLDER).is_empty());
    document.definitions[1].bodies.push(current.clone());
    assert_eq!(changed(&document, &[20], &[20], HOLDER), owned);

    // The blob of the feature has no history-only pair, and another blob has.
    let elsewhere = pair_of("BREP.b.smbh", None, 1000);
    let same = std::mem::replace(&mut document.native.design_body_bindings[0], elsewhere);
    assert!(changed(&document, &[20], &[20], HOLDER).is_empty());
    document.native.design_body_bindings[0] = same;

    document.definitions[1].bodies.clear();
    document.definitions[0].bodies.push(current);
    assert!(changed(&document, &[20], &[20], HOLDER).is_empty());

    // The outputs of a feature decide where it has some.
    document.definitions[0].bodies.clear();
    document.result(20, 0);
    assert_eq!(document.owner(20), Some(0));

    // A feature that keeps the state changes no body.
    let mut document = Document::extrusions();
    history(&mut document, 20, 8, 8);
    document.native.design_body_bindings = vec![blob_pair(None, 1000)];
    assert!(changed(&document, &[20], &[20], HOLDER).is_empty());
}
/// The owner that a scope names outranks the owner of the history that the
/// feature changes. A kind without a settled owner is charged where they differ.
#[test]
fn a_stated_owner_outranks_the_owner_of_a_changed_history() {
    let assumed = F3dLossCode::ScopeOwnerKindAssumed.kind();
    for (kind, holder, output, codes) in [
        (DesignFeatureKind::Extrude, 1, false, vec![]),
        (DesignFeatureKind::Web, 1, false, vec![assumed]),
        (DesignFeatureKind::Web, 0, false, vec![]),
        // The outputs of a feature decide where it has some.
        (DesignFeatureKind::Web, 1, true, vec![]),
    ] {
        let mut document = Document::new([(20, kind.clone())]);
        if output {
            document.result(20, 0);
        }
        let id = document.scope(20).id.clone();
        document
            .components
            .insert(id.clone(), StoredOwner::Component(10));
        let holder = HistoryOwner {
            definition: document.definitions[holder].id.clone(),
            clustered: true,
        };
        document.changed.insert(id, holder);
        assert_eq!(document.owner(20), Some(0), "{kind:?}");
        let losses = document.read().1;
        assert_eq!(crate::test_support::loss_codes(&losses), codes, "{kind:?}");
    }
}
/// A history state of `id` with no link metadata; the fixture links its
/// states from newest to oldest.
fn history_state(history: &str, state_id: i64, node: i64) -> crate::test_support::history::State {
    (
        crate::history_records::AsmDeltaState {
            id: format!("{history}:state-{state_id}"),
            parent: history.into(),
            byte_offset: 0,
            state_id,
            version_flag: 1,
            state_flag: 0,
            previous_ref: None,
            next_ref: None,
            node_index: node,
            partner_ref: None,
            owner_ref: 0,
            bulletin_boards: Vec::new(),
            records: Vec::new(),
            transition: None,
        },
        None,
        Vec::new(),
    )
}
#[test]
fn product_history_owner_follows_the_component_that_creates_the_edited_body() {
    // Component 0's naming space precedes record 20, which creates its body
    // in history "a" (state 2). Component 1's naming space follows at 30, and
    // record 40 edits the body of component 0 again (state 2 to 3) after it;
    // record 50 creates component 1's own body in history "b". The
    // naming-space position puts record 40 in component 1; the body history
    // it continues puts it in component 0.
    let mut document =
        Document::new([20, 40, 50].map(|record| (record, DesignFeatureKind::Extrude)));
    for (record, previous, state) in [(20, 1, 2), (40, 2, 3), (50, 1, 5)] {
        document
            .scope(record)
            .try_edit(|draft| {
                draft.previous_history_state_id = Some(previous);
                draft.history_state_id = Some(state);
                draft.layout_fixture_tail();
            })
            .unwrap();
    }
    document.native.asm_histories = vec![
        crate::test_support::history::history(
            "a".into(),
            0,
            None,
            false,
            vec![
                history_state("a", 3, 0),
                history_state("a", 2, 1),
                history_state("a", 1, 2),
            ],
        ),
        crate::test_support::history::history(
            "b".into(),
            0,
            None,
            false,
            vec![history_state("b", 5, 0), history_state("b", 1, 1)],
        ),
    ];
    assert_eq!(document.owner(20), Some(0));
    assert_eq!(document.owner(40), Some(0));
    assert_eq!(document.owner(50), Some(1));
}
