// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg query history`: current states and stored evaluations.
//!
//! Rows follow scope order, then timeline position. `name` is the name of
//! the feature the row's position follows. `bodies` counts the bodies of
//! the resolved state: an evaluation's base chain composed with its deltas.
//! It is absent where the evaluation stores no content or its chain does
//! not resolve. `base_depth` is the length of an evaluation's base chain;
//! it is absent for a cycle or a missing base. A current state and an
//! evaluation with no content have depth 0.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use anyhow::Result;
use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::edit::state_view::EvaluationResolver;
use cadmpeg_ir::design::edit::DesignDependencies;
use cadmpeg_ir::design::evaluation::{CurrentState, Evaluation, StateBase, StateContent};
use cadmpeg_ir::design::ids::{ConfigurationId, EvaluationId};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::CadIr;
use cadmpeg_registry::InputCatalog;
use clap::Args;

use super::features::status_text;
use super::semantic::{self, scope_choices, Cell, ScopeChoice, Table};
use crate::application::refusal::ApplicationError;

const HEADER: &[&str] = &[
    "scope",
    "configuration",
    "kind",
    "id",
    "name",
    "position",
    "status",
    "base",
    "bodies",
    "base_depth",
];

const AFTER_TIMELINE: i64 = i64::MAX;

/// Arguments for `query history`.
#[derive(Debug, Args)]
pub(crate) struct HistoryArgs {
    /// CADIR document, native CAD file, or `-` for CADIR JSON on standard input.
    #[arg(value_name = "FILE")]
    file: PathBuf,
    /// Write the JSON command report to standard output.
    #[arg(long)]
    json: bool,
    /// Product definition: exact id, label, source name, or unique id suffix.
    #[arg(long, value_name = "ID")]
    scope: Option<String>,
    /// Configuration: exact id, name, or unique id suffix.
    ///
    /// With no `--config`, every evaluation and current state is a row. A
    /// configuration of this scope keeps evaluations of that configuration,
    /// and keeps current states only when it is the active configuration.
    /// A configuration of another scope leaves this scope on its active
    /// configuration.
    #[arg(long, value_name = "ID")]
    config: Option<String>,
    /// Native decode selection.
    #[command(flatten)]
    decode: super::load::QueryDecodeArgs,
}

/// Runs `query history`.
pub(super) fn run(inputs: &InputCatalog, args: &HistoryArgs) -> Result<(), ApplicationError> {
    let ir = semantic::load_design(inputs, &args.file, &args.decode, "history")?;
    render(&ir, args).map_err(ApplicationError::from)
}

fn render(ir: &CadIr, args: &HistoryArgs) -> Result<()> {
    let choices = scope_choices(ir, args.scope.as_deref(), args.config.as_deref())?;
    semantic::emit(args.json, &table(ir, &choices, args.config.is_some())?)
}

struct Placed {
    scope_index: usize,
    rank: i64,
    sub: u8,
    sort_id: String,
    row: Vec<Cell>,
}

fn table(ir: &CadIr, choices: &[ScopeChoice], config_selected: bool) -> Result<Table> {
    let dependencies = ir.design_dependencies()?;
    let mut depths = BaseDepths {
        by_id: ir
            .design
            .evaluations
            .iter()
            .map(|record| (record.id.clone(), record))
            .collect(),
        known: BTreeMap::new(),
    };
    let mut resolver = ir.evaluation_resolver();
    let mut placed = Vec::new();
    for (scope_index, choice) in choices.iter().enumerate() {
        let ranks = feature_ranks(ir, &dependencies, &choice.definition);
        for evaluation in &ir.design.evaluations {
            if evaluation.scope != choice.definition
                || !keep_evaluation(choice, config_selected, evaluation.configuration.as_ref())
            {
                continue;
            }
            placed.push(evaluation_row(
                ir,
                &mut resolver,
                scope_index,
                evaluation,
                &ranks,
                &mut depths,
            ));
        }
        if !keep_current(choice, config_selected) {
            continue;
        }
        let scope = ir
            .design
            .scopes
            .iter()
            .find(|scope| scope.definition == choice.definition);
        for current in scope.into_iter().flat_map(|scope| &scope.current) {
            placed.push(current_row(ir, choice, scope_index, current, &ranks));
        }
    }
    placed.sort_by(|left, right| {
        (left.scope_index, left.rank, left.sub, left.sort_id.as_str()).cmp(&(
            right.scope_index,
            right.rank,
            right.sub,
            right.sort_id.as_str(),
        ))
    });
    Ok(Table {
        view: "history",
        header: HEADER,
        json_only: &[],
        rows: placed.into_iter().map(|row| row.row).collect(),
        empty_note: "(no history)",
    })
}

