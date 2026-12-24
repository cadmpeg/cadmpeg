// SPDX-License-Identifier: Apache-2.0
//! Part Studio history and assembly projection.

use crate::archive;
use cadmpeg_core::serde_erase::json;
mod assembly;
mod derived;
mod design;
pub(super) mod expression;
pub(super) mod external;
mod features;
mod helix;
mod history;
mod intersection;
mod operation;
mod parameter;
mod parameter_usage;
mod planes;
pub(super) mod query;
mod refusal;
mod regions;
mod selection;
pub(in crate::reader) mod sketch;
mod snapshot;
pub(super) mod solved;
mod sweep;
mod thin;
pub(super) mod topology;
mod variables;

use operation::Operation;
use serde_json::Value;

use crate::error::Error;
use crate::loss::OnshapeLossCode;
use archive::Bundle;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_ir::codec::Decoded;
use cadmpeg_ir::unknown::part::{record_given_up, Cause, GivenUpPart};

type Mapping<T> = Result<T, String>;
pub(super) const ROWS: usize = 10_000;
/// Nesting limit of referenced Part Studios.
// resource-cap: MAX_REFERENCE_DEPTH = 2
pub(super) const MAX_REFERENCE_DEPTH: usize = 7;

fn text<'a>(row: &'a Value, key: &str) -> Mapping<&'a str> {
    row.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("{key} is missing"))
}

fn rows<'a>(row: &'a Value, key: &str) -> Mapping<&'a [Value]> {
    row.get(key)
        .and_then(Value::as_array)
        .filter(|a| a.len() <= ROWS)
        .map(Vec::as_slice)
        .ok_or_else(|| format!("{key} is missing or exceeds the row limit"))
}

fn number(row: &Value, key: &str) -> Mapping<f64> {
    row.get(key)
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("{key} has no finite value"))
}
fn coordinate(row: &Value, key: &str) -> Mapping<f64> {
    if row.get(key).is_none() {
        Ok(0.0)
    } else {
        number(row, key)
    }
}

fn optional_rows<'a>(row: &'a Value, key: &str) -> Mapping<&'a [Value]> {
    if row.get(key).is_none() {
        Ok(&[])
    } else {
        rows(row, key)
    }
}

pub(super) fn microversion(row: &Value, key: &str, expected: &str) -> Mapping<()> {
    if let Some(value) = row.get(key) {
        let actual = value
            .as_str()
            .or_else(|| value.get("theId").and_then(Value::as_str));
        if actual != Some(expected) {
            return Err(format!(
                "{key} does not match the pinned microversion; fetch a new bundle"
            ));
        }
    }
    Ok(())
}

pub(super) fn id(kind: &str, native: &str) -> String {
    format!(
        "onshape:model:{kind}#{}",
        cadmpeg_ir::ids::IdentityKey::encode_key_text(native)
    )
}

fn mapping_loss_code(
    feature: &Value,
    region_budget_exhausted: bool,
    valid_suppression: bool,
    cause: &refusal::Cause,
) -> OnshapeLossCode {
    if features::is_custom(feature) {
        // A namespaced feature keeps its own reason whatever its feature type.
        OnshapeLossCode::HistoryNotSupported
    } else if feature.get("featureType").and_then(Value::as_str) == Some("extrude")
        && *cause == refusal::Cause::BodyFaceProfile
    {
        OnshapeLossCode::ExtrudeBodyFaceUnsupported
    } else if !region_budget_exhausted
        && feature.get("featureType").and_then(Value::as_str) == Some("extrude")
        && features::value(feature, "bodyType") == Some("THIN")
    {
        OnshapeLossCode::ThinNotSupported
    } else if !region_budget_exhausted
        && valid_suppression
        && feature.get("featureType").and_then(Value::as_str) == Some("sweep")
        && sweep::validate_record(feature).is_ok()
        && *cause != refusal::Cause::PathBudget
    {
        OnshapeLossCode::SweepNotSupported
    } else if feature.get("featureType").and_then(Value::as_str) == Some("loft") {
        OnshapeLossCode::LoftNotSupported
    } else if feature.get("featureType").and_then(Value::as_str) == Some("cPlane") {
        planes::loss_code(feature, cause)
    } else if valid_suppression
        && feature.get("featureType").and_then(Value::as_str) == Some("shell")
        && features::shell_record_valid(feature)
        && matches!(
            cause,
            refusal::Cause::ShellForm
                | refusal::Cause::Control(
                    refusal::Control::HollowShell | refusal::Control::OutwardShell
                )
        )
    {
        OnshapeLossCode::ShellNotSupported
    } else {
        OnshapeLossCode::HistoryNotSupported
    }
}

fn loss(report: &mut Report, subject: &str, reason: &str, has_step: bool, code: OnshapeLossCode) {
    report.push_coded(
        subject,
        code,
        format!(
            "{reason}; kept {}",
            if has_step {
                "the final STEP geometry"
            } else {
                "the supported sketch geometry"
            }
        ),
    );
}

// Keep the existing quote-delimited byte comparison, including across writes.
// A token longer than every occurrence ID can be discarded immediately.
struct OccurrenceCounts<'a> {
    counts: std::collections::HashMap<&'a [u8], usize>,
    longest: usize,
    token: Vec<u8>,
    skipped: bool,
}

