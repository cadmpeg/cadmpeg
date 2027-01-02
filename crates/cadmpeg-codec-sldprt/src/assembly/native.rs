// SPDX-License-Identifier: Apache-2.0
//! Native assembly structure of the component instance tree.
//!
//! The tree walk records native definitions and placed occurrences in source
//! order. [`NativeAssembly::into_projection`] is the single mapping to
//! [`AssemblyProjection`].

use cadmpeg_core::text::file_name;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use cadmpeg_core::decode::{ArenaClass, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{IdentityKey, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::{Cause, GivenUpPart};
use cadmpeg_ir::ExternalDocument;

use crate::loss::SldprtLossCode;

use super::mates::InstanceNames;
use super::AssemblyProjection;

const TREE_PART: &str = "component-tree";

#[derive(Debug, Clone)]
pub(crate) struct TreeSection<'a> {
    pub(crate) stream: cadmpeg_ir::StreamName,
    pub(crate) stored: &'a [u8],
}

#[derive(Debug, Default)]
pub(super) struct NativeAssembly {
    definitions: Vec<NativeDefinition>,
    links: Vec<AssemblyLink>,
    placements: Vec<NativePlacement>,
    losses: Vec<LossNote>,
    given_up: Vec<GivenUpPart>,
    root_instances: Vec<super::mirror::RootInstance>,
    /// The part instances that can have a shape of their own. Only those that
    /// have one are left after [`Self::retain_flexible_parts`].
    flexible_parts: Vec<FlexibleInstance>,
    /// Whether a part instance of any model has a shape of its own, as the
    /// component tree states or a shape record names. Such an instance can be
    /// suppressed, or belong to another configuration.
    states_own_shape: bool,
    user_components: Vec<super::component_bodies::UserComponent>,
    /// Whether the document names a shape that no instance is found for.
    unplaced_shape: bool,
    /// The names of the instances that the document's own models place.
    instance_names: std::collections::BTreeSet<String>,
}

/// A part instance that can have a shape of its own in the assembly.
#[derive(Debug)]
pub(super) struct FlexibleInstance {
    pub(super) occurrence: OccurrenceId,
    pub(super) name: String,
    /// Whether the root model places the instance.
    pub(super) root: bool,
    /// Whether the component tree states the shape.
    pub(super) own_shape: bool,
}

/// The document and configuration of a sub-assembly definition, which
/// neutral `Embedded` storage cannot name.
#[derive(Debug, serde::Serialize)]
pub(super) struct AssemblyLink {
    pub(super) id: String,
    pub(super) definition: ProductDefinitionId,
    pub(super) document: ExternalDocument,
}

impl NativeAssembly {
    pub(super) fn structure_lost(message: String) -> Self {
        let mut assembly = Self::default();
        assembly
            .losses
            .push(SldprtLossCode::AssemblyStructureNotTransferred.note(message));
        assembly
    }

    pub(super) fn structure_given_up(
        ctx: &DecodeContext<'_>,
        trees: &[TreeSection<'_>],
        cause: Cause,
        message: &str,
    ) -> Result<Self, CodecError> {
        let mut assembly = Self::default();
        let mut streams = BTreeSet::new();
        for tree in trees {
            if !streams.insert(tree.stream.as_str()) {
                continue;
            }
            crate::container::give_up_stream_digest_part(
                ctx,
                crate::container::DigestPart {
                    stream: &tree.stream,
                    stored: tree.stored,
                    kind: TREE_PART,
                    arena: ArenaClass::Model,
                },
                cause,
                CodecError::Malformed(message.to_owned()),
                &mut assembly.given_up,
            )?;
        }
        Ok(assembly)
    }

    pub(super) fn push_link(&mut self, link: AssemblyLink) {
        self.links.push(link);
    }

    pub(super) fn push_definition(&mut self, definition: NativeDefinition) {
        self.definitions.push(definition);
    }

    pub(super) fn push_placement(&mut self, placement: NativePlacement) {
        self.placements.push(placement);
    }

    pub(super) fn push_root_instance(&mut self, instance: super::mirror::RootInstance) {
        self.root_instances.push(instance);
    }

    pub(super) fn push_loss(&mut self, loss: LossNote) {
        self.losses.push(loss);
    }

    pub(super) fn push_part_instance(&mut self, instance: FlexibleInstance) {
        self.flexible_parts.push(instance);
    }

    /// Keeps the part instances that have a shape of their own: those whose
    /// shape the component tree states, and those of the root model that
    /// `shaped` names.
    ///
    /// A record can name an instance that places nothing here: one that is
    /// suppressed or that only another configuration places. That instance
    /// has a shape of its own all the same. A shape whose instance the
    /// document's own models do not place leaves a flexible part unknown,
    /// which [`Self::report_flexible_parts`] reports.
    pub(super) fn retain_flexible_parts(
        &mut self,
        shaped: &super::flexible_shape::ShapedInstances,
    ) {
        self.flexible_parts
            .retain(|part| part.own_shape || part.root && shaped.names.contains(&part.name));
        self.states_own_shape |= !shaped.names.is_disjoint(&self.instance_names);
        self.unplaced_shape = shaped.unnamed || !shaped.names.is_subset(&self.instance_names);
    }

    pub(super) fn set_instance_names(&mut self, names: std::collections::BTreeSet<String>) {
        self.instance_names = names;
    }

    /// States that an instance in the component tree has a shape of its own,
    /// in the active configuration or in another one, suppressed or not.
    pub(super) fn state_own_shape(&mut self) {
        self.states_own_shape = true;
    }

    pub(super) fn set_user_components(
        &mut self,
        components: Vec<super::component_bodies::UserComponent>,
    ) {
        self.user_components = components;
    }

    /// The flexible parts that the root model places, with their names.
    pub(super) fn root_flexible_parts(&self) -> Vec<(&OccurrenceId, &str)> {
        self.flexible_parts
            .iter()
            .filter(|part| part.root)
            .map(|part| (&part.occurrence, part.name.as_str()))
            .collect()
    }

    /// Reports the flexible parts: one loss for each occurrence with a shape of
    /// its own, or one loss without an occurrence where the document holds
    /// flexible part references and no instance in the whole component tree
    /// names such a shape, or a shape that no instance is found for.
    pub(super) fn report_flexible_parts(&mut self, references: bool) {
        let code = SldprtLossCode::AssemblyFlexiblePartShapeNotTransferred;
        if references && !self.states_own_shape && self.flexible_parts.is_empty() {
            self.losses.push(code.note(
                "The assembly holds the references of a flexible part, and no component instance \
                 names a shape of its own. The shape is not transferred; the occurrence keeps the \
                 shape of the part document.",
            ));
        } else if self.unplaced_shape {
            self.losses.push(code.note(
                "The assembly names the shape of a flexible part, and no component instance is \
                 found for it. The shape is not transferred; the occurrence keeps the shape of \
                 the part document.",
            ));
        }
        for FlexibleInstance {
            occurrence, name, ..
        } in &self.flexible_parts
        {
            self.losses.push(
                code.note(format!(
                    "component instance `{name}` is a flexible part. Its shape in the assembly is \
                     not transferred; the occurrence keeps the shape of the part document."
                ))
                .with_provenance(
                    cadmpeg_ir::SourceProvenance::root("sldprt", 0)
                        .with_tag(occurrence.to_string()),
                ),
            );
        }
    }

    pub(super) fn root_instance_names(&self) -> InstanceNames {
        let mut names = InstanceNames::new();
        let Some(root) = self.definitions.iter().find(|definition| definition.root) else {
            return names;
        };
        for placement in &self.placements {
            if let (true, Some(name)) = (placement.owner == root.id, &placement.name) {
                cadmpeg_core::decode::insert_unique_with(&mut names, name.clone(), || {
                    Some(placement.id.clone())
                });
            }
        }
        names
    }

    pub(super) fn into_projection(self) -> AssemblyProjection {
        let virtual_sites = self
            .definitions
            .iter()
            .filter_map(|definition| {
                let site = definition.bodies_site.clone()?;
                let name = definition
                    .source_name
                    .clone()
                    .unwrap_or_else(|| definition.id.to_string());
                Some((definition.id.clone(), site, name))
            })
            .collect();
        let mut definitions: Vec<ProductDefinition> = self
            .definitions
            .into_iter()
            .map(NativeDefinition::into_product_definition)
            .collect();
        let mut externals = BTreeMap::<(Arc<str>, Option<String>), ProductDefinitionId>::new();
        let mut occurrences = Vec::new();
        let mut owners = BTreeMap::new();
        for (index, definition) in definitions.iter().enumerate() {
            owners.entry(definition.id.clone()).or_insert(index);
        }
        for placement in self.placements {
            let prototype = match placement.prototype {
                NativePrototype::Local(definition) => definition,
                NativePrototype::External { document, object } => externals
                    .entry((document.clone(), object.clone()))
                    .or_insert_with(|| {
                        let definition = external_definition(&document, object.as_deref());
                        let id = definition.id.clone();
                        definitions.push(definition);
                        id
                    })
                    .clone(),
                NativePrototype::Unresolved => {
                    let id = ProductDefinitionId::compose(
                        &unresolved_namespace(),
                        placement.key.clone(),
                    );
                    let mut definition = ProductDefinition::new(id.clone(), Storage::Embedded);
                    definition.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                    definitions.push(definition);
                    id
                }
            };
            if let Some(&index) = owners.get(&placement.owner) {
                definitions[index].occurrences.push(placement.id.clone());
            }
            let mut occurrence =
                Occurrence::new(placement.id, prototype, Some(placement.transform));
            occurrence.name = placement.name;
            occurrence.visible = placement.visible;
            occurrence.excluded_from_bom = placement.excluded_from_bom;
            occurrence.suppressed = placement.suppressed;
            occurrences.push(occurrence);
        }
        AssemblyProjection {
            links: self.links,
            definitions,
            occurrences,
            losses: self.losses,
            given_up: self.given_up,
            mates: Vec::new(),
            flexible_parts: Vec::new(),
            joints: Vec::new(),
            carries_parasolid: false,
            virtual_sites,
            root_instances: self.root_instances,
            mirrors: Vec::new(),
            keeps_design: false,
            user_components: self.user_components,
            changed_components: Vec::new(),
        }
    }

    #[cfg(test)]
    pub(super) fn definitions(&self) -> &[NativeDefinition] {
        &self.definitions
    }

    #[cfg(test)]
    pub(super) fn placements(&self) -> &[NativePlacement] {
        &self.placements
    }

    #[cfg(test)]
    pub(super) fn losses(&self) -> &[LossNote] {
        &self.losses
    }
}

#[derive(Debug)]
pub(super) struct NativeDefinition {
    id: ProductDefinitionId,
    kind: Option<ProductDefinitionKind>,
    /// Whether the members of the definition are not known.
    unstated_members: bool,
    root: bool,
    source_name: Option<String>,
    bodies_site: Option<String>,
}

impl NativeDefinition {
    pub(super) fn tree_model(model: &str, source_name: Option<String>) -> Option<Self> {
        let id = ProductDefinitionId::compose(
            &definition_namespace(),
            IdentityKey::try_new(model).ok()?,
        );
        Some(Self {
            id,
            kind: Some(ProductDefinitionKind::Assembly),
            unstated_members: false,
            root: false,
            source_name,
            bodies_site: None,
        })
    }

    /// A component model whose document has no readable path. Its instances
    /// share it.
    pub(super) fn unlinked_model(model: &str) -> Self {
        let key = IdentityKey::encode_segment("model").dash(IdentityKey::encode_segment(model));
        Self {
            id: ProductDefinitionId::compose(&unresolved_namespace(), key),
            kind: None,
            unstated_members: true,
            root: false,
            source_name: None,
            bodies_site: None,
        }
    }

    pub(super) fn solved_model(
        model: &str,
        occurrence: &IdentityKey,
        source_name: Option<String>,
    ) -> Option<Self> {
        let key = IdentityKey::try_new(model).ok()?.dash(occurrence.clone());
        Some(Self {
            id: ProductDefinitionId::compose(&solved_definition_namespace(), key),
            kind: Some(ProductDefinitionKind::Assembly),
            unstated_members: false,
            root: false,
            source_name,
            bodies_site: None,
        })
    }

    pub(super) fn with_bodies_from(mut self, site: String) -> Self {
        self.bodies_site = Some(site);
        self.kind = Some(ProductDefinitionKind::Part);
        self
    }

    pub(super) fn into_root(mut self) -> Self {
        self.root = true;
        self
    }

    pub(super) fn id(&self) -> &ProductDefinitionId {
        &self.id
    }

    fn into_product_definition(self) -> ProductDefinition {
        let mut definition = if self.root {
            ProductDefinition::root(self.id, ExternalDocument::default())
        } else {
            ProductDefinition::new(self.id, Storage::Embedded)
        };
        definition.kind = self.kind;
        if self.unstated_members {
            definition.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
        }
        definition.source_name = self.source_name;
        definition
    }

    #[cfg(test)]
    pub(super) fn source_name(&self) -> Option<&str> {
        self.source_name.as_deref()
    }
}

#[derive(Debug, Clone)]
pub(super) enum NativePrototype {
    Local(ProductDefinitionId),
    External {
        document: Arc<str>,
        object: Option<String>,
    },
    Unresolved,
}

impl NativePrototype {
    pub(super) fn external(document: impl Into<Arc<str>>, configuration: Option<&str>) -> Self {
        Self::External {
            document: document.into(),
            object: configuration
                .filter(|configuration| !configuration.trim().is_empty())
                .map(str::to_string),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct NativePlacement {
    id: OccurrenceId,
    key: IdentityKey,
    prototype: NativePrototype,
    owner: ProductDefinitionId,
    ordinal: u32,
    transform: Transform,
    name: Option<String>,
    visible: Option<bool>,
    excluded_from_bom: Option<bool>,
    suppressed: Option<bool>,
}

impl NativePlacement {
    pub(super) fn tree_occurrence_id(reference: &str) -> Option<(IdentityKey, OccurrenceId)> {
        let key = IdentityKey::try_new(reference).ok()?;
        let occurrence = OccurrenceId::compose(&occurrence_namespace(), key.clone());
        Some((key, occurrence))
    }

    pub(super) fn solved_occurrence_id(
        reference: &str,
        owner: &IdentityKey,
    ) -> Option<(IdentityKey, OccurrenceId)> {
        let key = IdentityKey::try_new(reference).ok()?.dash(owner.clone());
        let occurrence = OccurrenceId::compose(&solved_occurrence_namespace(), key.clone());
        Some((key, occurrence))
    }

    pub(super) fn tree_child(
        (key, occurrence): (IdentityKey, OccurrenceId),
        prototype: NativePrototype,
        owner: ProductDefinitionId,
    ) -> Self {
        Self {
            id: occurrence,
            key,
            prototype,
            owner,
            ordinal: 0,
            transform: Transform::identity(),
            name: None,
            visible: None,
            excluded_from_bom: None,
            suppressed: None,
        }
    }

    pub(super) fn placed(
        mut self,
        ordinal: u32,
        transform: Transform,
        name: String,
        visible: Option<bool>,
    ) -> Self {
        self.ordinal = ordinal;
        self.transform = transform;
        self.name = Some(name);
        self.visible = visible;
        self
    }

    pub(super) fn with_bom_exclusion(mut self, excluded_from_bom: Option<bool>) -> Self {
        self.excluded_from_bom = excluded_from_bom;
        self
    }

    pub(super) fn with_suppression(mut self, suppressed: Option<bool>) -> Self {
        self.suppressed = suppressed;
        self
    }

    #[cfg(test)]
    pub(super) fn suppressed(&self) -> Option<bool> {
        self.suppressed
    }

    #[cfg(test)]
    pub(super) fn id(&self) -> &OccurrenceId {
        &self.id
    }

    #[cfg(test)]
    pub(super) fn prototype(&self) -> &NativePrototype {
        &self.prototype
    }

    #[cfg(test)]
    pub(super) fn owner(&self) -> &ProductDefinitionId {
        &self.owner
    }

    #[cfg(test)]
    pub(super) fn ordinal(&self) -> u32 {
        self.ordinal
    }

    #[cfg(test)]
    pub(super) fn transform(&self) -> Transform {
        self.transform
    }

    #[cfg(test)]
    pub(super) fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    #[cfg(test)]
    pub(super) fn visible(&self) -> Option<bool> {
        self.visible
    }
}

fn definition_namespace() -> cadmpeg_ir::ids::IdentityNamespace {
    cadmpeg_ir::identity_namespace!("sldprt", "assembly", "model")
}

fn solved_definition_namespace() -> cadmpeg_ir::ids::IdentityNamespace {
    cadmpeg_ir::identity_namespace!("sldprt", "assembly", "solved-model")
}

fn solved_occurrence_namespace() -> cadmpeg_ir::ids::IdentityNamespace {
    cadmpeg_ir::identity_namespace!("sldprt", "assembly", "solved-occurrence")
}

pub(crate) fn external_definition(document: &str, object: Option<&str>) -> ProductDefinition {
    let mut key = IdentityKey::encode_segment(document);
    if let Some(object) = object {
        key = key.dash(IdentityKey::encode_segment(object));
    }
    let id = ProductDefinitionId::compose(&external_namespace(), key);
    let mut external = ExternalDocument::path(document);
    if let Some(object) = object {
        external = external.with_object(object);
    }
    let mut definition = ProductDefinition::new(id, Storage::External(external));
    definition.source_name = document_stem(document);
    if document.trim().is_empty() {
        definition.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    }
    definition
}

fn external_namespace() -> cadmpeg_ir::ids::IdentityNamespace {
    cadmpeg_ir::identity_namespace!("sldprt", "assembly", "external")
}

fn unresolved_namespace() -> cadmpeg_ir::ids::IdentityNamespace {
    cadmpeg_ir::identity_namespace!("sldprt", "assembly", "unresolved")
}

fn occurrence_namespace() -> cadmpeg_ir::ids::IdentityNamespace {
    cadmpeg_ir::identity_namespace!("sldprt", "assembly", "occurrence")
}

pub(super) fn document_stem(name: &str) -> Option<String> {
    let file = file_name(name);
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    (!stem.trim().is_empty()).then(|| stem.to_string())
}
