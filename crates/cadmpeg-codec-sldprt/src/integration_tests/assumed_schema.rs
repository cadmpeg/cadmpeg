// SPDX-License-Identifier: Apache-2.0

use super::decode;
use crate::loss::SldprtLossCode;
use crate::test_support::container::{make_block, outer_header};
use crate::test_support::parasolid::sequence::{direct_sequence_of, loopless_nodes, node_fields};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_parasolid::test_support::sequence::{F, NULL_REAL};

#[test]
fn a_partition_of_a_direct_schema_without_field_lists_charges_the_assumed_lists() {
    let (stream, _) = direct_sequence_of("SCH_999_16100", &loopless_nodes(50));
    let mut source = outer_header();
    source.extend(make_block(0x41, "Contents/Config-0-Partition", &stream));
    let result = decode(source);
    let losses = &result.report().losses;
    let assumed: Vec<_> = losses
        .iter()
        .filter(|loss| loss.code == SldprtLossCode::KernelSchemaFieldsAssumed.kind())
        .collect();
    let [assumed] = assumed.as_slice() else {
        panic!("one loss states the assumed field lists: {losses:?}");
    };
    assert!(assumed.message.contains("16100"), "{}", assumed.message);
    assert!(
        assumed.message.contains("base 13006"),
        "{}",
        assumed.message
    );
}

#[test]
fn a_partition_of_an_established_schema_charges_no_assumed_lists() {
    let (stream, _) = direct_sequence_of("SCH_999_13006", &loopless_nodes(50));
    let mut source = outer_header();
    source.extend(make_block(0x41, "Contents/Config-0-Partition", &stream));
    let result = decode(source);
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != SldprtLossCode::KernelSchemaFieldsAssumed.kind()));
}

/// A sheet body whose one face is a disc on a flat bilinear B-surface, with an
/// empty LIST ahead of the topology. The LIST node has the schema-30100 layout.
fn listed_spline_body() -> Vec<(u16, u16, Vec<F>)> {
    use F::{B, C, I, L, P, R, S, V};
    let mut nodes = loopless_nodes(50);
    node_fields(&mut nodes, 14, 5)[5] = P(6);
    let last = nodes.len() - 1;
    nodes[last] = (
        124,
        20,
        vec![I(7), P(1), P(1), P(1), P(1), P(1), C(b'+'), P(21), P(1)],
    );
    let list = vec![
        I(0),
        B(4),
        L(true),
        P(2),
        P(1),
        P(1),
        I(0),
        I(20),
        I(1),
        P(1),
        P(1),
    ];
    nodes.insert(1, (70, 30, list));
    let vertices = vec![
        0.0, 0.0, 0.0, 0.0, 0.02, 0.0, 0.01, 0.0, 0.0, 0.01, 0.02, 0.0,
    ];
    let mut circle = vec![I(7), P(1), P(1), P(1), P(1), P(1), C(b'+')];
    circle.extend([
        V([0.005, 0.01, 0.0]),
        V([0.0, 0.0, 1.0]),
        V([1.0, 0.0, 0.0]),
        R(0.002),
    ]);
    #[rustfmt::skip]
    let edge = vec![
        I(6), P(1), R(NULL_REAL), P(7), P(1), P(1), P(28), P(1), P(1), P(2),
    ];
    #[rustfmt::skip]
    let fins = [
        vec![P(1), P(6), P(7), P(7), P(1), P(27), P(8), P(1), P(1), C(b'+')],
        vec![P(1), P(1), P(1), P(1), P(1), P(7), P(8), P(1), P(1), C(b'-')],
    ];
    let [inner, outer] = fins;
    nodes.extend([
        (15, 6, vec![I(5), P(1), P(7), P(5), P(1)]),
        (17, 7, inner),
        (17, 27, outer),
        (16, 8, edge),
        (31, 28, circle),
        (
            126,
            21,
            vec![
                L(false),
                L(false),
                S(1),
                S(1),
                I(2),
                I(2),
                B(1),
                B(1),
                I(2),
                I(2),
                L(false),
                L(false),
                L(false),
                B(1),
                S(3),
                P(22),
                P(23),
                P(24),
                P(25),
                P(26),
            ],
        ),
        (45, 22, vec![F::Reals(vertices)]),
        (127, 23, vec![F::Shorts(vec![2, 2])]),
        (127, 24, vec![F::Shorts(vec![2, 2])]),
        (128, 25, vec![F::Reals(vec![0.0, 1.0])]),
        (128, 26, vec![F::Reals(vec![0.0, 1.0])]),
    ]);
    nodes
}

#[test]
fn a_b_surface_of_a_schema_14000_partition_resolves_its_control_values() {
    for schema in [14000, 16004, 16100] {
        let token = format!("SCH_999_{schema}");
        let (stream, _) = direct_sequence_of(&token, &listed_spline_body());
        let mut source = outer_header();
        source.extend(make_block(0x41, "Contents/Config-0-Partition", &stream));
        let result = decode(source);
        let losses = &result.report().losses;
        assert!(
            losses
                .iter()
                .any(|loss| loss.code == SldprtLossCode::KernelSchemaFieldsAssumed.kind()),
            "{schema}: {losses:?}"
        );
        assert!(
            losses
                .iter()
                .all(|loss| !loss.message.contains("control values")),
            "{schema}: {losses:?}"
        );
        let geometry = &result.ir().geometry;
        let [surface] = geometry.surfaces.as_slice() else {
            panic!("{schema}: one surface: {:?}: {losses:?}", geometry.surfaces);
        };
        let Some(SolvedSurfaceGeometry::Nurbs(nurbs)) = surface.geometry.solved() else {
            panic!("{schema}: a B-surface: {:?}", surface.geometry);
        };
        let corner = nurbs.control_grid()[1][1].get();
        assert_eq!((corner.x, corner.y, corner.z), (10.0, 20.0, 0.0));
    }
}