impl std::io::Write for OccurrenceCounts<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        for chunk in bytes.split_inclusive(|byte| *byte == b'"') {
            let part = chunk.strip_suffix(b"\"");
            let fragment = part.unwrap_or(chunk);
            if fragment.len() > self.longest - self.token.len() {
                self.skipped = true;
            }
            if !self.skipped {
                self.token.extend_from_slice(fragment);
            }
            if part.is_some() {
                if !self.skipped {
                    if let Some(count) = self.counts.get_mut(self.token.as_slice()) {
                        *count += 1;
                    }
                }
                self.token.clear();
                self.skipped = false;
            }
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(super) fn part_studio_bodies(model: &mut Model) {
    use cadmpeg_ir::products::owner;
    let rows = &model.ir.model;
    if rows.occurrences.len() < 2 {
        return;
    }
    let owner = rows
        .occurrences
        .first()
        .and_then(|o| owner(&rows.product_definitions, &o.id));
    if owner.is_some_and(|root| !root.is_root() || root.occurrences.len() != rows.occurrences.len())
    {
        return;
    }
    let owner_id = owner.map(|root| root.id.clone());
    let mut placed = std::collections::BTreeSet::new();
    let mut owners = std::collections::HashMap::new();
    for definition in &rows.product_definitions {
        for id in &definition.occurrences {
            owners.entry(id).or_insert(&definition.id);
        }
    }
    for occurrence in &rows.occurrences {
        if owners.get(&occurrence.id).copied() != owner_id.as_ref()
            || occurrence.transform != Some(cadmpeg_ir::transform::Transform::identity())
            || occurrence.suppressed == Some(true)
            || occurrence.visible == Some(false)
            || !occurrence.overrides.is_empty()
            || !placed.insert(occurrence.prototype.as_str())
        {
            return;
        }
    }
    if rows
        .product_definitions
        .iter()
        .filter(|d| Some(&d.id) != owner_id.as_ref())
        .count()
        != placed.len()
        || rows
            .product_definitions
            .iter()
            .filter(|d| Some(&d.id) != owner_id.as_ref())
            .any(|d| {
                // A part body is an embedded leaf definition, active, with no own
                // occurrences, instance bodies or representations; anything else is a
                // real insertion and keeps its occurrence.
                !placed.contains(d.id.as_str())
                    || !matches!(d.storage, cadmpeg_ir::products::Storage::Embedded)
                    || !d.occurrences.is_empty()
                    || !d.instance_bodies.is_empty()
            })
    {
        return;
    }
    let counts: std::collections::HashMap<_, _> = rows
        .occurrences
        .iter()
        .map(|o| (o.id.as_str().as_bytes(), 0usize))
        .collect();
    let mut counter = OccurrenceCounts {
        longest: counts.keys().map(|key| key.len()).max().unwrap_or_default(),
        counts,
        token: Vec::new(),
        skipped: false,
    };
    if json::to_writer(&mut counter, &model.ir).is_err() {
        return;
    }
    let named = |id: &str| counter.counts[id.as_bytes()];
    if rows
        .occurrences
        .iter()
        .any(|occurrence| named(occurrence.id.as_str()) != if owner_id.is_some() { 2 } else { 1 })
    {
        return;
    }
    model.ir.model.occurrences.clear();
    if let Some(owner_id) = owner_id {
        if let Some(root) = model
            .ir
            .model
            .product_definitions
            .iter_mut()
            .find(|d| d.id == owner_id)
        {
            root.occurrences.clear();
        }
    }
    let names: std::collections::BTreeMap<String, String> = model
        .ir
        .model
        .product_definitions
        .iter()
        .filter_map(|definition| {
            let [body] = definition.bodies.as_slice() else {
                return None;
            };
            let name = definition
                .label
                .as_ref()
                .or(definition.source_name.as_ref())
                .filter(|name| !name.trim().is_empty())?;
            Some((body.as_str().to_owned(), name.clone()))
        })
        .collect();
    for body in &mut model.ir.geometry.bodies {
        if let Some(name) = names.get(body.id.as_str()) {
            body.name = Some(name.clone());
        }
    }
}
/// The creator at `ordinal` made the only part of the final rollback state. The rollback
/// ids are stable, so a derived feature cannot have supplied that part.
fn creator_made_final_body(
    ordinal: usize,
    final_state: usize,
    inputs: &topology::Inputs<'_>,
) -> bool {
    let (Ok(before), Ok(after), Ok(last)) = (
        inputs.parts(ordinal),
        inputs.parts(ordinal + 1),
        inputs.parts(final_state),
    ) else {
        return false;
    };
    let mut made = after.keys().filter(|id| !before.contains_key(*id));
    match (made.next(), made.next(), last.len()) {
        (Some(id), None, 1) => last.contains_key(id),
        _ => false,
    }
}

pub(super) fn part_bodies(
    creators: &[usize],
    inputs: &topology::Inputs<'_>,
    model: &Model,
    final_state: usize,
) -> std::collections::BTreeMap<usize, Vec<cadmpeg_ir::ids::BodyId>> {
    let mut named: std::collections::BTreeMap<&str, Vec<&cadmpeg_ir::ids::BodyId>> =
        std::collections::BTreeMap::new();
    for body in &model.ir.geometry.bodies {
        if let Some(name) = body.name.as_deref() {
            named.entry(name).or_default().push(&body.id);
        }
    }
    let last = inputs.parts(final_state).ok();
    let mut claims = Vec::new();
    for &ordinal in creators {
        let (Ok(before), Ok(after)) = (inputs.parts(ordinal), inputs.parts(ordinal + 1)) else {
            continue;
        };
        for (native, name) in after.iter().filter(|(id, _)| !before.contains_key(*id)) {
            let evidence = last
                .as_ref()
                .and_then(|parts| parts.get(native).map(|name| (name, parts)));
            let (name, state) = evidence.unwrap_or((name, &after));
            let Some(name) = name else { continue };
            if state.values().filter(|n| n.as_ref() == Some(name)).count() != 1 {
                continue;
            }
            if let Some([body]) = named.get(name.as_str()).map(Vec::as_slice) {
                claims.push((ordinal, *body, evidence.is_some()));
            }
        }
    }
    let mut bound = std::collections::BTreeMap::<usize, Vec<_>>::new();
    for &(ordinal, body, by_id) in &claims {
        let preferred = claims
            .iter()
            .any(|(_, candidate, proven)| candidate == &body && *proven);
        if by_id != preferred
            || claims
                .iter()
                .filter(|(_, candidate, proven)| candidate == &body && *proven == preferred)
                .count()
                != 1
        {
            continue;
        }
        bound.entry(ordinal).or_default().push(body.clone());
    }
    bound
}

fn boolean_field(row: &Value, key: &str) -> Mapping<bool> {
    match row.get(key) {
        None => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(format!("{key} must be Boolean")),
    }
}
/// The stored rollback bar: the IDs of the features at and after the bar,
/// in timeline order. Empty states the bar after the last feature.
#[derive(Debug, Default)]
pub(super) struct RollbackBar(pub(super) Vec<String>);

/// Reads `rollbackIndex`, the count of features before the rollback bar.
fn rollback_bar(
    response: &Value,
    features: &[Value],
    report: &mut Report,
    path: &str,
) -> RollbackBar {
    let Some(index) = response.get("rollbackIndex") else {
        if features.is_empty() {
            return RollbackBar::default();
        }
        report.push_coded(
            path,
            OnshapeLossCode::RollbackUnread,
            "rollbackIndex is absent; stated the rollback bar after the last feature",
        );
        return RollbackBar::default();
    };
    let Some(rest) = index
        .as_u64()
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| features.get(index..))
    else {
        report.push_coded(
            path,
            OnshapeLossCode::RollbackUnread,
            format!(
                "rollbackIndex {index} is not a position in the {} features; stated the rollback bar after the last feature",
                features.len()
            ),
        );
        return RollbackBar::default();
    };
    RollbackBar(
        rest.iter()
            .filter_map(|feature| feature.get("featureId").and_then(Value::as_str))
            .map(str::to_owned)
            .collect(),
    )
}

