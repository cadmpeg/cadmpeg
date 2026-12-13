// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg query assembly`: occurrence paths, or a bill of materials.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use anyhow::{Context, Result};
use cadmpeg_ir::design::edit::ConfiguredOccurrence;
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::design::refs::ConfigurationRef;
use cadmpeg_ir::design::selection::{OccurrencePath, StepRef};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{NestedOverride, Occurrence};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, Storage};
use cadmpeg_registry::InputCatalog;
use clap::Args;

use super::semantic::{
    self, cells, count_json, count_text, definition_label, edit, json_text, object,
    resolve_configuration, yes_no, Table,
};
use crate::application::refusal::ApplicationError;

const INSTANCE_HEADER: &[&str] = &[
    "path",
    "occurrence_id",
    "parent",
    "prototype",
    "prototype_name",
    "external_doc",
    "suppressed",
    "visible",
    "transform_kind",
];

const BOM_HEADER: &[&str] = &[
    "prototype",
    "prototype_name",
    "external_doc",
    "count",
    "active_count",
];

/// Matches the epsilon of [`Transform::is_proper_rigid`].
const SIMILARITY_EPSILON: f64 = 1.0e-9;

/// Arguments for `query assembly`.
#[derive(Debug, Args)]
pub(crate) struct AssemblyArgs {
    /// CADIR document, native CAD file, or `-` for CADIR JSON on standard input.
    #[arg(value_name = "FILE")]
    file: PathBuf,
    /// Print the query envelope instead of the table.
    #[arg(long)]
    json: bool,
    /// Configuration: exact id, unique name, or unique id suffix.
    ///
    /// The configuration applies to occurrences whose owner scope holds it.
    /// Other scopes keep their active configuration.
    #[arg(long, value_name = "ID")]
    config: Option<String>,
    /// Print one row per prototype instead of one row per occurrence.
    #[arg(long)]
    bom: bool,
    /// Native decode selection.
    #[command(flatten)]
    decode: super::load::QueryDecodeArgs,
}

/// Runs `query assembly`.
pub(super) fn run(inputs: &InputCatalog, args: &AssemblyArgs) -> Result<(), ApplicationError> {
    let ir = semantic::load_design(inputs, &args.file, &args.decode, "assembly")?;
    render(&ir, args).map_err(ApplicationError::from)
}

fn render(ir: &CadIr, args: &AssemblyArgs) -> Result<()> {
    let requested = match args.config.as_deref() {
        Some(request) => Some(resolve_configuration(ir, request, None)?),
        None => None,
    };
    let instances = walk(ir, requested)?;
    let table = if args.bom {
        bom_table(&instances)?
    } else {
        instance_table(&instances)
    };
    semantic::emit(args.json, &table)
}

struct Instance {
    path: String,
    occurrence_id: String,
    parent: String,
    prototype: String,
    prototype_name: String,
    external_doc: String,
    suppressed: String,
    visible: String,
    transform_kind: String,
}

struct Walk<'a> {
    ir: &'a CadIr,
    requested: Option<ConfigurationId>,
    rows: Vec<Instance>,
    states: StateCache,
}

fn walk(ir: &CadIr, requested: Option<ConfigurationId>) -> Result<Vec<Instance>> {
    let mut states = StateCache::default();
    let roots = roots(ir, requested.as_ref(), &mut states)?;
    let mut walk = Walk {
        ir,
        requested,
        rows: Vec::new(),
        states,
    };
    let mut seen = BTreeSet::new();
    for root in roots {
        walk.definition(&root, &root, &[], &mut seen)?;
    }
    Ok(walk.rows)
}

