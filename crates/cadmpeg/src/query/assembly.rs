// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg query assembly`: occurrence paths, or a bill of materials.
//!
//! Each occurrence resolves through [`CadIr::resolved_occurrences`]. An
//! instance is suppressed where an occurrence of its path is suppressed or
//! a definition it uses is inactive; it is visible where every occurrence
//! of its path is visible. A value no record states is unknown.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

use anyhow::{Context, Result};
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{first_listing, ProductDefinition};
use cadmpeg_ir::queries::ResolvedOccurrence;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, Storage};
use cadmpeg_registry::InputCatalog;
use clap::Args;
use serde_json::Value;

use super::semantic::{self, Cell, Table};
use crate::application::refusal::ApplicationError;
use crate::design_projection::{select_configuration, select_scope};

const INSTANCE_HEADER: &[&str] = &[
    "path",
    "id",
    "name",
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

const PATH_SEPARATOR: &str = " > ";

const SINGLE_PRECISION_TOLERANCE: f64 = 1.0e-5;

/// Arguments for `query assembly`.
#[derive(Debug, Args)]
pub(crate) struct AssemblyArgs {
    /// CADIR document, native CAD file, or `-` for CADIR JSON on standard input.
    #[arg(value_name = "FILE")]
    file: PathBuf,
    /// Write the JSON command report to standard output.
    #[arg(long)]
    json: bool,
    /// Product definition: exact id, label, source name, or unique id suffix.
    /// The walk starts at this definition.
    #[arg(long, value_name = "ID")]
    scope: Option<String>,
    /// Configuration: exact id, name, or unique id suffix.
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

pub(super) fn run(inputs: &InputCatalog, args: &AssemblyArgs) -> Result<(), ApplicationError> {
    let ir = semantic::load_design(inputs, &args.file, &args.decode, "assembly")?;
    render(&ir, args).map_err(ApplicationError::from)
}

fn render(ir: &CadIr, args: &AssemblyArgs) -> Result<()> {
    let scope = args
        .scope
        .as_deref()
        .map(|request| select_scope(ir, "--scope", request))
        .transpose()
        .map_err(anyhow::Error::msg)?;
    let requested = args
        .config
        .as_deref()
        .map(|request| select_configuration(ir, "--config", request, scope.as_ref()))
        .transpose()
        .map_err(anyhow::Error::msg)?;
    let mut walk = Walk::of(ir, requested.map(|record| &record.id));
    match &scope {
        Some(scope) => walk.definition(scope)?,
        None => {
            for root in walk.roots() {
                walk.definition(root)?;
            }
        }
    }
    let table = if args.bom {
        bom_table(&walk.rows)?
    } else {
        instance_table(walk.rows)
    };
    semantic::emit(args.json, &table)
}

// resource-cap: MAX_ASSEMBLY_ROWS = N
const MAX_ASSEMBLY_ROWS: usize = 1 << 20;
// resource-cap: MAX_ASSEMBLY_DEPTH = N
const MAX_ASSEMBLY_DEPTH: usize = 1 << 10;

/// Components that repeat at each level multiply the paths, so a small
/// document can hold more of them than a table can. Each row repeats its
/// path, so a deep chain does the same.
fn admit_row(listed: usize, depth: usize) -> Result<()> {
    anyhow::ensure!(
        listed < MAX_ASSEMBLY_ROWS,
        "the assembly has more than {MAX_ASSEMBLY_ROWS} placed occurrences; \
         pass --scope to list one product definition"
    );
    anyhow::ensure!(
        depth <= MAX_ASSEMBLY_DEPTH,
        "the assembly nests occurrences more than {MAX_ASSEMBLY_DEPTH} levels deep; \
         pass --scope to list one product definition"
    );
    Ok(())
}

struct Instance {
    path: Vec<String>,
    id: String,
    name: Option<String>,
    parent: Option<String>,
    prototype: String,
    prototype_name: Option<String>,
    external_doc: Option<String>,
    suppressed: Option<bool>,
    visible: Option<bool>,
    transform_kind: Option<&'static str>,
}

struct Walk<'a> {
    ir: &'a CadIr,
    definitions: BTreeMap<&'a ProductDefinitionId, &'a ProductDefinition>,
    owners: HashMap<&'a OccurrenceId, &'a ProductDefinition>,
    names: BTreeMap<&'a OccurrenceId, Option<&'a str>>,
    requested: Option<&'a ConfigurationId>,
    rolled_back: BTreeSet<&'a OccurrenceId>,
    rows: Vec<Instance>,
}

impl<'a> Walk<'a> {
    fn of(ir: &'a CadIr, requested: Option<&'a ConfigurationId>) -> Self {
        let mut definitions = BTreeMap::new();
        for definition in &ir.model.product_definitions {
            definitions.entry(&definition.id).or_insert(definition);
        }
        let owners: HashMap<_, _> = first_listing(&ir.model.product_definitions, |definition| {
            &definition.occurrences
        });
        let occurrences = ir.model.occurrences.iter().rev();
        Self {
            ir,
            definitions,
            owners,
            names: occurrences.map(|o| (&o.id, o.name.as_deref())).collect(),
            requested,
            rolled_back: ir.rolled_back_occurrences(),
            rows: Vec::new(),
        }
    }

    /// The definitions that no other places, and one of each cycle that
    /// none of them reaches.
    fn roots(&self) -> Vec<&'a ProductDefinitionId> {
        let mut placed: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for occurrence in &self.ir.model.occurrences {
            placed
                .entry(&occurrence.id)
                .or_default()
                .push(&occurrence.prototype);
        }
        let design = &self.ir.design;
        let overrides = design
            .configurations
            .iter()
            .map(|configuration| &configuration.overrides)
            .chain(
                design
                    .arrangements
                    .iter()
                    .map(|arrangement| &arrangement.overrides),
            );
        for (occurrence, entry) in overrides.flat_map(|overrides| &overrides.occurrences) {
            placed
                .entry(occurrence)
                .or_default()
                .extend(&entry.prototype);
        }
        // The ids that no id before them reaches.
        let unreached = |ids: Vec<&'a ProductDefinitionId>| {
            let mut reached = BTreeSet::new();
            let mut heads = Vec::new();
            for id in ids {
                if !reached.insert(id) {
                    continue;
                }
                heads.push(id);
                let mut open = vec![id];
                while let Some(next) = open.pop() {
                    let listed = self.definitions.get(next).map(|d| &d.occurrences);
                    let targets = listed.into_iter().flatten().filter_map(|id| placed.get(id));
                    open.extend(targets.flatten().copied().filter(|id| reached.insert(*id)));
                }
            }
            heads
        };
        let mut heads = unreached(self.definitions.keys().copied().collect());
        // A later head can reach an earlier one, and never the reverse.
        heads.reverse();
        let mut roots = unreached(heads);
        roots.sort();
        roots
    }

    /// Adds the occurrences below `root` in order. An occurrence that places
    /// a definition of its own path is the last of its path.
    fn definition(&mut self, root: &ProductDefinitionId) -> Result<()> {
        let mut path = Vec::new();
        let mut open = vec![(root.clone(), 0)];
        while let Some((id, next)) = open.last_mut() {
            let listed = self.definitions.get(id).map(|d| &d.occurrences);
            let Some(occurrence) = listed.and_then(|listed| listed.get(*next)) else {
                open.pop();
                path.pop();
                continue;
            };
            *next += 1;
            path.push(occurrence.clone());
            let prototype = self.visit(&path)?;
            if open.iter().any(|(id, _)| *id == prototype) {
                path.pop();
            } else {
                open.push((prototype, 0));
            }
        }
        Ok(())
    }

    fn visit(&mut self, path: &[OccurrenceId]) -> Result<ProductDefinitionId> {
        admit_row(self.rows.len(), path.len())?;
        let ir = self.ir;
        let id = path.last().context("an occurrence path is empty")?;
        let steps = path.iter().cloned().collect();
        let levels = ir
            .resolved_occurrences(&steps, self.requested)?
            .with_context(|| format!("occurrence {} is not in the document", id.as_str()))?;
        let last = levels.last().context("an occurrence path is empty")?;
        let owner = self.owners.get(&path[0]).map(|owner| &owner.id);
        let definition = self.definitions.get(&last.prototype).copied();
        self.rows.push(Instance {
            path: path.iter().map(|id| id.as_str().to_owned()).collect(),
            id: id.as_str().to_owned(),
            name: self
                .names
                .get(id)
                .copied()
                .flatten()
                .map(str::to_owned)
                .filter(|name| !name.is_empty()),
            parent: path
                .len()
                .checked_sub(2)
                .map(|at| path[at].as_str().to_owned()),
            prototype: last.prototype.as_str().to_owned(),
            prototype_name: definition
                .and_then(ProductDefinition::name)
                .map(str::to_owned),
            external_doc: definition.and_then(|definition| external_doc(&definition.storage)),
            suppressed: if path.iter().any(|id| self.rolled_back.contains(id)) {
                Some(true)
            } else {
                suppressed(&self.definitions, owner, &levels)
            },
            visible: visible(&levels),
            transform_kind: composed(&levels).map(transform_kind),
        });
        Ok(last.prototype.clone())
    }
}