fn suppression(feature: &Value) -> Mapping<bool> {
    Ok(boolean_field(feature, "suppressed")? | boolean_field(feature, "parentSuppressed")?)
}
/// Whether `feature` holds a `suppressed` or `parentSuppressed` key.
pub(super) fn suppression_stated(feature: &Value) -> bool {
    ["suppressed", "parentSuppressed"]
        .iter()
        .any(|key| feature.get(key).is_some())
}
fn reserve_history<T>(rows: &mut Vec<T>, count: usize) -> Result<(), Error> {
    rows.try_reserve(count)
        .map_err(|_| Error::Decode("Onshape history allocation failed".into()))
}
fn admit_history(ctx: &DecodeContext<'_>, feature: &Value) -> Result<(), Error> {
    let count = |key| optional_rows(feature, key).map_or(0, <[Value]>::len);
    let entities = count("entities");
    let parameters = count("parameters");
    let mut generated_entities = entities;
    let mut generated_constraints = 0usize;
    let mut generated_parameters = parameters;
    let add = |left: usize, right: usize| {
        left.checked_add(right)
            .ok_or_else(|| Error::Decode("history count overflow".into()))
    };
    for constraint in optional_rows(feature, "constraints").unwrap_or(&[]) {
        if let Ok(output) = sketch::constraint_output(constraint) {
            generated_entities = add(generated_entities, output.entities)?;
            generated_constraints = add(generated_constraints, output.constraints)?;
            generated_parameters = add(generated_parameters, output.parameters)?;
        }
    }
    let total = add(
        add(
            add(generated_entities, generated_constraints)?,
            generated_parameters,
        )?,
        2,
    )?;
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(total),
        "Onshape history admission",
    )?;
    Ok(())
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    step_decoder: crate::StepDecoder,
    report: &mut Report,
) -> Result<Model, Error> {
    let mut bundle = Bundle::open(ctx, root)?;
    report.notes.append(&mut bundle.losses);
    report.parts.append(&mut bundle.given_up);
    let manifest = bundle.json("manifest.json")?;
    crate::dialect::validate(manifest)?;
    report.schema = manifest["schema"].as_str().map(str::to_owned);
    match manifest.get("consistent") {
        Some(Value::Bool(false)) => report.push_coded(
            "manifest.json",
            OnshapeLossCode::RecordMalformed,
            "bundle consistency is false; each response is admitted against the pin of its owning manifest",
        ),
        Some(Value::Bool(true)) | None => {}
        Some(_) => {
            return Err(Error::Decode(
                "Onshape bundle consistency flag must be true or false".into(),
            ))
        }
    }
    if ctx.container_only() {
        let mut model = Model::from_decoded(empty(ctx, root));
        report.commit_parts(ctx, &mut model.ir, &mut model.source_fidelity)?;
        return Ok(model);
    }
    let document = manifest.get("document").unwrap_or(&Value::Null);
    let mid = text(document, "microversion").map_err(Error::Decode)?;
    let mid = mid.to_owned();
    for key in ["sourceMicroversion", "microversionId"] {
        microversion(manifest, key, &mid).map_err(Error::Decode)?;
    }
    bundle.admit_microversions(ctx, &mid, report)?;
    bundle.admit_topology(ctx, report)?;
    bundle.apply_solved_sketches(report);
    let manifest = bundle.json("manifest.json")?;
    let elements = rows(manifest, "elements").map_err(Error::Decode)?;
    let studio = studio_root(manifest, elements)?;
    let mut model = if studio.is_some() {
        let mut session = Session {
            ctx,
            bundle: &bundle,
            root,
            step_decoder,
            studios: std::collections::BTreeMap::new(),
        };
        read_studio(&mut session, manifest, "", 0, report)?
    } else {
        assembly::read(ctx, step_decoder, report, &bundle, &mid, manifest)?
    };
    report
        .notes
        .extend(bundle.retain_assets(ctx, &mut model.ir)?);
    report.commit_parts(ctx, &mut model.ir, &mut model.source_fidelity)?;
    let element = studio.or_else(|| assembly::root_element(manifest, elements));
    let document = root_document(manifest, element);
    if let Some(root) = model.ir.state_root_definition(
        ctx,
        cadmpeg_ir::ids::ProductDefinitionId::compose(
            &cadmpeg_ir::identity_namespace!("onshape", "model", "product"),
            cadmpeg_ir::identity_key!("root"),
        ),
        document.clone(),
    )? {
        if let cadmpeg_ir::products::Storage::File {
            document: stated, ..
        } = &mut root.storage
        {
            *stated = document;
        }
    }
    Ok(model)
}

/// The shared state of one decode across a host studio and its referenced studios.
struct Session<'s, 'a> {
    ctx: &'s DecodeContext<'a>,
    bundle: &'s Bundle<'a>,
    root: View<'a>,
    step_decoder: crate::StepDecoder,
    /// The read of each referenced studio by its member folder. A studio that several
    /// derived features name is read once.
    studios: std::collections::BTreeMap<String, Result<std::rc::Rc<Model>, String>>,
}

/// The identities the bundle records about its own document: its id, the
/// version it captures (its microversion where it captures a workspace), and
/// the root element.
fn root_document(
    manifest: &Value,
    element: Option<&str>,
) -> cadmpeg_ir::products::ExternalDocument {
    use cadmpeg_core::text::NonBlankString;
    let field = |pointer: &str| manifest.pointer(pointer).and_then(Value::as_str);
    let version = if field("/document/workspace_or_version") == Some("v") {
        field("/document/wvid")
    } else {
        field("/document/microversion")
    };
    cadmpeg_ir::products::ExternalDocument {
        document_id: field("/document/id").and_then(NonBlankString::new),
        version: version.and_then(NonBlankString::new),
        object: element.and_then(NonBlankString::new),
        ..Default::default()
    }
}

/// The Part Studio element a manifest selects, or `None` when the manifest does not
/// describe a Part Studio bundle. A manifest of several Part Studios names its own
/// Part Studio in `root_element`.
fn studio_root<'v>(manifest: &'v Value, elements: &'v [Value]) -> Result<Option<&'v str>, Error> {
    if elements.is_empty()
        || elements
            .iter()
            .any(|e| e.get("type").and_then(Value::as_str) != Some("PARTSTUDIO"))
    {
        return Ok(None);
    }
    let selected = match manifest.get("root_element") {
        None if elements.len() > 1 => return Ok(None),
        None => None,
        Some(value) => match value.as_str().filter(|root| !root.is_empty()) {
            Some(root) => Some(root),
            None => return Ok(None),
        },
    };
    let mut ids = std::collections::BTreeSet::new();
    for element in elements {
        if !ids.insert(text(element, "id").map_err(Error::Decode)?) {
            return Err(Error::Decode(
                "Onshape element ids repeat; fetch a new bundle".into(),
            ));
        }
    }
    let Some(element) = elements
        .iter()
        .find(|e| selected.is_none_or(|root| e.get("id").and_then(Value::as_str) == Some(root)))
    else {
        return Ok(None);
    };
    text(element, "id").map(Some).map_err(Error::Decode)
}

