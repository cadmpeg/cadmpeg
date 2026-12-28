// SPDX-License-Identifier: Apache-2.0
//! Product definitions, the occurrences they own, and the documents they
//! come from (CADIR v11 §8.1).

use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;

use crate::design::refs::ConfigurationRef;
use crate::design::selection::OccurrencePath;
use crate::design::units::UnitSystem;
use crate::document::SourceMeta;
use crate::ids::{BodyId, Identity, OccurrenceId, ProductDefinitionId};
use crate::transform::Transform;

crate::ids::id_type!(
    /// Stable assembly-joint identity.
    JointId, compose
);

pub mod placed;
mod placements;
pub use placements::{sole, Placements};

mod general_tolerance;
pub use general_tolerance::{AngularGeneral, GeneralTolerance, LinearGeneral, LinearGeneralClass};

/// The source's kind of a product definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum ProductDefinitionKind {
    /// A part document's definition, or a `FreeCAD` `App::Part`.
    Part,
    /// An assembly document's definition.
    Assembly,
    /// A `FreeCAD` group.
    Group,
    /// A `FreeCAD` link group.
    LinkGroup,
    /// Any other `FreeCAD` object that an `App::Link` places.
    Object,
}

/// A reusable product definition: the bodies and occurrences it owns, and
/// the document it was read from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct ProductDefinition {
    /// Globally unique definition identity.
    pub id: ProductDefinitionId,
    /// The source's kind of the definition; `None` where the source gives
    /// its definitions no kind (a Fusion component).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_kind"
    )]
    pub kind: Option<ProductDefinitionKind>,
    /// The source's stable object name.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_name"
    )]
    pub source_name: Option<String>,
    /// The user-visible label, where it differs from the source name.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_label"
    )]
    pub label: Option<String>,
    /// The description field the source itself defines.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_description"
    )]
    pub description: Option<String>,
    /// The part-number field the source itself defines.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_part_number"
    )]
    pub part_number: Option<String>,
    /// The source's summary title, where it states one apart from the source
    /// name and the label.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_title"
    )]
    pub title: Option<String>,
    /// The other BOM identity fields the source itself defines, by exact
    /// property name.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub bom_properties: BTreeMap<NonBlankString, String>,
    /// The factory definition and configuration a table-driven member came
    /// from. `None` means the source does not state that this definition is
    /// such a member.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_generated_from"
    )]
    pub generated_from: Option<GeneratedFrom>,
    /// Where the definition is stored.
    pub storage: Storage,
    /// The bodies of `CadIr.geometry` the definition owns.
    pub bodies: Vec<BodyId>,
    /// The occurrences the definition owns, in source order.
    pub occurrences: Vec<OccurrenceId>,
    /// Bodies an instance below the definition shows in place of its
    /// prototype's bodies.
    pub instance_bodies: Vec<InstanceBodies>,
    /// The named contents an occurrence can show in place of the definition's
    /// full content. `None` means the document does not state them, and an
    /// empty list that the source has none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_representations"
    )]
    pub representations: Option<Vec<Representation>>,
    /// What an occurrence of the definition shows where it states none.
    /// `None` is the definition's full content, or unknown on a definition
    /// marked `unstated`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_default_representation"
    )]
    pub default_representation: Option<RepresentationRef>,
    /// The unit system the definition's source document is authored and
    /// displayed in.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_units"
    )]
    pub units: Option<UnitSystem>,
    /// The rule for every dimension that states no tolerance of its own.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_general_tolerance"
    )]
    pub general_tolerance: Option<GeneralTolerance>,
    /// Marks a definition a record or value of which the document does not
    /// state (§8.1).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_unstated"
    )]
    pub unstated: Option<crate::topology::Unstated>,
    /// `Some(false)` where the source deactivates the definition wherever it
    /// is placed. `None` means the source states no activation.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_active"
    )]
    pub active: Option<bool>,
    /// Format-native object supplying this definition.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<Identity>,
}

entity_schema!(ProductDefinition, ProductDefinition);

impl ProductDefinition {
    /// A definition with the given storage and nothing else stated.
    #[must_use]
    pub fn new(id: ProductDefinitionId, storage: Storage) -> Self {
        Self {
            id,
            kind: None,
            source_name: None,
            label: None,
            description: None,
            part_number: None,
            title: None,
            bom_properties: BTreeMap::new(),
            generated_from: None,
            storage,
            bodies: Vec::new(),
            occurrences: Vec::new(),
            instance_bodies: Vec::new(),
            representations: None,
            default_representation: None,
            units: None,
            general_tolerance: None,
            unstated: None,
            active: None,
            native_ref: None,
        }
    }

