// SPDX-License-Identifier: Apache-2.0
use super::super::expansion::{AnchorResolver, NameExpansion, EXPANDED_PAYLOAD_BASE};
use super::super::{BTreeMap, Value};

#[test]
fn released_source_graph_drops_records_and_cached_entity_indexes() {
    let source = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=POINT();ENDSEC;END-ISO-10303-21;";
    let (mut exchange, _) =
        crate::test_support::with_service_context(source, crate::parse::parse_inner)
            .expect("required invariant");
    assert!(exchange.has_entity("POINT"));

    let _ = exchange.release_source_graph();

    assert!(exchange.records().is_empty());
    assert!(exchange.header().is_empty());
    assert!(exchange.data().is_empty());
    assert!(!exchange.has_entity("POINT"));
}

#[test]
fn entity_union_queries_remain_ordered_across_repeated_queries() {
    let source = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#3=C();#2=(A()B());#1=B();ENDSEC;END-ISO-10303-21;";
    let (exchange, _) =
        crate::test_support::with_service_context(source, crate::parse::parse_inner)
            .expect("valid record graph");
    assert_eq!(
        exchange
            .entities_any(&["A", "B"])
            .map(|(id, _)| id)
            .collect::<Vec<_>>(),
        vec![1, 2],
    );

    for names in [["B", "A"], ["B", "C"]] {
        let actual = exchange
            .entities_any(&names)
            .map(|(id, _)| id)
            .collect::<Vec<_>>();
        let expected = exchange
            .records()
            .iter()
            .filter(|(_, record)| {
                record
                    .partials
                    .iter()
                    .any(|partial| names.contains(&partial.name.as_str()))
            })
            .map(|(&id, _)| id)
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
    }
}

#[test]
fn anchor_node_limit_counts_only_resource_expansion() {
    crate::test_support::with_service_context(b"", |_, ctx| {
        let anchors = BTreeMap::new();
        let mut resolver = AnchorResolver::new(&anchors, EXPANDED_PAYLOAD_BASE, ctx);
        resolver.limits.remaining_nodes = 0;

        let ordinary = Value::List((0..1024).map(Value::Integer).collect());
        assert_eq!(
            resolver.resolve_value(&ordinary).expect("ordinary value"),
            ordinary
        );
        assert_eq!(resolver.limits.remaining_nodes, 0);
    });
}
