// SPDX-License-Identifier: Apache-2.0
//! Validation of body links, subentity tags, history graphs, and thread offsets.

use super::{push_constant_finding, Ctx};
use crate::history;
use cadmpeg_f3d_native::native::topology_faults::{topology_faults, TopologyFault};
use cadmpeg_f3d_native::records::sketch_links::faults::{
    design_link_faults, subentity_tag_faults, LinkFault,
};
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

pub(super) fn validate_body_links(ctx: &Ctx<'_, '_>, findings: &mut Vec<Finding>) {
    push_link_faults(
        findings,
        design_link_faults(&ctx.ir.geometry, &ctx.native.persistent_design_links),
        "Fusion persistent body link has an invalid target or group payload",
        "Fusion persistent body links have noncanonical history ordering",
    );
}

pub(super) fn validate_subentity_tags(ctx: &Ctx<'_, '_>, findings: &mut Vec<Finding>) {
    push_link_faults(
        findings,
        subentity_tag_faults(&ctx.ir.geometry, &ctx.native.persistent_subentity_tags),
        "Fusion persistent subentity tag has an invalid target or group payload",
        "Fusion persistent subentity tags have noncanonical group ordering",
    );
}

fn push_link_faults(
    findings: &mut Vec<Finding>,
    faults: Vec<LinkFault<'_>>,
    target: &'static str,
    ordinals: &'static str,
) {
    for fault in faults {
        let (message, entity) = match &fault {
            LinkFault::Target(id) => (target, Some(*id)),
            LinkFault::Ordinals(ids) => (ordinals, ids.first().copied()),
        };
        push_constant_finding(
            findings,
            Check::NativeLinks,
            message,
            entity.map(str::to_owned),
        );
    }
}

pub(super) fn validate_topology_metadata(ctx: &Ctx<'_, '_>, findings: &mut Vec<Finding>) {
    for (fault, ids) in topology_faults(&ctx.ir.geometry, ctx.native) {
        let message = match fault {
            TopologyFault::Target => "Fusion topology metadata names a missing record",
            TopologyFault::Shared => "Fusion topology metadata repeats an earlier record",
            TopologyFault::Untransformed => {
                "Fusion transform hints name a body without a transform"
            }
            TopologyFault::WireMembers => {
                "Fusion wire metadata names members that its shell does not hold"
            }
        };
        for id in ids {
            push_constant_finding(findings, Check::NativeLinks, message, Some(id));
        }
    }
}

pub(super) fn validate_history_graphs(ctx: &Ctx, findings: &mut Vec<Finding>) {
    let native = ctx.native;
    if ctx.ir.fragment
        && native.asm_histories.is_empty()
        && native
            .design_parameter_scopes
            .iter()
            .any(|scope| scope.history_state_id().is_some())
    {
        findings.push(Finding {
 rule: cadmpeg_ir::rule_name!("f3d/links.skipped-f3d-history-state-links-f3d"), check: Check::FragmentSkipped, severity: Severity::Info,
            entity: None, related: Vec::new(),
            message: "skipped f3d.history_state_links and f3d.historical_candidates: cited ASM states are outside this fragment".into() });
    }
    for history in &native.asm_histories {
        if let Err(error) = history.check_transitions() {
            findings.push(Finding {
                rule: cadmpeg_ir::rule_name!("f3d/links.fusion-asm-history-transition-invalid"),
                check: Check::NativeLinks,
                severity: Severity::Error,
                message: format!("Fusion ASM history transition is invalid: {error:?}"),
                entity: Some(history.id.clone()),
                related: Vec::new(),
            });
        }
        let coherent = history::graph_is_coherent(history);
        if !coherent {
            push_constant_finding(
                findings,
                Check::NativeLinks,
                "Fusion ASM history graph is not a coherent doubly linked state chain",
                Some(history.id.clone()),
            );
        }
    }
}
