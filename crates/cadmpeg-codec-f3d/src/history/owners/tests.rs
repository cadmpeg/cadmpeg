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

    /// Give the feature `scope` a parameter.
    fn expression(&mut self, scope: u32, name: &str, expression: &str) {
        use crate::records::parameters::{
            DesignParameter, DesignParameterDraft, DesignParameterOwner, DesignParameterOwnerWire,
            DesignParameterSource,
        };
        let record_index = scope * 100;
        let owner = record_index + 1;
        let source = DesignParameterSource::new("AlongDistance".into(), Some(owner), None).unwrap();
        self.native.design_parameters.push(
            DesignParameter::try_from(DesignParameterDraft {
                id: format!("f3d:Design/BulkStream.dat:design-parameter#{record_index}"),
                byte_offset: 0,
                class_tag: "301".to_owned().try_into().unwrap(),
                record_index,
                source_ordinal: 0,
                source,
                expression: expression.into(),
                expression_offset: 40,
                source_kind_offset: 60,
                unit: None,
                name: name.into(),
                name_offset: 80,
                evaluated_value: 2.0,
                evaluated_value_offset: 90,
            })
            .unwrap(),
        );
        self.native.design_parameter_owners.push(
            DesignParameterOwner::try_from(DesignParameterOwnerWire {
                id: format!("f3d:Design/BulkStream.dat:design-parameter-owner#{owner}"),
                byte_offset: 0,
                frame_length: 99,
                class_tag: "302".to_owned().try_into().unwrap(),
                record_index: owner,
                scope_record_index: scope,
                local_ordinal: 0,
                evaluated_value: 2.0,
                evaluated_value_offset: 40,
                parameter_record_index: record_index,
                owned_ordinal: 0,
                variant: None,
                companion_record_index: owner + 1,
            })
            .unwrap(),
        );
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

#[test]
fn a_feature_belongs_to_the_component_of_its_naming_space() {
    let document = Document::extrusions();
    let (_, losses) = document.read();
    assert!(losses.is_empty());
    assert_eq!(document.owner(20), Some(0));
    assert_eq!(document.owner(40), Some(1));
}

#[test]
fn a_naming_space_without_one_definition_is_reported() {
    let mut document = Document::extrusions();
    document.definitions.remove(0);
    let (owned, losses) = document.read();
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, F3dLossCode::ScopeOwnerUnresolved.kind());
    assert!(losses[0].message.contains("missing-definition"));
    assert!(document.feature(&owned, 20).owner.is_none());
    let second = component_naming_space(30, "33333333-3333-3333-3333-333333333333");
    document.definitions.push(definition(&second));
    document.native.design_component_naming_spaces.push(second);
    let (owned, losses) = document.read();
    assert!(losses
        .iter()
        .any(|loss| loss.message.contains("multiple-definitions")));
    assert!(document.feature(&owned, 40).owner.is_none());
}

#[test]
fn a_document_without_a_timeline_has_no_owner_loss() {
    let (owned, losses) = Document::new([]).read();
    assert!(owned.is_empty());
    assert!(losses.is_empty());
    let mut placed = Document::extrusions();
    placed.native.design_feature_timelines.clear();
    placed.definitions.clear();
    let (owned, losses) = placed.read();
    assert!(owned.is_empty());
    assert!(losses.is_empty());
}

#[test]
fn a_feature_before_every_naming_space_has_no_owner() {
    let document = Document::new([(5, DesignFeatureKind::Extrude)]);
    let (owned, losses) = document.read();
    assert!(owned[0].owner.is_none());
    assert!(losses.is_empty());
}

/// A joint stored after the second component belongs to the component that its
/// owner collection names, and to none where it names none.
#[test]
fn a_joint_belongs_to_the_component_of_its_owner_collection() {
    for kind in [
        DesignFeatureKind::Assemble,
        DesignFeatureKind::AsBuilt,
        DesignFeatureKind::GeometricRelationship,
    ] {
        for (component, owner) in [(Some(10), Some(0)), (Some(30), Some(1)), (None, None)] {
            let mut document = Document::new([(5, kind.clone()), (40, kind.clone())]);
            for record in [5, 40] {
                let id = document.scope(record).id.clone();
                let stored = component.map_or(StoredOwner::Unnamed, StoredOwner::Component);
                document.components.insert(id, stored);
                assert_eq!(document.owner(record), owner, "{record} {component:?}");
            }
            let (_, losses) = document.read();
            assert_eq!(losses.len(), if component.is_some() { 0 } else { 2 });
            assert!(losses
                .iter()
                .all(|loss| loss.code == F3dLossCode::AssemblyJointOwnerUnread.kind()));
        }
    }
}

