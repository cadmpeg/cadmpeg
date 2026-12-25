// SPDX-License-Identifier: Apache-2.0
//! Pinned Part Studio references. Only neutral geometry crosses the writer seam.
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use cadmpeg_core::decode::LimitScope;
use cadmpeg_core::CodecError;
use serde_json::Value;

use super::history::History;
use super::operation::Operation;
use super::refusal::{Cause, Control, Reading, Refusal};
use super::{features, id, rows, text, topology, Mapping, Report, Session};
use crate::error::Error;

/// A derived mapping failure. A local failure keeps the feature native; a fatal
/// failure is a caller resource refusal and stops the decode.
pub(super) enum Failure {
    Local(String),
    MissingStudio(String),
    Fatal(Error),
}
impl From<String> for Failure {
    fn from(reason: String) -> Self {
        Self::Local(reason)
    }
}
impl From<&str> for Failure {
    fn from(reason: &str) -> Self {
        Self::Local(reason.to_owned())
    }
}
impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        match error {
            Error::Codec(CodecError::ResourceLimit(limit))
                if limit.scope == LimitScope::Session =>
            {
                Self::Fatal(Error::Codec(CodecError::ResourceLimit(limit)))
            }
            other => Self::Local(other.to_string()),
        }
    }
}
impl From<CodecError> for Failure {
    fn from(error: CodecError) -> Self {
        Self::from(Error::Codec(error))
    }
}

/// The Onshape feature types that insert the bodies of another Part Studio.
const DERIVED_TYPE: &str = "importDerived";
const LEGACY_DERIVED_TYPE: &str = "derived";
/// The Onshape feature type of a Boolean.
pub(super) const BOOLEAN_TYPE: &str = "booleanBodies";

#[derive(Debug, Clone)]
pub(super) struct CapturedBody {
    /// Host native body id (`id("body", native)`) recorded in `History.results`.
    pub(super) host_native: String,
    /// Native body id of the body in the host Part Studio (e.g. `JHD`).
    pub(super) host_native_key: String,
    /// Rescoped neutral body id of this body in the retained referenced studio.
    pub(super) ref_body_id: cadmpeg_ir::ids::BodyId,
    /// Rescoped structured topo name of the referenced body, when available.
    pub(super) ref_topo_name: Option<cadmpeg_ir::design::names::TopoName>,
    /// Native name of the referenced body, when available or derived from the referenced studio.
    pub(super) ref_native_name: Option<cadmpeg_ir::design::names::NativeName>,
}

#[derive(Debug, Clone)]
pub(super) struct Captured {
    pub(super) definition: cadmpeg_ir::ids::ProductDefinitionId,
    pub(super) document_id: String,
    pub(super) version_id: String,
    pub(super) element_id: String,
    pub(super) step_path: String,
    pub(super) bodies: Vec<CapturedBody>,
    pub(super) studio: Rc<super::Model>,
}

pub(super) fn is_derived(feature: &Value) -> bool {
    matches!(
        feature.get("featureType").and_then(Value::as_str),
        Some(DERIVED_TYPE | LEGACY_DERIVED_TYPE)
    )
}