    /// The root definition of a decode: stored in the root file, with the
    /// identities that file records about itself.
    #[must_use]
    pub fn root(id: ProductDefinitionId, document: ExternalDocument) -> Self {
        Self::new(
            id,
            Storage::File {
                document,
                source: None,
            },
        )
    }

    /// The name to show: the label, or the source name where the label is
    /// blank or not stated.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        [&self.label, &self.source_name]
            .into_iter()
            .filter_map(Option::as_deref)
            .find(|name| !name.trim().is_empty())
    }

    /// Whether this is a root definition: stored in the root file.
    #[must_use]
    pub const fn is_root(&self) -> bool {
        matches!(self.storage, Storage::File { source: None, .. })
    }

    /// Whether this is the definition of a component file of the decode set.
    #[must_use]
    pub const fn is_component_file(&self) -> bool {
        matches!(
            self.storage,
            Storage::File {
                source: Some(_),
                ..
            }
        )
    }

    /// The key that qualifies the ids of the records of this component file
    /// (§2.2); `None` for a definition that is no component file.
    #[must_use]
    pub fn component_key(&self) -> Option<&str> {
        let (_, key) = self.id.as_str().split_once('#')?;
        self.is_component_file().then_some(key)
    }

    /// The bodies that this definition lists: its own, then those of its
    /// instances.
    pub fn listed_bodies(&self) -> impl Iterator<Item = &BodyId> {
        let instances = self.instance_bodies.iter();
        (self.bodies.iter()).chain(instances.flat_map(|instance| &instance.bodies))
    }

    /// Whether this is a root definition that states nothing beyond its kind
    /// and the bodies and meshes its file holds at its top: the document
    /// itself, which a writer of one document writes as that document and not
    /// as a component or an assembly level.
    #[must_use]
    pub fn is_document_root(&self) -> bool {
        matches!(&self.storage, Storage::File { document, source: None } if *document == ExternalDocument::default())
            && self.source_name.is_none()
            && self.label.is_none()
            && self.description.is_none()
            && self.part_number.is_none()
            && self.title.is_none()
            && self.bom_properties.is_empty()
            && self.generated_from.is_none()
            && self.occurrences.is_empty()
            && self.instance_bodies.is_empty()
            && self.representations.is_none()
            && self.default_representation.is_none()
            && self.units.is_none()
            && self.general_tolerance.is_none()
            && self.active.is_none()
            && self.native_ref.is_none()
    }
}

/// The definitions that state product structure: every one but a document
/// root ([`ProductDefinition::is_document_root`]).
pub fn stated_definitions(
    definitions: &[ProductDefinition],
) -> impl Iterator<Item = &ProductDefinition> {
    definitions
        .iter()
        .filter(|definition| !definition.is_document_root())
}

pub(crate) fn placed_definitions(
    model: &crate::document::Model,
) -> std::collections::BTreeSet<&ProductDefinitionId> {
    model
        .occurrences
        .iter()
        .map(|occurrence| &occurrence.prototype)
        .collect()
}

/// The definitions other than the root that no occurrence of `model`
/// places and that the document stores: each is a top-level definition of
/// its output (§3.4, Encode sets).
pub(crate) fn unplaced_definitions(
    model: &crate::document::Model,
) -> impl Iterator<Item = &ProductDefinition> {
    let placed = placed_definitions(model);
    model.product_definitions.iter().filter(move |definition| {
        !definition.is_root()
            && !matches!(definition.storage, Storage::External(_))
            && !placed.contains(&definition.id)
    })
}

/// The definitions at the top of `model`: those of its root file, or, in a
/// model without one, each unplaced definition that places others and a
/// definition that is alone in the model.
#[must_use]
pub fn top_definitions(model: &crate::document::Model) -> Vec<&ProductDefinition> {
    let definitions = &model.product_definitions;
    let roots: Vec<_> = definitions.iter().filter(|top| top.is_root()).collect();
    if !roots.is_empty() {
        return roots;
    }
    unplaced_definitions(model)
        .filter(|top| !top.occurrences.is_empty() || definitions.len() == 1)
        .collect()
}

