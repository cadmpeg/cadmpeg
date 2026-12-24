// SPDX-License-Identifier: Apache-2.0
//! Bundle product structure projection.

use super::{empty, id, optional_rows, rows, studio, text, Mapping, Model, Report, Session, ROWS};
use crate::archive::Bundle;
use crate::error::Error;
use crate::loss::OnshapeLossCode;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::native::NativeToken;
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

/// The rows of an optional array field of a source record.
enum Rows<'v> {
    /// The field is absent or holds an array within the row limit.
    Read(&'v [Value]),
    /// The field holds an array over the row limit.
    Bounded(String),
    /// The field holds no array.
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

/// The root element of an assembly bundle: `root_element`, or the first
/// assembly element where the manifest names none.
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
    token: NativeToken,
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
    for (_, prefix) in super::external::entries(manifest) {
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
        token,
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
        // The give-up of the root names an invalid root id.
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
                            crate::archive::cause_of(&error),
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
        let home = Rehome::new(&part.ir, tail);
        let rescope = |source: &str| Ok(home.map(source));
        let mut ir = rescope_cadir(ctx, &part.ir, &home)?;
        if model.ir.source.is_none() {
            model.ir.source.clone_from(&ir.source);
        }
        let mut annotations = part.source_fidelity.annotations;
        annotations
            .map_ids(rescope)?
            .map_err(|e| Error::Decode(e.to_string()))?;
        if eid.starts_with("external/") {
            if let Ok(details) = bundle.json(&format!("{eid}/bodydetails.json")) {
                if let Ok(final_bodies) = rows(details, "bodies") {
                    for native in final_bodies {
                        if let Some(native_id) = native.get("id").and_then(Value::as_str) {
                            let name = native.pointer("/properties/name").and_then(Value::as_str);
                            let found = ir
                                .geometry
                                .bodies
                                .iter()
                                .filter(|body| name.is_some() && body.name.as_deref() == name)
                                .collect::<Vec<_>>();
                            let body = if found.len() == 1 {
                                found.first().copied()
                            } else if final_bodies.len() == 1 && ir.geometry.bodies.len() == 1 {
                                ir.geometry.bodies.first()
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
        let nested_file_keys: BTreeSet<String> = ir
            .model
            .product_definitions
            .iter()
            .filter(|definition| is_component_file(definition))
            .filter_map(|definition| definition_key(definition.id.as_str()).map(str::to_owned))
            .collect();
        let mut own_bodies = Vec::new();
        for body in &ir.geometry.bodies {
            if id_qualifier(body.id.as_str()).is_some_and(|key| nested_file_keys.contains(key)) {
                continue;
            }
            own_bodies.push(body.id.clone());
            single_bodies
                .entry(eid.to_owned())
                .and_modify(|body| *body = None)
                .or_insert_with(|| Some(body.id.clone()));
            if !eid.starts_with("external/") {
                bodies
                    .entry((eid.to_owned(), body.name.clone().unwrap_or_default()))
                    .and_modify(|value| *value = None)
                    .or_insert_with(|| Some(body.id.clone()));
            }
        }
        let existing_definitions: BTreeSet<ProductDefinitionId> = model
            .ir
            .model
            .product_definitions
            .iter()
            .map(|definition| definition.id.clone())
            .collect();
        strip_existing_components(token, &mut ir, &mut annotations, &existing_definitions);
        let studio_definition = ir
            .model
            .product_definitions
            .iter()
            .find(|definition| definition.is_root())
            .map(|definition| definition.id.clone());
        let has_scope = studio_definition.as_ref().is_some_and(|definition| {
            ir.design
                .scopes
                .iter()
                .any(|scope| &scope.definition == definition)
        });
        if has_scope {
            if let Some(studio_id) = &studio_definition {
                let empty_occurrences = ir
                    .model
                    .product_definitions
                    .iter()
                    .find(|definition| &definition.id == studio_id)
                    .is_some_and(|definition| definition.occurrences.is_empty());
                if empty_occurrences {
                    let own_set: BTreeSet<&BodyId> = own_bodies.iter().collect();
                    for definition in &mut ir.model.product_definitions {
                        if &definition.id != studio_id {
                            definition.bodies.retain(|body| !own_set.contains(body));
                        }
                    }
                    if let Some(studio_root) = ir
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
        for definition in &mut ir.model.product_definitions {
            if definition.is_root() {
                definition.storage =
                    ir.source
                        .clone()
                        .map_or(Storage::Embedded, |source| Storage::File {
                            document: ExternalDocument::path(format!(
                                "{}/export.step",
                                studio_prefix(eid)
                            )),
                            source: Some(source),
                        });
            }
        }
        model
            .source_fidelity
            .annotations
            .append(annotations)
            .map_err(|e| Error::Decode(e.to_string()))?;
        merge_design(&mut model.ir.design, ir.design);
        model
            .ir
            .try_append(ir.geometry, ir.model, ir.native, |_| {
                Ok(Ok::<(), Error>(()))
            })??;
        let ledger: cadmpeg_ir::report::decode::TransferLedger =
            rescope_home(ctx, &part.body.transfer_ledger, &home)?;
        model.body.transfer_ledger.entries.extend(ledger.entries);
        let mut losses = part.body.losses;
        for loss in &mut losses {
            cadmpeg_ir::unknown::part::rescope_give_up(loss, |id| Ok(home.map(id)))
                .map_err(|e| Error::Decode(e.to_string()))?;
        }
        model.body.losses.extend(losses);
        model.body.notes.extend(part.body.notes);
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
            "Onshape assembly",
            &mut model.ir,
            &mut report.notes,
            |ir, notes| {
                crate::reader::design::assembly::project(ctx, ir, &root, &mates, &grounded, notes)
            },
        )?;
    }
    Ok(model)
}

/// One definition owns each body. A part definition lists the bodies its
/// instances bind, so the Part Studio definitions in front of `studios` list
/// only the bodies no part binds.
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

pub(super) fn id_qualifier(id: &str) -> Option<&str> {
    let scope = id.split(':').nth(1)?;
    scope.split_once('@').map(|(key, _)| key)
}

fn definition_key(id: &str) -> Option<&str> {
    id.split_once('#').map(|(_, key)| key)
}

fn is_component_file(definition: &ProductDefinition) -> bool {
    matches!(
        definition.storage,
        Storage::File {
            source: Some(_),
            ..
        }
    )
}

fn retained_definition_ids(home: &cadmpeg_ir::document::CadIr) -> BTreeSet<String> {
    home.model
        .product_definitions
        .iter()
        .filter(|definition| is_component_file(definition))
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
            .filter(|key| {
                !key.is_empty()
                    && !key.contains(|c: char| matches!(c, ':' | '@' | '#') || c.is_whitespace())
            });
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
        if key.is_empty()
            || key.contains(|c: char| matches!(c, ':' | '@' | '#') || c.is_whitespace())
        {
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

    pub(super) fn map(&self, text: &str) -> String {
        let Ok(id) = cadmpeg_ir::ids::Identity::new(text.to_owned()) else {
            return text.to_owned();
        };
        if let Some(target) = &self.target_definition {
            if self.definition.as_deref() == Some(text) {
                return target.clone();
            }
        }
        if self.retained_definitions.contains(text) || id_qualifier(text).is_some() {
            return text.to_owned();
        }
        match (&self.key, &self.tail) {
            (Some(key), _) if self.definition.as_deref() != Some(text) => {
                // Admission guarantees `format:scope:kind#key`.
                let (format, rest) = text.split_once(':').unwrap_or((text, ""));
                format!("{format}:{key}@{rest}")
            }
            (_, Some(tail)) => id.with_key_tail(tail).as_str().to_owned(),
            _ => text.to_owned(),
        }
    }
}

pub(super) fn strip_existing_components(
    token: NativeToken,
    ir: &mut cadmpeg_ir::document::CadIr,
    annotations: &mut cadmpeg_ir::annotations::Annotations,
    existing: &BTreeSet<ProductDefinitionId>,
) {
    use cadmpeg_ir::schema::ArenaRecord;
    let mut stripped_keys = BTreeSet::new();
    ir.model.product_definitions.retain(|definition| {
        if is_component_file(definition) && existing.contains(&definition.id) {
            if let Some(key) = definition_key(definition.id.as_str()) {
                stripped_keys.insert(key.to_owned());
            }
            return false;
        }
        true
    });
    if stripped_keys.is_empty() {
        return;
    }
    let keep_id = |id: &str| id_qualifier(id).is_none_or(|key| !stripped_keys.contains(key));
    macro_rules! retain_arenas {
        ($home:expr, $($field:ident),* $(,)?) => {
            $( $home.$field.retain(|record| keep_id(record.record_identity())); )*
        };
    }
    retain_arenas!(
        ir.geometry,
        bodies,
        regions,
        shells,
        faces,
        loops,
        coedges,
        edges,
        vertices,
        points,
        surfaces,
        curves,
        subds,
        pcurves,
        procedural_surfaces,
        procedural_curves,
    );
    retain_arenas!(
        ir.model,
        assets,
        product_definitions,
        occurrences,
        drawings,
        tessellations,
        appearances,
        appearance_bindings,
        attributes,
        pmi,
        presentation_layers,
        physical_materials,
        mass_properties,
        rigid_bodies,
        colliders,
        articulations,
        physics_scenes,
        solver_settings,
        declared_measures,
        point_clouds,
    );
    retain_arenas!(
        ir.design,
        scopes,
        containers,
        features,
        sketches,
        sketch_entities,
        sketch_constraints,
        spatial_sketches,
        spatial_sketch_entities,
        spatial_sketch_constraints,
        parameters,
        spreadsheets,
        sheet_metal_rules,
        programs,
        configurations,
        arrangements,
        publications,
        evaluations,
    );
    let mut names = ir.design.names.entries().clone();
    names.retain(|entity, _| keep_id(entity.id()));
    ir.design.names = names.into();
    if ir.native.own(token).is_some() {
        for records in ir.native.own_mut(token).arenas_mut().values_mut() {
            records.retain(|record| keep_id(record.id()));
        }
    }
    annotations.retain_entities(|id| keep_id(id));
}

fn json_record_key<'a>(record: &'a Value, key: &str) -> Option<&'a str> {
    record
        .get(key)
        .or_else(|| record.get("value").and_then(|value| value.get(key)))
        .and_then(Value::as_str)
}

fn sort_arena_by_key(records: &mut [Value], key: &str) {
    records.sort_by(|left, right| {
        let left_id = json_record_key(left, key);
        let right_id = json_record_key(right, key);
        left_id.cmp(&right_id)
    });
}

fn visit_rescope_value(
    ctx: &DecodeContext<'_>,
    value: &mut Value,
    rehome: &Rehome,
) -> Result<(), Error> {
    let _depth = ctx.enter_nested("Onshape nested home identities")?;
    let rescope = |text: &str| rehome.map(text);
    match value {
        Value::String(text) => *text = rescope(text),
        Value::Array(values) => {
            for value in values {
                visit_rescope_value(ctx, value, rehome)?;
            }
        }
        Value::Object(values) => {
            for (key, mut value) in std::mem::take(values) {
                let skip_string = matches!(
                    key.as_str(),
                    "name" | "label" | "source_name" | "description" | "expression"
                );
                if !(skip_string && value.is_string()) {
                    visit_rescope_value(ctx, &mut value, rehome)?;
                }
                values.insert(rescope(&key), value);
            }
        }
        _ => {}
    }
    Ok(())
}

pub(super) fn rescope_cadir(
    ctx: &DecodeContext<'_>,
    home: &cadmpeg_ir::document::CadIr,
    rehome: &Rehome,
) -> Result<cadmpeg_ir::document::CadIr, Error> {
    let mut trimmed = home.clone();
    let names: Vec<_> = trimmed
        .design
        .names
        .entries()
        .iter()
        .map(|(entity, entry)| (entity.clone(), entry.clone()))
        .collect();
    trimmed.design.names = cadmpeg_ir::design::names::NameTable::default();
    let mut value =
        cadmpeg_ir::schema::structural::project(ctx, &trimmed, "Onshape home projection")?;
    visit_rescope_value(ctx, &mut value, rehome)?;
    for home_key in ["geometry", "model", "design", "process"] {
        if let Some(Value::Object(arenas)) = value.get_mut(home_key) {
            for (arena_name, arena_value) in arenas {
                if let Value::Array(records) = arena_value {
                    let key = if home_key == "design" && arena_name == "scopes" {
                        "definition"
                    } else {
                        "id"
                    };
                    sort_arena_by_key(records, key);
                }
            }
        }
    }
    if let Some(Value::Object(namespaces)) = value.get_mut("native") {
        for namespace in namespaces.values_mut() {
            if let Some(Value::Object(arenas)) = namespace.get_mut("arenas") {
                for records in arenas.values_mut() {
                    if let Value::Array(records) = records {
                        sort_arena_by_key(records, "id");
                    }
                }
            } else if let Some(arenas) = namespace.as_object_mut() {
                for records in arenas.values_mut() {
                    if let Value::Array(records) = records {
                        sort_arena_by_key(records, "id");
                    }
                }
            }
        }
    }
    let mut rescoped: cadmpeg_ir::document::CadIr =
        json::from_value(value).map_err(|e| Error::Decode(e.to_string()))?;
    let rescoped_names: BTreeMap<_, _> = rescope_home(ctx, &names, rehome)?.into_iter().collect();
    rescoped.design.names = rescoped_names.into();
    Ok(rescoped)
}

pub(super) fn rescope_home<T: serde::Serialize + serde::de::DeserializeOwned>(
    ctx: &DecodeContext<'_>,
    home: &T,
    rehome: &Rehome,
) -> Result<T, Error> {
    let mut value = cadmpeg_ir::schema::structural::project(ctx, home, "Onshape home projection")?;
    visit_rescope_value(ctx, &mut value, rehome)?;
    json::from_value(value).map_err(|e| Error::Decode(e.to_string()))
}

pub(super) fn merge_design(
    target: &mut cadmpeg_ir::document::Design,
    source: cadmpeg_ir::document::Design,
) {
    macro_rules! append {
        ($($field:ident),* $(,)?) => {{
            let cadmpeg_ir::document::Design { $(mut $field,)* names } = source;
            $(target.$field.append(&mut $field);)*
            let mut combined = std::mem::take(&mut target.names).into_entries();
            combined.extend(names.into_entries());
            target.names = combined.into();
        }};
    }
    append!(
        scopes,
        containers,
        features,
        sketches,
        sketch_entities,
        sketch_constraints,
        spatial_sketches,
        spatial_sketch_entities,
        spatial_sketch_constraints,
        parameters,
        spreadsheets,
        sheet_metal_rules,
        programs,
        configurations,
        arrangements,
        publications,
        evaluations
    );
}

struct StudioInfo {
    definition: ProductDefinitionId,
    has_scope: bool,
    body_count: usize,
}
struct Placement {
    id: OccurrenceId,
    world: Option<Transform>,
}
struct Structure<'a, 'ctx> {
    ctx: &'a DecodeContext<'ctx>,
    report: &'a mut Report,
    model: &'a mut Model,
    index: index::Index<'a>,
    /// The prototype definition and representation that lists each bound body.
    claimed: BTreeMap<BodyId, (ProductDefinitionId, Option<RepresentationRef>)>,
    representation_names: BTreeMap<usize, BTreeMap<String, usize>>,
    bodies: &'a BTreeMap<(String, String), Option<BodyId>>,
    single_bodies: &'a BTreeMap<String, Option<BodyId>>,
    studio_infos: BTreeMap<String, StudioInfo>,
    microversion: &'a str,
    root_element: &'a str,
    /// The member path of the assembly definition.
    definition: &'a str,
    placements: BTreeMap<Vec<String>, Placement>,
    /// The source address of each instance the decode gives up, by its
    /// occurrence path.
    given_up: BTreeMap<Vec<String>, String>,
    products: BTreeMap<ProductDefinitionId, usize>,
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
    /// Each mate whose native paths every placement resolves, with those
    /// paths as occurrence ids of the definition that lists the mate.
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

    /// The occurrence paths of the connectors of `mate`, and the definition
    /// that lists it where that is not the root.
    fn mate_paths(
        &self,
        mate: &mates::Mate,
    ) -> Option<([Vec<OccurrenceId>; 2], Option<ProductDefinitionId>)> {
        let component = if mate.listed.is_empty() {
            None
        } else {
            let placed = self.placements.get(&mate.listed)?;
            Some(
                self.model
                    .ir
                    .model
                    .occurrences
                    .iter()
                    .find(|occurrence| occurrence.id == placed.id)?
                    .prototype
                    .clone(),
            )
        };
        // A path starts at the definition that lists the mate.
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
/// The bundle member prefix of a Part Studio element: a fetched external
/// studio is already named by its `external/<n>` prefix.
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
    // Each reserved name also tracks its next untried suffix as a base.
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
    /// Maps the assembly `assembly`, the source record at `source`, at the
    /// occurrence path `path`.
    fn level(
        &mut self,
        assembly: &Value,
        path: &[String],
        parent: Option<Transform>,
        suppressed: bool,
        source: &str,
    ) -> Result<ProductDefinitionId, Error> {
        let _depth = self.ctx.enter_nested("Onshape assembly structure")?;
        let pid = product_id(&format!("assembly:{}", key(path)))?;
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
                    product.occurrences.push(occurrence);
                    kept.insert(native, instance);
                    // A later instance that holds the path of a given-up one
                    // keeps the mates that name the path.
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

    /// Maps the instance `instance`, whose id is `native`, at the occurrence
    /// path `path`.
    fn instance(
        &mut self,
        instance: &Value,
        native: &str,
        path: &[String],
        parent: Option<Transform>,
        inherited_suppressed: bool,
    ) -> Result<OccurrenceId, Error> {
        let path = path.to_vec();
        let occurrence = self.index.occurrences.get(&path).copied();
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
        let (prototype, representation) = match text(instance, "type").map_err(Error::Decode)? {
            "Assembly" => {
                let sub = self
                    .index
                    .subassemblies
                    .get(&self.index.definition_key(instance))
                    .copied();
                let prototype = match sub {
                    Some((position, sub)) if path.len() < ASSEMBLY_DEPTH => {
                        let source = format!("{}#/subAssemblies/{position}", self.definition);
                        self.level(sub, &path, trusted_world, suppressed, &source)?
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
        let mut placed = Occurrence::new(oid.clone(), prototype, local);
        placed.representation = representation;
        placed.name = instance
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned);
        placed.suppressed = if suppressed {
            Some(true)
        } else {
            own_suppression.or(occurrence_suppression)
        };
        placed.visible = occurrence
            .and_then(|row| row.get("hidden"))
            .or_else(|| instance.get("hidden"))
            .and_then(Value::as_bool)
            .map(|hidden| !hidden);
        if occurrence
            .and_then(|o| o.get("fixed"))
            .and_then(Value::as_bool)
            == Some(true)
        {
            self.grounded.insert(oid.clone());
        }
        self.model.ir.model.occurrences.push(placed);
        self.placements.insert(
            path,
            Placement {
                id: oid.clone(),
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
        let part = self.index.parts.get(&reference).copied();
        let (name, placed_name) = part
            .and_then(|part| self.index.part_name(part))
            .map_or((None, false), |(name, placed)| (Some(name), placed));
        let (document, element) = self.index.studio_key(instance);
        let unique_name = name.is_some_and(|name| {
            self.index
                .names
                .get(&(document.clone(), element.clone(), name.into()))
                == Some(&1)
        });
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
            part.is_some() && self.index.studios.get(&(document, element)) == Some(&1);
        let single_body = self.single_bodies.get(eid).and_then(Option::as_ref);
        let fetched = super::external::resolve(self.index.manifest, instance);
        let part_id = instance.get("partId").and_then(Value::as_str).unwrap_or("");
        let external_body = fetched.and_then(|prefix| {
            self.bodies
                .get(&(prefix.to_owned(), part_id.to_owned()))
                .and_then(Option::as_ref)
        });
        let local_bodies =
            external_body.is_none() && local_document && pinned && default_configuration;
        let named_body = name
            .filter(|_| local_bodies && unique_name)
            .and_then(|name| self.bodies.get(&(eid.into(), name.into())))
            .and_then(Option::as_ref);
        let matched = external_body
            .or(named_body)
            .or(single_body.filter(|_| local_bodies && single_part));
        // The name of the instances is the name of the part only where it selects a body.
        let label =
            name.filter(|name| !name.trim().is_empty() && (!placed_name || named_body.is_some()));
        product.label = label.map(str::to_owned);
        let studio_key = if external_body.is_some() {
            fetched.unwrap_or(eid)
        } else {
            eid
        };
        if let Some(body) = matched {
            if placed_name && named_body.is_some() {
                self.report.push_coded(
                    &native,
                    OnshapeLossCode::AssemblyPartNameAssumed,
                    "the part record states no name; the part takes the final body that carries the name of its instances without their number",
                );
            }
            // Spellings of one part reference that bind the same final body
            // place the definition that lists it first.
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
                                studio_product.label = label.map(str::to_owned);
                            }
                            self.claimed.insert(body.clone(), (studio_id.clone(), None));
                            return Ok((studio_id, None));
                        }
                        let rep_name = representation_name(
                            studio_product,
                            self.representation_names.entry(position).or_default(),
                            Some(part_id),
                            label,
                            body,
                        )?;
                        studio_product
                            .representations
                            .get_or_insert_with(Vec::new)
                            .push(Representation {
                                name: rep_name.clone(),
                                content: Some(RepresentationContent::Listed(ListedContent {
                                    bodies: vec![body.clone()],
                                    occurrences: Vec::new(),
                                    features: Vec::new(),
                                })),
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
            if super::external::entries(self.index.manifest).any(|(entry, _)| {
                entry.get("documentId") == instance.get("documentId")
                    && entry.get("elementId") == instance.get("elementId")
            }) {
                self.report.push_coded(&native, OnshapeLossCode::ExternalReferenceMismatch, "fetched reference version, configuration or final part identity does not match");
            }
            let diagnostic_key = if local_document {
                eid
            } else {
                fetched
                    .or_else(|| {
                        super::external::entries(self.index.manifest).find_map(|(entry, prefix)| {
                            (entry.get("documentId") == instance.get("documentId")
                                && entry.get("elementId") == instance.get("elementId"))
                            .then_some(prefix)
                        })
                    })
                    .unwrap_or(eid)
            };
            // A local final body is keyed by the name of its part record, a fetched one by part id.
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

    /// The document, microversion and element that an instance of a target
    /// outside the pinned bundle names.
    fn external(&self, instance: &Value) -> ExternalDocument {
        let (document, element) = self.index.studio_key(instance);
        ExternalDocument {
            version: self
                .index
                .microversion(instance)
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

#[cfg(test)]
mod tests;
