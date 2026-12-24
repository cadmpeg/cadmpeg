// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;
use std::fmt::Write as _;

use cadmpeg_core::decode::{DecodeContext, DecodePolicy, ResourceDimension};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::BodyId;

use super::super::{shape_representation_relationships, TopologyData};
use super::RepresentationBodies;
use crate::parse::{parse_inner, Exchange};
use crate::test_support::{with_policy_context, with_service_context};

fn body(number: u64) -> BodyId {
    BodyId::mint(format!("step:data:body#{number}")).expect("identity grammar")
}

/// Reads `records`, gives each root of `roots` the body of its number, and runs
/// `use_bodies` with at most `max_entities` charged.
fn with_bodies<T>(
    records: &str,
    roots: &[u64],
    max_entities: u64,
    use_bodies: impl FnOnce(&Exchange, &TopologyData, &DecodeContext<'_>) -> T,
) -> T {
    let source = format!(
        "ISO-10303-21;HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','2026-07-14T00:00:00',(''),(''),'','','');FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));ENDSEC;DATA;{records}ENDSEC;END-ISO-10303-21;"
    );
    let (exchange, _) =
        with_service_context(source.as_bytes(), parse_inner).expect("test exchange parses");
    let topology = TopologyData {
        body_by_root: roots.iter().map(|&root| (root, vec![body(root)])).collect(),
        shape_representation_relationships: shape_representation_relationships(&exchange),
        body_by_shell: BTreeMap::new(),
        faces_by_source: BTreeMap::new(),
        edges_by_source: BTreeMap::new(),
        vertices_by_source: BTreeMap::new(),
    };
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = max_entities;
    with_policy_context(b"", &policy, |_, ctx| use_bodies(&exchange, &topology, ctx))
}

/// The bodies of each representation of `representations`, in that order.
fn bodies_of(
    representations: impl IntoIterator<Item = u64>,
    exchange: &Exchange,
    topology: &TopologyData,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<Vec<BodyId>>, CodecError> {
    let mut represented = RepresentationBodies::default();
    representations
        .into_iter()
        .map(|representation| {
            Ok(represented
                .of(representation, exchange, topology, ctx)?
                .to_vec())
        })
        .collect()
}

/// `count` representations with the numbers from 1, where each one of `order`
/// maps the one after it. The item of representation `n` is `n + 10,000`.
fn mapped_chain(order: &[u64]) -> String {
    let mut records = String::new();
    for pair in order.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        writeln!(
            records,
            "#{from}=SHAPE_REPRESENTATION('',(#{0},#{1}),$);\n#{0}=SHAPE_ITEM('');\n#{1}=MAPPED_ITEM('',#{2},$);\n#{2}=REPRESENTATION_MAP($,#{to});",
            from + 10_000,
            from + 20_000,
            from + 30_000,
        )
        .expect("write a link");
    }
    let last = order[order.len() - 1];
    writeln!(
        records,
        "#{last}=SHAPE_REPRESENTATION('',(#{0}),$);\n#{0}=SHAPE_ITEM('');",
        last + 10_000
    )
    .expect("write the last representation");
    records
}

#[test]
fn a_long_one_way_chain_is_walked_once_in_either_id_order() {
    const COUNT: u64 = 2_000;
    let up = (1..=COUNT).collect::<Vec<_>>();
    let down = (1..=COUNT).rev().collect::<Vec<_>>();
    for order in [up, down] {
        let root = order[order.len() - 1] + 10_000;
        let bodies = with_bodies(
            &mapped_chain(&order),
            &[root],
            2 * COUNT,
            |exchange, topology, ctx| bodies_of(1..=COUNT, exchange, topology, ctx),
        )
        .expect("the work grows with the number of links");
        assert!(bodies.iter().all(|bodies| *bodies == [body(root)]));
    }
}

#[test]
fn the_bodies_of_a_chain_are_charged() {
    const COUNT: u64 = 200;
    let order = (1..=COUNT).collect::<Vec<_>>();
    let roots = order.iter().map(|id| id + 10_000).collect::<Vec<_>>();
    let records = mapped_chain(&order);
    let walk = |max_entities| {
        with_bodies(&records, &roots, max_entities, |exchange, topology, ctx| {
            bodies_of([1], exchange, topology, ctx)
        })
    };
    // Representation `n` stands for `COUNT - n + 1` bodies.
    let bodies = walk(COUNT * COUNT).expect("within the limit");
    assert_eq!(bodies[0].len(), roots.len());
    assert!(matches!(
        walk(10 * COUNT),
        Err(CodecError::ResourceLimit(limit))
            if limit.dimension == ResourceDimension::Entities
                && limit.operation == "STEP bodies of a representation"
    ));
}

#[test]
fn representations_that_reach_each_other_have_the_same_bodies() {
    // 1 and 2 name each other, 3 and 4 map each other, 2 maps 3, and 5 maps 1.
    let records = "#1=SHAPE_REPRESENTATION('',(#11),$);
#2=SHAPE_REPRESENTATION('',(#12,#23),$);
#3=SHAPE_REPRESENTATION('',(#24),$);
#4=SHAPE_REPRESENTATION('',(#14,#25),$);
#5=SHAPE_REPRESENTATION('',(#26,#15),$);
#6=SHAPE_REPRESENTATION('',(),$);
#11=SHAPE_ITEM('');
#12=SHAPE_ITEM('');
#14=SHAPE_ITEM('');
#15=SHAPE_ITEM('');
#23=MAPPED_ITEM('',#33,$);
#24=MAPPED_ITEM('',#34,$);
#25=MAPPED_ITEM('',#33,$);
#26=MAPPED_ITEM('',#31,$);
#31=REPRESENTATION_MAP($,#1);
#33=REPRESENTATION_MAP($,#3);
#34=REPRESENTATION_MAP($,#4);
#41=SHAPE_REPRESENTATION_RELATIONSHIP('','',#1,#2);
";
    let set = |numbers: &[u64]| numbers.iter().map(|&n| body(n)).collect::<Vec<_>>();
    for order in [[1, 2, 3, 4, 5, 6], [6, 5, 4, 3, 2, 1], [3, 5, 1, 6, 2, 4]] {
        let bodies = with_bodies(
            records,
            &[11, 12, 14, 15],
            100,
            |exchange, topology, ctx| bodies_of(order, exchange, topology, ctx),
        )
        .expect("within the limit");
        for (representation, bodies) in order.into_iter().zip(bodies) {
            let expected = match representation {
                1 | 2 => set(&[11, 12, 14]),
                3 | 4 => set(&[14]),
                5 => set(&[11, 12, 14, 15]),
                _ => Vec::new(),
            };
            assert_eq!(bodies, expected, "representation #{representation}");
        }
    }
}

#[test]
fn a_representation_that_roots_a_body_also_stands_for_its_items_and_relatives() {
    let records = "#1=SHAPE_REPRESENTATION('',(#11),$);
#2=SHAPE_REPRESENTATION('',(#12),$);
#11=SHAPE_ITEM('');
#12=SHAPE_ITEM('');
#41=SHAPE_REPRESENTATION_RELATIONSHIP('','',#1,#2);
";
    let bodies = with_bodies(records, &[1, 11, 12], 100, |exchange, topology, ctx| {
        bodies_of([1], exchange, topology, ctx)
    })
    .expect("within the limit");
    assert_eq!(bodies, [[body(1), body(11), body(12)]]);
}