/// The factory definition and configuration a table-driven member came from:
/// at least one of them, except on a definition marked `unstated`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct GeneratedFrom {
    /// The factory definition, of `External` storage where its file was not
    /// read. `None` where the member's own record names no factory.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_definition"
    )]
    pub definition: Option<ProductDefinitionId>,
    /// The factory's configuration the definition was generated from:
    /// `Named` where the factory states no configuration of that name.
    /// `None` where the row is not stated.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_configuration"
    )]
    pub configuration: Option<ConfigurationRef>,
}

/// Where a product definition is stored.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum Storage {
    /// Stored in the file of the definition that places it.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Embedded,
    /// Read from its own file of the decode set, or the root definition.
    File {
        /// The identities the file records about itself.
        document: ExternalDocument,
        /// The file's own format, attributes, and dialect layers; `None` for
        /// the root definition, whose source is `CadIr.source`.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_file_source"
        )]
        source: Option<SourceMeta>,
    },
    /// A document that was not read.
    External(ExternalDocument),
}

/// Every identity a source records for a document link, and the object
/// inside the document that the link names.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
#[derive(cadmpeg_derive::OneZero)]
pub struct ExternalDocument {
    /// The document's path.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_path"
    )]
    pub path: Option<NonBlankString>,
    /// The document's identity.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_document_id"
    )]
    pub document_id: Option<NonBlankString>,
    /// The document's version.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_version"
    )]
    pub version: Option<NonBlankString>,
    /// The document's stamp.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_stamp"
    )]
    pub stamp: Option<NonBlankString>,
    /// The object inside the document that the link names.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_object"
    )]
    pub object: Option<NonBlankString>,
}

impl ExternalDocument {
    /// A document named by its path; no identity where the path is blank.
    pub fn path(path: impl Into<String>) -> Self {
        Self {
            path: NonBlankString::new(path),
            ..Self::default()
        }
    }

    /// A document named by its identity; no identity where it is blank.
    pub fn document_id(document_id: impl Into<String>) -> Self {
        Self {
            document_id: NonBlankString::new(document_id),
            ..Self::default()
        }
    }

    /// The same document with the object the link names inside it; no
    /// object where it is blank.
    #[must_use]
    pub fn with_object(self, object: impl Into<String>) -> Self {
        Self {
            object: NonBlankString::new(object),
            ..self
        }
    }
}

/// One placement of a prototype definition inside the definition that owns
/// the occurrence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct Occurrence {
    /// Globally unique occurrence identity.
    pub id: OccurrenceId,
    /// The definition the occurrence places.
    pub prototype: ProductDefinitionId,
    /// The base placement in the owning definition's frame; `None` where the
    /// source states no placement.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform"
    )]
    pub transform: Option<Transform>,
    /// Whether the source holds the instance out of the product.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_suppressed"
    )]
    pub suppressed: Option<bool>,
    /// The instance's display state.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_visible"
    )]
    pub visible: Option<bool>,
    /// Whether the source leaves the instance out of the bill of materials.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_excluded_from_bom"
    )]
    pub excluded_from_bom: Option<bool>,
    /// The content of the prototype the occurrence shows. `None` means the
    /// source does not state it: the prototype's default representation,
    /// else its full content.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_representation"
    )]
    pub representation: Option<RepresentationRef>,
    /// Changes to instances nested inside the prototype, for this occurrence
    /// only, in every configuration.
    pub overrides: Vec<NestedOverride>,
    /// The source's occurrence name.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub name: Option<String>,
    /// Format-native object supplying this occurrence.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<Identity>,
}

entity_schema!(Occurrence, Occurrence);

impl Occurrence {
    /// An occurrence of `prototype` at `transform`, with nothing else stated.
    #[must_use]
    pub const fn new(
        id: OccurrenceId,
        prototype: ProductDefinitionId,
        transform: Option<Transform>,
    ) -> Self {
        Self {
            id,
            prototype,
            transform,
            suppressed: None,
            visible: None,
            excluded_from_bom: None,
            representation: None,
            overrides: Vec::new(),
            name: None,
            native_ref: None,
        }
    }
}

/// Limits and entity-admission accounting for [`CadIr::place_multiple_roots`].
pub struct RootPlacement<'a> {
    /// Maximum number of occurrences allowed in the model.
    pub max_occurrences: usize,
    /// Count of already-admitted entities in the model.
    pub admitted: &'a mut u64,
    /// Operation label passed to [`cadmpeg_core::decode::DecodeContext::admit_entities`].
    pub label: &'static str,
}