fn keep_evaluation(
    choice: &ScopeChoice,
    config_selected: bool,
    configuration: Option<&ConfigurationId>,
) -> bool {
    !config_selected || configuration == choice.configuration.as_ref()
}

fn keep_current(choice: &ScopeChoice, config_selected: bool) -> bool {
    !config_selected || !choice.requested || choice.configuration == choice.active
}

fn evaluation_row(
    ir: &CadIr,
    resolver: &mut EvaluationResolver<'_>,
    scope_index: usize,
    evaluation: &Evaluation,
    ranks: &Ranks,
    depths: &mut BaseDepths<'_>,
) -> Placed {
    let position = evaluated_text(&evaluation.of);
    let feature = match &evaluation.of {
        Evaluated::Tool(id) => Some(id.as_str()),
        Evaluated::State(position) => position_feature(position),
    };
    let bodies = evaluation.content.as_ref().and_then(|_| {
        resolver
            .resolve(&evaluation.id, &ResourceLimits::default())
            .ok()
            .map(|state| state.records().bodies.len())
    });
    let row = vec![
        Cell::text(evaluation.scope.as_str()),
        Cell::optional(
            evaluation
                .configuration
                .as_ref()
                .map(ConfigurationId::as_str),
        ),
        Cell::text("evaluation"),
        Cell::text(evaluation.id.as_str()),
        Cell::optional(feature.and_then(|id| feature_name(ir, id))),
        Cell::text(position),
        Cell::text(status_text(evaluation.status)),
        Cell::optional(base_text(evaluation.content.as_ref())),
        bodies.map_or_else(Cell::null, Cell::count),
        depths
            .of(&evaluation.id)
            .map_or_else(Cell::null, Cell::count),
    ];
    Placed {
        scope_index,
        rank: evaluated_rank(&evaluation.of, ranks),
        sub: match &evaluation.of {
            Evaluated::Tool(_) => 0,
            Evaluated::State(Position::After(Member::Container(_))) => 2,
            Evaluated::State(_) => 1,
        },
        sort_id: evaluation.id.as_str().to_owned(),
        row,
    }
}

fn current_row(
    ir: &CadIr,
    choice: &ScopeChoice,
    scope_index: usize,
    current: &CurrentState,
    ranks: &Ranks,
) -> Placed {
    let position = position_text(&current.at);
    let row = vec![
        Cell::text(choice.definition.as_str()),
        Cell::optional(choice.active.as_ref().map(ConfigurationId::as_str)),
        Cell::text("current_state"),
        Cell::text(position.clone()),
        Cell::optional(position_feature(&current.at).and_then(|id| feature_name(ir, id))),
        Cell::text(position.clone()),
        Cell::text(status_text(current.status)),
        Cell::null(),
        Cell::count(current.bodies.len()),
        Cell::count(0),
    ];
    Placed {
        scope_index,
        rank: position_rank(&current.at, ranks),
        sub: 3,
        sort_id: position,
        row,
    }
}

fn base_text(content: Option<&StateContent>) -> Option<String> {
    Some(match &content?.base {
        StateBase::Empty => "empty".to_owned(),
        StateBase::Current(position) => format!("current:{}", position_text(position)),
        StateBase::Evaluation(id) => id.as_str().to_owned(),
    })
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

fn evaluated_text(of: &Evaluated) -> String {
    match of {
        Evaluated::State(position) => position_text(position),
        Evaluated::Tool(id) => format!("tool:{}", id.as_str()),
    }
}

fn position_feature(position: &Position) -> Option<&str> {
    match position {
        Position::After(Member::Feature(id)) => Some(id.as_str()),
        Position::After(Member::Container(_)) | Position::Start(_) => None,
    }
}

fn feature_name<'a>(ir: &'a CadIr, id: &str) -> Option<&'a str> {
    ir.design
        .features
        .iter()
        .find(|feature| feature.id.as_str() == id)
        .and_then(|feature| feature.name.as_deref())
}

struct Ranks {
    features: BTreeMap<String, i64>,
    containers: BTreeMap<String, i64>,
    roots: BTreeSet<String>,
}