/// The pinned document, version and element of the `partStudio` reference parameter.
/// It is a structured REST reference, never an evaluated `FeatureScript` query or a
/// guessed URL.
pub(super) fn reference(feature: &Value) -> Mapping<(&str, &str, &str)> {
    let mut found = None;
    for parameter in rows(feature, "parameters")? {
        if parameter.get("parameterId").and_then(Value::as_str) != Some("partStudio") {
            continue;
        }
        if found.is_some() {
            return Err("the derived feature has several partStudio parameters".into());
        }
        let identity = |key| {
            parameter
                .get(key)
                .and_then(Value::as_str)
                .filter(|id| id.len() == 24 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        };
        found = Some(
            match (identity("documentId"), identity("versionId"), identity("elementId")) {
                (Some(d), Some(v), Some(e)) => (d, v, e),
                _ => return Err("the derived reference has no pinned document/version/element identity; fetch a new bundle".into()),
            },
        );
    }
    found.ok_or_else(|| {
        "the derived Part Studio reference is not resolved; fetch a new bundle".into()
    })
}

/// A namespace pins an element and its evaluated microversion, not a document version.
pub(super) fn namespace(parameter: &Value) -> Mapping<(&str, &str)> {
    let raw = text(parameter, "namespace")?;
    let (element, microversion) = raw
        .split_once("::")
        .ok_or("the derived namespace has no pinned element/microversion identity")?;
    let identifier =
        |value: &str| value.len() == 24 && value.bytes().all(|byte| byte.is_ascii_hexdigit());
    let element = element.strip_prefix('e').filter(|value| identifier(value));
    let microversion = microversion
        .strip_prefix('m')
        .filter(|value| identifier(value));
    match (element, microversion) {
        (Some(element), Some(microversion)) => Ok((element, microversion)),
        _ => Err("the derived namespace has no pinned element/microversion identity".into()),
    }
}

pub(super) fn frozen_insert(
    feature: &Value,
    ordinal: usize,
    inputs: &topology::Inputs<'_>,
) -> Mapping<(Value, Vec<String>, String)> {
    if features::is_custom(feature) {
        return Err("custom derived features cannot use an imported rollback".into());
    }
    let parameter = features::parameter(feature, "partStudio").map_err(|refusal| refusal.reason)?;
    let (element, _) = namespace(parameter)?;
    if !parameter
        .get("btType")
        .and_then(Value::as_str)
        .is_some_and(|kind| kind.starts_with("BTMParameterReferencePartStudio"))
    {
        return Err("the derived partStudio parameter is not a Part Studio reference".into());
    }
    let fields = ["documentId", "versionId", "elementId"];
    if fields.iter().any(|field| parameter.get(field).is_some()) {
        let (_, _, explicit_element) = reference(feature)?;
        if explicit_element != element {
            return Err(
                "the derived namespace conflicts with the explicit element identity".into(),
            );
        }
    }
    let (before, after) = inputs.solid_parts_across(ordinal)?;
    if before.iter().any(|(id, name)| after.get(id) != Some(name)) {
        return Err("the derived feature changes an existing body".into());
    }
    let made: BTreeSet<_> = after
        .keys()
        .filter(|key| !before.contains_key(*key))
        .collect();
    if made.is_empty() {
        return Err("the derived rollback contains no inserted solid bodies".into());
    }
    let mut snapshot = inputs.frozen(ordinal + 1)?;
    let bodies = snapshot
        .get_mut("bodies")
        .and_then(Value::as_array_mut)
        .ok_or("the derived rollback has no body array")?;
    bodies.retain(|body| {
        body.get("id")
            .and_then(Value::as_str)
            .is_some_and(|key| made.iter().any(|id| id.as_str() == key))
    });
    let results = made.into_iter().map(|native| id("body", native)).collect();
    Ok((snapshot, results, text(parameter, "namespace")?.to_owned()))
}

/// A boolean parameter at the value its feature specification gives as default.
fn at_default_flag(parameter: &Value, key: &str, default: bool) -> Mapping<()> {
    if parameter.get("value").and_then(Value::as_bool) == Some(default) {
        Ok(())
    } else {
        Err(format!("derived parameter {key} is not at its default; the insert placement and content must be resolved"))
    }
}

/// A quantity parameter at the value its feature specification gives as default.
fn at_default_quantity(parameter: &Value, key: &str, default: f64) -> Mapping<()> {
    if parameter.get("value").and_then(Value::as_f64) == Some(default) {
        Ok(())
    } else {
        Err(format!(
            "derived parameter {key} is not at its default; the insert placement must be resolved"
        ))
    }
}

/// A query parameter with no stored query.
fn empty_query(parameter: &Value, key: &str) -> Mapping<()> {
    match parameter.get("queries") {
        None => Ok(()),
        Some(Value::Array(queries)) if queries.is_empty() => Ok(()),
        _ => Err(format!("derived parameter {key} is not at its default; the insert placement and content must be resolved")),
    }
}

/// Validate the `partStudio` reference parameter and collect the part identities of its
/// `partQuery`. An empty `partQuery` selects the whole referenced studio.
fn part_studio<'a>(parameter: &'a Value, selected: &mut BTreeSet<&'a str>) -> Mapping<()> {
    if !parameter
        .get("btType")
        .and_then(Value::as_str)
        .is_some_and(|name| name.starts_with("BTMParameterReferencePartStudio"))
    {
        return Err("the derived partStudio parameter is not a Part Studio reference".into());
    }
    for (key, value) in parameter.as_object().into_iter().flatten() {
        match key.as_str() {
            "btType" | "parameterId" | "parameterName" | "nodeId" | "libraryRelationType"
            | "documentId" | "versionId" | "elementId" => {}
            "namespace" if value.as_str() == Some("") => {}
            "namespace" => {
                namespace(parameter)?;
            }
            "standardContentParametersId" if value.as_str() == Some("") => {}
            "elementLibraryData" | "partIdentity" if value.is_null() => {}
            "configuration" if value.as_array().is_some_and(Vec::is_empty) => {}
            "partQuery" => part_query(value, selected)?,
            _ => return Err(format!("derived reference field {key} is not supported yet; its configuration and placement must be resolved")),
        }
    }
    Ok(())
}