fn roots(
    ir: &CadIr,
    requested: Option<&ConfigurationId>,
    states: &mut StateCache,
) -> Result<Vec<ProductDefinitionId>> {
    let mut used = BTreeSet::new();
    for occurrence in &ir.model.occurrences {
        used.insert(occurrence.prototype.clone());
    }
    for configuration in &ir.design.configurations {
        for entry in configuration.overrides.occurrences.values() {
            if let Some(prototype) = &entry.prototype {
                used.insert(prototype.clone());
            }
        }
    }
    for arrangement in &ir.design.arrangements {
        for entry in arrangement.overrides.occurrences.values() {
            if let Some(prototype) = &entry.prototype {
                used.insert(prototype.clone());
            }
        }
    }
    for scope in &ir.design.scopes {
        let Some(configuration) = scope_configuration(ir, &scope.definition, requested) else {
            continue;
        };
        let resolved = ir
            .configured_occurrence_states(&scope.definition, &configuration)
            .map_err(edit)?;
        for state in resolved.values() {
            used.insert(state.prototype.clone());
        }
        states.insert(scope.definition.clone(), configuration, resolved);
    }
    let used: BTreeSet<&ProductDefinitionId> = used.iter().collect();
    let mut ids: Vec<_> = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| !used.contains(&definition.id))
        .map(|definition| definition.id.clone())
        .collect();
    ids.sort();
    if !ids.is_empty() {
        return Ok(ids);
    }
    let mut owners: Vec<_> = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| !definition.occurrences.is_empty())
        .map(|definition| definition.id.clone())
        .collect();
    owners.sort();
    owners.truncate(1);
    Ok(owners)
}

impl Walk<'_> {
    fn definition(
        &mut self,
        id: &ProductDefinitionId,
        root: &ProductDefinitionId,
        ancestors: &[OccurrenceId],
        seen: &mut BTreeSet<ProductDefinitionId>,
    ) -> Result<()> {
        if !seen.insert(id.clone()) {
            return Ok(());
        }
        let listed = self
            .ir
            .model
            .product_definitions
            .iter()
            .find(|definition| &definition.id == id)
            .map(|definition| definition.occurrences.clone())
            .unwrap_or_default();
        for occurrence_id in listed {
            let prototype = self.visit(root, ancestors, &occurrence_id)?;
            let mut path = ancestors.to_vec();
            path.push(occurrence_id);
            self.definition(&prototype, root, &path, seen)?;
        }
        seen.remove(id);
        Ok(())
    }

    fn visit(
        &mut self,
        root: &ProductDefinitionId,
        ancestors: &[OccurrenceId],
        occurrence_id: &OccurrenceId,
    ) -> Result<ProductDefinitionId> {
        let record = self
            .ir
            .model
            .occurrences
            .iter()
            .find(|occurrence| &occurrence.id == occurrence_id)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "occurrence {} is not in the document",
                    occurrence_id.as_str()
                )
            })?;
        let mut path = ancestors.to_vec();
        path.push(record.id.clone());
        let resolved = resolve_instance(
            self.ir,
            root,
            &path,
            self.requested.as_ref(),
            &mut self.states,
        )?;
        let (prototype_name, external_doc) = prototype_fields(self.ir, &resolved.prototype);
        let parent = ancestors
            .last()
            .map(|id| id.as_str().to_owned())
            .unwrap_or_default();
        let prototype = resolved.prototype.clone();
        self.rows.push(Instance {
            path: path
                .iter()
                .map(OccurrenceId::as_str)
                .collect::<Vec<_>>()
                .join("/"),
            occurrence_id: record.id.as_str().to_owned(),
            parent,
            prototype: prototype.as_str().to_owned(),
            prototype_name,
            external_doc,
            suppressed: yes_no(resolved.suppressed).to_owned(),
            visible: yes_no(resolved.visible).to_owned(),
            transform_kind: transform_kind(resolved.transform),
        });
        Ok(prototype)
    }
}

#[derive(Default)]
struct StateCache {
    by_scope: BTreeMap<
        (ProductDefinitionId, ConfigurationId),
        BTreeMap<OccurrenceId, ConfiguredOccurrence>,
    >,
}

impl StateCache {
    fn insert(
        &mut self,
        scope: ProductDefinitionId,
        configuration: ConfigurationId,
        states: BTreeMap<OccurrenceId, ConfiguredOccurrence>,
    ) {
        self.by_scope.insert((scope, configuration), states);
    }

    fn occurrence(
        &mut self,
        ir: &CadIr,
        scope: &ProductDefinitionId,
        configuration: &ConfigurationId,
        id: &OccurrenceId,
    ) -> Result<Option<ConfiguredOccurrence>> {
        let key = (scope.clone(), configuration.clone());
        if !self.by_scope.contains_key(&key) {
            let resolved = ir
                .configured_occurrence_states(scope, configuration)
                .map_err(edit)?;
            self.by_scope.insert(key.clone(), resolved);
        }
        Ok(self
            .by_scope
            .get(&key)
            .and_then(|states| states.get(id))
            .cloned())
    }
}

struct Resolved {
    prototype: ProductDefinitionId,
    suppressed: bool,
    visible: bool,
    transform: Option<Transform>,
}

