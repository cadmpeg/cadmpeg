// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg query dependents`: readers of a parameter or feature, or what it reads.
//!
//! `query graph` walks raw JSON ID fields. This view resolves canonical
//! expression `$i` and `@i` references, `StateRead` anchors, timeline order,
//! owned sketch and sheet rollup, and configuration and occurrence overrides.

use std::path::PathBuf;

use anyhow::{bail, Result};
use cadmpeg_ir::design::edit::{
    DependencyEdgeKind, DependencyImpact, DependencyNode, DesignDependencies,
};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::CadIr;
use cadmpeg_registry::InputCatalog;
use clap::Args;

use super::semantic::{
    self, cells, definition_label, edit, json_text, object, resolve_index, resolve_scope, Labeled,
    Table,
};
use crate::application::refusal::ApplicationError;

const HEADER: &[&str] = &["direction", "kind", "id", "name", "via"];

/// Arguments for `query dependents`.
#[derive(Debug, Args)]
#[command(group(
    clap::ArgGroup::new("seed")
        .required(true)
        .multiple(false)
        .args(["parameter", "feature"])
))]
pub(crate) struct DependentsArgs {
    /// CADIR document, native CAD file, or `-` for CADIR JSON on standard input.
    #[arg(value_name = "FILE")]
    file: PathBuf,
    /// Print the query envelope instead of the table.
    #[arg(long)]
    json: bool,
    /// Parameter seed: exact id, unique name, or unique id suffix.
    #[arg(long, value_name = "ID_OR_NAME", conflicts_with = "feature")]
    parameter: Option<String>,
    /// Feature seed: exact id, unique name, or unique id suffix.
    #[arg(long, value_name = "ID_OR_NAME", conflicts_with = "parameter")]
    feature: Option<String>,
    /// Limit the seed to one product definition: exact id, unique name, or unique id suffix.
    #[arg(long, value_name = "ID")]
    scope: Option<String>,
    /// List what the seed reads. The default lists what reads the seed.
    #[arg(long)]
    upstream: bool,
    /// Native decode selection.
    #[command(flatten)]
    decode: super::load::QueryDecodeArgs,
}

/// Runs `query dependents`.
pub(super) fn run(inputs: &InputCatalog, args: &DependentsArgs) -> Result<(), ApplicationError> {
    let ir = semantic::load_design(inputs, &args.file, &args.decode, "dependents")?;
    render(&ir, args).map_err(ApplicationError::from)
}

fn render(ir: &CadIr, args: &DependentsArgs) -> Result<()> {
    let scope = match args.scope.as_deref() {
        Some(request) => Some(resolve_scope(ir, request)?),
        None => None,
    };
    let dependencies = ir.design_dependencies().map_err(edit)?;
    let seed = seed(ir, &dependencies, args, scope.as_ref())?;
    let impact = if args.upstream {
        dependencies.upstream([seed.clone()])
    } else {
        dependencies.dependents([seed.clone()])
    };
    semantic::emit(
        args.json,
        &table(ir, &dependencies, &seed, &impact, args.upstream),
    )
}

fn seed(
    ir: &CadIr,
    dependencies: &DesignDependencies,
    args: &DependentsArgs,
    scope: Option<&ProductDefinitionId>,
) -> Result<DependencyNode> {
    match (&args.parameter, &args.feature) {
        (Some(request), None) => Ok(DependencyNode::Parameter(resolve_parameter(
            ir, request, scope,
        )?)),
        (None, Some(request)) => Ok(DependencyNode::Feature(resolve_feature(
            ir,
            dependencies,
            request,
            scope,
        )?)),
        _ => bail!("name the seed with --parameter or --feature"),
    }
}

fn resolve_parameter(
    ir: &CadIr,
    request: &str,
    scope: Option<&ProductDefinitionId>,
) -> Result<ParameterId> {
    let records: Vec<_> = ir
        .design
        .parameters
        .iter()
        .filter(|record| scope.is_none_or(|scope| &record.scope == scope))
        .collect();
    let items: Vec<Labeled> = records
        .iter()
        .map(|record| Labeled {
            id: record.id.as_str().to_owned(),
            name: record.name.as_ref().map(|name| name.as_str().to_owned()),
        })
        .collect();
    let index = resolve_index("parameter", request, &items)?;
    Ok(records[index].id.clone())
}

fn resolve_feature(
    ir: &CadIr,
    dependencies: &DesignDependencies,
    request: &str,
    scope: Option<&ProductDefinitionId>,
) -> Result<FeatureId> {
    let records: Vec<_> = ir
        .design
        .features
        .iter()
        .filter(|feature| {
            scope.is_none_or(|scope| {
                dependencies.scope_of(&Member::Feature(feature.id.clone())) == Some(scope)
            })
        })
        .collect();
    let items: Vec<Labeled> = records
        .iter()
        .map(|feature| Labeled {
            id: feature.id.as_str().to_owned(),
            name: feature.name.clone().filter(|name| !name.is_empty()),
        })
        .collect();
    let index = resolve_index("feature", request, &items)?;
    Ok(records[index].id.clone())
}