impl crate::document::CadIr {
    /// The root definition of a document that holds a model (§8.1), stated
    /// here where it is absent: [`Self::root_definition`]. A container decode
    /// holds no model records, so it states none and returns `None`.
    pub fn state_root_definition(
        &mut self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        id: ProductDefinitionId,
        document: ExternalDocument,
    ) -> Result<Option<&mut ProductDefinition>, cadmpeg_core::CodecError> {
        if ctx.container_only() {
            return Ok(None);
        }
        self.root_definition(ctx, id, document).map(Some)
    }

    /// States the root definition (§8.1) and returns it: the first
    /// definition stored in the root file, or else a new one with `id` and
    /// the identities `document` the root file records about itself. The
    /// root then owns every body that no definition owns or shows for an
    /// instance: what the file holds at its top. A later call gives it the
    /// bodies added since. A new root is charged to `ctx` as one entity, so a
    /// decoder that then admits its entity total counts it as admitted.
    pub fn root_definition(
        &mut self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        id: ProductDefinitionId,
        document: ExternalDocument,
    ) -> Result<&mut ProductDefinition, cadmpeg_core::CodecError> {
        let definitions = &self.model.product_definitions;
        let held: std::collections::BTreeSet<&str> = definitions
            .iter()
            .flat_map(ProductDefinition::listed_bodies)
            .map(BodyId::as_str)
            .collect();
        let bodies: Vec<BodyId> = self
            .geometry
            .bodies
            .iter()
            .filter(|body| !held.contains(body.id.as_str()))
            .map(|body| body.id.clone())
            .collect();
        let index = match definitions.iter().position(ProductDefinition::is_root) {
            Some(index) => index,
            None => {
                ctx.charge_entities(1, "root product definition")?;
                self.model
                    .product_definitions
                    .push(ProductDefinition::root(id, document));
                self.model.product_definitions.len() - 1
            }
        };
        let root = &mut self.model.product_definitions[index];
        root.bodies.extend(bodies);
        Ok(root)
    }

    /// Places multiple top-level `roots` under a synthetic root definition
    /// with identity occurrences (§8.1), stopping when
    /// `self.model.occurrences.len() >= placement.max_occurrences`. Returns the
    /// slot of the first unplaced root if stopped.
    pub fn place_multiple_roots(
        &mut self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        document_id: ProductDefinitionId,
        roots: &[ProductDefinitionId],
        placement: &mut RootPlacement<'_>,
        mut occurrence_id: impl FnMut(usize) -> OccurrenceId,
    ) -> Result<Option<usize>, cadmpeg_core::CodecError> {
        let mut document = ProductDefinition::root(document_id, ExternalDocument::default());
        let mut stopped_at = None;
        for (slot, root) in roots.iter().enumerate() {
            if self.model.occurrences.len() >= placement.max_occurrences {
                stopped_at = Some(slot);
                break;
            }
            let id = occurrence_id(slot);
            self.model.occurrences.push(Occurrence::new(
                id.clone(),
                root.clone(),
                Some(Transform::identity()),
            ));
            document.occurrences.push(id);
            ctx.admit_entities(
                cadmpeg_core::decode::u64_from_index(self.entity_count()),
                placement.admitted,
                placement.label,
            )?;
        }
        self.model.product_definitions.push(document);
        Ok(stopped_at)
    }

    /// States each tessellation whose role is `Unresolved` as a display of
    /// `definition`: for a decoder whose stored meshes each display the
    /// geometry of the one definition its file holds at its top.
    pub fn display_unresolved_meshes(&mut self, definition: &ProductDefinitionId) {
        for mesh in &mut self.model.tessellations {
            if matches!(mesh.of, crate::tessellation::Meshed::Unresolved) {
                mesh.of = crate::tessellation::Meshed::Display {
                    definition: definition.clone(),
                };
            }
        }
    }
}

/// The definition that lists `occurrence` among the occurrences it owns.
/// [`Placements`] answers this for many occurrences.
pub fn owner<'ir>(
    definitions: &'ir [ProductDefinition],
    occurrence: &OccurrenceId,
) -> Option<&'ir ProductDefinition> {
    definitions
        .iter()
        .find(|definition| definition.occurrences.contains(occurrence))
}

