// SPDX-License-Identifier: Apache-2.0
//! Bundle product structure projection.

use super::external::Reference;
use super::{empty, id, optional_rows, rows, studio, text, Mapping, Model, Report, Session};
use crate::archive::Bundle;
use crate::archive::ROWS;
use crate::error::Error;
use crate::loss::OnshapeLossCode;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::codec::Decoded;
use cadmpeg_ir::ids::{component, BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{
    ExternalDocument, ListedContent, Occurrence, ProductDefinition, ProductDefinitionKind,
    Representation, RepresentationContent, RepresentationRef, Storage,
};
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::Cause;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

mod index;
pub(in crate::reader) mod mates;

const ASSEMBLY_DEPTH: usize = 64;

enum Rows<'v> {
    Read(&'v [Value]),
    Bounded(String),
    Malformed(String),
}

fn split_rows<'v>(row: &'v Value, field: &str) -> Rows<'v> {
    match optional_rows(row, field) {
        Ok(rows) => Rows::Read(rows),
        Err(reason) if row.get(field).is_some_and(Value::is_array) => Rows::Bounded(reason),
        Err(_) => Rows::Malformed(format!("{field} is not an array")),
    }
}
const MATE_NOTES_PER_LEVEL: usize = 16;
const MATE_NOTE_LIMIT: usize = 256;

pub(super) fn root_element<'v>(manifest: &'v Value, elements: &'v [Value]) -> Option<&'v str> {
    match manifest.get("root_element") {
        None | Some(Value::Null) => elements
            .iter()
            .find(|element| element.get("type").and_then(Value::as_str) == Some("ASSEMBLY"))
            .and_then(|element| element.get("id"))
            .and_then(Value::as_str),
        Some(Value::String(eid)) => Some(eid.as_str()),
        Some(Value::Object(root)) => root.get("id").and_then(Value::as_str),
        Some(_) => None,
    }
}