fn part_query<'a>(parameter: &'a Value, selected: &mut BTreeSet<&'a str>) -> Mapping<()> {
    for (key, value) in parameter.as_object().into_iter().flatten() {
        match key.as_str() {
            "btType"
            | "parameterId"
            | "parameterName"
            | "nodeId"
            | "libraryRelationType"
            | "queries" => {}
            "filter" if value.is_null() => {}
            _ => {
                return Err(format!(
                    "derived part query field {key} is not supported yet"
                ))
            }
        }
    }
    if parameter.get("queries").is_none() {
        return Ok(());
    }
    for query in rows(parameter, "queries")? {
        let ids = rows(query, "deterministicIds")?;
        if ids.is_empty()
            || query.get("queryString").is_some()
            || query
                .get("namespace")
                .and_then(Value::as_str)
                .is_some_and(|namespace| !namespace.is_empty())
        {
            return Err("derived part queries are not fully resolved; select the whole referenced Part Studio".into());
        }
        for value in ids {
            let native = value
                .as_str()
                .filter(|id| !id.trim().is_empty())
                .ok_or("a selected derived part identity is missing")?;
            if !selected.insert(native) || selected.len() > super::ROWS {
                return Err("derived part identities repeat or exceed the row limit".into());
            }
        }
    }
    Ok(())
}

/// Whether the build function `parameter` names no function.
pub(super) fn empty_build_function(parameter: &Value) -> bool {
    let empty = |name| {
        parameter
            .get(name)
            .is_none_or(|v| v.as_array().is_some_and(Vec::is_empty))
    };
    empty("imports")
        && empty("configuration")
        && parameter
            .get("namespace")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
}

/// Validate every parameter of an `importDerived` feature against its feature
/// specification and return the part identities its `partQuery` selects. A parameter
/// that is absent has its default. A parameter at a non-default value places or
/// configures the insert and keeps the feature native.
fn selected_parts(feature: &Value) -> Mapping<BTreeSet<&str>> {
    let mut selected = BTreeSet::new();
    for parameter in rows(feature, "parameters")? {
        let key = text(parameter, "parameterId")?;
        match key {
            "newUI" | "includeMateConnectors" | "includeProperties" => {
                at_default_flag(parameter, key, true)?;
            }
            "preserveActiveSheetMetal" => at_default_flag(parameter, key, false)?,
            "placement" => {
                if parameter.get("value").and_then(Value::as_str) != Some("AT_ORIGIN") {
                    return Err("derived placement at a mate connector is not supported yet; the insert placement must be resolved".into());
                }
            }
            "mateConnectorIndex" | "mateConnectorIndexInFeature" => {
                at_default_quantity(parameter, key, -1.0)?;
            }
            "mateConnectorId" => at_default_quantity(parameter, key, 0.0)?,
            "location" | "parts" => empty_query(parameter, key)?,
            "buildFunction" => {
                if !empty_build_function(parameter) {
                    return Err("derived parameter buildFunction is not at its default".into());
                }
            }
            "partStudio" => part_studio(parameter, &mut selected)?,
            _ => {
                return Err(format!(
                    "derived parameter {key} is not in the importDerived feature specification"
                ));
            }
        }
    }
    Ok(selected)
}