/// In a stream of one component, a joint without a read owner collection
/// belongs to that component.
#[test]
fn a_joint_of_a_sole_component_belongs_to_it() {
    let mut document = Document::new([20, 40].map(|at| (at, DesignFeatureKind::Assemble)));
    document.native.design_component_naming_spaces.remove(0);
    for record in [20, 40] {
        let id = document.scope(record).id.clone();
        document.components.insert(id, StoredOwner::Unnamed);
        assert_eq!(document.owner(record), Some(1));
    }
    assert!(document.read().1.is_empty());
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

/// A feature that names a component without a naming space and without a
/// definition takes the stored-frame group that holds every output body. The
/// bodies of a bound component do not give it an owner, and neither does a joint
/// follow the group.
#[test]
fn a_feature_of_a_component_without_a_definition_takes_the_group_of_its_outputs() {
    let bound = definition(&component_naming_space(
        10,
        "11111111-1111-1111-1111-111111111111",
    ))
    .id;
    let grouped = |id: String| ProductDefinitionId::mint(id).unwrap();
    let stream = grouped("f3d:Design/BulkStream.dat:product-definition#stored-frame".into());
    let component = grouped(format!("{bound}/stored-frame"));
    let unresolved = F3dLossCode::ScopeOwnerUnresolved;
    let settled = vec![unresolved.kind()];
    let open = vec![unresolved.kind(), F3dLossCode::ScopeOwnerKindAssumed.kind()];
    for (kind, group, holders, owner, codes) in [
        (DesignFeatureKind::Extrude, &stream, [1, 1], true, &settled),
        (
            DesignFeatureKind::Extrude,
            &component,
            [1, 1],
            true,
            &settled,
        ),
        (DesignFeatureKind::Web, &stream, [1, 1], true, &open),
        (DesignFeatureKind::Extrude, &stream, [0, 0], false, &settled),
        (DesignFeatureKind::Extrude, &stream, [0, 1], false, &settled),
        (
            DesignFeatureKind::Assemble,
            &stream,
            [1, 1],
            false,
            &settled,
        ),
    ] {
        let mut document = partly_bound(kind.clone());
        for id in [&bound, group] {
            let mut definition = definition(&component_naming_space(
                10,
                "11111111-1111-1111-1111-111111111111",
            ));
            definition.id = id.clone();
            document.definitions.push(definition);
        }
        let outputs = ["a", "b"].map(body);
        for (output, holder) in outputs.iter().zip(holders) {
            document.definitions[holder].bodies.push(output.clone());
        }
        document.scope(20).output_bodies = outputs.to_vec();
        let id = document.scope(20).id.clone();
        document.components.insert(id, StoredOwner::Unbound(31));
        let (owned, losses) = document.read();
        let case = format!("{kind:?} {group} {holders:?}");
        assert_eq!(owned[0].owner.as_ref(), owner.then_some(group), "{case}");
        assert_eq!(owned[0].outputs, outputs, "{case}");
        assert_eq!(crate::test_support::loss_codes(&losses), *codes, "{case}");
        assert_eq!(
            losses[0].message.contains("is assumed to own its feature"),
            owner,
            "{case}"
        );
    }
}

/// In a stream that binds no naming space, a joint takes the definition of the
/// record that it names, or none, where the stream registers two components, and
/// that of the document where it registers at most one.
#[test]
fn a_joint_of_a_stream_without_a_bound_naming_space_takes_the_document_of_a_sole_component() {
    let archive = crate::ids::archive_product_definition_id();
    let stream = "f3d:Design/BulkStream.dat";
    let record = crate::ids::neutral_component_record_id(stream, 31);
    let unresolved = F3dLossCode::ScopeOwnerUnresolved;
    let unread = F3dLossCode::AssemblyJointOwnerUnread;
    for kind in [DesignFeatureKind::Assemble, DesignFeatureKind::AsBuilt] {
        for (registered, named, defined, owner, code) in [
            (vec![10, 30], Some(31), true, Some(&record), None),
            (vec![10, 30], Some(31), false, None, Some(unresolved)),
            (vec![10, 30], None, false, None, Some(unread)),
            (vec![10], Some(31), false, Some(&archive), None),
            (vec![10], None, false, Some(&archive), None),
            (Vec::new(), None, false, Some(&archive), None),
        ] {
            let mut document = Document::new([(20, kind.clone())]);
            document.native.design_component_naming_spaces.clear();
            document.native.design_types = vec![crate::test_support::origin_types::component_row(
                "f3d:Design/MetaStream.dat",
                registered.iter().copied(),
            )];
            document.definitions.truncate(usize::from(defined));
            if let Some(definition) = document.definitions.first_mut() {
                definition.id = record.clone();
            }
            let id = document.scope(20).id.clone();
            document.components =
                super::stored_owners([(id, named)].into(), &BTreeMap::new(), &document.native);
            let (owned, losses) = document.read();
            assert_eq!(owned[0].owner.as_ref(), owner, "{registered:?} {named:?}");
            assert_eq!(
                losses
                    .iter()
                    .map(|loss| loss.code.clone())
                    .collect::<Vec<_>>(),
                code.map(F3dLossCode::kind).into_iter().collect::<Vec<_>>(),
                "{registered:?} {named:?}"
            );
        }
    }
}

/// In a stream that binds no naming space, a feature other than a joint belongs
/// to the document, whatever component its scope names.
#[test]
fn a_feature_of_a_stream_without_a_bound_naming_space_belongs_to_the_document() {
    for named in [Some(31), None] {
        let mut document = partly_bound(DesignFeatureKind::Extrude);
        document.native.design_component_naming_spaces.clear();
        let id = document.scope(20).id.clone();
        document.components =
            super::stored_owners([(id, named)].into(), &BTreeMap::new(), &document.native);
        let (owned, losses) = document.read();
        let archive = crate::ids::archive_product_definition_id();
        assert_eq!(owned[0].owner, Some(archive), "{named:?}");
        assert!(losses.is_empty(), "{losses:?}");
    }
}

/// A stream whose naming spaces are bound but whose components do not read
/// tells no definition record apart.
#[test]
fn a_definition_record_of_an_unread_stream_with_a_naming_space_is_not_named() {
    let id = scope(20, DesignFeatureKind::Assemble).id;
    let native = Document::new([(20, DesignFeatureKind::Assemble)]).native;
    let owners = super::stored_owners([(id.clone(), Some(31))].into(), &BTreeMap::new(), &native);
    assert_eq!(owners[&id], StoredOwner::Unnamed);
}

/// A definition record without a naming space is told apart from an owner
/// collection that names no component, unless a naming space of the stream has no
/// known definition record.
#[test]
fn a_definition_record_without_a_naming_space_is_told_apart() {
    let stream = "f3d:Design/BulkStream.dat";
    let bound = component_naming_space(10, "11111111-1111-1111-1111-111111111111");
    let mut components = StreamComponents {
        root_entities: [10].into(),
        ..Default::default()
    };
    components.roots.insert(
        11,
        crate::design::decode::components::ComponentDefinition {
            root_entity: 10,
            context_uuid: bound.context_uuid,
            name: None,
        },
    );
    let id = |record: u32| scope(record, DesignFeatureKind::Assemble).id;
    for (entity, root, stored) in [
        (None, 11, StoredOwner::Unbound(31)),
        (None, 31, StoredOwner::Root(31)),
        (Some(30), 31, StoredOwner::Unnamed),
    ] {
        components.root_entities.extend(entity);
        components.root_component = Some(root);
        let owners = super::stored_owners(
            [(id(20), Some(11)), (id(40), Some(31)), (id(50), None)].into(),
            &BTreeMap::from([(stream.to_owned(), components.clone())]),
            &Document::new([]).native,
        );
        assert_eq!(owners[&id(20)], StoredOwner::Component(10));
        assert_eq!(owners[&id(40)], stored);
        assert_eq!(owners[&id(50)], StoredOwner::Unnamed);
    }
}

#[test]
fn a_component_that_the_document_stands_for_leaves_the_owner_to_the_document() {
    let mut document = Document::extrusions();
    document.native.design_component_naming_spaces.truncate(1);
    let root = document.definitions.remove(0).id;
    document.implicit_roots.insert(root);
    let (owned, losses) = document.read();
    assert!(losses.is_empty());
    let archive = crate::ids::archive_product_definition_id();
    assert!(owned.iter().all(|row| row.owner.as_ref() == Some(&archive)));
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

/// The stored owner outranks the position of the scope for every kind.
#[test]
fn a_feature_belongs_to_the_component_of_its_owner_collection() {
    for kind in [
        DesignFeatureKind::Extrude,
        DesignFeatureKind::Sketch,
        DesignFeatureKind::BaseFeature,
        DesignFeatureKind::JointOrigin,
    ] {
        for (component, owner) in [(10, 0), (30, 1)] {
            let mut document = Document::new([(5, kind.clone()), (40, kind.clone())]);
            for record in [5, 40] {
                let id = document.scope(record).id.clone();
                document
                    .components
                    .insert(id, StoredOwner::Component(component));
                assert_eq!(document.owner(record), Some(owner), "{kind:?} {record}");
            }
            assert!(document.read().1.is_empty());
        }
    }
}

/// A kind without a settled owner keeps the stored owner and charges a loss
/// where the position names another component.
#[test]
fn the_stored_owner_of_an_unsettled_kind_is_charged() {
    for (component, charged) in [(10, 1), (30, 0)] {
        let mut document = Document::new([(40, DesignFeatureKind::Web)]);
        let id = document.scope(40).id.clone();
        document
            .components
            .insert(id, StoredOwner::Component(component));
        assert_eq!(document.owner(40), Some(usize::from(component == 30)));
        let (_, losses) = document.read();
        assert_eq!(losses.len(), charged);
        assert!(losses
            .iter()
            .all(|loss| loss.code == F3dLossCode::ScopeOwnerKindAssumed.kind()));
    }
}

/// A scope that names no owner collection takes the component stored before
/// it, and a loss names the assumption.
#[test]
fn a_feature_without_an_owner_collection_takes_the_component_before_it() {
    let mut document = Document::new([
        (5, DesignFeatureKind::Extrude),
        (40, DesignFeatureKind::Extrude),
    ]);
    for record in [5, 40] {
        let id = document.scope(record).id.clone();
        document.components.insert(id, StoredOwner::Unnamed);
    }
    assert_eq!(document.owner(5), None);
    assert_eq!(document.owner(40), Some(1));
    let losses = document.read().1;
    assert_eq!(losses.len(), 2);
    for code in [
        F3dLossCode::ScopeOwnerUnresolved,
        F3dLossCode::ScopeOwnerPositionAssumed,
    ] {
        assert!(losses.iter().any(|loss| loss.code == code.kind()));
    }
}

/// An input that names its owner collection stays there when the feature that
/// consumes it moves to the component of its outputs.
#[test]
fn an_input_with_a_stated_owner_stays_when_its_consumer_moves() {
    let (mut document, _) = consumed_sketch();
    let id = document.scope(15).id.clone();
    document.components.insert(id, StoredOwner::Component(10));
    assert_eq!(document.owner(15), Some(0));
}

#[test]
fn a_feature_belongs_to_the_one_definition_that_holds_its_outputs() {
    let mut document = Document::extrusions();
    document.result(20, 1);
    let (owned, losses) = document.read();
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(document.owner(20), Some(1));
    assert_eq!(document.feature(&owned, 20).outputs, [body("20")]);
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

#[test]
fn a_feature_belongs_to_the_one_definition_that_holds_its_assumed_output() {
    let mut document = Document::extrusions();
    let assumed: BodyId = "f3d:brep/assumed.smbh/brep:entity#1".try_into().unwrap();
    document.definitions[1].bodies = vec![assumed.clone()];
    document
        .native
        .design_body_bindings
        .push(assumed_binding(&assumed));
    document.scope(20).output_bodies = vec![assumed.clone()];
    assert_eq!(document.owner(20), Some(1));
    let (rows, losses) = document.read();
    assert_eq!(document.feature(&rows, 20).outputs, [assumed]);
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn assumed_output_membership_retains_every_output_and_releases_the_owner() {
    let mut document = Document::extrusions();
    let owned: BodyId = "f3d:brep/owned.smbh/brep:entity#1".try_into().unwrap();
    let assumed: BodyId = "f3d:brep/assumed.smbh/brep:entity#1".try_into().unwrap();
    document.definitions[0].bodies = vec![owned.clone()];
    document.definitions[1].bodies = vec![assumed.clone()];
    document
        .native
        .design_body_bindings
        .push(assumed_binding(&assumed));
    let outputs = vec![owned, assumed];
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
    assert!(losses[0].message.contains("unadmitted or assumed"));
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
fn an_unstitch_feature_moves_to_the_definition_that_holds_the_bodies_it_keeps() {
    let (mut document, owned, consumed) = unstitch("Design/BulkStream.dat", 281, &[281]);
    document.definitions[0].bodies.clear();
    document.definitions[1].bodies = vec![owned.clone()];
    let (rows, losses) = document.read();
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(document.feature(&rows, 20).outputs, [consumed, owned]);
    assert_eq!(document.owner(20), Some(1));
}

#[test]
fn an_unstitch_feature_keeps_the_consumed_link_beside_a_foreign_output() {
    let (mut document, owned, consumed) = unstitch("Design/BulkStream.dat", 281, &[281]);
    let foreign = body("foreign");
    document.definitions[1].bodies = vec![foreign.clone()];
    document.scope(20).output_bodies.push(foreign);
    let (rows, losses) = document.read();
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, F3dLossCode::ScopeOutputOwnerMismatch.kind());
    assert!(
        losses[0].message.contains(" has 1 output body link(s) "),
        "{losses:?}"
    );
    super::state(&rows, &mut document.native.design_parameter_scopes);
    assert_eq!(document.scope(20).output_bodies, [consumed, owned]);
}

#[test]
fn an_unstitch_feature_counts_a_body_that_its_source_run_does_not_name() {
    for (stream, node, source) in [
        ("Design/BulkStream.dat", 282, &[281][..]),
        ("Other/BulkStream.dat", 281, &[281]),
        ("Design/BulkStream.dat", 281, &[281, 300]),
        ("Design/BulkStream.dat", 467, &[467]),
        ("Design/BulkStream.dat", 329, &[329]),
        ("Design/BulkStream.dat", 1001, &[1001]),
    ] {
        let (document, owned, consumed) = unstitch(stream, node, source);
        assert_unresolved(
            &document,
            owned,
            consumed,
            &format!("{stream} {node} {source:?}"),
        );
    }
}

#[test]
fn an_unstitch_body_selection_takes_its_owner_from_the_bodies_it_keeps() {
    let (document, owned, consumed) = unstitched(
        "Design/BulkStream.dat",
        281,
        &[281],
        vec![329, 1001],
        &[467, 468],
    );
    let (rows, losses) = document.read();
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(document.feature(&rows, 20).outputs, [consumed, owned]);
    assert_eq!(document.owner(20), Some(0));
}

#[test]
fn an_unstitch_feature_counts_the_source_body_when_its_table_differs_from_the_prologue() {
    for table in [vec![329], vec![330, 1001], vec![329, 1001, 1002]] {
        let (document, owned, consumed) =
            unstitched("Design/BulkStream.dat", 281, &[281], table.clone(), &[467]);
        assert_unresolved(&document, owned, consumed, &format!("{table:?}"));
    }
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

#[test]
fn an_unstitch_feature_counts_a_consumed_body_that_is_its_only_output() {
    let (mut document, _, consumed) = unstitch("Design/BulkStream.dat", 281, &[281]);
    document.scope(20).output_bodies = vec![consumed.clone()];
    let (rows, losses) = document.read();
    assert_eq!(document.feature(&rows, 20).outputs, [consumed]);
    assert!(document.feature(&rows, 20).owner.is_none());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        F3dLossCode::ScopeOutputOwnerUnresolved.kind()
    );
}

#[test]
fn a_listed_sketch_belongs_to_the_definition_whose_collection_lists_it() {
    let mut document = Document::new([(20, DesignFeatureKind::Sketch)]);
    let sketch = document.place(20, 7);
    assert_eq!(document.owner(20), Some(0));
    let holder = document.definitions[1].id.clone();
    document.listed.insert(sketch, holder);
    assert_eq!(document.owner(20), Some(1));
    assert!(document.read().1.is_empty());
}

/// The sketch collection outranks the owner that the scope names, and a loss
/// names the conflict.
#[test]
fn a_sketch_with_two_stated_owners_is_charged() {
    for (component, charged) in [(10, 1), (30, 0)] {
        let mut document = Document::new([(20, DesignFeatureKind::Sketch)]);
        let sketch = document.place(20, 7);
        let holder = document.definitions[1].id.clone();
        document.listed.insert(sketch, holder);
        let id = document.scope(20).id.clone();
        document
            .components
            .insert(id, StoredOwner::Component(component));
        assert_eq!(document.owner(20), Some(1));
        let (_, losses) = document.read();
        assert_eq!(losses.len(), charged, "{losses:?}");
        assert!(losses
            .iter()
            .all(|loss| loss.code == F3dLossCode::ScopeSketchOwnerMismatch.kind()));
    }
}

/// The document that stands for the root owns the sketches of the root's
/// collection, also where the scope names a component.
#[test]
fn a_sketch_of_the_document_whose_scope_names_a_component_is_charged() {
    let mut document = Document::new([(40, DesignFeatureKind::Sketch)]);
    let root = document.definitions.remove(0).id;
    document.implicit_roots.insert(root);
    let sketch = document.place(40, 7);
    let archive = crate::ids::archive_product_definition_id();
    document.listed.insert(sketch, archive.clone());
    let id = document.scope(40).id.clone();
    for (component, charged) in [(10, 0), (30, 1)] {
        document
            .components
            .insert(id.clone(), StoredOwner::Component(component));
        let (owned, losses) = document.read();
        assert_eq!(document.feature(&owned, 40).owner.as_ref(), Some(&archive));
        assert_eq!(losses.len(), charged, "{losses:?}");
        assert!(losses
            .iter()
            .all(|loss| loss.code == F3dLossCode::ScopeSketchOwnerMismatch.kind()));
    }
}

#[test]
fn the_first_of_two_clusters_keeps_an_unlisted_sketch() {
    let mut document = Document::new([20, 40].map(|record| (record, DesignFeatureKind::Sketch)));
    let sketch = document.place(20, 7);
    assert_eq!(document.place(40, 7), sketch);
    let (owned, losses) = document.read();
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, F3dLossCode::ScopeSketchOwnerMismatch.kind());
    assert_eq!(document.feature(&owned, 20).sketch, Some(sketch));
    assert_eq!(document.feature(&owned, 40).sketch, None);
}

/// An extrusion of the first component whose result the second component
/// holds, and the sketch that it extrudes.
fn consumed_sketch() -> (Document, SketchId) {
    let mut document = Document::new([
        (15, DesignFeatureKind::Sketch),
        (20, DesignFeatureKind::Extrude),
        (25, DesignFeatureKind::Extrude),
    ]);
    let sketch = document.place(15, 7);
    document.extrude(20, &sketch);
    document.result(20, 1);
    (document, sketch)
}

#[test]
fn a_consumed_sketch_moves_with_its_feature() {
    let (document, _) = consumed_sketch();
    assert_eq!(document.owner(15), Some(1));
    assert_eq!(document.owner(25), Some(0));
}

#[test]
fn a_listed_sketch_stays_when_its_consumer_moves() {
    let (mut document, sketch) = consumed_sketch();
    let listing = document.definitions[0].id.clone();
    document.listed.insert(sketch, listing);
    assert_eq!(document.owner(15), Some(0));
    assert_eq!(document.owner(20), Some(1));
}

#[test]
fn a_sketch_that_its_component_still_consumes_stays() {
    let (mut document, sketch) = consumed_sketch();
    document.extrude(25, &sketch);
    assert_eq!(document.owner(15), Some(0));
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

#[test]
fn the_feature_before_a_moved_one_moves_unless_it_holds_captured_bodies() {
    for (kind, owner) in [
        (DesignFeatureKind::Chamfer, 1),
        (DesignFeatureKind::BaseFeature, 0),
    ] {
        let mut document = Document::new([(15, kind), (20, DesignFeatureKind::Extrude)]);
        history(&mut document, 15, 8, 7);
        history(&mut document, 20, 9, 8);
        document.result(20, 1);
        assert_eq!(document.owner(15), Some(owner));
    }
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

/// The container owner, or the entity-cluster owner, of the history-only pair
/// at an offset.
#[derive(Clone, Copy)]
enum PairOwner {
    Container(u64, usize),
    Cluster(u64, usize),
    /// The entity cluster of the component that the document stands for.
    Document(u64),
    /// The container names the root component, which the model holds at a
    /// position or does not hold.
    Root(u64, Option<usize>),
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
                PairOwner::Cluster(offset, at) => (
                    offset,
                    HistoryPairOwner {
                        definition: definition(at),
                        ..HistoryPairOwner::default()
                    },
                ),
                PairOwner::Document(offset) => (
                    offset,
                    HistoryPairOwner {
                        definition: document.implicit_roots.first().cloned(),
                        ..HistoryPairOwner::default()
                    },
                ),
                PairOwner::Root(offset, at) => {
                    let root = at.map_or_else(
                        || ProductDefinitionId::mint("f3d:model:product-definition#root").ok(),
                        definition,
                    );
                    (
                        offset,
                        HistoryPairOwner {
                            container_owner: root.clone(),
                            root_component: root,
                            ..HistoryPairOwner::default()
                        },
                    )
                }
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

#[test]
fn the_document_owns_a_feature_of_consumed_bodies_of_a_root_component_without_a_definition() {
    let mut document = Document::extrusions();
    history(&mut document, 20, 9, 8);
    document.native.design_body_bindings = vec![blob_pair(None, 1000)];
    for (held, stated) in [
        (None, DesignScopeOwner::Document),
        (
            Some(1),
            DesignScopeOwner::Component(document.definitions[1].id.clone()),
        ),
    ] {
        document.changed = changed(&document, &[20], &[20], &[PairOwner::Root(1000, held)]);
        let (owned, losses) = document.read();
        assert!(losses.is_empty());
        super::state(&owned, &mut document.native.design_parameter_scopes);
        assert_eq!(document.scope(20).product_owner, Some(stated));
    }
}

#[test]
fn an_entity_cluster_that_gives_a_consumed_body_its_owner_is_charged() {
    let mut document = Document::extrusions();
    history(&mut document, 20, 9, 8);
    document.native.design_body_bindings = vec![blob_pair(None, 1000), blob_pair(None, 2000)];
    for (definition, clustered) in [(0, true), (1, true), (1, false)] {
        let second = if clustered {
            PairOwner::Cluster(2000, definition)
        } else {
            PairOwner::Container(2000, definition)
        };
        document.changed = changed(
            &document,
            &[20],
            &[20],
            &[PairOwner::Container(1000, definition), second],
        );
        assert_eq!(document.owner(20), Some(definition));
        let losses = document.read().1;
        let codes: Vec<_> = losses.iter().map(|loss| loss.code.clone()).collect();
        let expected = clustered.then(|| F3dLossCode::ComponentBodyOwnerFallback.kind());
        assert_eq!(codes, expected.into_iter().collect::<Vec<_>>());
    }
}

#[test]
fn a_feature_that_changes_a_consumed_body_does_not_follow_its_consumer() {
    for (known, owner) in [(false, 1), (true, 0)] {
        let mut document = Document::new([
            (15, DesignFeatureKind::Chamfer),
            (20, DesignFeatureKind::Extrude),
        ]);
        history(&mut document, 15, 8, 7);
        history(&mut document, 20, 9, 8);
        document.result(20, 1);
        if known {
            let id = document.scope(15).id.clone();
            let holder = HistoryOwner {
                definition: document.definitions[0].id.clone(),
                clustered: false,
            };
            document.changed.insert(id, holder);
        }
        assert_eq!(document.owner(15), Some(owner));
    }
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

/// The document owns a changed history of the component that it stands for, so
/// that history agrees with a scope that names the component.
#[test]
fn a_changed_history_of_the_component_that_the_document_stands_for_is_its_own() {
    let fallback = F3dLossCode::ComponentBodyOwnerFallback.kind();
    for (component, codes) in [(Some(10), vec![]), (None, vec![fallback])] {
        let mut document = Document::new([(20, DesignFeatureKind::Web)]);
        history(&mut document, 20, 9, 8);
        document.native.design_body_bindings = vec![blob_pair(None, 1000)];
        document.native.design_component_naming_spaces.truncate(1);
        let root = document.definitions.remove(0).id;
        document.implicit_roots.insert(root);
        document
            .definitions
            .push(definition(&component_naming_space(
                50,
                "33333333-3333-3333-3333-333333333333",
            )));
        document.changed = changed(&document, &[20], &[20], &[PairOwner::Document(1000)]);
        assert_eq!(document.changed.len(), 1);
        if let Some(component) = component {
            let id = document.scope(20).id.clone();
            document
                .components
                .insert(id, StoredOwner::Component(component));
        }
        let (owned, losses) = document.read();
        let archive = crate::ids::archive_product_definition_id();
        assert_eq!(document.feature(&owned, 20).owner, Some(archive));
        assert_eq!(crate::test_support::loss_codes(&losses), codes);
    }
}

/// The owner that the scope of a joint names outranks the owner of a history
/// that the joint changes.
#[test]
fn a_joint_does_not_follow_the_history_that_it_changes() {
    for (kind, owner, charges) in [
        (DesignFeatureKind::Extrude, 1, 1),
        (DesignFeatureKind::Assemble, 0, 0),
        (DesignFeatureKind::AsBuilt, 0, 0),
    ] {
        let mut document = Document::new([(20, kind)]);
        let id = document.scope(20).id.clone();
        let holder = HistoryOwner {
            definition: document.definitions[1].id.clone(),
            clustered: true,
        };
        document.changed.insert(id, holder);
        assert_eq!(document.owner(20), Some(owner));
        assert_eq!(document.read().1.len(), charges);
    }
}

/// A joint keeps its owner and every output body, whether another component
/// holds all of them or a part, and whether their membership is admitted.
#[test]
fn a_joint_does_not_follow_the_component_of_its_outputs() {
    for kind in [DesignFeatureKind::Assemble, DesignFeatureKind::AsBuilt] {
        for outputs in [&[Some(1)][..], &[Some(0), Some(1)][..], &[None][..]] {
            let mut document = Document::new([(20, kind.clone())]);
            for (at, definition) in outputs.iter().enumerate() {
                let body = body(&format!("output-{at}"));
                document.scope(20).output_bodies.push(body.clone());
                match definition {
                    Some(definition) => document.definitions[*definition].bodies.push(body),
                    None => document
                        .native
                        .design_body_bindings
                        .push(unadmitted_binding(&body, 0)),
                }
            }
            assert_eq!(document.owner(20), Some(0), "{kind:?} {outputs:?}");
            let (owned, losses) = document.read();
            assert!(losses.is_empty(), "{losses:?}");
            assert_eq!(document.feature(&owned, 20).outputs.len(), outputs.len());
        }
    }
}

/// The selection operand of the feature 20 that names `identity`, or the
/// entity `part` of it.
fn selection(
    identity: u64,
    part: Option<u64>,
) -> crate::records::topology::entity_selection::DesignEntitySelectionOperand {
    use crate::records::identity::{DesignSecondaryIdentity, Located};
    use crate::records::topology::entity_selection::{
        DesignEntitySelectionOperand, DesignEntitySelectionOperandDraft, SelectionSerializationForm,
    };
    DesignEntitySelectionOperand::try_new(DesignEntitySelectionOperandDraft {
        id: "f3d:Design/BulkStream.dat:design-entity-selection-operand#112".to_owned(),
        scope_record_index: 20,
        group_record_index: 102,
        group_member_ordinal: 0,
        record_index: 112,
        byte_offset: 0,
        class_tag: "000".to_owned().try_into().unwrap(),
        asset_id: "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"
            .to_owned()
            .try_into()
            .unwrap(),
        asset_id_offset: 0,
        context_id: "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e"
            .to_owned()
            .try_into()
            .unwrap(),
        context_id_offset: 0,
        serialization_form: SelectionSerializationForm::Zero,
        identity_record_index: 115,
        identity_record_offset: 0,
        primary_identity: identity,
        primary_identity_offset: 21,
        secondary: part.map(|value| DesignSecondaryIdentity {
            identity: Located { value, offset: 29 },
            curve_identity: None,
        }),
        historical_edge_candidates: Vec::new(),
        historical_face_candidates: Vec::new(),
        resolved_edge_slot: None,
        next_record_index: 116,
        next_byte_offset: if part.is_some() { 37 } else { 29 },
    })
    .unwrap()
}

#[test]
fn a_feature_moves_what_its_selections_name() {
    for (kind, input, identity, part, moves) in [
        (
            DesignFeatureKind::Split,
            DesignFeatureKind::WorkPlane,
            14,
            None,
            true,
        ),
        (
            DesignFeatureKind::Split,
            DesignFeatureKind::Chamfer,
            14,
            None,
            false,
        ),
        (
            DesignFeatureKind::Split,
            DesignFeatureKind::Sketch,
            7,
            Some(1),
            true,
        ),
        (
            DesignFeatureKind::Split,
            DesignFeatureKind::Sketch,
            8,
            Some(1),
            false,
        ),
        (
            DesignFeatureKind::Mirror,
            DesignFeatureKind::Chamfer,
            15,
            None,
            true,
        ),
        (
            DesignFeatureKind::Split,
            DesignFeatureKind::Chamfer,
            15,
            None,
            false,
        ),
    ] {
        let mut document = Document::new([(15, input.clone()), (20, kind)]);
        if input == DesignFeatureKind::Sketch {
            document.place(15, 7);
        } else {
            history(&mut document, 15, 8, 7);
        }
        document.result(20, 1);
        document
            .native
            .design_entity_selection_operands
            .push(selection(identity, part));
        assert_eq!(
            document.owner(15),
            Some(usize::from(moves)),
            "{input:?} {identity}"
        );
    }
}

#[test]
fn a_scope_states_the_component_or_the_document_that_owns_its_feature() {
    let mut document = Document::extrusions();
    let (mut owned, _) = document.read();
    let component = document.definitions[0].id.clone();
    owned[1].owner = Some(crate::ids::archive_product_definition_id());
    super::state(&owned, &mut document.native.design_parameter_scopes);
    assert_eq!(
        document.scope(20).product_owner,
        Some(DesignScopeOwner::Component(component))
    );
    assert_eq!(
        document.scope(40).product_owner,
        Some(DesignScopeOwner::Document)
    );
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

#[test]
fn an_input_follows_a_feature_its_body_history_moves() {
    // As above, with component 1's body created at record 32 and record 40 an
    // extrusion of the sketch of record 35, which follows component 1's
    // naming space. The body history moves record 40 into component 0, and
    // the sketch it alone consumes moves with it.
    let mut document = Document::new([
        (20, DesignFeatureKind::Extrude),
        (32, DesignFeatureKind::Extrude),
        (35, DesignFeatureKind::Sketch),
        (40, DesignFeatureKind::Extrude),
    ]);
    for (record, previous, state) in [(20, 1, 2), (40, 2, 3), (32, 1, 5)] {
        document
            .scope(record)
            .try_edit(|draft| {
                draft.previous_history_state_id = Some(previous);
                draft.history_state_id = Some(state);
                draft.layout_fixture_tail();
            })
            .unwrap();
    }
    // The state edit rebuilds the scope, so the profile is set after it.
    let sketch = document.place(35, 1);
    document.extrude(40, &sketch);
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
    assert_eq!(document.owner(40), Some(0));
    assert_eq!(document.owner(35), Some(0));
    assert_eq!(document.owner(32), Some(1));
}

#[test]
fn a_joint_keeps_the_component_of_its_owner_collection_beside_a_body_history() {
    // Record 20 creates the body of component 0, and records 40 and 50
    // continue its history after the naming space of component 1.
    let mut document = Document::new([
        (20, DesignFeatureKind::Extrude),
        (40, DesignFeatureKind::Assemble),
        (50, DesignFeatureKind::Extrude),
    ]);
    for (record, previous, state) in [(20, 1, 2), (40, 2, 3), (50, 3, 4)] {
        document
            .scope(record)
            .try_edit(|draft| {
                draft.previous_history_state_id = Some(previous);
                draft.history_state_id = Some(state);
                draft.layout_fixture_tail();
            })
            .unwrap();
    }
    document.native.asm_histories = vec![crate::test_support::history::history(
        "a".into(),
        0,
        None,
        false,
        vec![
            history_state("a", 4, 0),
            history_state("a", 3, 1),
            history_state("a", 2, 2),
            history_state("a", 1, 3),
        ],
    )];
    let id = document.scope(40).id.clone();
    document.components.insert(id, StoredOwner::Component(30));
    assert_eq!(document.owner(40), Some(1));
    assert_eq!(document.owner(50), Some(0));
}