/// Read one studio of a bundle. `folder` is the member folder of its manifest and
/// `depth` counts the derived references above it.
fn read_studio<'s>(
    session: &mut Session<'s, '_>,
    manifest: &'s Value,
    folder: &str,
    depth: usize,
    report: &mut Report,
) -> Result<Model, Error> {
    let document = manifest.get("document").unwrap_or(&Value::Null);
    let mid = text(document, "microversion").map_err(Error::Decode)?;
    let elements = rows(manifest, "elements").map_err(Error::Decode)?;
    let eid = studio_root(manifest, elements)?.ok_or_else(|| {
        Error::Decode(
            "the Onshape manifest selects no Part Studio; fetch a bundle whose root is a Part Studio"
                .into(),
        )
    })?;
    studio_in(session, mid, eid, folder, depth, report)
}

fn studio(
    session: &mut Session<'_, '_>,
    report: &mut Report,
    mid: &str,
    eid: &str,
) -> Result<Model, Error> {
    studio_in(session, mid, eid, "", 0, report)
}

fn studio_in(
    session: &mut Session<'_, '_>,
    mid: &str,
    eid: &str,
    folder: &str,
    depth: usize,
    report: &mut Report,
) -> Result<Model, Error> {
    let (ctx, bundle, root, step_decoder) = (
        session.ctx,
        session.bundle,
        session.root,
        session.step_decoder,
    );
    if !eid.starts_with("external/")
        && !eid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(Error::Decode(
            "Onshape element id cannot name a bundle folder; fetch a new bundle".into(),
        ));
    }
    let prefix = if eid.starts_with("external/") {
        eid.to_owned()
    } else {
        format!("{folder}partstudios/{eid}")
    };
    let history_path = format!("{prefix}/features.json");
    let (features, bar) = match bundle.json(&history_path) {
        Ok(response) => match rows(response, "features") {
            Ok(features) => (
                features,
                rollback_bar(response, features, report, &history_path),
            ),
            Err(reason) => {
                let cause = if response.get("features").and_then(Value::as_array).is_some() {
                    Cause::Undecoded
                } else {
                    Cause::Unreadable
                };
                report.give_up(
                    ctx,
                    bundle,
                    &history_path,
                    (cause, OnshapeLossCode::HistoryNotSupported),
                    format!("{reason}; feature history is missing"),
                )?;
                (&[][..], RollbackBar::default())
            }
        },
        Err(error) => {
            if !bundle.omitted(&history_path) {
                report.push_coded(
                    &history_path,
                    OnshapeLossCode::HistoryNotSupported,
                    format!("{error}; feature history is missing"),
                );
            }
            (&[][..], RollbackBar::default())
        }
    };
    let inputs = topology::Inputs::new(bundle, &prefix, mid, features, report);
    let step_path = format!("{prefix}/export.step");
    let step = if bundle.contains(&step_path) {
        let source = bundle.view(&step_path)?;
        let decoded = ctx.run_part(|| {
            let _depth = ctx.enter_nested("Onshape STEP member")?;
            step_decoder(ctx, source)
        })?;
        match decoded {
            Ok(mut decoded) => {
                if depth > 0 {
                    let label = assembly::component_label(&step_path);
                    for loss in &mut decoded.body.losses {
                        loss.message.insert_str(0, &label);
                    }
                }
                Some(Model::from_step(
                    decoded,
                    std::str::from_utf8(source.window()).ok().map(str::to_owned),
                ))
            }
            Err(error) if features.is_empty() => return Err(error.into()),
            Err(error) => {
                report.give_up(
                    ctx,
                    bundle,
                    &step_path,
                    (archive::cause_of(&error), OnshapeLossCode::StepUnreadable),
                    format!("{error}; final geometry is missing"),
                )?;
                None
            }
        }
    } else {
        if features.is_empty() {
            return Err(Error::Refused {
                message: "Onshape bundle has no history or final geometry".into(),
                schema: report.schema.clone(),
            });
        }
        if features.iter().any(|feature| {
            suppression(feature) != Ok(true)
                && !matches!(
                    feature.get("featureType").and_then(Value::as_str),
                    Some("newSketch" | "assignVariable")
                )
                && !variables::is_reference(feature)
        }) && !bundle.omitted(&step_path)
        {
            report.push_coded(
                &step_path,
                OnshapeLossCode::StepUnreadable,
                "STEP export is missing; final geometry is missing",
            );
        }
        None
    };
    let mut model = step.unwrap_or_else(|| Model::from_decoded(empty(ctx, root)));
    if model.final_step && model.source_step.is_none() {
        report.push_coded(
            &step_path,
            OnshapeLossCode::StepTextUnavailable,
            "STEP export is not UTF-8 text; decoded the final geometry from its bytes; the source STEP text is unavailable",
        );
    }
    if !model.ir.geometry.bodies.is_empty() {
        part_studio_bodies(&mut model);
    }
    if ctx.depth() == cadmpeg_core::decode::DecodeDepth::Geometry {
        model.body.transfer = cadmpeg_ir::report::decode::DecodeTransfer::at(
            ctx.depth(),
            model.body.transfer.geometry_transferred(),
        );
        if !features.is_empty() {
            model
                .body
                .source_holds(cadmpeg_core::decode::ArenaClass::Design);
        }
        return Ok(model);
    }
    let creators: Vec<usize> = features
        .iter()
        .enumerate()
        .filter(|(_, feature)| {
            matches!(
                feature.get("featureType").and_then(Value::as_str),
                Some("extrude" | "revolve" | "sweep")
            ) && features::value(feature, "operationType") == Some("NEW")
                && suppression(feature) == Ok(false)
        })
        .map(|(ordinal, _)| ordinal)
        .collect();
    let has_derived = features
        .iter()
        .any(|feature| derived::is_derived(feature) && suppression(feature) != Ok(true));
    let single_body = match (creators.as_slice(), model.ir.geometry.bodies.as_slice()) {
        ([ordinal], [body])
            if !has_derived || creator_made_final_body(*ordinal, features.len(), &inputs) =>
        {
            Some(body.id.clone())
        }
        _ => None,
    };
    let parts = model.ir.geometry.bodies.len();
    let part_bodies = if single_body.is_none() && parts > 1 && !creators.is_empty() {
        let bound = part_bodies(&creators, &inputs, &model, features.len());
        let bound_count: usize = bound.values().map(Vec::len).sum();
        if bound_count < parts {
            report.push_coded(
                "part identities",
                OnshapeLossCode::PartNotMatched,
                format!(
                    "{} of {} parts could not be matched by body id or name to the feature that made \
                     them; part identities and colours remain unbound",
                    parts
                        .checked_sub(bound_count)
                        .ok_or_else(|| Error::Decode("part claim count exceeds bodies".into()))?,
                    parts
                ),
            );
        }
        bound
    } else {
        std::collections::BTreeMap::new()
    };
    let mut sources = design::Sources::default();
    let mut seen = std::collections::BTreeMap::<&str, &Value>::new();
    let mut history = history::History::default();
    let studio_manifest = bundle
        .json(&format!("{folder}manifest.json"))
        .cloned()
        .unwrap_or(Value::Null);
    let timeline_vars =
        variables::timeline_defined_names(bundle, &studio_manifest, folder, &prefix, features);
    variables::load_local_table(
        bundle,
        &prefix,
        eid,
        &timeline_vars,
        &mut history,
        &mut sources,
        report,
    );
    let mut assumed_sides = std::collections::BTreeSet::new();
    for (ordinal, feature) in features.iter().enumerate() {
        let mut thin_design = None;
        let mut legacy = None;
        let note_start = report.notes.len();
        let native = match text(feature, "featureId") {
            Ok(native) => match seen.entry(native) {
                std::collections::btree_map::Entry::Vacant(slot) => {
                    slot.insert(feature);
                    native
                }
                std::collections::btree_map::Entry::Occupied(first) if *first.get() == feature => {
                    report.push_coded(
                        native,
                        OnshapeLossCode::RecordMalformed,
                        "a feature repeats an earlier feature with the same id and content; kept the earlier feature",
                    );
                    continue;
                }
                std::collections::btree_map::Entry::Occupied(_) => {
                    report.give_up_as(
                        &format!("{history_path}#/features/{ordinal}"),
                        native,
                        (Cause::Unreadable, OnshapeLossCode::RecordMalformed),
                        "a feature repeats an earlier feature id with different content; omitted the feature",
                    );
                    continue;
                }
            },
            Err(reason) => {
                if feature.get("featureType").and_then(Value::as_str) == Some("assignVariable")
                    && suppression(feature) == Ok(false)
                {
                    if let Some(name) =
                        features::value(feature, "name").filter(|name| !name.trim().is_empty())
                    {
                        history.unresolved.insert(name.to_owned());
                    } else {
                        history.obscure_variables();
                    }
                    sources.unidentified.push((ordinal, feature));
                }
                report.give_up_as(
                    &format!("{history_path}#/features/{ordinal}"),
                    &format!("feature #{ordinal}"),
                    (Cause::Unreadable, OnshapeLossCode::RecordMalformed),
                    format!("{reason}; omitted the feature"),
                );
                continue;
            }
        };
        let feature_id = id("feature", native);
        let name = text(feature, "name").unwrap_or(native);
        let suppressed = suppression(feature);
        let bindings: Vec<_> =
            if feature.get("featureType").and_then(Value::as_str) == Some("assignVariable") {
                optional_rows(feature, "parameters")
                    .unwrap_or(&[])
                    .iter()
                    .filter(|p| p.get("parameterId").and_then(Value::as_str) == Some("name"))
                    .filter_map(|p| p.get("value").and_then(Value::as_str))
                    .collect()
            } else {
                Vec::new()
            };
        admit_history(ctx, feature)?;
        let usage = parameter_usage::ParameterUsage::new(feature);
        let mut staged = history::Staged::default();
        let mut result = None;
        let mut plane = None;
        let mut reference = None;
        let mut dependencies = features::ValidatedDependencies {
            producers: std::collections::BTreeMap::new(),
            identities: design::DependencyIdentities::default(),
        };
        let mut ref_loss: Option<OnshapeLossCode> = None;
        let mut frozen_derived = None;
        let mapped = if let Err(reason) = &suppressed {
            Err(reason.clone().into())
        } else if variables::is_reference(feature) {
            match variables::map_reference(
                variables::ReferenceContext {
                    bundle,
                    manifest: &studio_manifest,
                    folder,
                    prefix: &prefix,
                    feature,
                    feature_native: native,
                    ordinal,
                    suppressed: suppressed == Ok(true),
                    usage: &usage,
                },
                &mut variables::ReferenceState {
                    history: &mut history,
                    staged: &mut staged,
                    ambiguous: &mut sources.ambiguous_variables,
                    report,
                },
            ) {
                Ok(Some(ext)) => {
                    if !sources
                        .external_variable_studios
                        .iter()
                        .any(|known| known.definition == ext.definition)
                    {
                        sources.external_variable_studios.push(ext);
                    }
                    Ok(Operation::Variable)
                }
                Ok(None) => Ok(Operation::Variable),
                Err(err) => {
                    ref_loss = Some(err.code);
                    Err(refusal::Refusal::from(err.reason))
                }
            }
        } else if suppressed == Ok(true) && derived::is_derived(feature) {
            derived::reference(feature)
                .map(|_| Operation::StoredGeometry)
                .map_err(refusal::Refusal::from)
        } else if derived::is_derived(feature) {
            match derived::map(session, feature, ordinal, &inputs, folder, depth, report) {
                Ok(captured) => {
                    reference = Some(captured);
                    Ok(Operation::StoredGeometry)
                }
                Err(derived::Failure::Fatal(error)) => return Err(error),
                Err(derived::Failure::Local(reason)) => Err(reason.into()),
                Err(derived::Failure::MissingStudio(reason)) => {
                    match derived::frozen_insert(feature, ordinal, &inputs) {
                        Ok((snapshot, bodies, namespace)) => {
                            report.push_coded(
                                name,
                                OnshapeLossCode::DerivedLinkSevered,
                                format!("derived source link {namespace} is severed: {reason}; inserted bodies retain the evaluated configuration and placement from the rollback state"),
                            );
                            frozen_derived = Some(snapshot);
                            result = Some(bodies);
                            Ok(Operation::StoredGeometry)
                        }
                        Err(refusal) => Err(format!(
                            "{reason}; its inserted bodies are not retained: {refusal}"
                        )
                        .into()),
                    }
                }
            }
        } else if has_derived
            && feature.get("featureType").and_then(Value::as_str) == Some(derived::BOOLEAN_TYPE)
        {
            derived::boolean(feature, ordinal, &inputs, &history)
        } else {
            features::map(
                feature,
                ordinal,
                &inputs,
                &history,
                &mut staged,
                report,
                &usage,
            )
            .and_then(|operation| {
                dependencies = features::validate_dependencies(
                    feature, &operation, ordinal, &inputs, &history, report, name,
                )?;
                if features::value(feature, "bodyType") == Some("THIN")
                    && feature.get("featureType").and_then(Value::as_str) == Some("extrude")
                {
                    let thin = thin::feature(feature, &history, &inputs, ordinal, &usage)?;
                    if let Some(assumed) = &thin.assumed {
                        assumed_sides.insert(feature_id.clone());
                        report.push_coded(
                            name,
                            OnshapeLossCode::ThinNotSupported,
                            assumed.as_str(),
                        );
                    }
                    thin_design = Some(Box::new(thin));
                    return Ok(Operation::Native);
                }
                Ok(operation)
            })
        };
        if dependencies.producers.is_empty() && dependencies.identities.is_empty() {
            let operation = match feature.get("featureType").and_then(Value::as_str) {
                Some("sweep") if sweep::validate_record(feature).is_ok() => Some(Operation::Sweep),
                Some("shell") if features::shell_record_valid(feature) => Some(Operation::Shell),
                Some("split" | "splitPart") => Some(Operation::Sweep),
                _ => None,
            };
            if let Some(operation) = operation {
                let mut charged = Report::default();
                if let Ok(resolved) = features::validate_dependencies(
                    feature,
                    &operation,
                    ordinal,
                    &inputs,
                    &history,
                    &mut charged,
                    name,
                ) {
                    dependencies = resolved;
                    report.notes.append(&mut charged.notes);
                }
            }
        }
        let assigned_value_read = staged
            .parameters
            .iter()
            .any(|parameter| parameter.is_active_variable() && parameter.value.is_some());
        if dependencies.producers.is_empty() {
            dependencies.producers = features::plane_bounds(feature, &history);
        }
        if mapped.is_ok() {
            plane = staged.commit(&mut history, &inputs);
        }
        let mut read = match (&mapped, thin_design.take()) {
            (Err(_), _) => design::Read::Refused,
            (Ok(_), Some(thin)) => design::Read::Thin(thin),
            (Ok(_), None) => match (plane, feature.get("featureType").and_then(Value::as_str)) {
                (Some(plane), _) => design::Read::Plane(plane),
                (None, Some("assignVariable")) => design::Read::Variable,
                (None, _) if variables::is_reference(feature) => design::Read::Variable,
                (None, _) => design::Read::Stated,
            },
        };
        match mapped {
            Ok(_) => {}
            Err(refusal::Refusal { reason, cause }) => {
                let mut tail = report.notes.split_off(note_start);
                tail.retain(|note| !OnshapeLossCode::SketchPlaneAssumed.matches(note));
                report.notes.extend(tail);
                let region_budget_exhausted = inputs
                    .regions
                    .try_borrow()
                    .is_ok_and(|recovery| recovery.exhausted());
                let code = ref_loss.unwrap_or_else(|| {
                    mapping_loss_code(feature, region_budget_exhausted, suppressed.is_ok(), &cause)
                });
                loss(report, name, &reason, model.final_step, code);
                if design::Source::independently_projected(feature) && suppressed.is_ok() {
                    let note = report.notes.pop();
                    if !matches!(
                        feature.get("featureType").and_then(Value::as_str),
                        Some(
                            "offsetSurface"
                                | "extendSurface"
                                | "fill"
                                | "boundarySurface"
                                | "ruledSurface"
                        )
                    ) {
                        legacy = note.map(|note| design::Legacy {
                            note,
                            reason,
                            cause,
                        });
                    }
                }
            }
        }
        if let Some(snapshot) = frozen_derived {
            read = design::Read::Frozen(snapshot);
        }
        if features::is_custom(feature) && suppressed == Ok(false) {
            if let Ok(snapshot) = inputs.frozen(ordinal + 1) {
                read = design::Read::Frozen(snapshot);
            }
        }
        let assignment =
            feature.get("featureType").and_then(Value::as_str) == Some("assignVariable");
        if suppressed != Ok(true)
            && (matches!(read, design::Read::Refused) || assignment && !assigned_value_read)
        {
            if bindings.is_empty()
                && feature.get("featureType").and_then(Value::as_str) == Some("assignVariable")
            {
                history.obscure_variables();
            }
            for name in &bindings {
                history.unresolved.insert((*name).to_owned());
            }
        }
        if suppressed == Ok(false)
            && matches!(read, design::Read::Variable)
            && (!assignment || assigned_value_read)
        {
            for name in &bindings {
                history.unresolved.remove(*name);
            }
        }
        let mut source =
            design::Source::read(feature_id.clone(), name, feature, ordinal, usage, &history);
        source.legacy = legacy;
        source.dependencies = dependencies.producers;
        source.dependency_identities = dependencies.identities;
        if suppressed.is_ok() && !features::is_custom(feature) {
            if let Err(reason) = source.prepare_quantities(&history) {
                report.push_coded(name, OnshapeLossCode::RecordMalformed, reason);
            }
        }
        if suppressed == Ok(false)
            && matches!(read, design::Read::Stated | design::Read::Plane(_))
            && !matches!(
                feature.get("featureType").and_then(Value::as_str),
                Some("newSketch" | "assignVariable")
            )
            && !variables::is_reference(feature)
        {
            if let Err(reason) =
                features::report_evaluated_variables(feature, &history, &source.parameters, report)
            {
                report.push_coded(name, OnshapeLossCode::RecordMalformed, reason);
            }
        }
        if let Some(captured) = reference {
            result = Some(
                captured
                    .bodies
                    .iter()
                    .map(|body| body.host_native.clone())
                    .collect(),
            );
            source.derived = Some(captured);
        }
        // Historical bodies can be consumed by a later Boolean and absent from final STEP.
        // Keep their proven rollback identities; names without a current body are lost.
        if has_derived
            && creators.contains(&ordinal)
            && matches!(read, design::Read::Stated)
            && matches!(
                feature.get("featureType").and_then(Value::as_str),
                Some("extrude" | "revolve")
            )
        {
            if let (Ok(before), Ok(after)) = (inputs.parts(ordinal), inputs.parts(ordinal + 1)) {
                let made: Vec<_> = after
                    .iter()
                    .filter(|(key, _)| !before.contains_key(*key))
                    .collect();
                if let [(native, Some(part_name))] = made.as_slice() {
                    let body = id("body", native);
                    if single_body.is_none()
                        && !part_bodies.contains_key(&ordinal)
                        && !inputs
                            .parts(features.len())
                            .is_ok_and(|final_parts| final_parts.contains_key(*native))
                    {
                        report.push_coded(name, OnshapeLossCode::HistoricalPartName, format!("intermediate body {body} has name {part_name:?}, but no current body is matched to it"));
                    }
                    result = Some(vec![body.clone()]);
                }
            }
        }
        source.outputs = single_body
            .iter()
            .chain(part_bodies.get(&ordinal).into_iter().flatten())
            .filter(|_| suppressed == Ok(false))
            .filter(|_| {
                features::value(feature, "operationType") == Some("NEW")
                    && matches!(
                        feature.get("featureType").and_then(Value::as_str),
                        Some("extrude" | "revolve" | "sweep")
                    )
            })
            .cloned()
            .collect();
        // A source with neither key does not state suppression (§5.10).
        if let (Ok(suppressed), true) = (suppressed, suppression_stated(feature)) {
            source.suppressed = Some(suppressed);
        }
        history
            .results
            .extend(result.map(|bodies| history::ResultBodies {
                feature: feature_id.clone(),
                bodies,
            }));
        history.features.insert(feature_id, plane);
        source.read = read;
        sources.features.push(source);
    }
    project_design(
        ctx,
        &mut model.ir,
        report,
        &bar,
        &sources,
        &history,
        &inputs,
    )?;
    report
        .notes
        .extend(inputs.sampling_report.into_inner().notes);
    annotate(&mut model, features, &history, &assumed_sides)?;
    if !model.ir.design.features.is_empty() {
        retain_derived_studios(ctx, &mut model, &sources)?;
    }
    if depth > 0 {
        model.ir.finalize();
    }
    Ok(model)
}