struct Step {
    prototype: ProductDefinitionId,
    suppressed: Option<bool>,
    visible: Option<bool>,
    transform: Option<Transform>,
    nested: Vec<NestedOverride>,
    applied: Option<ConfigurationId>,
    selects: Option<ConfigurationRef>,
    scope: Option<ProductDefinitionId>,
}

struct Parent {
    prototype: ProductDefinitionId,
    applied: Option<ConfigurationId>,
    selects: Option<ConfigurationRef>,
    scope: Option<ProductDefinitionId>,
}

fn resolve_instance(
    ir: &CadIr,
    root: &ProductDefinitionId,
    path: &[OccurrenceId],
    requested: Option<&ConfigurationId>,
    states: &mut StateCache,
) -> Result<Resolved> {
    let steps = resolve_steps(ir, path, requested, states)?;
    let prototype = steps
        .last()
        .map(|step| step.prototype.clone())
        .context("an occurrence path is empty")?;
    Ok(Resolved {
        suppressed: definition_inactive(ir, root)
            || steps.iter().any(|step| {
                step.suppressed == Some(true) || definition_inactive(ir, &step.prototype)
            }),
        visible: steps.iter().all(|step| step.visible != Some(false)),
        transform: composed_transform(&steps),
        prototype,
    })
}

fn resolve_steps(
    ir: &CadIr,
    path: &[OccurrenceId],
    requested: Option<&ConfigurationId>,
    states: &mut StateCache,
) -> Result<Vec<Step>> {
    let mut steps: Vec<Step> = Vec::new();
    for id in path {
        let parent = steps.last().map(|step| Parent {
            prototype: step.prototype.clone(),
            applied: step.applied.clone(),
            selects: step.selects.clone(),
            scope: step.scope.clone(),
        });
        let scope = owning_scope(
            ir,
            id,
            parent.as_ref().and_then(|parent| parent.scope.as_ref()),
        );
        let applied = configuration_for(ir, scope.as_ref(), parent.as_ref(), requested);
        steps.push(load_step(ir, id, scope, applied, states)?);
    }
    overlay_nested(&mut steps, path);
    for at in 0..steps.len() {
        if let Some(pose) = current_pose(ir, &steps, path, at) {
            steps[at].transform = Some(pose);
        }
    }
    Ok(steps)
}

fn configuration_for(
    ir: &CadIr,
    scope: Option<&ProductDefinitionId>,
    parent: Option<&Parent>,
    requested: Option<&ConfigurationId>,
) -> Option<ConfigurationId> {
    let Some(scope) = scope else {
        return parent.and_then(|parent| parent.applied.clone());
    };
    if let Some(requested) = requested {
        if configuration_scope(ir, requested) == Some(scope) {
            return Some(requested.clone());
        }
    }
    if let Some(parent) = parent {
        if &parent.prototype == scope {
            if let Some(ConfigurationRef::Local(selected)) = &parent.selects {
                if configuration_scope(ir, selected) == Some(scope) {
                    return Some(selected.clone());
                }
            }
            return scope_configuration(ir, scope, requested);
        }
        return parent.applied.clone();
    }
    scope_configuration(ir, scope, requested)
}

fn scope_configuration(
    ir: &CadIr,
    scope: &ProductDefinitionId,
    requested: Option<&ConfigurationId>,
) -> Option<ConfigurationId> {
    if let Some(requested) = requested {
        if configuration_scope(ir, requested) == Some(scope) {
            return Some(requested.clone());
        }
    }
    active_configuration(ir, scope)
}

fn owning_scope(
    ir: &CadIr,
    occurrence: &OccurrenceId,
    above: Option<&ProductDefinitionId>,
) -> Option<ProductDefinitionId> {
    let owned = cadmpeg_ir::products::owner(&ir.model.product_definitions, occurrence)
        .map(|definition| definition.id.clone());
    if owned
        .as_ref()
        .is_some_and(|definition| scope_defined(ir, definition))
    {
        return owned;
    }
    above.cloned()
}

fn scope_defined(ir: &CadIr, definition: &ProductDefinitionId) -> bool {
    ir.design
        .scopes
        .iter()
        .any(|scope| &scope.definition == definition)
}