struct Hit {
    rank: u8,
    id: String,
    name: String,
    via: &'static str,
    kind: &'static str,
}

fn table(
    ir: &CadIr,
    dependencies: &DesignDependencies,
    seed: &DependencyNode,
    impact: &DependencyImpact,
    upstream: bool,
) -> Table {
    let mut hits = Vec::new();
    for id in &impact.parameters {
        let node = DependencyNode::Parameter(id.clone());
        hits.push(Hit {
            rank: 0,
            id: id.as_str().to_owned(),
            name: parameter_name(ir, id),
            via: via_label(dependencies, upstream, seed, &node),
            kind: "parameter",
        });
    }
    for id in &impact.features {
        let node = DependencyNode::Feature(id.clone());
        hits.push(Hit {
            rank: 1,
            id: id.as_str().to_owned(),
            name: feature_name(ir, id.as_str()),
            via: via_label(dependencies, upstream, seed, &node),
            kind: "feature",
        });
    }
    for id in &impact.evaluations {
        let evaluation = ir.design.evaluations.iter().find(|record| &record.id == id);
        hits.push(Hit {
            rank: 2,
            id: id.as_str().to_owned(),
            name: evaluation
                .map(|record| evaluated_name(ir, &record.of))
                .unwrap_or_default(),
            via: "transitive",
            kind: "evaluation",
        });
    }
    for (scope, position) in &impact.current_states {
        let id = position_text(position);
        hits.push(Hit {
            rank: 3,
            id,
            name: definition_label(ir, scope).unwrap_or_default(),
            via: "transitive",
            kind: "current_state",
        });
    }
    hits.sort_by(|left, right| (left.rank, left.id.as_str()).cmp(&(right.rank, right.id.as_str())));
    let direction = if upstream { "upstream" } else { "downstream" };
    let mut rows = Vec::new();
    let mut json_rows = Vec::new();
    for hit in &hits {
        rows.push(cells(&[direction, hit.kind, &hit.id, &hit.name, hit.via]));
        json_rows.push(object(vec![
            ("direction", json_text(direction)),
            ("kind", json_text(hit.kind)),
            ("id", json_text(&hit.id)),
            ("name", json_text(&hit.name)),
            ("via", json_text(hit.via)),
        ]));
    }
    Table {
        view: "dependents",
        header: HEADER,
        rows,
        json_rows,
        empty_note: "(no dependents)",
    }
}

fn via_label(
    dependencies: &DesignDependencies,
    upstream: bool,
    seed: &DependencyNode,
    node: &DependencyNode,
) -> &'static str {
    if node == seed {
        return "seed";
    }
    let edges = if upstream {
        dependencies.direct_edges(seed)
    } else {
        dependencies.direct_edges(node)
    };
    let target = if upstream { node } else { seed };
    edges
        .into_iter()
        .find(|edge| &edge.to == target)
        .map_or("transitive", |edge| edge_label(edge.kind))
}

fn edge_label(kind: DependencyEdgeKind) -> &'static str {
    match kind {
        DependencyEdgeKind::ExpressionRef => "expression_ref",
        DependencyEdgeKind::FeatureRef => "feature_ref",
        DependencyEdgeKind::StateRead => "state_read",
        DependencyEdgeKind::OverrideRef => "override_ref",
        DependencyEdgeKind::ProgramRef => "program_ref",
        _ => "transitive",
    }
}

fn parameter_name(ir: &CadIr, id: &ParameterId) -> String {
    ir.design
        .parameters
        .iter()
        .find(|record| &record.id == id)
        .and_then(|record| record.name.as_ref())
        .map(|name| name.as_str().to_owned())
        .unwrap_or_default()
}

fn feature_name(ir: &CadIr, id: &str) -> String {
    ir.design
        .features
        .iter()
        .find(|feature| feature.id.as_str() == id)
        .and_then(|feature| feature.name.clone())
        .unwrap_or_default()
}

fn evaluated_name(ir: &CadIr, of: &Evaluated) -> String {
    let id = match of {
        Evaluated::Tool(id) => id.as_str(),
        Evaluated::State(Position::After(Member::Feature(id))) => id.as_str(),
        Evaluated::State(_) => return String::new(),
    };
    feature_name(ir, id)
}

fn position_text(position: &Position) -> String {
    match position {
        Position::Start(id) => format!("start:{}", id.as_str()),
        Position::After(member) => format!("after:{}", member_text(member)),
    }
}

fn member_text(member: &Member) -> &str {
    match member {
        Member::Feature(id) => id.as_str(),
        Member::Container(id) => id.as_str(),
    }
}