fn retain_derived_studios(
    ctx: &DecodeContext<'_>,
    model: &mut Model,
    sources: &design::Sources<'_>,
) -> Result<(), Error> {
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::products::{ExternalDocument, Storage};
    let mut existing_definitions: std::collections::BTreeSet<_> = model
        .ir
        .model
        .product_definitions
        .iter()
        .map(|definition| definition.id.clone())
        .collect();
    for source in &sources.features {
        let Some(captured) = &source.derived else {
            continue;
        };
        if !existing_definitions.insert(captured.definition.clone()) {
            continue;
        }
        let studio = &captured.studio;
        let mut part = assembly::Rehome::for_definition(&studio.ir, &captured.definition)?.apply(
            ctx,
            Decoded {
                ir: studio.ir.clone(),
                body: studio.body.clone(),
                source_fidelity: studio.source_fidelity.clone(),
            },
        )?;
        assembly::strip_existing_components(&mut part, &existing_definitions);
        for definition in &mut part.ir.model.product_definitions {
            if definition.id == captured.definition {
                let source_meta = part
                    .ir
                    .source
                    .clone()
                    .or_else(|| model.ir.source.clone())
                    .ok_or_else(|| {
                        Error::Decode(
                            "derived Part Studio has no decoded STEP source metadata".to_owned(),
                        )
                    })?;
                definition.storage = Storage::File {
                    document: ExternalDocument {
                        path: NonBlankString::new(captured.step_path.clone()),
                        document_id: NonBlankString::new(captured.document_id.clone()),
                        version: NonBlankString::new(captured.version_id.clone()),
                        object: NonBlankString::new(captured.element_id.clone()),
                        ..ExternalDocument::default()
                    },
                    source: Some(source_meta),
                };
            }
        }
        existing_definitions.extend(
            part.ir
                .model
                .product_definitions
                .iter()
                .map(|definition| definition.id.clone()),
        );
        model.append_component(part, Some(&captured.definition))?;
    }
    Ok(())
}