fn load_step(
    ir: &CadIr,
    id: &OccurrenceId,
    scope: Option<ProductDefinitionId>,
    applied: Option<ConfigurationId>,
    states: &mut StateCache,
) -> Result<Step> {
    let configured = if let (Some(scope_id), Some(applied_id)) = (scope.as_ref(), applied.as_ref())
    {
        states.occurrence(ir, scope_id, applied_id, id)?
    } else {
        None
    };
    if let Some(state) = configured {
        return Ok(Step {
            prototype: state.prototype,
            suppressed: state.suppressed,
            visible: state.visible,
            transform: state.transform,
            nested: state.nested,
            applied,
            selects: state.configuration,
            scope,
        });
    }
    let record = occurrence_record(ir, id)?;
    let arranged = applied.is_none();
    let merged = merge_record(ir, record, scope.as_ref(), id, arranged);
    Ok(Step {
        prototype: merged.prototype,
        suppressed: merged.suppressed,
        visible: merged.visible,
        transform: merged.transform,
        nested: merged.nested,
        applied,
        selects: merged.selects,
        scope,
    })
}

struct Merged {
    prototype: ProductDefinitionId,
    suppressed: Option<bool>,
    visible: Option<bool>,
    transform: Option<Transform>,
    nested: Vec<NestedOverride>,
    selects: Option<ConfigurationRef>,
}

fn merge_record(
    ir: &CadIr,
    record: &Occurrence,
    scope: Option<&ProductDefinitionId>,
    id: &OccurrenceId,
    arranged: bool,
) -> Merged {
    let design = scope.and_then(|scope| design_configuration(ir, scope, id));
    let Some(scope) = scope.filter(|_| arranged) else {
        return Merged {
            prototype: record.prototype.clone(),
            suppressed: record.suppressed,
            visible: record.visible,
            transform: record.transform,
            nested: record.overrides.clone(),
            selects: design,
        };
    };
    let mut suppressed = None;
    let mut visible = None;
    let mut transform = None;
    let mut selects = None;
    let mut nested = Vec::new();
    for arrangement in semantic::arrangements_in_force(ir, scope, &[]) {
        let Some(entry) = arrangement.overrides.occurrences.get(id) else {
            continue;
        };
        suppressed = suppressed.or(entry.suppressed);
        visible = visible.or(entry.visible);
        transform = transform.or(entry.transform);
        if selects.is_none() {
            selects.clone_from(&entry.configuration);
        }
        for item in &entry.nested {
            merge_nested(&mut nested, item);
        }
    }
    for item in &record.overrides {
        merge_nested(&mut nested, item);
    }
    Merged {
        prototype: record.prototype.clone(),
        suppressed: suppressed.or(record.suppressed),
        visible: visible.or(record.visible),
        transform: transform.or(record.transform),
        nested,
        selects: selects.or(design),
    }
}

fn merge_nested(merged: &mut Vec<NestedOverride>, entry: &NestedOverride) {
    let Some(held) = merged.iter_mut().find(|held| held.path == entry.path) else {
        merged.push(entry.clone());
        return;
    };
    held.transform = held.transform.or(entry.transform);
    held.suppressed = held.suppressed.or(entry.suppressed);
    held.visible = held.visible.or(entry.visible);
    if held.representation.is_none() {
        held.representation.clone_from(&entry.representation);
    }
}

fn design_configuration(
    ir: &CadIr,
    scope: &ProductDefinitionId,
    id: &OccurrenceId,
) -> Option<ConfigurationRef> {
    ir.design
        .scopes
        .iter()
        .find(|record| &record.definition == scope)
        .and_then(|record| record.occurrences.get(id))
        .and_then(|design| design.configuration.clone())
}

fn occurrence_record<'a>(ir: &'a CadIr, id: &OccurrenceId) -> Result<&'a Occurrence> {
    ir.model
        .occurrences
        .iter()
        .find(|occurrence| &occurrence.id == id)
        .ok_or_else(|| anyhow::anyhow!("occurrence {} is not in the document", id.as_str()))
}

fn overlay_nested(steps: &mut [Step], path: &[OccurrenceId]) {
    for at in 0..steps.len() {
        let mut transform = None;
        let mut suppressed = None;
        let mut visible = None;
        for above in 0..at {
            let below = &path[above + 1..=at];
            for entry in &steps[above].nested {
                if !names_path(entry, below) {
                    continue;
                }
                transform = transform.or(entry.transform);
                suppressed = suppressed.or(entry.suppressed);
                visible = visible.or(entry.visible);
            }
        }
        if let Some(value) = transform {
            steps[at].transform = Some(value);
        }
        if let Some(value) = suppressed {
            steps[at].suppressed = Some(value);
        }
        if let Some(value) = visible {
            steps[at].visible = Some(value);
        }
    }
}