pub(super) fn read<'a>(
    ctx: &DecodeContext<'a>,
    step_decoder: crate::StepDecoder,
    report: &mut Report,
    bundle: &Bundle<'a>,
    mid: &str,
    manifest: &Value,
) -> Result<Model, Error> {
    let root = bundle.root;
    let mut model = Model::from_decoded(empty(ctx, root));
    let mut bodies = BTreeMap::new();
    let mut single_bodies = BTreeMap::new();
    let mut studio_infos = BTreeMap::new();
    let mut all_elements = rows(manifest, "elements").map_err(Error::Decode)?.to_vec();
    for (_, prefix) in crate::archive::external_entries(manifest) {
        ctx.charge_entities(1, "Onshape fetched studio")?;
        all_elements.push(cadmpeg_core::json!({"id":prefix,"type":"PARTSTUDIO"}));
    }
    let elements = all_elements.as_slice();
    let mut declared = BTreeMap::new();
    for (position, element) in elements.iter().enumerate() {
        if let Some(eid) = element.get("id").and_then(Value::as_str) {
            declared.entry(eid).or_insert(position);
        }
    }
    let root_id = root_element(manifest, elements);
    let mut session = Session {
        ctx,
        bundle,
        root,
        step_decoder,
        studios: BTreeMap::new(),
    };
    for (position, element) in elements.iter().enumerate() {
        if let Some(eid) = element.get("id").and_then(Value::as_str) {
            if let Some(&first) = declared.get(eid).filter(|&&first| first != position) {
                report.push_coded(
                    eid,
                    OnshapeLossCode::AssemblyRecordRepeated,
                    if elements.get(first) == Some(element) {
                        "element id repeats with the same content; retained the first declaration"
                    } else {
                        "element id repeats with different content; retained the first declaration"
                    },
                );
                continue;
            }
        }
        let stated = element.get("id").and_then(Value::as_str);
        if element.get("type").and_then(Value::as_str) == Some("ASSEMBLY")
            && !stated.is_some_and(element_id)
            && (stated.is_none() || stated != root_id)
        {
            report.push_coded(
                "assembly element",
                OnshapeLossCode::AssemblyRecordUnsupported,
                "assembly element id has an invalid folder character",
            );
        }
        if element.get("type").and_then(Value::as_str) != Some("PARTSTUDIO") {
            continue;
        }
        let eid = match text(element, "id") {
            Ok(eid) => eid,
            Err(reason) => {
                report.give_up_as(
                    &format!("manifest.json#/elements/{position}"),
                    "element",
                    (
                        Cause::Unreadable,
                        OnshapeLossCode::AssemblyReferenceUnresolved,
                    ),
                    reason,
                );
                continue;
            }
        };
        if !element_id(eid) && !eid.starts_with("external/") {
            report.give_up_as(
                &format!("manifest.json#/elements/{position}"),
                eid,
                (
                    Cause::Unreadable,
                    OnshapeLossCode::AssemblyRecordUnsupported,
                ),
                "element id has an invalid folder character",
            );
            continue;
        }
        if eid.starts_with("external/") {
            let missing = ["features.json", "bodydetails.json", "export.step"]
                .into_iter()
                .find(|member| !bundle.contains(&format!("{eid}/{member}")));
            if let Some(member) = missing {
                report.push_coded(
                    eid,
                    OnshapeLossCode::ExternalMemberMissing,
                    format!("{eid}/{member} is missing; reference remains unresolved"),
                );
                continue;
            }
        }
        let part =
            match ctx.run_part(|| studio(&mut session, report, mid, eid).map_err(Into::into))? {
                Ok(part) => part,
                Err(error @ cadmpeg_core::CodecError::ResourceLimit(_)) => {
                    report.push_coded(
                        eid,
                        OnshapeLossCode::AssemblyReferenceUnresolved,
                        error.to_string(),
                    );
                    continue;
                }
                Err(error) => {
                    report.give_up_as(
                        &studio_prefix(eid),
                        eid,
                        (
                            Cause::Unreadable.of(&error),
                            OnshapeLossCode::AssemblyReferenceUnresolved,
                        ),
                        error.to_string(),
                    );
                    continue;
                }
            };
        let tail = cadmpeg_ir::ids::IdentityKeyTail::try_new(format!(
            "/{}",
            cadmpeg_ir::ids::IdentityKey::encode_key_text(eid)
        ))
        .map_err(|e| Error::Decode(e.to_string()))?;
        let mut part = Rehome::new(&part.ir, tail).apply(ctx, part.into_decoded())?;
        if model.ir.source.is_none() {
            model.ir.source.clone_from(&part.ir.source);
        }
        if eid.starts_with("external/") {
            if let Ok(details) = bundle.json(&format!("{eid}/bodydetails.json")) {
                if let Ok(final_bodies) = rows(details, "bodies") {
                    for native in final_bodies {
                        if let Some(native_id) = native.get("id").and_then(Value::as_str) {
                            let name = native.pointer("/properties/name").and_then(Value::as_str);
                            let found = part
                                .ir
                                .geometry
                                .bodies
                                .iter()
                                .filter(|body| name.is_some() && body.name.as_deref() == name)
                                .collect::<Vec<_>>();
                            let body = if found.len() == 1 {
                                found.first().copied()
                            } else if final_bodies.len() == 1 && part.ir.geometry.bodies.len() == 1
                            {
                                part.ir.geometry.bodies.first()
                            } else {
                                None
                            };
                            if let Some(body) = body {
                                bodies.insert(
                                    (eid.to_owned(), native_id.to_owned()),
                                    Some(body.id.clone()),
                                );
                            }
                        }
                    }
                }
            }
        }
        let nested_file_keys: BTreeSet<String> = part
            .ir
            .model
            .product_definitions
            .iter()
            .filter_map(|definition| definition.component_key().map(str::to_owned))
            .collect();
        let mut own_bodies = Vec::new();
        for body in &part.ir.geometry.bodies {
            if component::key(body.id.as_str()).is_some_and(|key| nested_file_keys.contains(key)) {
                continue;
            }
            own_bodies.push(body.id.clone());
            cadmpeg_core::decode::insert_unique_with(&mut single_bodies, eid.to_owned(), || {
                Some(body.id.clone())
            });
            if !eid.starts_with("external/") {
                cadmpeg_core::decode::insert_unique_with(
                    &mut bodies,
                    (eid.to_owned(), body.name.clone().unwrap_or_default()),
                    || Some(body.id.clone()),
                );
            }
        }
        let existing_definitions: BTreeSet<ProductDefinitionId> = model
            .ir
            .model
            .product_definitions
            .iter()
            .map(|definition| definition.id.clone())
            .collect();
        strip_existing_components(&mut part, &existing_definitions);
        let studio_definition = part
            .ir
            .model
            .product_definitions
            .iter()
            .find(|definition| definition.is_root())
            .map(|definition| definition.id.clone());
        let has_scope = studio_definition.as_ref().is_some_and(|definition| {
            part.ir
                .design
                .scopes
                .iter()
                .any(|scope| &scope.definition == definition)
        });
        if has_scope {
            if let Some(studio_id) = &studio_definition {
                let empty_occurrences = part
                    .ir
                    .model
                    .product_definitions
                    .iter()
                    .find(|definition| &definition.id == studio_id)
                    .is_some_and(|definition| definition.occurrences.is_empty());
                if empty_occurrences {
                    let own_set: BTreeSet<&BodyId> = own_bodies.iter().collect();
                    for definition in &mut part.ir.model.product_definitions {
                        if &definition.id != studio_id {
                            definition.bodies.retain(|body| !own_set.contains(body));
                        }
                    }
                    if let Some(studio_root) = part
                        .ir
                        .model
                        .product_definitions
                        .iter_mut()
                        .find(|definition| &definition.id == studio_id)
                    {
                        for body in &own_bodies {
                            if !studio_root.bodies.contains(body) {
                                studio_root.bodies.push(body.clone());
                            }
                        }
                    }
                }
            }
        }
        if let Some(studio_id) = studio_definition {
            studio_infos.insert(
                eid.to_owned(),
                StudioInfo {
                    definition: studio_id,
                    has_scope,
                    body_count: own_bodies.len(),
                },
            );
        }
        let mut file = None;
        for definition in &mut part.ir.model.product_definitions {
            if definition.is_root() {
                definition.storage = match part.ir.source.clone() {
                    None => Storage::Embedded,
                    Some(source) => {
                        file = Some(definition.id.clone());
                        Storage::File {
                            document: ExternalDocument::path(format!(
                                "{}/export.step",
                                studio_prefix(eid)
                            )),
                            source: Some(source),
                        }
                    }
                };
            }
        }
        model.append_component(part, file.as_ref())?;
    }
    model.body.transfer = cadmpeg_ir::report::decode::DecodeTransfer::at(
        ctx.depth(),
        !model.ir.geometry.bodies.is_empty(),
    );
    if root_id.is_none()
        && manifest
            .get("root_element")
            .is_some_and(|root| !root.is_null())
    {
        report.give_up_as(
            "manifest.json#/root_element",
            "root_element",
            (
                Cause::Unreadable,
                OnshapeLossCode::AssemblyRecordUnsupported,
            ),
            "root_element requires a string or an object with a string id",
        );
    }
    let Some(root_id) = root_id else {
        return Ok(model);
    };
    if declared.get(root_id).is_some_and(|position| {
        elements
            .get(*position)
            .and_then(|element| element.get("type"))
            .and_then(Value::as_str)
            == Some("PARTSTUDIO")
    }) {
        return Ok(model);
    }
    if !element_id(root_id) {
        let root_record = match manifest.get("root_element") {
            None | Some(Value::Null) => declared.get(root_id).map_or_else(
                || "manifest.json#/elements".to_owned(),
                |position| format!("manifest.json#/elements/{position}"),
            ),
            Some(_) => "manifest.json#/root_element".to_owned(),
        };
        report.give_up_as(
            &root_record,
            root_id,
            (
                Cause::Unreadable,
                OnshapeLossCode::AssemblyRecordUnsupported,
            ),
            "assembly root id has an invalid folder character",
        );
        return Ok(model);
    }
    let definition_path = format!("assemblies/{root_id}/definition.json");
    let definition_path = definition_path.as_str();
    let definition = match bundle.json(definition_path) {
        Ok(value) => value,
        Err(error) => {
            if !bundle.omitted(definition_path) {
                report.push_coded(
                    root_id,
                    OnshapeLossCode::AssemblyRecordUnsupported,
                    error.to_string(),
                );
            }
            return Ok(model);
        }
    };
    let studio_definitions = model.ir.model.product_definitions.len();
    let index = index::Index::build(
        ctx,
        definition,
        definition_path,
        manifest,
        bundle,
        mid,
        report,
    )?;
    let mut products = BTreeMap::new();
    for (position, product) in model.ir.model.product_definitions.iter().enumerate() {
        ctx.charge_entities(1, "Onshape product identity index")?;
        products.insert(product.id.clone(), position);
    }
    let mut structure = Structure {
        ctx,
        report,
        model: &mut model,
        index,
        claimed: BTreeMap::new(),
        representation_names: BTreeMap::new(),
        bodies: &bodies,
        single_bodies: &single_bodies,
        studio_infos,
        microversion: mid,
        root_element: root_id,
        definition: definition_path,
        placements: BTreeMap::new(),
        given_up: BTreeMap::new(),
        products,
        subassembly_children: BTreeMap::new(),
        joint_ids: BTreeSet::new(),
        mates: Vec::new(),
        grounded: BTreeSet::new(),
        count: 0,
        mate_work: 0,
        mate_notes: 0,
        omitted_mate_notes: 0,
        mate_exhausted: false,
    };
    let mut structure_root = None;
    if let Some(root) = definition
        .get("rootAssembly")
        .filter(|root| root.is_object())
    {
        let product = structure.level(
            root,
            &[],
            Some(Transform::identity()),
            false,
            &format!("{definition_path}#/rootAssembly"),
        )?;
        structure_root = Some(product.clone());
        if let Some(position) = structure.products.get(&product) {
            if let Some(product) = structure
                .model
                .ir
                .model
                .product_definitions
                .get_mut(*position)
            {
                product.storage = Storage::File {
                    document: ExternalDocument::default(),
                    source: None,
                };
            }
        }
    } else {
        structure.report.give_up_as(
            definition_path,
            root_id,
            (
                Cause::Unreadable,
                OnshapeLossCode::AssemblyRecordUnsupported,
            ),
            "rootAssembly is missing or malformed",
        );
    }
    if structure.omitted_mate_notes > 0 {
        structure.report.push_coded(
            root_id,
            OnshapeLossCode::MateDiagnosticsAggregated,
            format!(
                "{} additional mate diagnostics aggregated; source feature responses remain assets",
                structure.omitted_mate_notes
            ),
        );
    }

    let root = structure_root;
    let mates = structure.resolved_mates();
    let grounded = structure.grounded.clone();
    release_bound_bodies(&mut model.ir.model.product_definitions, studio_definitions);
    if ctx.depth() < cadmpeg_core::decode::DecodeDepth::Design {
        if !mates.is_empty() || !grounded.is_empty() {
            model
                .body
                .source_holds(cadmpeg_core::decode::ArenaClass::Design);
        }
    } else if let Some(root) = root {
        cadmpeg_ir::design::projection::project_layer(
            ctx,
            &cadmpeg_ir::codec_id!("onshape"),
            &mut model.ir,
            &mut report.notes,
            |ir, notes| {
                crate::reader::design::assembly::project(ctx, ir, &root, &mates, &grounded, notes)
            },
        )?;
    }
    Ok(model)
}