/// Lists each id of `owned` in the `list` of its owner and in no other list.
/// An id whose owner is not one of `definitions` keeps its places.
pub fn relist<I: Ord + Clone>(
    definitions: &mut [ProductDefinition],
    list: fn(&mut ProductDefinition) -> &mut Vec<I>,
    owned: &[(&I, &ProductDefinitionId)],
) {
    if owned.is_empty() {
        return;
    }
    let mut places = BTreeMap::new();
    for (at, definition) in definitions.iter().enumerate() {
        places.entry(&definition.id).or_insert(at);
    }
    let places: Vec<(&I, usize)> = owned
        .iter()
        .filter_map(|(id, owner)| Some((*id, *places.get(owner)?)))
        .collect();
    let owners: BTreeMap<&I, usize> = places.iter().copied().collect();
    let mut listed = BTreeSet::new();
    for (at, definition) in definitions.iter_mut().enumerate() {
        list(definition).retain(|id| match owners.get_key_value(id) {
            Some((&id, &owner)) if owner == at => {
                listed.insert(id);
                true
            }
            Some(_) => false,
            None => true,
        });
    }
    for (id, owner) in owners {
        if listed.insert(id) {
            list(&mut definitions[owner]).push(id.clone());
        }
    }
}

/// The bodies an instance at a path shows in place of its prototype's
/// bodies, in the prototype's coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct InstanceBodies {
    /// The instance, by its path from the owning definition.
    pub occurrence: OccurrencePath,
    /// The bodies of `CadIr.geometry` it shows.
    pub bodies: Vec<BodyId>,
}

#[cfg(test)]
mod tests {
    mod instance;
    mod placements;
    mod presence;
    mod root;
    mod wire;
}

cadmpeg_core::named_optional_field!(deserialize_unstated<T>, T, "unstated");
cadmpeg_core::named_optional_field!(deserialize_kind, ProductDefinitionKind, "kind");
cadmpeg_core::named_optional_field!(deserialize_source_name, String, "source_name");
cadmpeg_core::named_optional_field!(deserialize_label, String, "label");
cadmpeg_core::named_optional_field!(deserialize_description, String, "description");
cadmpeg_core::named_optional_field!(deserialize_part_number, String, "part_number");
cadmpeg_core::named_optional_field!(deserialize_title, String, "title");
cadmpeg_core::named_optional_field!(deserialize_units, UnitSystem, "units");
cadmpeg_core::named_optional_field!(
    deserialize_general_tolerance,
    GeneralTolerance,
    "general_tolerance"
);
cadmpeg_core::named_optional_field!(deserialize_native_ref<T>, T, "native_ref");
cadmpeg_core::named_optional_field!(deserialize_file_source, SourceMeta, "source");
cadmpeg_core::named_optional_field!(deserialize_path, NonBlankString, "path");
cadmpeg_core::named_optional_field!(deserialize_document_id, NonBlankString, "document_id");
cadmpeg_core::named_optional_field!(deserialize_version, NonBlankString, "version");
cadmpeg_core::named_optional_field!(deserialize_stamp, NonBlankString, "stamp");
cadmpeg_core::named_optional_field!(deserialize_object, NonBlankString, "object");
cadmpeg_core::named_optional_field!(deserialize_name, String, "name");
cadmpeg_core::named_optional_field!(deserialize_suppressed<T>, T, "suppressed");
cadmpeg_core::named_optional_field!(deserialize_excluded_from_bom<T>, T, "excluded_from_bom");
cadmpeg_core::named_optional_field!(deserialize_transform<T>, T, "transform");
cadmpeg_core::named_optional_field!(deserialize_visible<T>, T, "visible");
cadmpeg_core::named_optional_field!(deserialize_generated_from, GeneratedFrom, "generated_from");
cadmpeg_core::named_optional_field!(deserialize_active, bool, "active");
cadmpeg_core::named_optional_field!(deserialize_definition, ProductDefinitionId, "definition");
cadmpeg_core::named_optional_field!(
    deserialize_representation,
    RepresentationRef,
    "representation"
);
cadmpeg_core::named_optional_field!(deserialize_representations<T>, T, "representations");
cadmpeg_core::named_optional_field!(
    deserialize_default_representation,
    RepresentationRef,
    "default_representation"
);
cadmpeg_core::named_optional_field!(deserialize_configuration, ConfigurationRef, "configuration");

mod instance;
pub use instance::{decisive_path, instance_bodies, InstanceState};

mod nested_override;
pub use nested_override::NestedOverride;

mod presence;
pub use presence::{Absence, AbsentParts, Presence};

mod representation;
pub use representation::{
    ListedContent, MemberAction, MemberRule, Representation, RepresentationContent,
    RepresentationDetail, RepresentationMember, RepresentationRef,
};