/// Project the design layer of the Part Studio `ir` as one part. A thin
/// extrude whose design feature the projection refuses keeps its family, and
/// its note names the refusal.
fn project_design<'a>(
    ctx: &DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    report: &mut Report,
    bar: &RollbackBar,
    sources: &design::Sources<'a>,
    history: &history::History,
    inputs: &topology::Inputs<'a>,
) -> Result<(), Error> {
    let mut refused = Vec::new();
    cadmpeg_ir::design::projection::project_layer(
        ctx,
        "Onshape",
        ir,
        &mut report.notes,
        |ir, notes| {
            refused = design::project(ctx, ir, notes, bar, sources, history, inputs)?;
            Ok(())
        },
    )?;
    let stated = !ir.design.features.is_empty();
    for source in &sources.features {
        if !matches!(source.read, design::Read::Thin(_)) {
            continue;
        }
        let reason = if stated {
            refused
                .iter()
                .find(|(id, _)| *id == source.id)
                .map(|(_, reason)| reason.as_str())
        } else {
            Some("the design layer is not stated")
        };
        if let Some(reason) = reason {
            report.push_coded(
                &source.name,
                OnshapeLossCode::ThinNotSupported,
                format!("{reason}; thin construction is not fully stated in design"),
            );
        }
    }
    Ok(())
}