fn release_bound_bodies(definitions: &mut [ProductDefinition], studios: usize) {
    let (studio, structure) = definitions.split_at_mut(studios.min(definitions.len()));
    let bound: BTreeSet<&BodyId> = structure
        .iter()
        .flat_map(|definition| &definition.bodies)
        .collect();
    for definition in studio {
        definition.bodies.retain(|body| !bound.contains(body));
    }
}

/// The ids of one Part Studio in the bundle's document. The studio's `File`
/// definition is a record of the bundle and takes the element id as a key
/// tail; every other record is read from the studio's file, so its scope
/// begins with that definition's key and `@` (CADIR §2.2, §3.1). A studio
/// with no source file is embedded, and all its ids take the key tail.
pub(super) struct Rehome {
    definition: Option<String>,
    target_definition: Option<String>,
    retained_definitions: BTreeSet<String>,
    tail: Option<cadmpeg_ir::ids::IdentityKeyTail>,
    key: Option<String>,
}

fn retained_definition_ids(home: &cadmpeg_ir::document::CadIr) -> BTreeSet<String> {
    home.model
        .product_definitions
        .iter()
        .filter(|definition| definition.is_component_file())
        .map(|definition| definition.id.as_str().to_owned())
        .collect()
}

fn single_root_definition_id(home: &cadmpeg_ir::document::CadIr) -> Option<String> {
    let mut roots = home
        .model
        .product_definitions
        .iter()
        .filter(|definition| definition.is_root());
    match (roots.next(), roots.next()) {
        (Some(root), None) => Some(root.id.as_str().to_owned()),
        _ => None,
    }
}