fn tristate(values: impl Iterator<Item = Option<bool>>, dominant: bool) -> Option<bool> {
    let mut all_opposite = true;
    for value in values {
        if value == Some(dominant) {
            return Some(dominant);
        }
        if value != Some(!dominant) {
            all_opposite = false;
        }
    }
    all_opposite.then_some(!dominant)
}

fn suppressed(
    definitions: &BTreeMap<&ProductDefinitionId, &ProductDefinition>,
    owner: Option<&ProductDefinitionId>,
    levels: &[ResolvedOccurrence],
) -> Option<bool> {
    let inactive =
        |id: &ProductDefinitionId| definitions.get(id).is_some_and(|d| d.active == Some(false));
    if owner.is_some_and(inactive) || levels.iter().any(|level| inactive(&level.prototype)) {
        return Some(true);
    }
    tristate(levels.iter().map(|level| level.suppressed), true)
}

fn visible(levels: &[ResolvedOccurrence]) -> Option<bool> {
    tristate(levels.iter().map(|level| level.visible), false)
}

fn composed(levels: &[ResolvedOccurrence]) -> Option<Transform> {
    let mut world = Transform::identity();
    for level in levels {
        world = world.compose(level.transform?).ok()?;
    }
    Some(world)
}

fn external_doc(storage: &Storage) -> Option<String> {
    let document = match storage {
        Storage::Embedded => return None,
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
}

fn transform_kind(transform: Transform) -> &'static str {
    if transform == Transform::identity() {
        return "identity";
    }
    match transform.similarity(SINGLE_PRECISION_TOLERANCE) {
        None => "affine",
        Some(fit) if !fit.mirrored && transform.rigid_deviation() <= SINGLE_PRECISION_TOLERANCE => {
            "rigid"
        }
        Some(_) => "similarity",
    }
}

