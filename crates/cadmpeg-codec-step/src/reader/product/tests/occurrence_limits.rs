// SPDX-License-Identifier: Apache-2.0
//! Product occurrence expansion stops at its local limits and reports a loss.

use std::fmt::Write as _;

use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_ir::unknown::part::Cause;

use super::super::MAX_OCCURRENCES;
use crate::loss::StepLossCode;
use crate::lost::Lost;
use crate::test_support::has_loss;

fn given_up(exchange: &crate::parse::Exchange) -> Vec<(u64, Cause, String)> {
    exchange
        .lost()
        .take()
        .instances
        .into_iter()
        .filter_map(|(id, lost)| match lost {
            Lost::GivenUp { cause, error } => Some((id, cause, error)),
            Lost::Dropped { .. } => None,
        })
        .collect()
}

type Expand<'a> = dyn FnMut(
        &mut cadmpeg_ir::CadIr,
        usize,
    ) -> Result<
        crate::reader::StageOutcome<super::super::ProductData>,
        cadmpeg_core::CodecError,
    > + 'a;

fn with_decoded_carriers(
    source: &[u8],
    policy: &DecodePolicy,
    check: impl FnOnce(
        &crate::parse::Exchange,
        cadmpeg_ir::CadIr,
        &cadmpeg_core::decode::DecodeContext<'_>,
        &mut Expand<'_>,
    ),
) {
    crate::test_support::with_policy_context(source, policy, |source, ctx| {
        let (exchange, _) = crate::parse::parse_inner(source, ctx).expect("valid product source");
        let mut ir = cadmpeg_ir::CadIr::empty();
        let (geometry, _) = crate::reader::geometry::decode(&exchange, &mut ir, ctx).unwrap();
        let index = crate::reader::index::CarrierIndex::from_ir(&ir);
        let topology = crate::reader::topology::decode(&exchange, &mut ir, &index, ctx).unwrap();
        let mut admitted = 0;
        check(&exchange, ir, ctx, &mut |ir, limit| {
            super::super::decode(
                &exchange,
                &geometry.value,
                &topology.value,
                ir,
                ctx,
                &mut admitted,
                limit,
            )
        });
    });
}

fn occurrence_output_truncates(source: &[u8]) {
    with_decoded_carriers(
        source,
        &DecodePolicy::service(),
        |exchange, mut ir, ctx, expand| {
            expand(&mut ir, MAX_OCCURRENCES).expect("initial assembly fits");
            let limit = ir.model.occurrences.len();
            let outcome =
                expand(&mut ir, limit).expect("the occurrence limit truncates instead of refusing");
            let stated = format!("limit of {limit} occurrences");
            let noted = has_loss(
                &outcome.losses,
                StepLossCode::OccurrenceExpansionOutputTruncated.kind(),
                &[&stated],
            );
            let usage_given_up = given_up(exchange)
                .iter()
                .any(|(_, cause, error)| *cause == Cause::Undecoded && error.contains(&stated));
            assert!(noted != usage_given_up, "one entry states the truncation");
            assert_eq!(ctx.resource_refusal(), None);
            assert_eq!(ir.model.occurrences.len(), limit);
        },
    );
}

#[test]
fn document_root_occurrence_output_limit_truncates_with_a_loss() {
    let source = std::str::from_utf8(super::PRODUCT_STRING_LIMIT_SOURCE)
        .expect("ASCII source")
        .replace(
            "#10=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u','Child instance','',#6,#9,$);",
            "",
        );
    occurrence_output_truncates(source.as_bytes());
}

#[test]
fn child_occurrence_output_limit_truncates_with_a_loss() {
    occurrence_output_truncates(super::PRODUCT_STRING_LIMIT_SOURCE);
}

fn assembly_chain(levels: u64) -> Vec<u8> {
    let mut data = String::from(
        "#1=APPLICATION_CONTEXT('mechanical design');#2=PRODUCT_CONTEXT('',#1,'mechanical');#3=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');",
    );
    for level in 0..levels {
        let base = 10 + level * 10;
        write!(
            data,
            "#{base}=PRODUCT('P{level}','Part {level}','',(#2));#{}=PRODUCT_DEFINITION_FORMATION('','',#{base});#{}=PRODUCT_DEFINITION('part','',#{},#3);",
            base + 1,
            base + 2,
            base + 1,
        )
        .expect("write product fixture");
        if level > 0 {
            write!(
                data,
                "#{}=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u{level}','','',#{},#{},$);",
                base + 3,
                base - 8,
                base + 2,
            )
            .expect("write usage fixture");
        }
    }
    format!("ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;{data}ENDSEC;END-ISO-10303-21;").into_bytes()
}

fn fanned_assembly(chain: u64, fan: u64) -> Vec<u8> {
    let mut data = String::from(
        "#1=APPLICATION_CONTEXT('mechanical design');#2=PRODUCT_CONTEXT('',#1,'mechanical');#3=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');",
    );
    let last = chain + fan;
    for level in 0..=last {
        let base = 10 + level * 10;
        write!(
            data,
            "#{base}=PRODUCT('P{level}','Part {level}','',(#2));#{}=PRODUCT_DEFINITION_FORMATION('','',#{base});#{}=PRODUCT_DEFINITION('part','',#{},#3);",
            base + 1,
            base + 2,
            base + 1,
        )
        .expect("write product fixture");
        let copies = match level {
            0 => 0,
            level if level > chain => 2,
            _ => 1,
        };
        for copy in 0..copies {
            write!(
                data,
                "#{}=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u{level}','','',#{},#{},$);",
                base + 3 + copy,
                base - 8,
                base + 2,
            )
            .expect("write usage fixture");
        }
    }
    write!(
        data,
        "#5=NEXT_ASSEMBLY_USAGE_OCCURRENCE('back','','',#{},#512,$);",
        12 + last * 10
    )
    .expect("write cycle fixture");
    format!("ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;{data}ENDSEC;END-ISO-10303-21;").into_bytes()
}