impl Rehome {
    fn new(home: &cadmpeg_ir::document::CadIr, tail: cadmpeg_ir::ids::IdentityKeyTail) -> Self {
        let definition = single_root_definition_id(home);
        let retained_definitions = retained_definition_ids(home);
        let key = definition
            .as_deref()
            .filter(|_| home.source.is_some())
            .and_then(|id| cadmpeg_ir::ids::Identity::new(id.to_owned()).ok())
            .map(|id| id.with_key_tail(&tail).key().as_str().to_owned())
            .filter(|key| component::is_key(key));
        Self {
            definition,
            target_definition: None,
            retained_definitions,
            tail: Some(tail),
            key,
        }
    }

    pub(super) fn for_definition(
        home: &cadmpeg_ir::document::CadIr,
        target: &ProductDefinitionId,
    ) -> Result<Self, Error> {
        let definition = single_root_definition_id(home).ok_or_else(|| {
            Error::Decode("a derived Part Studio has no unique root definition".to_owned())
        })?;
        let key = cadmpeg_ir::ids::Identity::new(target.as_str().to_owned())
            .map_err(|e| Error::Decode(e.to_string()))?
            .key()
            .as_str()
            .to_owned();
        if !component::is_key(&key) {
            return Err(Error::Decode(
                "derived Part Studio definition key cannot qualify component records".to_owned(),
            ));
        }
        Ok(Self {
            definition: Some(definition),
            target_definition: Some(target.as_str().to_owned()),
            retained_definitions: retained_definition_ids(home),
            tail: None,
            key: Some(key),
        })
    }

    pub(super) fn apply(
        &self,
        ctx: &DecodeContext<'_>,
        part: Decoded,
    ) -> Result<Decoded, cadmpeg_core::CodecError> {
        let mut part = part.rescoped(ctx, &|id| self.identity(id), &|name| self.stream(name))?;
        part.ir.finalize();
        Ok(part)
    }

    pub(super) fn identity(&self, text: &str) -> Option<String> {
        let is_definition = self.definition.as_deref() == Some(text);
        if is_definition && self.target_definition.is_some() {
            return self.target_definition.clone();
        }
        if self.retained_definitions.contains(text) || component::key(text).is_some() {
            return None;
        }
        match (&self.key, &self.tail) {
            (Some(key), _) if !is_definition => component::qualify(text, key),
            (_, Some(tail)) => Some([text, tail.as_str()].concat()),
            _ => None,
        }
    }

    fn stream(&self, name: &str) -> Option<String> {
        let key = self.key.as_ref()?;
        component::key(name).is_none().then(|| {
            let format = crate::dialect::registry_ids::FORMAT;
            format!("{format}:{}", component::scope(key, name))
        })
    }
}

pub(super) fn strip_existing_components(
    part: &mut Decoded,
    existing: &BTreeSet<ProductDefinitionId>,
) {
    let mut keys = BTreeSet::new();
    let mut paths = Vec::new();
    part.ir.model.product_definitions.retain(|definition| {
        if !definition.is_component_file() || !existing.contains(&definition.id) {
            return true;
        }
        keys.extend(definition.component_key().map(str::to_owned));
        if let Storage::File { document, .. } = &definition.storage {
            let path = document.path.as_ref();
            paths.extend(path.map(|path| component_label(path.as_str())));
        }
        false
    });
    if keys.is_empty() {
        return;
    }
    part.retain_records(&|id| component::key(id).is_none_or(|key| !keys.contains(key)));
    part.body
        .losses
        .retain(|loss| !paths.iter().any(|path| loss.message.starts_with(path)));
}

pub(super) fn component_label(path: &str) -> String {
    format!("{path}: ")
}

struct StudioInfo {
    definition: ProductDefinitionId,
    has_scope: bool,
    body_count: usize,
}
struct Placement {
    id: OccurrenceId,
    prototype: ProductDefinitionId,
    world: Option<Transform>,
}
struct Structure<'a, 'ctx> {
    ctx: &'a DecodeContext<'ctx>,
    report: &'a mut Report,
    model: &'a mut Model,
    index: index::Index<'a>,
    claimed: BTreeMap<BodyId, (ProductDefinitionId, Option<RepresentationRef>)>,
    representation_names: BTreeMap<usize, BTreeMap<String, usize>>,
    bodies: &'a BTreeMap<(String, String), Option<BodyId>>,
    single_bodies: &'a BTreeMap<String, Option<BodyId>>,
    studio_infos: BTreeMap<String, StudioInfo>,
    microversion: &'a str,
    root_element: &'a str,
    definition: &'a str,
    placements: BTreeMap<Vec<String>, Placement>,
    given_up: BTreeMap<Vec<String>, String>,
    products: BTreeMap<ProductDefinitionId, usize>,
    subassembly_children: BTreeMap<ProductDefinitionId, BTreeMap<String, OccurrenceId>>,
    joint_ids: BTreeSet<cadmpeg_ir::products::JointId>,
    mates: Vec<mates::Mate>,
    grounded: BTreeSet<OccurrenceId>,
    count: usize,
    mate_work: usize,
    mate_notes: usize,
    omitted_mate_notes: usize,
    mate_exhausted: bool,
}
impl Structure<'_, '_> {
    fn resolved_mates(&mut self) -> Vec<crate::reader::design::assembly::StatedMate> {
        let mates = std::mem::take(&mut self.mates);
        let mut stated = Vec::with_capacity(mates.len());
        for mate in mates {
            match self.mate_paths(&mate) {
                Some((connectors, component)) => {
                    stated.push(crate::reader::design::assembly::StatedMate {
                        mate,
                        connectors,
                        component,
                    });
                }
                None => self.report.push_coded(
                    mate.id.as_str(),
                    OnshapeLossCode::MateUnsupported,
                    "mate occurrence path is unresolved",
                ),
            }
        }
        stated
    }