/// Read the referenced studio of a derived feature. Returns the decoded
/// studio, its pinned identity, and host-to-reference body correspondences.
pub(super) fn map(
    session: &mut Session<'_, '_>,
    feature: &Value,
    ordinal: usize,
    inputs: &topology::Inputs<'_>,
    folder: &str,
    depth: usize,
    report: &mut Report,
) -> Result<Captured, Failure> {
    if feature
        .get("namespace")
        .and_then(Value::as_str)
        .is_some_and(|namespace| !namespace.is_empty())
    {
        return Err("custom FeatureScript derived features are not supported yet".into());
    }
    if depth >= super::MAX_REFERENCE_DEPTH {
        return Err("derived Part Studios exceed the reference depth limit".into());
    }
    let bundle = session.bundle;
    let (d, v, e, prefix) = match reference(feature) {
        Ok((d, v, e)) => (d, v, e, format!("{folder}references/{d}/{v}/{e}/")),
        Err(reason) => {
            let parameter =
                features::parameter(feature, "partStudio").map_err(|refusal| refusal.reason)?;
            if ["documentId", "versionId", "elementId"]
                .iter()
                .any(|field| parameter.get(field).is_some())
            {
                return Err(reason.into());
            }
            let (element, microversion) = namespace(parameter)?;
            let mut matches = Vec::new();
            for entry in bundle.snapshot.entries() {
                let Some(prefix) = entry.name.strip_suffix("manifest.json") else {
                    continue;
                };
                if !prefix.starts_with(&format!("{folder}references/")) {
                    continue;
                }
                let Ok(manifest) = bundle.json(&entry.name) else {
                    continue;
                };
                let document = manifest.get("document").unwrap_or(&Value::Null);
                if manifest.get("root_element").and_then(Value::as_str) != Some(element)
                    || document.get("microversion").and_then(Value::as_str) != Some(microversion)
                {
                    continue;
                }
                let d = text(document, "id")?;
                let v = text(document, "wvid")?;
                if [d, v].iter().any(|value| {
                    value.len() != 24 || !value.bytes().all(|byte| byte.is_ascii_hexdigit())
                }) || document.get("workspace_or_version").and_then(Value::as_str) != Some("v")
                    || prefix != format!("{folder}references/{d}/{v}/{element}/")
                {
                    return Err(
                        "the namespace capture has no pinned document/version identity".into(),
                    );
                }
                matches.push((d, v, element, prefix.to_owned()));
            }
            match matches.as_slice() {
                [only] => only.clone(),
                [] => {
                    return Err(Failure::MissingStudio(
                        "the referenced Part Studio is missing; fetch a new bundle".into(),
                    ))
                }
                _ => {
                    return Err("the namespace matches several captured document identities".into())
                }
            }
        }
    };
    let manifest = bundle
        .json(&format!("{prefix}manifest.json"))
        .map_err(|_| {
            Failure::MissingStudio(
                "the referenced Part Studio is missing; fetch a new bundle".into(),
            )
        })?;
    let document = manifest.get("document").unwrap_or(&Value::Null);
    if text(document, "id")? != d
        || text(document, "wvid")? != v
        || text(document, "workspace_or_version")? != "v"
        || text(manifest, "root_element")? != e
    {
        return Err("the captured Part Studio does not match the pinned derived reference; fetch a new bundle".into());
    }
    let parameter = features::parameter(feature, "partStudio").map_err(|refusal| refusal.reason)?;
    if parameter
        .get("namespace")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.is_empty())
    {
        let (element, microversion) = namespace(parameter)?;
        if element != e || text(document, "microversion")? != microversion {
            return Err("the captured Part Studio does not match the pinned namespace".into());
        }
    }
    if manifest.get("consistent").and_then(Value::as_bool) == Some(false) {
        return Err("the referenced Part Studio is marked inconsistent: its files do not reflect one microversion; fetch a new bundle".into());
    }
    for key in ["sourceMicroversion", "microversionId"] {
        super::microversion(manifest, key, text(document, "microversion")?)?;
    }
    let selected = selected_parts(feature)?;
    // The checks that need only the host rollback states and the final parts of the
    // referenced studio run before the referenced studio is read.
    let (before, after) = inputs.solid_parts_across(ordinal)?;
    if before.iter().any(|(id, name)| after.get(id) != Some(name)) {
        return Err("the derived feature changes an existing body; only an unchanged-placement Part Studio insert is supported yet".into());
    }
    let made: BTreeMap<_, _> = after
        .iter()
        .filter(|(key, _)| !before.contains_key(*key))
        .collect();
    if made.is_empty() {
        return Err(
            "the derived bodies cannot be matched to the whole referenced Part Studio".into(),
        );
    }
    let source_prefix = format!("{prefix}partstudios/{e}");
    let source_features = rows(
        bundle
            .json(&format!("{source_prefix}/features.json"))
            .map_err(|e| e.to_string())?,
        "features",
    )?;
    let mut scratch = Report::default();
    let source_inputs = topology::Inputs::new(
        bundle,
        &source_prefix,
        text(document, "microversion")?,
        source_features,
        &mut scratch,
    );
    // The final parts snapshot is needed only for a part subset and for a sole unnamed
    // solid; its failure is raised there.
    let source_parts = source_inputs
        .solid_parts(source_features.len())
        .map_err(|reason| {
            format!(
                "the referenced final parts snapshot cannot be used ({reason}); fetch a new bundle"
            )
        });
    if !selected.is_empty() {
        let parts = source_parts.as_ref().map_err(Clone::clone)?;
        if selected.len() != parts.len() || !selected.iter().all(|id| parts.contains_key(*id)) {
            return Err(
                "derived part subsets are not supported yet; select the whole referenced Part Studio"
                    .into(),
            );
        }
    }
    let source = match session.studios.get(&prefix) {
        Some(cached) => cached.clone()?,
        None => match super::read_studio(session, manifest, &prefix, depth + 1, report) {
            Ok(read) => {
                let read = Rc::new(read);
                session.studios.insert(prefix.clone(), Ok(Rc::clone(&read)));
                read
            }
            Err(error) => match Failure::from(error) {
                Failure::Fatal(error) => return Err(Failure::Fatal(error)),
                Failure::Local(reason) | Failure::MissingStudio(reason) => {
                    session.studios.insert(prefix.clone(), Err(reason.clone()));
                    return Err(Failure::Local(reason));
                }
            },
        },
    };
    if !source.final_step {
        return Err("the derived Part Studio has no solid bodies".into());
    }
    let source_bodies: Vec<_> = source
        .ir
        .geometry
        .bodies
        .iter()
        .filter(|body| cadmpeg_ir::ids::component::key(body.id.as_str()).is_none())
        .collect();
    if made.len() != source_bodies.len() {
        return Err(
            "the derived bodies cannot be matched to the whole referenced Part Studio".into(),
        );
    }
    // A STEP export can omit its sole solid's name. The name of the sole solid in the
    // final rollback state then names the body.
    let sole_name = match source_bodies.as_slice() {
        [body] if body.name.as_ref().is_none_or(|name| name.trim().is_empty()) => {
            let parts = source_parts.as_ref().map_err(Clone::clone)?;
            let names: Vec<_> = parts.values().collect();
            match names.as_slice() {
                [Some(name)] => Some(name.as_str()),
                _ => None,
            }
        }
        _ => None,
    };
    let definition = super::design::external_definition_id(d, v, e)?;
    let rehome = super::assembly::Rehome::for_definition(&source.ir, &definition)?;
    let codec = cadmpeg_ir::codec_id!(crate::dialect::registry_ids::FORMAT);
    let mut bodies = Vec::new();
    let mut names = BTreeSet::new();
    for body in source_bodies {
        let name = body
            .name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
            .or(sole_name)
            .ok_or("a referenced body has no unique name")?;
        let matches: Vec<_> = made
            .iter()
            .filter(|(_, n)| n.as_deref() == Some(name))
            .collect();
        let [(native, _)] = matches.as_slice() else {
            return Err("derived body names do not match the captured Part Studio uniquely".into());
        };
        if !names.insert(name) {
            return Err("referenced body names are not unique".into());
        }
        let entry = source
            .ir
            .design
            .names
            .entries()
            .get(&cadmpeg_ir::design::refs::EntityRef::Body(body.id.clone()))
            .cloned();
        let (ref_body_id, rescoped_entry): (
            cadmpeg_ir::ids::BodyId,
            Option<cadmpeg_ir::design::names::NameEntry>,
        ) = cadmpeg_ir::codec::member::rescoped(session.ctx, &(body.id.clone(), entry), &|id| {
            rehome.identity(id)
        })
        .map_err(Error::from)?;
        let (ref_topo_name, mut ref_native_name) = match rescoped_entry {
            Some(entry) => (entry.name, entry.native),
            None => (None, None),
        };
        if ref_topo_name.is_none() && ref_native_name.is_none() {
            let fallback = source_parts
                .as_ref()
                .ok()
                .and_then(|parts| {
                    let matching: Vec<_> = parts
                        .iter()
                        .filter(|(_, part_name)| {
                            part_name.as_deref() == Some(name) || parts.len() == 1
                        })
                        .map(|(part_id, _)| part_id.as_str())
                        .collect();
                    (matching.len() == 1).then(|| matching[0])
                })
                .unwrap_or(name);
            if let Some(non_blank) = cadmpeg_core::text::NonBlankString::new(fallback.to_owned()) {
                ref_native_name = Some(cadmpeg_ir::design::names::NativeName::text(
                    codec.clone(),
                    non_blank,
                ));
            }
        }
        bodies.push(CapturedBody {
            host_native: id("body", native),
            host_native_key: native.as_str().to_owned(),
            ref_body_id,
            ref_topo_name,
            ref_native_name,
        });
    }
    Ok(Captured {
        definition,
        document_id: d.to_owned(),
        version_id: v.to_owned(),
        element_id: e.to_owned(),
        step_path: format!("{source_prefix}/export.step"),
        bodies,
        studio: source,
    })
}

