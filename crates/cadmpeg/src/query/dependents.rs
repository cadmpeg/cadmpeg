// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg query dependents`: readers of a parameter or feature, or what it reads.
//!
//! `query graph` walks raw JSON ID fields. This view resolves canonical
//! expression `$i` and `@i` references, `StateRead` anchors, timeline order,
//! owned sketch and sheet rollup, and configuration and occurrence overrides.

use std::path::PathBuf;

use anyhow::Result;
use cadmpeg_ir::design::edit::{
    DependencyEdgeKind, DependencyImpact, DependencyNode, DesignDependencies,
};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::CadIr;
use cadmpeg_registry::InputCatalog;
use clap::Args;

use super::semantic::{self, Cell, Table};
use crate::application::refusal::ApplicationError;
use crate::design_projection::{select_feature, select_parameter, select_scope};

const HEADER: &[&str] = &["scope", "kind", "id", "name", "via"];

/// Arguments for `query dependents`.
#[derive(Debug, Args)]
pub(crate) struct DependentsArgs {
    /// CADIR document, native CAD file, or `-` for CADIR JSON on standard input.
    #[arg(value_name = "FILE")]
    file: PathBuf,
    /// Write the JSON command report to standard output.
    #[arg(long)]
    json: bool,
    /// Parameter seed: exact id, name, `owner.name`, or unique id suffix.
    #[arg(
        long,
        value_name = "ID",
        conflicts_with = "feature",
        required_unless_present = "feature"
    )]
    parameter: Option<String>,
    /// Feature seed: exact id, name, or unique id suffix.
    #[arg(long, value_name = "ID")]
    feature: Option<String>,
    /// Product definition: exact id, label, source name, or unique id suffix.
    /// The seed and every row come from this scope.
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
    let scope = args
        .scope
        .as_deref()
        .map(|request| select_scope(ir, "--scope", request))
        .transpose()
        .map_err(anyhow::Error::msg)?;
    let dependencies = ir.design_dependencies()?;
    let seed = if let Some(request) = &args.parameter {
        select_parameter(ir, "--parameter", request, scope.as_ref()).map(DependencyNode::Parameter)
    } else {
        let request = args.feature.as_deref().unwrap_or_default();
        select_feature(ir, &dependencies, "--feature", request, scope.as_ref())
            .map(DependencyNode::Feature)
    }
    .map_err(anyhow::Error::msg)?;
    let impact = if args.upstream {
        dependencies.upstream([seed.clone()])
    } else {
        dependencies.dependents([seed.clone()])
    };
    let query = Query {
        ir,
        dependencies: &dependencies,
        seed: &seed,
        upstream: args.upstream,
        scope: scope.as_ref(),
    };
    semantic::emit(args.json, &query.table(&impact))
}

struct Query<'a> {
    ir: &'a CadIr,
    dependencies: &'a DesignDependencies,
    seed: &'a DependencyNode,
    upstream: bool,
    scope: Option<&'a ProductDefinitionId>,
}

struct Hit {
    rank: u8,
    scope: Option<String>,
    id: String,
    name: Option<String>,
    via: &'static str,
    kind: &'static str,
}

impl Query<'_> {
    fn in_scope(&self, scope: Option<&ProductDefinitionId>) -> bool {
        self.scope.is_none_or(|wanted| scope == Some(wanted))
    }

    /// Whether an evaluation of `of` belongs in the result. Downstream, the
    /// evaluation's state reads a reached feature. Upstream, the state is
    /// not the seed's own output.
    fn keeps(&self, impact: &DependencyImpact, of: &Evaluated) -> bool {
        if !self.upstream {
            return self.dependencies.invalidates(&impact.features, of);
        }
        let DependencyNode::Feature(seed) = self.seed else {
            return true;
        };
        match of {
            Evaluated::Tool(id) | Evaluated::State(Position::After(Member::Feature(id))) => {
                id != seed
            }
            Evaluated::State(_) => true,
        }
    }

    fn table(&self, impact: &DependencyImpact) -> Table {
        let ir = self.ir;
        let mut hits = Vec::new();
        for record in &ir.design.parameters {
            if !impact.parameters.contains(&record.id) || !self.in_scope(Some(&record.scope)) {
                continue;
            }
            hits.push(Hit {
                rank: 0,
                scope: Some(record.scope.as_str().to_owned()),
                id: record.id.as_str().to_owned(),
                name: record.name.as_ref().map(|name| name.as_str().to_owned()),
                via: self.via(&DependencyNode::Parameter(record.id.clone())),
                kind: "parameter",
            });
        }
        for id in &impact.features {
            let scope = self.dependencies.scope_of(id);
            if !self.in_scope(scope) {
                continue;
            }
            hits.push(Hit {
                rank: 1,
                scope: scope.map(|scope| scope.as_str().to_owned()),
                id: id.as_str().to_owned(),
                name: feature_name(ir, id.as_str()),
                via: self.via(&DependencyNode::Feature(id.clone())),
                kind: "feature",
            });
        }
        for record in &ir.design.evaluations {
            if !impact.evaluations.contains(&record.id)
                || !self.in_scope(Some(&record.scope))
                || !self.keeps(impact, &record.of)
            {
                continue;
            }
            let feature = match &record.of {
                Evaluated::Tool(id) | Evaluated::State(Position::After(Member::Feature(id))) => {
                    Some(id.as_str())
                }
                Evaluated::State(_) => None,
            };
            hits.push(Hit {
                rank: 2,
                scope: Some(record.scope.as_str().to_owned()),
                id: record.id.as_str().to_owned(),
                name: feature.and_then(|id| feature_name(ir, id)),
                via: "transitive",
                kind: "evaluation",
            });
        }
        for (scope, position) in &impact.current_states {
            if !self.in_scope(Some(scope))
                || !self.keeps(impact, &Evaluated::State(position.clone()))
            {
                continue;
            }
            let feature = match position {
                Position::After(Member::Feature(id)) => Some(id.as_str()),
                Position::After(Member::Container(_)) | Position::Start(_) => None,
            };
            hits.push(Hit {
                rank: 3,
                scope: Some(scope.as_str().to_owned()),
                id: position_text(position),
                name: feature.and_then(|id| feature_name(ir, id)),
                via: "transitive",
                kind: "current_state",
            });
        }
        hits.sort_by(|left, right| {
            (left.rank, &left.scope, left.id.as_str()).cmp(&(
                right.rank,
                &right.scope,
                right.id.as_str(),
            ))
        });
        let rows = hits
            .into_iter()
            .map(|hit| {
                vec![
                    Cell::optional(hit.scope),
                    Cell::text(hit.kind),
                    Cell::text(hit.id),
                    Cell::optional(hit.name),
                    Cell::text(hit.via),
                ]
            })
            .collect();
        Table {
            view: "dependents",
            header: HEADER,
            json_only: &[],
            rows,
            empty_note: if self.upstream {
                "(the seed reads nothing)"
            } else {
                "(nothing reads the seed)"
            },
        }
    }

    fn via(&self, node: &DependencyNode) -> &'static str {
        via_label(self.dependencies, self.upstream, self.seed, node)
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

fn feature_name(ir: &CadIr, id: &str) -> Option<String> {
    ir.design
        .features
        .iter()
        .find(|feature| feature.id.as_str() == id)
        .and_then(|feature| feature.name.clone())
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
