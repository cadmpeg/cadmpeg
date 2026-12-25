// SPDX-License-Identifier: Apache-2.0
//! Presentation graph walks refuse at the session recursion depth.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, DecodePolicy, ResourceDimension};
use cadmpeg_core::CodecError;

use crate::test_support::{
    assert_depth_refusal, p21_data, with_depth_limit, with_policy_context, with_service_context,
};

fn style_target_refuses(operation: &str) {
    let source = p21_data("#1=GEOMETRIC_SET('',(#2));#2=CARTESIAN_POINT('',(0.,0.,0.));");
    let (exchange, _) = with_service_context(source.as_bytes(), crate::parse::parse_inner)
        .expect("style set exchange");
    let refused = (0..=8).any(|limit| {
        with_depth_limit(source.as_bytes(), limit, |ctx| {
            matches!(
                super::super::expand_style_targets(
                    1,
                    &exchange,
                    &mut HashSet::new(),
                    &mut BTreeSet::new(),
                    ctx
                ),
                Err(CodecError::ResourceLimit(refusal))
                    if refusal.operation == operation
                        && refusal.dimension == ResourceDimension::RecursionDepth
            )
        })
    });
    assert!(refused, "no refusal for {operation}");
}

#[test]
fn presentation_style_target_walk_refuses_depth_limit() {
    style_target_refuses("step_presentation_style_target_walk");
}

fn style_graph_refuses(
    operation: &str,
    run: impl Fn(&crate::parse::Exchange, &DecodeContext<'_>) -> Result<(), CodecError>,
) {
    let source = p21_data(
        "#1=OVER_RIDING_STYLED_ITEM('',(),#2,#3);#2=CARTESIAN_POINT('',(0.,0.,0.));#3=STYLED_ITEM('',(),#2);#4=GEOMETRIC_SET('',(#2));#5=NULL_STYLE();",
    );
    assert_depth_refusal(source.as_bytes(), 0, operation, run);
}

#[test]
fn presentation_style_depth_walk_refuses_depth_limit() {
    style_graph_refuses("step_presentation_style_depth_walk", |exchange, ctx| {
        super::super::style_application_order(1, exchange, ctx).map(|_| ())
    });
}

#[test]
fn presentation_style_domain_walk_refuses_depth_limit() {
    style_graph_refuses("step_presentation_style_domain_walk", |exchange, ctx| {
        super::super::style_domain(4, exchange, &mut BTreeMap::new(), ctx).map(|_| ())
    });
}

#[test]
fn presentation_hidden_style_walk_refuses_depth_limit() {
    style_graph_refuses("step_presentation_hidden_style_walk", |exchange, ctx| {
        super::super::style_is_hidden(1, &BTreeSet::new(), exchange, &mut BTreeSet::new(), ctx)
            .map(|_| ())
    });
}

#[test]
fn presentation_style_inheritance_walk_refuses_depth_limit() {
    style_graph_refuses(
        "step_presentation_style_inheritance_walk",
        |exchange, ctx| {
            super::super::collect_style_ancestors(
                1,
                1,
                exchange,
                &mut Vec::new(),
                &mut HashMap::new(),
                ctx,
            )
        },
    );
}

#[test]
fn presentation_null_style_walk_refuses_depth_limit() {
    style_graph_refuses("step_presentation_null_style_walk", |exchange, ctx| {
        super::super::contains_null_style(
            &crate::parse::Value::Reference(5),
            exchange,
            &mut BTreeSet::new(),
            ctx,
        )
        .map(|_| ())
    });
}

fn invisible_body_refuses(operation: &str) {
    let source = p21_data("#1=ITEM();");
    let topology = with_policy_context(source.as_bytes(), &DecodePolicy::default(), |_, ctx| {
        let (exchange, _) = with_service_context(source.as_bytes(), crate::parse::parse_inner)
            .expect("invisibility exchange");
        let mut ir = cadmpeg_ir::document::CadIr::empty();
        let index = crate::reader::index::CarrierIndex::from_ir(&ir);
        crate::reader::topology::decode(&exchange, &mut ir, &index, ctx)
            .expect("setup topology")
            .value
    });
    assert_depth_refusal(source.as_bytes(), 0, operation, |exchange, ctx| {
        super::super::invisible_body_ids(1, exchange, &topology, &BTreeMap::new(), ctx)
    });
}

#[test]
fn presentation_invisible_body_walk_refuses_depth_limit() {
    invisible_body_refuses("step_presentation_invisible_body_walk");
}

#[test]
fn presentation_color_walk_refuses_depth_limit() {
    let source = p21_data("#1=COLOUR_RGB('red',1.,0.,0.);");
    assert_depth_refusal(
        source.as_bytes(),
        0,
        "step_presentation_color_walk",
        |exchange, ctx| {
            super::super::find_color(
                1,
                exchange,
                super::super::StyleDomain::Any,
                super::super::ColorSearchState {
                    active: &mut BTreeSet::new(),
                    cache: &mut super::super::ColorCache::default(),
                    losses: &mut Vec::new(),
                    invalid_surface_sides: &mut BTreeSet::new(),
                },
                ctx,
            )
        },
    );
}

#[test]
fn presentation_style_override_walk_refuses_depth_limit() {
    style_graph_refuses("step_presentation_style_override_walk", |exchange, ctx| {
        super::super::propagate_suppression(
            1,
            None,
            exchange,
            &mut std::collections::HashMap::new(),
            ctx,
        )
    });
}

#[test]
fn presentation_context_usage_walk_refuses_depth_limit() {
    let source = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;\
#1=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u1','','',#10,#11,$);\
#2=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u2','','',#11,#12,$);\
#3=SPECIFIED_HIGHER_USAGE_OCCURRENCE('s1','','',#10,#12,$,#1,#2);\
#4=PRODUCT_DEFINITION_SHAPE('','',#3);\
#5=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#6,#4);\
#6=ITEM();\
#10=ITEM();\
#11=ITEM();\
#12=ITEM();\
ENDSEC;END-ISO-10303-21;";
    let (exchange, _) =
        crate::test_support::with_service_context(source, crate::parse::parse_inner)
            .expect("shuo exchange");
    let ir = cadmpeg_ir::document::CadIr::empty();
    let graph = super::super::context::OccurrenceGraph::of(&ir);
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_recursion_depth = 0;
    let (ctx, _) =
        DecodeContext::from_root_bytes(source, &arena, &policy).expect("root fits policy");
    let result = super::super::context::resolve_context_occurrence(5, &exchange, &graph, &ctx);
    assert!(matches!(
        result,
        Err(CodecError::ResourceLimit(refusal))
            if refusal.dimension == ResourceDimension::RecursionDepth
                && refusal.operation == "step_presentation_context_usage_walk"
    ));
}