#[derive(Debug)]
pub(super) struct Model {
    pub(super) ir: cadmpeg_ir::CadIr,
    pub(super) body: cadmpeg_ir::codec::DecodeBody,
    pub(super) source_fidelity: cadmpeg_ir::SourceFidelity,
    /// The text of the decoded STEP export, where it is UTF-8.
    pub(super) source_step: Option<String>,
    /// Whether the final geometry comes from a decoded STEP export.
    pub(super) final_step: bool,
}

#[derive(Default)]
pub(super) struct Report {
    pub(super) notes: Vec<cadmpeg_ir::report::loss::LossNote>,
    /// The members the decode gives up, in the order it gives them up.
    pub(super) parts: Vec<GivenUpPart>,
    /// The manifest's schema string, as stored.
    pub(super) schema: Option<String>,
}
impl Report {
    fn push_coded(&mut self, subject: &str, code: OnshapeLossCode, detail: impl Into<String>) {
        self.notes
            .push(code.note(format!("{}; subject: {subject}", detail.into())));
    }
    /// Gives up `record`, a member path of `bundle`, for `cause` as the
    /// coded note states, as a part over its stored bytes. The member stays
    /// an asset.
    fn give_up(
        &mut self,
        ctx: &DecodeContext<'_>,
        bundle: &Bundle<'_>,
        record: &str,
        (cause, code): (Cause, OnshapeLossCode),
        detail: impl Into<String>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let note = code.note(format!("{}; subject: {record}", detail.into()));
        let why = format!("{}: {}", note.code, note.message);
        bundle.give_up_member(
            ctx,
            record,
            (cause, why),
            true,
            &mut self.notes,
            &mut self.parts,
        )
    }
    /// Commits the given-up members to `ir` and `fidelity`, and pushes
    /// their give-up losses.
    fn commit_parts(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut cadmpeg_ir::CadIr,
        fidelity: &mut cadmpeg_ir::SourceFidelity,
    ) -> Result<(), cadmpeg_core::CodecError> {
        for part in std::mem::take(&mut self.parts) {
            self.notes.push(part.commit(ctx, ir, fidelity)?);
        }
        Ok(())
    }
    /// Gives up `record`, the source address of `subject`, for `cause` as
    /// the coded note states.
    fn give_up_as(
        &mut self,
        record: &str,
        subject: &str,
        (cause, code): (Cause, OnshapeLossCode),
        detail: impl Into<String>,
    ) {
        let note = code.note(format!("{}; subject: {subject}", detail.into()));
        self.notes.push(record_given_up(
            archive::source_record(record),
            cause,
            &note,
        ));
    }
}
fn empty(ctx: &DecodeContext<'_>, root: View<'_>) -> Decoded {
    Decoded {
        ir: cadmpeg_ir::CadIr::empty(),
        body: cadmpeg_ir::codec::DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
            ctx.depth(),
            false,
        )),
        source_fidelity: cadmpeg_ir::SourceFidelity::for_root(root),
    }
}