#[test]
fn a_cycle_beside_a_root_is_given_up() {
    let source = String::from_utf8(assembly_chain(4)).unwrap();
    let source = source.replace("'u2','','',#22,#32", "'u2','','',#42,#32");
    with_decoded_carriers(
        source.as_bytes(),
        &DecodePolicy::service(),
        |exchange, mut ir, _, expand| {
            expand(&mut ir, MAX_OCCURRENCES).expect("the assembly expands");
            assert_eq!(ir.model.occurrences.len(), 1);
            let cyclic = given_up(exchange)
                .into_iter()
                .filter(|(_, cause, error)| {
                    *cause == Cause::Unreadable && error.contains("no root product definition")
                })
                .map(|(id, _, _)| id)
                .collect::<Vec<_>>();
            assert_eq!(cyclic, [33, 43]);
        },
    );
}

#[test]
fn deep_occurrence_paths_keep_depth_and_cycle_checks() {
    let source = fanned_assembly(100, 10);
    with_decoded_carriers(
        &source,
        &DecodePolicy::service(),
        |exchange, mut ir, _, expand| {
            let outcome = expand(&mut ir, MAX_OCCURRENCES).expect("the assembly expands");
            // One occurrence per usage: a definition's children are stated once,
            // however many paths reach it (§8.1). The back usage is checked once.
            assert_eq!(ir.model.occurrences.len(), 100 + 2 * 10);
            let given_up = given_up(exchange);
            assert_eq!(
                given_up
                    .iter()
                    .filter(|(id, cause, error)| *id == 5
                        && *cause == Cause::Unreadable
                        && error.ends_with("NAUO #5 closes an assembly definition cycle"))
                    .count(),
                1
            );
            assert!(!given_up
                .iter()
                .any(|(_, _, error)| error.contains("recursion depth limit")));
            assert!(!outcome
                .losses
                .iter()
                .any(|loss| loss.message.contains("closes an assembly definition cycle")));
        },
    );
}

#[test]
fn occurrence_paths_stop_at_the_session_depth_with_a_loss() {
    let source = assembly_chain(6);
    let mut policy = DecodePolicy::service();
    policy.limits.max_recursion_depth = 4;
    with_decoded_carriers(&source, &policy, |exchange, mut ir, ctx, expand| {
        let outcome = expand(&mut ir, MAX_OCCURRENCES)
            .expect("a deep assembly truncates instead of refusing");
        assert_eq!(ir.model.occurrences.len(), 3);
        let truncated = given_up(exchange)
            .into_iter()
            .filter(|(_, _, error)| error.contains("past the recursion depth limit"))
            .map(|(id, cause, _)| (id, cause))
            .collect::<Vec<_>>();
        assert_eq!(truncated, [(53, Cause::Undecoded)]);
        assert!(!outcome
            .losses
            .iter()
            .any(|loss| loss.message.contains("recursion depth limit")));
        assert_eq!(ctx.resource_refusal(), None);
    });
}

#[test]
fn multi_root_occurrence_limit_reports_dropped_count() {
    let source = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('t'),'2;1');FILE_NAME('t','2026-07-14T00:00:00',('c'),('c'),'c','','');FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));ENDSEC;DATA;\
#1=APPLICATION_CONTEXT('mechanical design');\
#2=PRODUCT_CONTEXT('',#1,'mechanical');\
#3=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');\
#10=PRODUCT('P1','P1','',(#2));#11=PRODUCT_DEFINITION_FORMATION('','',#10);#12=PRODUCT_DEFINITION('d1','',#11,#3);\
#20=PRODUCT('P2','P2','',(#2));#21=PRODUCT_DEFINITION_FORMATION('','',#20);#22=PRODUCT_DEFINITION('d2','',#21,#3);\
#30=PRODUCT('P3','P3','',(#2));#31=PRODUCT_DEFINITION_FORMATION('','',#30);#32=PRODUCT_DEFINITION('d3','',#31,#3);\
ENDSEC;END-ISO-10303-21;";
    with_decoded_carriers(
        source,
        &DecodePolicy::service(),
        |_exchange, mut ir, ctx, expand| {
            let outcome = expand(&mut ir, 1).expect("truncates instead of refusing");
            assert_eq!(ir.model.occurrences.len(), 1);
            assert_eq!(ctx.resource_refusal(), None);
            let loss = outcome
                .losses
                .iter()
                .find(|loss| loss.code == StepLossCode::OccurrenceExpansionOutputTruncated.kind())
                .expect("truncation loss");
            assert!(
                loss.message.contains("2 occurrence(s) starting at"),
                "expected dropped count phrase in truncation loss: {}",
                loss.message
            );
        },
    );
}
