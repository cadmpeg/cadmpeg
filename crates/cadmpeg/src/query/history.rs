// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg query history`: current states and stored evaluations.
//!
//! Rows follow scope order, then timeline position. JSON rows add `name` and
//! `base_depth`, the length of an evaluation's base chain. A cycle or a
//! missing base is `null`. A current state and an evaluation with no content
//! have depth 0.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use anyhow::Result;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::edit::DesignDependencies;
use cadmpeg_ir::design::evaluation::{Evaluation, EvaluationStatus, StateBase, StateContent};
use cadmpeg_ir::design::ids::{ConfigurationId, EvaluationId};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::CadIr;
use cadmpeg_registry::InputCatalog;
use clap::Args;

use super::semantic::{
    self, cells, count_json, count_text, definition_label, edit, json_text, json_u64, object,
    scope_choices, yes_no, ScopeChoice, Table,
};
use crate::application::refusal::ApplicationError;

const HEADER: &[&str] = &[
    "scope",
    "configuration",
    "kind",
    "id",
    "position",
    "status",
    "base",
    "has_content",
    "bodies",
];

const AFTER_TIMELINE: i64 = i64::MAX;

/// Arguments for `query history`.
#[derive(Debug, Args)]
pub(crate) struct HistoryArgs {
    /// CADIR document, native CAD file, or `-` for CADIR JSON on standard input.
    #[arg(value_name = "FILE")]
    file: PathBuf,
    /// Print the query envelope instead of the table.
    #[arg(long)]
    json: bool,
    /// Product definition: exact id, unique definition name, or unique id suffix.
    #[arg(long, value_name = "ID")]
    scope: Option<String>,
    /// Configuration: exact id, unique name, or unique id suffix.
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
    row: Vec<String>,
    json: serde_json::Value,
}

struct Fields<'a> {
    scope: &'a str,
    configuration: &'a str,
    kind: &'a str,
    id: &'a str,
    position: &'a str,
    status: &'a str,
    base: &'a str,
    has_content: &'a str,
    bodies: usize,
    base_depth: Option<u64>,
    name: &'a str,
}

fn table(ir: &CadIr, choices: &[ScopeChoice], config_selected: bool) -> Result<Table> {
    let dependencies = ir.design_dependencies().map_err(edit)?;
    let by_id = evaluation_index(ir);
    let mut placed = Vec::new();
    for (scope_index, choice) in choices.iter().enumerate() {
        collect_scope(
            ir,
            &dependencies,
            &by_id,
            scope_index,
            choice,
            config_selected,
            &mut placed,
        )?;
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
        rows: placed.iter().map(|row| row.row.clone()).collect(),
        json_rows: placed.iter().map(|row| row.json.clone()).collect(),
        empty_note: "(no history)",
    })
}

fn collect_scope(
    ir: &CadIr,
    dependencies: &DesignDependencies,
    by_id: &BTreeMap<EvaluationId, &Evaluation>,
    scope_index: usize,
    choice: &ScopeChoice,
    config_selected: bool,
    placed: &mut Vec<Placed>,
) -> Result<()> {
    let ranks = feature_ranks(ir, dependencies, &choice.definition);
    for evaluation in &ir.design.evaluations {
        if evaluation.scope != choice.definition {
            continue;
        }
        if !keep_evaluation(choice, config_selected, evaluation.configuration.as_ref()) {
            continue;
        }
        placed.push(evaluation_row(
            ir,
            scope_index,
            choice,
            evaluation,
            &ranks,
            by_id,
        )?);
    }
    if !keep_current(choice, config_selected) {
        return Ok(());
    }
    let Some(scope) = ir
        .design
        .scopes
        .iter()
        .find(|scope| scope.definition == choice.definition)
    else {
        return Ok(());
    };
    for current in &scope.current {
        placed.push(current_row(ir, choice, scope_index, current, &ranks)?);
    }
    Ok(())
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
    scope_index: usize,
    choice: &ScopeChoice,
    evaluation: &Evaluation,
    ranks: &Ranks,
    by_id: &BTreeMap<EvaluationId, &Evaluation>,
) -> Result<Placed> {
    let position = evaluated_text(&evaluation.of);
    let name = evaluated_name(ir, &evaluation.of);
    let base = base_text(evaluation.content.as_ref());
    let bodies = evaluation
        .content
        .as_ref()
        .map_or(0, |content| content.delta.records.bodies.len());
    let fields = Fields {
        scope: choice.definition.as_str(),
        configuration: text_of(evaluation.configuration.as_ref()),
        kind: "evaluation",
        id: evaluation.id.as_str(),
        position: &position,
        status: status_text(evaluation.status),
        base: &base,
        has_content: yes_no(evaluation.content.is_some()),
        bodies,
        base_depth: base_depth(by_id, &evaluation.id),
        name: &name,
    };
    let (row, json) = emit_fields(&fields)?;
    Ok(Placed {
        scope_index,
        rank: evaluated_rank(&evaluation.of, ranks),
        sub: match &evaluation.of {
            Evaluated::Tool(_) => 0,
            Evaluated::State(Position::After(Member::Container(_))) => 2,
            Evaluated::State(_) => 1,
        },
        sort_id: evaluation.id.as_str().to_owned(),
        row,
        json,
    })
}