pub(super) struct BooleanBody<'a> {
    pub native: &'a str,
    pub producer: String,
}

pub(super) struct BooleanInputs<'a> {
    pub operation: &'static str,
    pub keep: bool,
    pub target: Vec<BooleanBody<'a>>,
    pub tools: Vec<BooleanBody<'a>>,
}

/// The operands of the Boolean `feature`.
pub(super) fn boolean_inputs<'a>(
    feature: &'a Value,
    ordinal: usize,
    inputs: &topology::Inputs<'_>,
    usage: Option<&super::parameter_usage::ParameterUsage<'_>>,
) -> Reading<BooleanInputs<'a>> {
    read_boolean(feature, ordinal, inputs, usage)
        .map_err(|reason| Refusal::new(Cause::BooleanBodies, reason))
}

fn read_boolean<'a>(
    feature: &'a Value,
    ordinal: usize,
    inputs: &topology::Inputs<'_>,
    usage: Option<&super::parameter_usage::ParameterUsage<'_>>,
) -> Mapping<BooleanInputs<'a>> {
    if feature
        .get("namespace")
        .and_then(Value::as_str)
        .is_some_and(|namespace| !namespace.is_empty())
    {
        return Err("custom FeatureScript Boolean features are not supported yet".into());
    }
    let parameters = rows(feature, "parameters")?;
    for parameter in parameters {
        let key = text(parameter, "parameterId")?;
        if !matches!(
            key,
            "targets"
                | "tools"
                | "operationType"
                | "keepTools"
                | "offset"
                | "offsetAll"
                | "entitiesToOffset"
                | "offsetDistance"
                | "oppositeDirection"
                | "reFillet"
                | "asVersion"
        ) {
            return Err(format!("Boolean parameter {key} is not supported yet"));
        }
    }
    // The enumeration is exactly UNION, SUBTRACTION and INTERSECTION; UNION is its default.
    let operation = match features::value(feature, "operationType") {
        None | Some("UNION") => "UNION",
        Some("SUBTRACTION") => "SUBTRACTION",
        Some("INTERSECTION") => "INTERSECTION",
        Some(_) => return Err("this Boolean operation is not supported yet".into()),
    };
    // The offset family is visible only for SUBTRACTION, and only `offset` set to true
    // makes the rest operative. A hidden stale value is ignored.
    if operation == "SUBTRACTION"
        && features::parameter(feature, "offset")
            .ok()
            .is_some_and(|offset| offset.get("value").and_then(Value::as_bool) != Some(false))
    {
        return Err("Boolean parameter offset is not supported yet".into());
    }
    let keep = features::enabled(feature, "keepTools")?;
    if let Some(usage) = usage {
        usage.account(&["operationType", "keepTools"]);
        usage.account(&[
            "offset",
            "offsetAll",
            "entitiesToOffset",
            "offsetDistance",
            "oppositeDirection",
            "reFillet",
        ]);
    }
    let parts = inputs.solid_parts(ordinal)?;
    let selected = |key| -> Mapping<Vec<BooleanBody<'a>>> {
        let mut picked: Vec<BooleanBody<'a>> = Vec::new();
        for query in features::queries(feature, key)? {
            let ids = rows(query, "deterministicIds")?;
            if ids.is_empty()
                || query
                    .get("namespace")
                    .is_some_and(|namespace| namespace.as_str() != Some(""))
            {
                return Err("Boolean body queries are not resolved".into());
            }
            for value in ids {
                let native = value.as_str().ok_or("a Boolean body identity is missing")?;
                if !parts.contains_key(native) || picked.iter().any(|body| body.native == native) {
                    return Err(
                        "a Boolean body is missing or repeats in its input rollback state".into(),
                    );
                }
                let producer = inputs.producer(ordinal, native, topology::OperandKind::Body)?;
                inputs.unique_feature(&producer, ordinal)?;
                picked.push(BooleanBody {
                    native,
                    producer: id("feature", &producer),
                });
            }
        }
        Ok(picked)
    };
    let tools = selected("tools")?;
    let target = if operation == "SUBTRACTION" {
        let target = selected("targets")?;
        if target.len() != 1
            || target
                .iter()
                .any(|body| tools.iter().any(|tool| tool.native == body.native))
        {
            return Err("this Boolean needs one target and disjoint tool bodies".into());
        }
        target
    } else {
        Vec::new()
    };
    if tools.is_empty() {
        return Err("the Boolean names no tools".into());
    }
    if let Some(usage) = usage {
        usage.account(&["tools", "targets"]);
    }
    Ok(BooleanInputs {
        operation,
        keep,
        target,
        tools,
    })
}

/// A Boolean whose operands are bodies made by earlier features of a studio with a
/// derived insert. The operands name the stored result topology of their producers.
pub(super) fn boolean(
    feature: &Value,
    ordinal: usize,
    inputs: &topology::Inputs<'_>,
    history: &History,
) -> Reading<Operation> {
    let BooleanInputs {
        operation,
        keep: _,
        target,
        tools,
    } = boolean_inputs(feature, ordinal, inputs, None)?;
    if target.is_empty() {
        return Err(Refusal::control(
            Control::PeerCombine,
            format!(
                "a {operation} Boolean combines its {} tool bodies as peers; the combine form names one target body, so the operands cannot be stated",
                tools.len()
            ),
        ));
    }
    for body in target.into_iter().chain(tools) {
        let local = id("body", body.native);
        let owners: Vec<_> = history
            .results
            .iter()
            .filter(|result| result.bodies.contains(&local))
            .collect();
        let [owner] = owners.as_slice() else {
            return Err(
                "a Boolean body cannot be tied uniquely to an earlier feature result".into(),
            );
        };
        if owner.feature != body.producer {
            return Err(
                "the Boolean body producer disagrees with its stored rollback transition".into(),
            );
        }
    }
    Ok(Operation::Cut)
}