fn instance_table(instances: Vec<Instance>) -> Table {
    let rows = instances
        .into_iter()
        .map(|instance| {
            let path = instance.path.join(PATH_SEPARATOR);
            vec![
                Cell::shown(
                    path,
                    Value::Array(instance.path.into_iter().map(Value::String).collect()),
                ),
                Cell::text(instance.id),
                Cell::optional(instance.name),
                Cell::optional(instance.parent),
                Cell::text(instance.prototype),
                Cell::optional(instance.prototype_name),
                Cell::optional(instance.external_doc),
                Cell::tristate(instance.suppressed),
                Cell::tristate(instance.visible),
                Cell::optional(instance.transform_kind),
            ]
        })
        .collect();
    Table {
        view: "assembly",
        header: INSTANCE_HEADER,
        json_only: &[],
        rows,
        empty_note: "(no occurrences)",
    }
}

fn bom_table(instances: &[Instance]) -> Result<Table> {
    let mut totals: BTreeMap<&str, (&Instance, usize, usize)> = BTreeMap::new();
    for instance in instances {
        let entry = totals
            .entry(instance.prototype.as_str())
            .or_insert((instance, 0, 0));
        entry.1 = entry
            .1
            .checked_add(1)
            .context("an occurrence count overflowed")?;
        if instance.suppressed != Some(true) {
            entry.2 = entry
                .2
                .checked_add(1)
                .context("an occurrence count overflowed")?;
        }
    }
    let rows = totals
        .into_values()
        .map(|(instance, count, active)| {
            vec![
                Cell::text(instance.prototype.clone()),
                Cell::optional(instance.prototype_name.clone()),
                Cell::optional(instance.external_doc.clone()),
                Cell::count(count),
                Cell::count(active),
            ]
        })
        .collect();
    Ok(Table {
        view: "assembly",
        header: BOM_HEADER,
        json_only: &[],
        rows,
        empty_note: "(no occurrences)",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(rows: [[f64; 4]; 3]) -> &'static str {
        Transform::affine(rows).map_or("invalid", transform_kind)
    }

    #[test]
    fn the_table_refuses_the_row_after_its_last_and_the_level_below_its_deepest() {
        admit_row(MAX_ASSEMBLY_ROWS - 1, MAX_ASSEMBLY_DEPTH).unwrap();
        let rows = admit_row(MAX_ASSEMBLY_ROWS, 1).unwrap_err().to_string();
        assert!(rows.contains("1048576 placed occurrences"), "{rows}");
        let depth = admit_row(0, MAX_ASSEMBLY_DEPTH + 1)
            .unwrap_err()
            .to_string();
        assert!(depth.contains("1024 levels"), "{depth}");
    }

    #[test]
    fn a_visit_refuses_a_path_below_the_deepest_level() {
        let ir = CadIr::empty();
        let id = OccurrenceId::mint("synthetic:test:occurrence#o").unwrap();
        let visit = |levels| {
            let path = vec![id.clone(); levels];
            Walk::of(&ir, None).visit(&path).unwrap_err().to_string()
        };
        let deepest = visit(MAX_ASSEMBLY_DEPTH);
        assert!(deepest.contains("not in the document"), "{deepest}");
        let deeper = visit(MAX_ASSEMBLY_DEPTH + 1);
        assert!(deeper.contains("1024 levels"), "{deeper}");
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

    #[test]
    fn a_single_precision_rotation_is_rigid() {
        let cos = f64::from(0.866_025_4_f32);
        let sin = f64::from(0.5_f32);
        let scale = 1.000_001_9;
        assert_eq!(
            kind([
                [cos * scale, -sin * scale, 0.0, 1.0],
                [sin * scale, cos * scale, 0.0, 2.0],
                [0.0, 0.0, scale, 3.0],
            ]),
            "rigid"
        );
        assert_eq!(
            kind([
                [2.0 * cos, -2.0 * sin, 0.0, 0.0],
                [2.0 * sin, 2.0 * cos, 0.0, 0.0],
                [0.0, 0.0, 2.0, 0.0],
            ]),
            "similarity"
        );
        assert_eq!(
            kind([
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, -1.0, 0.0],
            ]),
            "similarity"
        );
    }
}