fn names_path(entry: &NestedOverride, below: &[OccurrenceId]) -> bool {
    entry.path.0.len() == below.len()
        && entry
            .path
            .0
            .iter()
            .zip(below)
            .all(|(step, id)| matches!(&step.occurrence, StepRef::Occurrence(found) if found == id))
}

fn current_pose(ir: &CadIr, steps: &[Step], path: &[OccurrenceId], at: usize) -> Option<Transform> {
    let step = &steps[at];
    let scope_id = step.scope.as_ref()?;
    let record = ir
        .design
        .scopes
        .iter()
        .find(|record| &record.definition == scope_id)?;
    if step.applied != record.active_configuration {
        return None;
    }
    let from = (0..=at)
        .rev()
        .find(|&start| owned_by(ir, &path[start], scope_id))?;
    let key = &path[from..=at];
    record
        .current
        .iter()
        .flat_map(|current| current.poses.iter())
        .find(|(pose_path, _)| names_ids(pose_path, key))
        .map(|(_, pose)| *pose)
}

fn names_ids(path: &OccurrencePath, key: &[OccurrenceId]) -> bool {
    path.0.len() == key.len()
        && path
            .0
            .iter()
            .zip(key)
            .all(|(step, id)| matches!(&step.occurrence, StepRef::Occurrence(found) if found == id))
}

fn owned_by(ir: &CadIr, occurrence: &OccurrenceId, definition: &ProductDefinitionId) -> bool {
    cadmpeg_ir::products::owner(&ir.model.product_definitions, occurrence)
        .is_some_and(|owner| &owner.id == definition)
}

fn composed_transform(steps: &[Step]) -> Option<Transform> {
    let mut world = Transform::identity();
    for step in steps {
        world = world.compose(step.transform?).ok()?;
    }
    Some(world)
}

fn active_configuration(ir: &CadIr, scope: &ProductDefinitionId) -> Option<ConfigurationId> {
    ir.design
        .scopes
        .iter()
        .find(|record| &record.definition == scope)
        .and_then(|record| record.active_configuration.clone())
}

fn configuration_scope<'a>(ir: &'a CadIr, id: &ConfigurationId) -> Option<&'a ProductDefinitionId> {
    ir.design
        .configurations
        .iter()
        .find(|record| &record.id == id)
        .map(|record| &record.scope)
}

fn definition_inactive(ir: &CadIr, id: &ProductDefinitionId) -> bool {
    ir.model
        .product_definitions
        .iter()
        .any(|definition| &definition.id == id && definition.active == Some(false))
}

fn prototype_fields(ir: &CadIr, id: &ProductDefinitionId) -> (String, String) {
    let Some(definition) = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| &definition.id == id)
    else {
        return (String::new(), String::new());
    };
    (
        definition_label(ir, id).unwrap_or_default(),
        external_doc(&definition.storage),
    )
}

fn external_doc(storage: &Storage) -> String {
    let document = match storage {
        Storage::Embedded => return String::new(),
        Storage::External(document) | Storage::File { document, .. } => document,
    };
    document
        .path
        .as_ref()
        .map(|path| path.as_str().to_owned())
        .or_else(|| {
            document
                .document_id
                .as_ref()
                .map(|id| id.as_str().to_owned())
        })
        .unwrap_or_default()
}

fn transform_kind(transform: Option<Transform>) -> String {
    let Some(transform) = transform else {
        return String::new();
    };
    if transform == Transform::identity() {
        return "identity".to_owned();
    }
    if transform.is_proper_rigid() {
        return "rigid".to_owned();
    }
    if is_similarity(transform) {
        return "similarity".to_owned();
    }
    "affine".to_owned()
}