impl Model {
    /// A model with no STEP geometry.
    pub(super) fn from_decoded(decoded: Decoded) -> Self {
        Self {
            ir: decoded.ir,
            body: decoded.body,
            source_fidelity: decoded.source_fidelity,
            source_step: None,
            final_step: false,
        }
    }
    /// A model of a decoded STEP export with its source text.
    pub(super) fn from_step(decoded: Decoded, source_step: Option<String>) -> Self {
        Self {
            source_step,
            final_step: true,
            ..Self::from_decoded(decoded)
        }
    }
    /// Moves the decode of a component, whose `File` definition is `file`,
    /// into this model.
    pub(super) fn append_component(
        &mut self,
        component: Decoded,
        file: Option<&cadmpeg_ir::ids::ProductDefinitionId>,
    ) -> Result<(), Error> {
        let mut body = component.append_to(&mut self.ir, &mut self.source_fidelity, file)?;
        self.body.losses.append(&mut body.losses);
        self.body.notes.append(&mut body.notes);
        let ledger = &mut self.body.transfer_ledger.entries;
        ledger.append(&mut body.transfer_ledger.entries);
        Ok(())
    }
    pub(super) fn into_decoded(self) -> Decoded {
        Decoded {
            ir: self.ir,
            body: self.body,
            source_fidelity: self.source_fidelity,
        }
    }
}

/// States the exactness of the decoded records. A thin design feature in
/// `assumed_sides` takes its wall side from an unresolved convention.
fn annotate(
    model: &mut Model,
    features: &[Value],
    history: &history::History,
    assumed_sides: &std::collections::BTreeSet<String>,
) -> Result<(), Error> {
    use cadmpeg_ir::annotations::AnnotationBuilder;
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
    use cadmpeg_ir::Exactness;
    let mut annotations =
        AnnotationBuilder::resume(std::mem::take(&mut model.source_fidelity.annotations));
    for entity in &model.ir.design.sketch_entities {
        if !matches!(
            entity.definition,
            EntityDefinition::Free(PlanarCurve::Point(_))
        ) {
            annotations
                .field_exactness(&entity.id, "definition", Exactness::Derived)
                .map_err(cadmpeg_core::CodecError::from)?;
        }
    }
    let evaluated: std::collections::BTreeSet<_> = history
        .parameters
        .iter()
        .filter(|parameter| parameter.evaluated())
        .map(|parameter| &parameter.id)
        .collect();
    for parameter in &model.ir.design.parameters {
        if evaluated.contains(&parameter.id) {
            let value = parameter.value.is_some().then_some("value");
            for field in value.into_iter().chain(["kind"]) {
                annotations
                    .field_exactness(&parameter.id, field, Exactness::Derived)
                    .map_err(cadmpeg_core::CodecError::from)?;
            }
        }
    }
    for feature in &model.ir.design.features {
        if history.features.contains_key(feature.id.as_str()) {
            annotations
                .field_exactness(&feature.id, "definition", Exactness::Derived)
                .map_err(cadmpeg_core::CodecError::from)?;
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for source in features {
        let Ok(native) = text(source, "featureId") else {
            continue;
        };
        let feature_id = id("feature", native);
        if !seen.insert(native) || !history.features.contains_key(&feature_id) {
            continue;
        }
        let sketches = &model.ir.design.sketches;
        if let Some(sketch) = sketches
            .iter()
            .find(|sketch| sketch.owner.as_str() == feature_id)
        {
            let queries = features::queries(source, "sketchPlane").unwrap_or(&[]);
            let inferred = queries.iter().all(|q| {
                q.get("deterministicIds")
                    .and_then(Value::as_array)
                    .is_none_or(Vec::is_empty)
                    && q.get("queryString")
                        .and_then(Value::as_str)
                        .is_none_or(|text| {
                            !text.contains("qCompressed(")
                                || query::resolved(q).is_ok_and(|v| v["queryType"] == "DUMMY")
                        })
            });
            annotations
                .field_exactness(
                    &sketch.id,
                    "plane",
                    if inferred {
                        Exactness::Inferred
                    } else {
                        Exactness::Derived
                    },
                )
                .map_err(cadmpeg_core::CodecError::from)?;
        }
    }
    for feature in &model.ir.design.features {
        if assumed_sides.contains(feature.id.as_str()) {
            annotations
                .field_exactness(&feature.id, thin::SIDE, Exactness::Inferred)
                .map_err(cadmpeg_core::CodecError::from)?;
        }
        if let cadmpeg_ir::design::feature::FeatureOperation::Sweep(sweep) =
            &feature.definition.operation
        {
            if sweep.controls.scaling.is_some() {
                annotations
                    .field_exactness(
                        &feature.id,
                        "definition.operation.value.controls.scaling",
                        Exactness::Inferred,
                    )
                    .map_err(cadmpeg_core::CodecError::from)?;
            }
        }
        if let cadmpeg_ir::design::feature::FeatureOperation::Chamfer(chamfer) =
            &feature.definition.operation
        {
            use cadmpeg_ir::design::ops::dressup::ChamferSize;
            for (index, set) in chamfer
                .sets
                .iter()
                .enumerate()
                .filter(|(_, set)| set.reference.is_none())
            {
                let side = match set.size {
                    Some(ChamferSize::Distances { .. }) => "first",
                    Some(ChamferSize::DistanceAngle { .. }) => "distance",
                    _ => continue,
                };
                annotations
                    .field_exactness(
                        &feature.id,
                        format!("definition.operation.value.sets.{index}.size.value.{side}"),
                        Exactness::Inferred,
                    )
                    .map_err(cadmpeg_core::CodecError::from)?;
            }
        }
    }
    model.source_fidelity.annotations = annotations.build();
    Ok(())
}

#[cfg(test)]
mod tests;