    fn mate_paths(
        &self,
        mate: &mates::Mate,
    ) -> Option<([Vec<OccurrenceId>; 2], Option<ProductDefinitionId>)> {
        let component = if mate.listed.is_empty() {
            None
        } else {
            Some(self.placements.get(&mate.listed)?.prototype.clone())
        };
        let local = |path: &[String]| {
            (mate.listed.len() + 1..=path.len())
                .map(|level| {
                    self.placements
                        .get(&path[..level])
                        .map(|placement| placement.id.clone())
                })
                .collect::<Option<Vec<_>>>()
        };
        let [first, second] = &mate.native_paths;
        Some(([local(first)?, local(second)?], component))
    }
}
fn studio_prefix(eid: &str) -> String {
    if eid.starts_with("external/") {
        eid.to_owned()
    } else {
        format!("partstudios/{eid}")
    }
}

fn element_id(eid: &str) -> bool {
    !eid.is_empty()
        && eid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn key(path: &[String]) -> String {
    json::to_string(path).unwrap_or_default()
}
fn product_id(native: &str) -> Result<ProductDefinitionId, Error> {
    id("product", native)
        .try_into()
        .map_err(|e| Error::Decode(format!("{e}")))
}

fn representation_name(
    product: &ProductDefinition,
    names: &mut BTreeMap<String, usize>,
    part_id: Option<&str>,
    name: Option<&str>,
    body: &BodyId,
) -> Result<NonBlankString, Error> {
    let base = part_id
        .and_then(|s| NonBlankString::new(s.trim().to_owned()))
        .or_else(|| name.and_then(|s| NonBlankString::new(s.trim().to_owned())))
        .or_else(|| NonBlankString::new(body.as_str()))
        .ok_or_else(|| Error::Decode("part representation identity is blank".to_owned()))?;
    if names.is_empty() {
        for existing in product.representations.iter().flatten() {
            names.insert(existing.name.as_str().to_owned(), 2);
        }
    }
    let Some(&next) = names.get(base.as_str()) else {
        names.insert(base.as_str().to_owned(), 2);
        return Ok(base);
    };
    for suffix in next..=names.len() + 2 {
        let candidate = format!("{}-{suffix}", base.as_str());
        if !names.contains_key(&candidate) {
            names.insert(base.as_str().to_owned(), suffix + 1);
            names.insert(candidate.clone(), 2);
            return NonBlankString::new(candidate)
                .ok_or_else(|| Error::Decode("part representation identity is blank".to_owned()));
        }
    }
    Err(Error::Decode(
        "part representation identity exceeds unique name limit".to_owned(),
    ))
}
fn transform(value: &Value) -> Mapping<Transform> {
    const MM_PER_METRE: f64 = 1000.0;
    let values = value
        .as_array()
        .filter(|v| v.len() == 16)
        .ok_or("transform requires 16 coefficients")?;
    let mut coefficients = [0.0; 16];
    for (out, value) in coefficients.iter_mut().zip(values) {
        *out = value
            .as_f64()
            .filter(|v| v.is_finite())
            .ok_or("transform coefficient must be finite")?;
    }
    let rows =
        std::array::from_fn(|row| std::array::from_fn(|column| coefficients[4 * row + column]));
    let transform = Transform::from_matrix(rows).ok_or("transform bottom row is invalid")?;
    PositiveReal::new(MM_PER_METRE)
        .and_then(|scale| transform.scaled_translation(scale))
        .ok_or_else(|| "transform exceeds finite coordinates".into())
}

impl Structure<'_, '_> {
    fn insert_product(&mut self, product: ProductDefinition) {
        self.products.insert(
            product.id.clone(),
            self.model.ir.model.product_definitions.len(),
        );
        self.model.ir.model.product_definitions.push(product);
    }
    fn admit_mate_work(&mut self) -> Result<bool, Error> {
        if self.mate_work >= ROWS {
            if !self.mate_exhausted {
                self.report.push_coded(self.root_element, OnshapeLossCode::MateWorkLimited,
                    "expanded assembly mate and parameter work exceeds the row limit; remaining features retain their assets");
                self.mate_exhausted = true;
            }
            return Ok(false);
        }
        self.ctx
            .charge_entities(1, "Onshape assembly mate and parameter work")?;
        self.mate_work += 1;
        Ok(true)
    }
    fn mate_loss(
        &mut self,
        level_notes: &mut usize,
        subject: &str,
        code: OnshapeLossCode,
        detail: impl Into<String>,
    ) -> Result<(), Error> {
        if *level_notes >= MATE_NOTES_PER_LEVEL || self.mate_notes >= MATE_NOTE_LIMIT {
            self.omitted_mate_notes += 1;
        } else {
            self.ctx
                .charge_entities(1, "Onshape assembly mate diagnostic")?;
            self.report.push_coded(subject, code, detail);
            *level_notes += 1;
            self.mate_notes += 1;
        }
        Ok(())
    }
    fn level(
        &mut self,
        assembly: &Value,
        path: &[String],
        parent: Option<Transform>,
        suppressed: bool,
        source: &str,
    ) -> Result<ProductDefinitionId, Error> {
        let _depth = self.ctx.enter_nested("Onshape assembly structure")?;
        let pid = if path.is_empty() {
            product_id(&format!("assembly:{}", key(path)))?
        } else {
            product_id(&format!(
                "assembly:{}",
                key(&self.index.definition_key(assembly))
            ))?
        };
        let mut product = ProductDefinition::new(pid.clone(), Storage::Embedded);
        product.kind = Some(ProductDefinitionKind::Assembly);
        let instances = match split_rows(assembly, "instances") {
            Rows::Read(rows) => rows,
            Rows::Bounded(reason) => {
                self.report.push_coded(
                    &key(path),
                    OnshapeLossCode::AssemblyRecordUnsupported,
                    reason,
                );
                &[]
            }
            Rows::Malformed(reason) => {
                self.report.give_up_as(
                    &format!("{source}/instances"),
                    &key(path),
                    (
                        Cause::Unreadable,
                        OnshapeLossCode::AssemblyRecordUnsupported,
                    ),
                    reason,
                );
                &[]
            }
        };
        let mut kept = BTreeMap::<&str, &Value>::new();
        for (position, instance) in instances.iter().enumerate() {
            if self.count >= ROWS {
                self.report.push_coded(
                    &key(path),
                    OnshapeLossCode::AssemblyRecordUnsupported,
                    "expanded assembly exceeds the occurrence limit",
                );
                break;
            }
            self.count += 1;
            self.ctx.charge_entities(3, "Onshape assembly instance")?;
            let record = format!("{source}/instances/{position}");
            let native = match text(instance, "id") {
                Ok(native) => native,
                Err(reason) => {
                    self.report.give_up_as(
                        &record,
                        &key(path),
                        (
                            Cause::Unreadable,
                            OnshapeLossCode::AssemblyRecordUnsupported,
                        ),
                        reason,
                    );
                    continue;
                }
            };
            let mut child = path.to_vec();
            child.push(native.to_owned());
            if let Some(&first) = kept.get(native) {
                if first == instance {
                    self.report.push_coded(
                        &key(&child),
                        OnshapeLossCode::AssemblyRecordRepeated,
                        "instance path repeats with the same content; retained the first instance",
                    );
                } else {
                    self.report.give_up_as(
                        &record,
                        &key(&child),
                        (Cause::Unreadable, OnshapeLossCode::AssemblyRecordRepeated),
                        "instance path repeats with different content; retained the first instance",
                    );
                }
                continue;
            }
            match self.instance(instance, native, &child, parent, suppressed) {
                Ok(occurrence) => {
                    self.subassembly_children
                        .entry(pid.clone())
                        .or_default()
                        .insert(native.to_owned(), occurrence.clone());
                    product.occurrences.push(occurrence);
                    kept.insert(native, instance);
                    self.given_up.remove(&child);
                }
                Err(Error::Decode(reason)) => {
                    self.report.give_up_as(
                        &record,
                        &key(&child),
                        (
                            Cause::Unreadable,
                            OnshapeLossCode::AssemblyRecordUnsupported,
                        ),
                        reason,
                    );
                    self.given_up.insert(child, record);
                }
                Err(error) => return Err(error),
            }
        }
        self.ctx.charge_entities(1, "Onshape assembly definition")?;
        self.insert_product(product);
        mates::project(self, assembly, path, suppressed, source)?;
        Ok(pid)
    }

    fn occurrence_state(
        &mut self,
        instance: &Value,
        native: &str,
        path: &[String],
        parent: Option<Transform>,
        inherited_suppressed: bool,
    ) -> (
        Option<Transform>,
        Option<Transform>,
        bool,
        Option<bool>,
        Option<bool>,
        bool,
    ) {
        let occurrence = self.index.occurrences.get(path).copied();
        let world = occurrence
            .and_then(|o| o.get("transform"))
            .map(transform)
            .transpose();
        let world = match world {
            Ok(value) => value,
            Err(reason) => {
                self.report
                    .push_coded(native, OnshapeLossCode::AssemblyRecordUnsupported, reason);
                None
            }
        };
        if world.is_none() {
            self.report.push_coded(
                native,
                OnshapeLossCode::AssemblyRecordUnsupported,
                "occurrence has no resolved transform; placement remains unstated",
            );
        }
        let local = match (parent, world) {
            (Some(parent), Some(world)) => parent
                .try_inverse_affine()
                .and_then(|inverse| inverse.compose(world))
                .map_or_else(
                    |reason| {
                        self.report.push_coded(
                            native,
                            OnshapeLossCode::AssemblyRecordUnsupported,
                            reason.to_string(),
                        );
                        None
                    },
                    Some,
                ),
            _ => None,
        };
        if parent.is_none() {
            self.report.push_coded(
                native,
                OnshapeLossCode::AssemblyRecordUnsupported,
                "ancestor placement is unresolved; local placement remains unstated",
            );
        }
        let trusted_world = if local.is_some() { world } else { None };
        let own_suppression = instance.get("suppressed").and_then(Value::as_bool);
        let occurrence_suppression = occurrence
            .and_then(|row| row.get("suppressed"))
            .and_then(Value::as_bool);
        let suppressed = inherited_suppressed
            || own_suppression == Some(true)
            || occurrence_suppression == Some(true);
        let eff_suppressed = if suppressed {
            Some(true)
        } else {
            own_suppression.or(occurrence_suppression)
        };
        let visible = occurrence
            .and_then(|row| row.get("hidden"))
            .or_else(|| instance.get("hidden"))
            .and_then(Value::as_bool)
            .map(|hidden| !hidden);
        let fixed = occurrence
            .and_then(|o| o.get("fixed"))
            .and_then(Value::as_bool)
            == Some(true);
        (
            local,
            trusted_world,
            suppressed,
            eff_suppressed,
            visible,
            fixed,
        )
    }

    fn reuse_level(
        &mut self,
        assembly: &Value,
        world_path: &[String],
        rel_path: &[OccurrenceId],
        parent: Option<Transform>,
        suppressed: bool,
        prototype: &ProductDefinitionId,
        overrides: &mut Vec<cadmpeg_ir::products::NestedOverride>,
    ) -> Result<(), Error> {
        let _depth = self.ctx.enter_nested("Onshape assembly structure")?;
        let Rows::Read(instances) = split_rows(assembly, "instances") else {
            return Ok(());
        };
        for instance in instances {
            let Ok(native) = text(instance, "id") else {
                continue;
            };
            let Some(proto_oid) = self
                .subassembly_children
                .get(prototype)
                .and_then(|children| children.get(native))
                .cloned()
            else {
                continue;
            };
            let Some(proto_occ) = self
                .model
                .ir
                .model
                .occurrences
                .iter()
                .find(|o| o.id == proto_oid)
                .cloned()
            else {
                continue;
            };
            let mut child_path = world_path.to_vec();
            child_path.push(native.to_owned());
            let (local, trusted_world, child_suppressed, eff_suppressed, visible, _) =
                self.occurrence_state(instance, native, &child_path, parent, suppressed);
            let mut child_rel = rel_path.to_vec();
            child_rel.push(proto_oid.clone());
            let diff_transform = (local != proto_occ.transform).then_some(local).flatten();
            let diff_suppressed = (eff_suppressed != proto_occ.suppressed)
                .then_some(eff_suppressed)
                .flatten();
            let diff_visible = (visible != proto_occ.visible).then_some(visible).flatten();
            if diff_transform.is_some() || diff_suppressed.is_some() || diff_visible.is_some() {
                if let Ok(occ_path) =
                    cadmpeg_ir::design::selection::OccurrencePath::try_from(child_rel.clone())
                {
                    overrides.push(cadmpeg_ir::products::NestedOverride {
                        transform: diff_transform,
                        suppressed: diff_suppressed,
                        visible: diff_visible,
                        ..cadmpeg_ir::products::NestedOverride::new(occ_path)
                    });
                }
            }
            self.placements.insert(
                child_path.clone(),
                Placement {
                    id: proto_oid,
                    prototype: proto_occ.prototype.clone(),
                    world: trusted_world,
                },
            );
            if text(instance, "type").ok() == Some("Assembly") && child_path.len() < ASSEMBLY_DEPTH
            {
                if let Some((_, sub)) = self.index.subassembly(instance) {
                    self.reuse_level(
                        sub,
                        &child_path,
                        &child_rel,
                        trusted_world,
                        child_suppressed,
                        &proto_occ.prototype,
                        overrides,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn instance(
        &mut self,
        instance: &Value,
        native: &str,
        path: &[String],
        parent: Option<Transform>,
        inherited_suppressed: bool,
    ) -> Result<OccurrenceId, Error> {
        let path = path.to_vec();
        let (local, trusted_world, suppressed, eff_suppressed, visible, fixed) =
            self.occurrence_state(instance, native, &path, parent, inherited_suppressed);
        let mut overrides = Vec::new();
        let (prototype, representation) = match text(instance, "type").map_err(Error::Decode)? {
            "Assembly" => {
                let sub = self.index.subassembly(instance);
                let prototype = match sub {
                    Some((position, sub)) if path.len() < ASSEMBLY_DEPTH => {
                        let pid = product_id(&format!(
                            "assembly:{}",
                            key(&self.index.definition_key(sub))
                        ))?;
                        if self.products.contains_key(&pid) {
                            self.reuse_level(
                                sub,
                                &path,
                                &[],
                                trusted_world,
                                suppressed,
                                &pid,
                                &mut overrides,
                            )?;
                            pid
                        } else {
                            let source = format!("{}#/subAssemblies/{position}", self.definition);
                            self.level(sub, &path, trusted_world, suppressed, &source)?
                        }
                    }
                    Some(_) => {
                        self.report.push_coded(
                            native,
                            OnshapeLossCode::AssemblyRecordUnsupported,
                            "subassembly expansion reaches the supported depth limit",
                        );
                        self.unresolved(instance, &path)?
                    }
                    None => self.unresolved(instance, &path)?,
                };
                (prototype, None)
            }
            "Part" => match self.part(instance) {
                Ok(resolved) => resolved,
                Err(Error::Decode(reason)) => {
                    self.report.push_coded(
                        native,
                        OnshapeLossCode::AssemblyReferenceUnresolved,
                        reason,
                    );
                    (self.unresolved(instance, &path)?, None)
                }
                Err(error) => return Err(error),
            },
            _ => (self.unresolved(instance, &path)?, None),
        };
        let oid: OccurrenceId = id("occurrence", &key(&path))
            .try_into()
            .map_err(|e| Error::Decode(format!("{e}")))?;
        let mut placed = Occurrence::new(oid.clone(), prototype.clone(), local);
        placed.representation = representation;
        placed.name = instance
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned);
        placed.suppressed = eff_suppressed;
        placed.visible = visible;
        placed.overrides = overrides;
        if fixed {
            self.grounded.insert(oid.clone());
        }
        self.model.ir.model.occurrences.push(placed);
        self.placements.insert(
            path,
            Placement {
                id: oid.clone(),
                prototype,
                world: trusted_world,
            },
        );
        Ok(oid)
    }

    fn part(
        &mut self,
        instance: &Value,
    ) -> Result<(ProductDefinitionId, Option<RepresentationRef>), Error> {
        let reference = self.index.reference(instance);
        let native = key(&reference);
        let pid = product_id(&format!("part:{native}"))?;
        if self.products.contains_key(&pid) {
            return Ok((pid, None));
        }
        let mut product = ProductDefinition::new(pid.clone(), Storage::Embedded);
        product.kind = Some(ProductDefinitionKind::Part);
        let part = self.index.part(instance, reference);
        let name = part
            .and_then(|part| part.get("name"))
            .and_then(Value::as_str);
        let (document, element) = self.index.studio_key(instance);
        let unique_name = name.is_some_and(|name| {
            self.index
                .names
                .get(&(document.clone(), element.clone(), name.into()))
                == Some(&Some(()))
        });
        product.label = name.filter(|s| !s.trim().is_empty()).map(str::to_owned);
        let eid = text(instance, "elementId").map_err(Error::Decode)?;
        let local_document = self.index.local_document(instance);
        let pinned = self
            .index
            .microversion(instance)
            .is_none_or(|value| value == self.microversion);
        let default_configuration = instance
            .get("configuration")
            .and_then(Value::as_str)
            .is_none_or(|value| matches!(value, "" | "default"));
        let single_part =
            part.is_some() && self.index.studios.get(&(document, element)) == Some(&Some(()));
        let single_body = self.single_bodies.get(eid).and_then(Option::as_ref);
        let fetched = super::external::resolve(self.index.manifest, instance);
        let part_id = instance.get("partId").and_then(Value::as_str).unwrap_or("");
        let external_body = fetched.and_then(|prefix| {
            self.bodies
                .get(&(prefix.to_owned(), part_id.to_owned()))
                .and_then(Option::as_ref)
        });
        let matched = if external_body.is_some() {
            external_body
        } else if local_document && pinned && default_configuration {
            name.filter(|_| unique_name)
                .and_then(|name| {
                    self.bodies
                        .get(&(eid.into(), name.into()))
                        .and_then(Option::as_ref)
                })
                .or(if single_part { single_body } else { None })
        } else {
            None
        };
        let studio_key = if external_body.is_some() {
            fetched.unwrap_or(eid)
        } else {
            eid
        };
        if let Some(body) = matched {
            if let Some((owner, representation)) = self.claimed.get(body) {
                return Ok((owner.clone(), representation.clone()));
            }
            if let Some((studio_id, body_count)) = self
                .studio_infos
                .get(studio_key)
                .filter(|info| info.has_scope)
                .map(|info| (info.definition.clone(), info.body_count))
            {
                if let Some(position) = self.products.get(&studio_id).copied() {
                    let studio_product = &mut self.model.ir.model.product_definitions[position];
                    if studio_product.bodies.contains(body) {
                        if studio_product.kind.is_none() {
                            studio_product.kind = Some(ProductDefinitionKind::Part);
                        }
                        if body_count == 1 {
                            if studio_product.label.is_none() {
                                studio_product.label =
                                    name.filter(|s| !s.trim().is_empty()).map(str::to_owned);
                            }
                            self.claimed.insert(body.clone(), (studio_id.clone(), None));
                            return Ok((studio_id, None));
                        }
                        let rep_name = representation_name(
                            studio_product,
                            self.representation_names.entry(position).or_default(),
                            Some(part_id),
                            name,
                            body,
                        )?;
                        studio_product
                            .representations
                            .get_or_insert_with(Vec::new)
                            .push(Representation {
                                content: Some(RepresentationContent::Listed(ListedContent {
                                    bodies: vec![body.clone()],
                                    ..ListedContent::new()
                                })),
                                ..Representation::new(rep_name.clone())
                            });
                        let rep = Some(RepresentationRef::Named(rep_name));
                        self.claimed
                            .insert(body.clone(), (studio_id.clone(), rep.clone()));
                        return Ok((studio_id, rep));
                    }
                }
            }
            self.claimed.insert(body.clone(), (pid.clone(), None));
            product.bodies.push(body.clone());
        } else {
            let wanted = Reference::of(instance);
            let captured = crate::archive::external_entries(self.index.manifest)
                .find(|(entry, _)| wanted.same_element(&Reference::of(entry)))
                .map(|(_, prefix)| prefix);
            if captured.is_some() {
                self.report.push_coded(&native, OnshapeLossCode::ExternalReferenceMismatch, "fetched reference version, configuration or final part identity does not match");
            }
            let diagnostic_key = if local_document {
                eid
            } else {
                fetched.or(captured).unwrap_or(eid)
            };
            let bound = if local_document {
                name.and_then(|name| self.bodies.get(&(eid.to_owned(), name.to_owned())))
            } else {
                self.bodies
                    .get(&(diagnostic_key.to_owned(), part_id.to_owned()))
            };
            let local_reason = if !pinned {
                "the local reference names another microversion of the document"
            } else if !default_configuration {
                "the local reference names a configuration whose final bodies the bundle does not hold"
            } else if part.is_none() {
                "the local reference has no part record"
            } else if name.is_none() {
                "the part record of the local reference states no name"
            } else if !unique_name {
                "several part records of the Part Studio share the name of the local reference"
            } else if bound.is_some() {
                "several final bodies share the name of the local reference"
            } else {
                "no final body carries the name of the local reference"
            };
            self.report.push_coded(
                &native,
                OnshapeLossCode::AssemblyReferenceUnresolved,
                format!(
                    "Part remains unresolved; the Part Studio {}; the requested part id {}; {}.",
                    if self.studio_infos.contains_key(diagnostic_key) {
                        "was captured"
                    } else {
                        "was not captured"
                    },
                    if bound.is_some() {
                        "is among its final bodies"
                    } else if local_document && name.is_none() {
                        "has no named part record"
                    } else {
                        "is not among its final bodies"
                    },
                    if local_document {
                        local_reason.to_owned()
                    } else {
                        super::external::unresolved(self.index.manifest, instance)
                    }
                ),
            );
            product.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
            if !local_document || !pinned {
                product.storage = Storage::External(self.external(instance));
            }
        }
        self.insert_product(product);
        Ok((pid, None))
    }

    fn external(&self, instance: &Value) -> ExternalDocument {
        let (document, element) = self.index.studio_key(instance);
        ExternalDocument {
            version: self
                .index
                .state(instance)
                .and_then(cadmpeg_core::text::NonBlankString::new),
            ..ExternalDocument::document_id(document).with_object(element)
        }
    }

    fn unresolved(
        &mut self,
        instance: &Value,
        path: &[String],
    ) -> Result<ProductDefinitionId, Error> {
        let pid = product_id(&format!("unresolved:{}", key(path)))?;
        let local = self.index.local_document(instance)
            && self
                .index
                .microversion(instance)
                .is_none_or(|version| version == self.microversion);
        let storage = if local {
            Storage::Embedded
        } else {
            Storage::External(self.external(instance))
        };
        let mut product = ProductDefinition::new(pid.clone(), storage);
        product.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
        self.insert_product(product);
        self.report.push_coded(
            &key(path),
            OnshapeLossCode::AssemblyReferenceUnresolved,
            format!(
                "instance retains an unresolved product reference; {}",
                index::description(instance)
            ),
        );
        Ok(pid)
    }
}