fn feature_ranks(
    ir: &CadIr,
    dependencies: &DesignDependencies,
    scope: &ProductDefinitionId,
) -> Ranks {
    let timeline = dependencies.scope_timeline(scope);
    let mut features = BTreeMap::new();
    let mut containers: BTreeMap<String, i64> = BTreeMap::new();
    for (index, entry) in timeline.iter().enumerate() {
        let rank = i64::try_from(index).unwrap_or(AFTER_TIMELINE);
        features.insert(entry.feature.as_str().to_owned(), rank);
        let slot = containers
            .entry(entry.container.as_str().to_owned())
            .or_insert(rank);
        if rank > *slot {
            *slot = rank;
        }
    }
    propagate_container_ranks(ir, &mut containers);
    let roots = ir
        .design
        .scopes
        .iter()
        .find(|record| &record.definition == scope)
        .map(|record| {
            record
                .roots
                .iter()
                .map(|id| id.as_str().to_owned())
                .collect()
        })
        .unwrap_or_default();
    Ranks {
        features,
        containers,
        roots,
    }
}

fn propagate_container_ranks(ir: &CadIr, containers: &mut BTreeMap<String, i64>) {
    let mut parents: BTreeMap<String, String> = BTreeMap::new();
    for container in &ir.design.containers {
        let id = container.id().as_str();
        for member in members_of(container) {
            let Member::Container(child) = member else {
                continue;
            };
            parents
                .entry(child.as_str().to_owned())
                .or_insert_with(|| id.to_owned());
        }
    }
    let seeds: Vec<(String, i64)> = containers
        .iter()
        .map(|(id, rank)| (id.clone(), *rank))
        .collect();
    for (mut current, rank) in seeds {
        let mut seen = BTreeSet::new();
        while let Some(parent) = parents.get(&current).cloned() {
            if !seen.insert(parent.clone()) {
                break;
            }
            let slot = containers.entry(parent.clone()).or_insert(rank);
            if rank > *slot {
                *slot = rank;
            }
            current = parent;
        }
    }
}

fn members_of(container: &Container) -> Vec<&Member> {
    match container {
        Container::Ordered { members, .. } => members.iter().collect(),
        Container::Unordered { members, .. } | Container::Unstated { members, .. } => {
            members.iter().collect()
        }
    }
}

fn evaluated_rank(of: &Evaluated, ranks: &Ranks) -> i64 {
    match of {
        Evaluated::Tool(id) => ranks
            .features
            .get(id.as_str())
            .copied()
            .unwrap_or(AFTER_TIMELINE),
        Evaluated::State(position) => position_rank(position, ranks),
    }
}

fn position_rank(position: &Position, ranks: &Ranks) -> i64 {
    match position {
        Position::Start(id) if ranks.roots.contains(id.as_str()) => -1,
        Position::After(Member::Feature(id)) => ranks
            .features
            .get(id.as_str())
            .copied()
            .unwrap_or(AFTER_TIMELINE),
        Position::After(Member::Container(id)) => ranks
            .containers
            .get(id.as_str())
            .copied()
            .unwrap_or(AFTER_TIMELINE),
        Position::Start(_) => AFTER_TIMELINE,
    }
}

/// The base depths of evaluations, each read once.
struct BaseDepths<'a> {
    by_id: BTreeMap<EvaluationId, &'a Evaluation>,
    known: BTreeMap<&'a EvaluationId, Option<usize>>,
}

impl BaseDepths<'_> {
    fn of(&mut self, id: &EvaluationId) -> Option<usize> {
        let mut chain = Vec::new();
        let mut next = self.by_id.get(id).copied();
        let mut depth = loop {
            // A missing base.
            let Some(evaluation) = next else {
                break None;
            };
            if let Some(known) = self.known.get(&evaluation.id) {
                break *known;
            }
            let Some(content) = &evaluation.content else {
                break Some(0);
            };
            // The depth holds for an evaluation that this chain reaches
            // again, whose base chain is a cycle.
            self.known.insert(&evaluation.id, None);
            chain.push(&evaluation.id);
            match &content.base {
                StateBase::Empty | StateBase::Current(_) => break Some(0),
                StateBase::Evaluation(base) => next = self.by_id.get(base).copied(),
            }
        };
        for id in chain.into_iter().rev() {
            depth = depth.and_then(|depth| depth.checked_add(1));
            self.known.insert(id, depth);
        }
        depth
    }
}