fn current_row(
    ir: &CadIr,
    choice: &ScopeChoice,
    scope_index: usize,
    current: &cadmpeg_ir::design::evaluation::CurrentState,
    ranks: &Ranks,
) -> Result<Placed> {
    let position = position_text(&current.at);
    let name = definition_label(ir, &choice.definition).unwrap_or_default();
    let fields = Fields {
        scope: choice.definition.as_str(),
        configuration: text_of(choice.active.as_ref()),
        kind: "current",
        id: &position,
        position: &position,
        status: status_text(current.status),
        base: "",
        has_content: "yes",
        bodies: current.bodies.len(),
        base_depth: Some(0),
        name: &name,
    };
    let (row, json) = emit_fields(&fields)?;
    Ok(Placed {
        scope_index,
        rank: position_rank(&current.at, ranks),
        sub: 3,
        sort_id: position,
        row,
        json,
    })
}

fn emit_fields(fields: &Fields<'_>) -> Result<(Vec<String>, serde_json::Value)> {
    let bodies = count_text(fields.bodies)?;
    let row = cells(&[
        fields.scope,
        fields.configuration,
        fields.kind,
        fields.id,
        fields.position,
        fields.status,
        fields.base,
        fields.has_content,
        &bodies,
    ]);
    let depth = match fields.base_depth {
        Some(depth) => json_u64(depth),
        None => serde_json::Value::Null,
    };
    let json = object(vec![
        ("scope", json_text(fields.scope)),
        ("configuration", json_text(fields.configuration)),
        ("kind", json_text(fields.kind)),
        ("id", json_text(fields.id)),
        ("position", json_text(fields.position)),
        ("status", json_text(fields.status)),
        ("base", json_text(fields.base)),
        ("has_content", json_text(fields.has_content)),
        ("bodies", count_json(fields.bodies)?),
        ("base_depth", depth),
        ("name", json_text(fields.name)),
    ]);
    Ok((row, json))
}

fn text_of(id: Option<&ConfigurationId>) -> &str {
    id.map_or("", |id| id.as_str())
}

fn status_text(status: EvaluationStatus) -> &'static str {
    match status {
        EvaluationStatus::Current => "current",
        EvaluationStatus::Stale => "stale",
        EvaluationStatus::Failed => "failed",
    }
}

fn base_text(content: Option<&StateContent>) -> String {
    let Some(content) = content else {
        return String::new();
    };
    match &content.base {
        StateBase::Empty => "empty".to_owned(),
        StateBase::Current(position) => format!("current:{}", position_text(position)),
        StateBase::Evaluation(id) => id.as_str().to_owned(),
    }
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

fn evaluated_name(ir: &CadIr, of: &Evaluated) -> String {
    let id = match of {
        Evaluated::Tool(id) => id.as_str(),
        Evaluated::State(Position::After(Member::Feature(id))) => id.as_str(),
        Evaluated::State(_) => return String::new(),
    };
    feature_name(ir, id)
}

fn feature_name(ir: &CadIr, id: &str) -> String {
    ir.design
        .features
        .iter()
        .find(|feature| feature.id.as_str() == id)
        .and_then(|feature| feature.name.clone())
        .unwrap_or_default()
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

fn evaluation_index(ir: &CadIr) -> BTreeMap<EvaluationId, &Evaluation> {
    ir.design
        .evaluations
        .iter()
        .map(|record| (record.id.clone(), record))
        .collect()
}

fn base_depth(by_id: &BTreeMap<EvaluationId, &Evaluation>, id: &EvaluationId) -> Option<u64> {
    depth_of(by_id, id, &mut BTreeSet::new())
}

fn depth_of(
    by_id: &BTreeMap<EvaluationId, &Evaluation>,
    id: &EvaluationId,
    seen: &mut BTreeSet<EvaluationId>,
) -> Option<u64> {
    let evaluation = by_id.get(id)?;
    let Some(content) = &evaluation.content else {
        return Some(0);
    };
    if !seen.insert(id.clone()) {
        return None;
    }
    match &content.base {
        StateBase::Empty | StateBase::Current(_) => Some(1),
        StateBase::Evaluation(base) => depth_of(by_id, base, seen)?.checked_add(1),
    }
}
