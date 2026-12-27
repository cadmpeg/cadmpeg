use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::validate::geometry_consistency::check_edge_endpoint_consistency;
use crate::validate::identity_order::check_identity_and_order;
use crate::validate::referential_integrity::check_typed_references;
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::native::view::NativeView;
use cadmpeg_ir::report::check::Finding;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::validate) enum NestRules {
    Admission,
    All { caches: bool },
}

pub(in crate::validate) fn check(
    ctx: &DecodeContext<'_>,
    document: NativeView<'_>,
    topology: Topology,
    closed: Option<&BTreeSet<&str>>,
    rules: NestRules,
) -> Result<Vec<Finding>, CodecError> {
    check_with_schedule(ctx, document, topology, closed, rules, None)
}

pub(in crate::validate) fn check_with_schedule(
    ctx: &DecodeContext<'_>,
    document: NativeView<'_>,
    topology: Topology,
    closed: Option<&BTreeSet<&str>>,
    rules: NestRules,
    schedule: Option<cadmpeg_core::parallelism::Schedule>,
) -> Result<Vec<Finding>, CodecError> {
    let _depth = ctx.enter_nested("nested topology validation")?;
    let _running = crate::validate::Running::enter(None);
    let mut alone = CadIr::empty();
    alone.fragment = document.ir.fragment;
    alone.tolerances = document.ir.tolerances;
    alone.geometry = topology;
    let index = ModelIndex::build(&alone);
    let mut findings = Vec::new();
    if let Some(file_keys) = closed {
        check_identity_and_order(&index, file_keys, &mut findings)?;
        super::check_references(ctx, &alone, &index, &mut findings)?;
        check_typed_references(ctx, &alone, &index, &mut findings)?;
    }
    match rules {
        NestRules::Admission => {
            super::graphs::check_coedge_pairing(&alone, &mut findings, None)?;
            super::graphs::check_shell_connectivity(&index, &mut findings, None);
            super::graphs::check_wire_topology(&alone, &mut findings, None);
            check_edge_endpoint_consistency(ctx, &index, &mut findings, None)?;
        }
        NestRules::All { caches } => {
            super::super::check_topology_rules(
                ctx,
                &index,
                document,
                caches,
                super::super::Scope::All,
                schedule,
                &mut findings,
            )?;
        }
    }
    Ok(findings)
}

#[cfg(test)]
mod tests {
    #[test]
    fn nested_topology_validation_propagates_the_callers_depth_limit() {
        let mut policy = cadmpeg_core::decode::DecodePolicy::service();
        policy.limits.max_recursion_depth = 0;
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let ir = cadmpeg_ir::document::CadIr::empty();
        let error = super::check(
            &ctx,
            cadmpeg_ir::native::view::NativeView::new(&ir, None),
            cadmpeg_ir::document::Topology::default(),
            Some(&std::collections::BTreeSet::new()),
            super::NestRules::All { caches: true },
        )
        .unwrap_err();
        assert!(matches!(error, cadmpeg_core::CodecError::ResourceLimit(_)));
    }

    #[test]
    fn a_nest_reads_the_file_keys_of_the_document_that_holds_it() {
        let topology = cadmpeg_ir::document::Topology {
            bodies: vec![cadmpeg_ir::topology::Body {
                unstated: None,
                id: "f3d:member.f3d@brep:entity#1".try_into().unwrap(),
                kind: cadmpeg_ir::topology::BodyKind::Solid,
                transform: None,
                name: None,
                color: None,
                visible: None,
            }],
            ..cadmpeg_ir::document::Topology::default()
        };
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let ir = cadmpeg_ir::document::CadIr::empty();
        let unqualified = |file_keys: &std::collections::BTreeSet<&str>| {
            super::check(
                &ctx,
                cadmpeg_ir::native::view::NativeView::new(&ir, None),
                topology.clone(),
                Some(file_keys),
                super::NestRules::All { caches: true },
            )
            .unwrap()
            .iter()
            .filter(|finding| finding.rule.as_str() == "products.entity-id-scope-key-names-no-file")
            .count()
        };
        assert_eq!(
            unqualified(&std::collections::BTreeSet::from(["member.f3d"])),
            0
        );
        assert_eq!(unqualified(&std::collections::BTreeSet::new()), 1);
    }
}