fn is_similarity(transform: Transform) -> bool {
    let rows = transform.affine_rows();
    let column = |index: usize| [rows[0][index], rows[1][index], rows[2][index]];
    let columns = [column(0), column(1), column(2)];
    let dot = |left: [f64; 3], right: [f64; 3]| {
        left[0] * right[0] + left[1] * right[1] + left[2] * right[2]
    };
    let length_sq = |axis: [f64; 3]| dot(axis, axis);
    let first = length_sq(columns[0]);
    let minimum = SIMILARITY_EPSILON * SIMILARITY_EPSILON;
    if !(first.is_finite() && first > minimum) {
        return false;
    }
    let close =
        |length: f64| length.is_finite() && (length - first).abs() <= SIMILARITY_EPSILON * first;
    let orthogonal = |left: [f64; 3], right: [f64; 3]| {
        let product = dot(left, right);
        product.is_finite() && product.abs() <= SIMILARITY_EPSILON * first
    };
    columns.iter().all(|axis| close(length_sq(*axis)))
        && orthogonal(columns[0], columns[1])
        && orthogonal(columns[0], columns[2])
        && orthogonal(columns[1], columns[2])
}

fn instance_table(instances: &[Instance]) -> Table {
    let mut rows = Vec::new();
    let mut json_rows = Vec::new();
    for instance in instances {
        rows.push(cells(&[
            &instance.path,
            &instance.occurrence_id,
            &instance.parent,
            &instance.prototype,
            &instance.prototype_name,
            &instance.external_doc,
            &instance.suppressed,
            &instance.visible,
            &instance.transform_kind,
        ]));
        json_rows.push(object(vec![
            ("path", json_text(&instance.path)),
            ("occurrence_id", json_text(&instance.occurrence_id)),
            ("parent", json_text(&instance.parent)),
            ("prototype", json_text(&instance.prototype)),
            ("prototype_name", json_text(&instance.prototype_name)),
            ("external_doc", json_text(&instance.external_doc)),
            ("suppressed", json_text(&instance.suppressed)),
            ("visible", json_text(&instance.visible)),
            ("transform_kind", json_text(&instance.transform_kind)),
        ]));
    }
    Table {
        view: "assembly",
        header: INSTANCE_HEADER,
        rows,
        json_rows,
        empty_note: "(no occurrences)",
    }
}

fn bom_table(instances: &[Instance]) -> Result<Table> {
    let mut totals: BTreeMap<String, Bom> = BTreeMap::new();
    for instance in instances {
        let entry = totals
            .entry(instance.prototype.clone())
            .or_insert_with(|| Bom {
                prototype: instance.prototype.clone(),
                prototype_name: instance.prototype_name.clone(),
                external_doc: instance.external_doc.clone(),
                count: 0,
                active_count: 0,
            });
        entry.count = entry
            .count
            .checked_add(1)
            .context("an occurrence count overflowed")?;
        if instance.suppressed == "no" {
            entry.active_count = entry
                .active_count
                .checked_add(1)
                .context("an occurrence count overflowed")?;
        }
    }
    let mut rows = Vec::new();
    let mut json_rows = Vec::new();
    for bom in totals.values() {
        let count = count_text(bom.count)?;
        let active = count_text(bom.active_count)?;
        rows.push(cells(&[
            &bom.prototype,
            &bom.prototype_name,
            &bom.external_doc,
            &count,
            &active,
        ]));
        json_rows.push(object(vec![
            ("prototype", json_text(&bom.prototype)),
            ("prototype_name", json_text(&bom.prototype_name)),
            ("external_doc", json_text(&bom.external_doc)),
            ("count", count_json(bom.count)?),
            ("active_count", count_json(bom.active_count)?),
        ]));
    }
    Ok(Table {
        view: "assembly",
        header: BOM_HEADER,
        rows,
        json_rows,
        empty_note: "(no occurrences)",
    })
}

struct Bom {
    prototype: String,
    prototype_name: String,
    external_doc: String,
    count: usize,
    active_count: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(rows: [[f64; 4]; 3]) -> String {
        transform_kind(Transform::affine(rows))
    }

    #[test]
    fn a_singular_linear_map_is_affine() {
        assert_eq!(
            kind([
                [0.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 0.0, 0.0],
            ]),
            "affine"
        );
        assert_eq!(
            kind([
                [1.0e-6, 0.0, 0.0, 0.0],
                [0.0, 1.0e-12, 0.0, 0.0],
                [0.0, 0.0, 0.0, 0.0],
            ]),
            "affine"
        );
        assert_eq!(
            kind([
                [1.0e-6, 0.0, 0.0, 0.0],
                [0.0, 1.0e-6, 0.0, 0.0],
                [0.0, 0.0, 1.0e-6, 0.0],
            ]),
            "similarity"
        );
    }
}
