// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the links between the nodes of one written body.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, LoopId, RegionId, ShellId};
use cadmpeg_ir::topology::{BodyKind, Loop, LoopBoundary, Region, Shell};
use cadmpeg_test_support::polyhedron::{solids_of_shells, ShellShape};

use crate::records::fields::NULL_REAL as MISSING_TOLERANCE;
use crate::records::node_type as kind;
use crate::records::{PrimaryRead, PrimaryRecords};
use crate::test_support::mesh::profile;
use crate::xt::encode::transmit::tests::{extended_model, pcurve_model, surface_curve_model};
use crate::xt::encode::write_transmit_stream;
use crate::xt::topology::shell_roles::{shell_evidence, ShellRole};

const OUTER: ShellShape = ShellShape::Box {
    min: [0.0; 3],
    max: [10.0; 3],
    cavity: false,
};

const BESIDE: ShellShape = ShellShape::Box {
    min: [20.0; 3],
    max: [30.0; 3],
    cavity: false,
};

const CAVITY: ShellShape = ShellShape::Box {
    min: [2.0; 3],
    max: [4.0; 3],
    cavity: true,
};

const SECOND_CAVITY: ShellShape = ShellShape::Box {
    min: [6.0; 3],
    max: [8.0; 3],
    cavity: true,
};

fn cube() -> CadIr {
    cadmpeg_ir::examples::unit_cube().expect("the example cube")
}

fn written(ir: &CadIr) -> Vec<u8> {
    write_transmit_stream(ir, &profile()).expect("the model states a transmit stream")
}

fn framed(stream: &[u8]) -> PrimaryRecords<'_> {
    match PrimaryRecords::read_source(stream).expect("the stream frames") {
        PrimaryRead::Framed(records) => {
            assert_eq!(records.stop_offset(), None);
            records
        }
        PrimaryRead::UnestablishedBase { base, .. } => panic!("base {base} is unestablished"),
        PrimaryRead::NotPrimary => panic!("the transmit header is not primary"),
    }
}

/// The pointer fields of every node of one type, by node index. A null
/// pointer reads as 1.
fn pointers<const N: usize>(
    records: &PrimaryRecords<'_>,
    tag: u16,
    names: [&str; N],
) -> BTreeMap<u32, [u32; N]> {
    records
        .nodes()
        .filter(|node| node.kind() == tag)
        .map(|node| {
            (
                node.index(),
                names.map(|name| node.pointer(name).unwrap_or(1)),
            )
        })
        .collect()
}

fn sense(records: &PrimaryRecords<'_>, index: u32) -> u8 {
    let node = records
        .nodes()
        .find(|node| node.kind() == kind::FIN && node.index() == index)
        .expect("the FIN is written");
    node.char("sense").expect("a FIN states a sense")
}

/// The members of the chain that `head` starts, with each back link checked.
fn chain(links: &BTreeMap<u32, [u32; 2]>, head: u32) -> Vec<u32> {
    let mut members = Vec::new();
    let mut previous = 1;
    let mut current = head;
    while current > 1 {
        let [next, back] = links[&current];
        assert_eq!(back, previous, "node {current} names its predecessor");
        assert!(!members.contains(&current), "the chain is open");
        members.push(current);
        previous = current;
        current = next;
    }
    members
}

fn body_heads<const N: usize>(records: &PrimaryRecords<'_>, names: [&str; N]) -> [u32; N] {
    let bodies = pointers(records, kind::BODY, names);
    assert_eq!(bodies.len(), 1);
    *bodies.values().next().expect("one BODY")
}

fn region_types(records: &PrimaryRecords<'_>) -> BTreeMap<u32, u8> {
    records
        .nodes()
        .filter(|node| node.kind() == kind::REGION)
        .map(|node| (node.index(), node.char("type").expect("a REGION type")))
        .collect()
}

#[test]
fn a_body_heads_the_chains_of_its_edges_vertices_and_boundary_geometry() {
    let stream = written(&cube());
    let records = framed(&stream);
    let heads = body_heads(
        &records,
        [
            "edge",
            "vertex",
            "boundary_surface",
            "boundary_curve",
            "boundary_point",
        ],
    );
    for (head, tag, count) in [
        (heads[0], kind::EDGE, 12),
        (heads[1], kind::VERTEX, 8),
        (heads[2], kind::PLANE, 6),
        (heads[4], kind::POINT, 8),
    ] {
        let links = pointers(&records, tag, ["next", "previous"]);
        let members = chain(&links, head);
        assert_eq!(members.len(), count, "type {tag}");
        assert_eq!(
            members.into_iter().collect::<BTreeSet<_>>(),
            links.keys().copied().collect()
        );
    }
    let mut curves = pointers(&records, kind::LINE, ["next", "previous"]);
    curves.extend(pointers(
        &records,
        kind::TRIMMED_CURVE,
        ["next", "previous"],
    ));
    assert_eq!(chain(&curves, heads[3]).len(), curves.len());

    let [body] = pointers::<0>(&records, kind::BODY, [])
        .into_keys()
        .collect::<Vec<_>>()[..]
    else {
        panic!("one BODY");
    };
    for tag in [kind::EDGE, kind::VERTEX] {
        assert!(pointers(&records, tag, ["owner"])
            .values()
            .all(|owner| *owner == [body]));
    }
}

#[test]
fn each_of_two_bodies_heads_chains_of_its_own_nodes() {
    let ir = solids_of_shells(&[&[OUTER], &[BESIDE]]).expect("two boxes");
    let stream = written(&ir);
    let records = framed(&stream);
    let bodies = pointers(
        &records,
        kind::BODY,
        [
            "edge",
            "vertex",
            "boundary_surface",
            "boundary_point",
            "region",
        ],
    );
    assert_eq!(bodies.len(), 2);
    for (at, tag, count) in [
        (0, kind::EDGE, 12),
        (1, kind::VERTEX, 8),
        (2, kind::PLANE, 6),
        (3, kind::POINT, 8),
        (4, kind::REGION, 2),
    ] {
        let links = pointers(&records, tag, ["next", "previous"]);
        let mut members = BTreeSet::new();
        for heads in bodies.values() {
            let chain = chain(&links, heads[at]);
            assert_eq!(chain.len(), count, "type {tag}");
            members.extend(chain);
        }
        assert_eq!(members, links.keys().copied().collect());
    }
    for tag in [kind::EDGE, kind::VERTEX] {
        for body in bodies.keys() {
            let owned = pointers(&records, tag, ["owner"])
                .into_values()
                .filter(|owner| owner == &[*body])
                .count();
            assert_eq!(owned * 2, pointers::<0>(&records, tag, []).len());
        }
    }
}

#[test]
fn an_edge_of_two_bodies_is_in_the_chains_of_one_of_them() {
    let mut ir = cube();
    ir.geometry.bodies[0].kind = BodyKind::Sheet;
    let mut second = ir.geometry.bodies[0].clone();
    second.id = BodyId::mint("test:model:body#second").expect("identity grammar");
    let region = RegionId::mint("test:model:region#second").expect("identity grammar");
    let shell = ShellId::mint("test:model:shell#second").expect("identity grammar");
    ir.geometry.regions.push(Region::new(
        region.clone(),
        second.id.clone(),
        vec![shell.clone()],
    ));
    ir.geometry.shells.push(Shell::new(shell.clone(), region));
    ir.geometry.bodies.push(second);
    for face in ir.geometry.faces.iter_mut().skip(3) {
        face.shell = shell.clone();
    }
    let stream = written(&ir);
    let records = framed(&stream);
    let bodies = pointers(
        &records,
        kind::BODY,
        ["edge", "vertex", "boundary_surface", "boundary_point"],
    );
    assert_eq!(bodies.len(), 2);
    for (at, tag) in [kind::EDGE, kind::VERTEX, kind::PLANE, kind::POINT]
        .into_iter()
        .enumerate()
    {
        let links = pointers(&records, tag, ["next", "previous"]);
        let owners = pointers(&records, tag, ["owner"]);
        let mut members = Vec::new();
        for (body, heads) in &bodies {
            let chain = chain(&links, heads[at]);
            if matches!(tag, kind::EDGE | kind::VERTEX) {
                assert!(chain.iter().all(|member| owners[member] == [*body]));
            }
            members.extend(chain);
        }
        assert_eq!(members.len(), links.len(), "type {tag}");
        assert_eq!(
            members.into_iter().collect::<BTreeSet<_>>(),
            links.keys().copied().collect()
        );
    }
}

#[test]
fn a_body_states_an_unindexed_part_without_nominal_geometry() {
    let stream = written(&cube());
    let records = framed(&stream);
    let body = records
        .nodes()
        .find(|node| node.kind() == kind::BODY)
        .expect("the BODY is written");
    assert_eq!(body.byte("state"), Some(1));
    assert_eq!(body.byte("nom_geom_state"), Some(1));
}

#[test]
fn a_trimmed_edge_curve_belongs_to_its_edge_and_the_basis_to_the_body() {
    let mut ir = cube();
    for edge in &mut ir.geometry.edges {
        edge.set_param_range(cadmpeg_ir::scalar::ParameterInterval::new([0.0, 1.0]).ok());
    }
    let mut profile = profile();
    profile.line_edge_trims = true;
    let stream = write_transmit_stream(&ir, &profile).expect("the cube states a stream");
    let records = framed(&stream);
    let trimmed = pointers(&records, kind::TRIMMED_CURVE, ["owner", "basis_curve"]);
    assert_eq!(trimmed.len(), 12);
    let edges = pointers(&records, kind::EDGE, ["curve"]);
    let lines = pointers(&records, kind::LINE, ["owner"]);
    let bodies = pointers::<0>(&records, kind::BODY, []);
    for (curve, [owner, basis]) in trimmed {
        assert_eq!(edges[&owner], [curve]);
        assert!(bodies.contains_key(&lines[&basis][0]));
    }
}

#[test]
fn a_basis_curve_names_the_ring_of_the_curves_that_depend_on_it() {
    let mut ir = cube();
    for edge in &mut ir.geometry.edges {
        edge.set_param_range(cadmpeg_ir::scalar::ParameterInterval::new([0.0, 1.0]).ok());
    }
    // Two edges on one basis curve.
    ir.geometry.edges[1].carrier = ir.geometry.edges[0].carrier.clone();
    let mut profile = profile();
    profile.line_edge_trims = true;
    let stream = write_transmit_stream(&ir, &profile).expect("the cube states a stream");
    let records = framed(&stream);
    let owners = pointers(
        &records,
        kind::GEOMETRIC_OWNER,
        ["owner", "next", "previous", "shared_geometry"],
    );
    assert_eq!(owners.len(), 12);
    let trimmed = pointers(&records, kind::TRIMMED_CURVE, ["basis_curve"]);
    let mut lengths = Vec::new();
    for (line, [first]) in pointers(&records, kind::LINE, ["geometric_owner"]) {
        let mut ring = BTreeSet::new();
        let mut current = first;
        while current > 1 && ring.insert(current) {
            let [owner, next, _, shared] = owners[&current];
            assert_eq!(shared, line);
            assert_eq!(trimmed[&owner], [line]);
            assert_eq!(owners[&next][2], current);
            current = next;
        }
        assert_eq!(current, first);
        lengths.push(ring.len());
    }
    lengths.sort_unstable();
    assert_eq!(lengths, [0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2]);
}

/// Every curve of the kinds that a body with surface curves holds, by node
/// index: its owner, its chain links and its `geometric_owner`.
fn curve_nodes(records: &PrimaryRecords<'_>) -> BTreeMap<u32, [u32; 4]> {
    [kind::LINE, kind::TRIMMED_CURVE, kind::SP_CURVE]
        .into_iter()
        .flat_map(|tag| {
            pointers(
                records,
                tag,
                ["owner", "next", "previous", "geometric_owner"],
            )
        })
        .collect()
}

/// The owners of the ring of `GEOMETRIC_OWNER`s that `carrier` names, with each
/// link checked.
fn dependents(records: &PrimaryRecords<'_>, carrier: u32, first: u32) -> BTreeSet<u32> {
    let nodes = pointers(
        records,
        kind::GEOMETRIC_OWNER,
        ["owner", "next", "previous", "shared_geometry"],
    );
    let mut owners = BTreeSet::new();
    let mut current = first;
    while current > 1 {
        let [owner, next, _, shared] = nodes[&current];
        assert_eq!(shared, carrier);
        assert_eq!(nodes[&next][2], current);
        assert!(owners.insert(owner), "the ring names a curve once");
        current = next;
        if current == first {
            break;
        }
    }
    owners
}

/// Checks that the BODY heads one chain of the curves that have an owner.
fn assert_the_chain_holds_the_owned_curves(records: &PrimaryRecords<'_>) {
    let [head] = body_heads(records, ["boundary_curve"]);
    let links: BTreeMap<u32, [u32; 2]> = curve_nodes(records)
        .into_iter()
        .filter(|(_, [owner, ..])| *owner > 1)
        .map(|(curve, [_, next, previous, _])| (curve, [next, previous]))
        .collect();
    assert_eq!(chain(&links, head).len(), links.len());
}

/// Checks a `TRIMMED_CURVE` of `owner` whose basis is the only `SP_CURVE`.
fn assert_trimmed_surface_curve(records: &PrimaryRecords<'_>, trimmed: u32, owner: u32) {
    let curves = curve_nodes(records);
    assert_eq!(curves[&trimmed][0], owner);
    assert_eq!(curves[&trimmed][3], 1);
    let [basis] = pointers(records, kind::TRIMMED_CURVE, ["basis_curve"])[&trimmed];
    let [(surface_curve, [surface])] = pointers(records, kind::SP_CURVE, ["surface"])
        .into_iter()
        .collect::<Vec<_>>()[..]
    else {
        panic!("one SP_CURVE");
    };
    assert_eq!(basis, surface_curve);
    let bodies = pointers::<0>(records, kind::BODY, []);
    assert!(bodies.contains_key(&curves[&basis][0]));
    assert_eq!(
        dependents(records, basis, curves[&basis][3]),
        BTreeSet::from([trimmed])
    );
    let [on_surface] = pointers(records, kind::PLANE, ["geometric_owner"])[&surface];
    assert_eq!(
        dependents(records, surface, on_surface),
        BTreeSet::from([basis])
    );
    assert_the_chain_holds_the_owned_curves(records);
}

#[test]
fn a_trimmed_surface_curve_on_a_fin_belongs_to_the_fin_and_its_basis_to_the_body() {
    let stream = written(&pcurve_model());
    let records = framed(&stream);
    let fins = pointers(&records, kind::FIN, ["curve"]);
    let [(fin, [trimmed])] = fins
        .into_iter()
        .filter(|(_, [curve])| *curve > 1)
        .collect::<Vec<_>>()[..]
    else {
        panic!("one FIN states a curve");
    };
    assert_trimmed_surface_curve(&records, trimmed, fin);
}

#[test]
fn a_trimmed_surface_curve_on_an_edge_belongs_to_the_edge_and_its_basis_to_the_body() {
    let stream = written(&surface_curve_model([0.5, 1.5]));
    let records = framed(&stream);
    let surface_curves = pointers::<0>(&records, kind::SP_CURVE, []);
    let (trimmed, _) = pointers(&records, kind::TRIMMED_CURVE, ["basis_curve"])
        .into_iter()
        .find(|(_, [basis])| surface_curves.contains_key(basis))
        .expect("a TRIMMED_CURVE of the SP_CURVE");
    let edges = pointers(&records, kind::EDGE, ["curve"]);
    let (edge, _) = edges
        .into_iter()
        .find(|(_, [curve])| *curve == trimmed)
        .expect("an EDGE names the TRIMMED_CURVE");
    assert_trimmed_surface_curve(&records, trimmed, edge);
}

#[test]
fn an_untrimmed_surface_curve_belongs_to_its_edge_and_depends_on_its_surface() {
    let stream = written(&surface_curve_model([0.0, 2.0]));
    let records = framed(&stream);
    let [(curve, [surface])] = pointers(&records, kind::SP_CURVE, ["surface"])
        .into_iter()
        .collect::<Vec<_>>()[..]
    else {
        panic!("one SP_CURVE");
    };
    let owner = curve_nodes(&records)[&curve][0];
    assert_eq!(pointers(&records, kind::EDGE, ["curve"])[&owner], [curve]);
    let [first] = pointers(&records, kind::PLANE, ["geometric_owner"])[&surface];
    assert_eq!(
        dependents(&records, surface, first),
        BTreeSet::from([curve])
    );
    assert_the_chain_holds_the_owned_curves(&records);
}

#[test]
fn a_surface_names_the_ring_of_the_surface_curves_that_lie_on_it() {
    let mut ir = pcurve_model();
    let on_face = ir.geometry.coedges[0].owner_loop.clone();
    let use_ = ir.geometry.coedges[0].pcurves[0].clone();
    for coedge in &mut ir.geometry.coedges {
        if coedge.owner_loop == on_face {
            coedge.pcurves = vec![use_.clone()];
        }
    }
    let stream = written(&ir);
    let records = framed(&stream);
    let on_surface = pointers(&records, kind::SP_CURVE, ["surface"]);
    assert_eq!(on_surface.len(), 4);
    let mut lengths = Vec::new();
    for (surface, [first]) in pointers(&records, kind::PLANE, ["geometric_owner"]) {
        let ring = dependents(&records, surface, first);
        assert!(ring.iter().all(|curve| on_surface[curve] == [surface]));
        lengths.push(ring.len());
    }
    lengths.sort_unstable();
    assert_eq!(lengths, [0, 0, 0, 0, 0, 4]);
    assert_the_chain_holds_the_owned_curves(&records);
}

#[test]
fn a_basis_curve_on_an_edge_belongs_to_the_edge_when_a_fin_curve_depends_on_it() {
    let mut ir = extended_model();
    let mut profile = profile();
    profile.line_edge_trims = false;
    for on_edge in [false, true] {
        if on_edge {
            let edge = ir.geometry.coedges[1].edge.clone();
            let edge = ir.geometry.edges.iter().find(|other| other.id == edge);
            let curve = edge.and_then(|edge| edge.curve()).cloned();
            let use_curve = ir.geometry.coedges[1].use_curve.as_mut();
            use_curve.expect("the coedge states a curve").curve =
                curve.expect("the edge states a curve");
        }
        let stream = write_transmit_stream(&ir, &profile).expect("the model states a stream");
        let records = framed(&stream);
        let (fin, [trimmed]) = pointers(&records, kind::FIN, ["curve"])
            .into_iter()
            .find(|(_, [curve])| *curve > 1)
            .expect("a FIN states a curve");
        let [owner, basis] =
            pointers(&records, kind::TRIMMED_CURVE, ["owner", "basis_curve"])[&trimmed];
        assert_eq!(owner, fin);
        let [basis_owner, _, _, first] = curve_nodes(&records)[&basis];
        let edges = pointers(&records, kind::EDGE, ["curve"]);
        assert_eq!(edges.get(&basis_owner) == Some(&[basis]), on_edge);
        let bodies = pointers::<0>(&records, kind::BODY, []);
        assert_eq!(bodies.contains_key(&basis_owner), !on_edge);
        assert_eq!(
            dependents(&records, basis, first),
            BTreeSet::from([trimmed])
        );
    }
}

#[test]
fn the_faces_of_a_surface_and_the_edges_of_a_curve_are_rings() {
    let mut ir = cube();
    for at in [1, 2] {
        ir.geometry.faces[at].surface = ir.geometry.faces[0].surface.clone();
    }
    ir.geometry.edges[1].carrier = ir.geometry.edges[0].carrier.clone();
    let mut profile = profile();
    profile.line_edge_trims = false;
    let stream = write_transmit_stream(&ir, &profile).expect("the cube states a stream");
    let records = framed(&stream);
    for (tag, names, expected) in [
        (
            kind::FACE,
            ["surface", "next_on_surface", "previous_on_surface"],
            [1, 1, 1, 3],
        ),
        (
            kind::EDGE,
            ["curve", "next_on_curve", "previous_on_curve"],
            [1, 1, 1, 2],
        ),
    ] {
        let nodes = pointers(&records, tag, names);
        let mut on_carrier: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for (node, [carrier, ..]) in &nodes {
            on_carrier.entry(*carrier).or_default().push(*node);
        }
        let mut lengths = Vec::new();
        for members in on_carrier.values() {
            lengths.push(members.len());
            if let [alone] = members[..] {
                assert_eq!(nodes[&alone][1..], [1, 1], "type {tag}");
                continue;
            }
            let mut ring = BTreeSet::new();
            let mut current = members[0];
            while ring.insert(current) {
                let next = nodes[&current][1];
                assert_eq!(nodes[&next][2], current, "type {tag}");
                current = next;
            }
            assert_eq!(ring, members.iter().copied().collect());
        }
        lengths.sort_unstable();
        assert_eq!(lengths[lengths.len() - 4..], expected, "type {tag}");
    }
}

#[test]
fn a_body_lists_the_chain_of_its_colour_attributes() {
    let mut ir = cube();
    for face in ir.geometry.faces.iter_mut().take(3) {
        face.color = cadmpeg_ir::topology::Color::new(0.5, 0.25, 0.0, 1.0);
    }
    let stream = written(&ir);
    let records = framed(&stream);
    let [list] = body_heads(&records, ["attribute_chains"]);
    let bodies = pointers::<0>(&records, kind::BODY, []);
    let [owner, block] = pointers(&records, kind::LIST, ["owner", "list_block"])[&list];
    assert!(bodies.contains_key(&owner));
    let entries = records
        .nodes()
        .find(|node| node.kind() == kind::POINTER_LIS_BLOCK && node.index() == block)
        .and_then(|node| node.pointer_list("entries"))
        .expect("the LIST has a block");
    let attributes = pointers(
        &records,
        kind::ATTRIBUTE,
        ["next_of_type", "previous_of_type"],
    );
    assert_eq!(chain(&attributes, entries[0]).len(), 3);
    assert!(entries[1..].iter().all(|entry| *entry <= 1));
}

#[test]
fn a_stream_of_several_bodies_starts_with_the_list_of_them() {
    let one = written(&cube());
    assert!(framed(&one)
        .nodes()
        .all(|node| node.kind() != kind::POINTER_LIS_BLOCK));
    let ir = solids_of_shells(&[&[OUTER], &[BESIDE]]).expect("two boxes");
    let stream = written(&ir);
    let records = framed(&stream);
    let first = records.nodes().next().expect("the stream holds nodes");
    assert_eq!((first.kind(), first.index()), (kind::POINTER_LIS_BLOCK, 2));
    let bodies = pointers::<0>(&records, kind::BODY, []);
    assert_eq!(
        first.pointer_list("entries"),
        Some(bodies.into_keys().collect())
    );
}

#[test]
fn a_vertex_heads_the_fins_that_end_at_it() {
    let stream = written(&cube());
    let records = framed(&stream);
    let fins = pointers(&records, kind::FIN, ["vertex", "next_at_vx"]);
    let mut seen = 0;
    for (vertex, [head]) in pointers(&records, kind::VERTEX, ["halfedge"]) {
        let mut members = BTreeSet::new();
        let mut current = head;
        while current > 1 {
            assert!(members.insert(current), "the chain is open");
            current = fins[&current][1];
        }
        let expected: BTreeSet<u32> = fins
            .iter()
            .filter(|(_, [end, _])| *end == vertex)
            .map(|(fin, _)| *fin)
            .collect();
        assert_eq!(members, expected);
        seen += members.len();
    }
    assert_eq!(seen, 24);
}

#[test]
fn an_edge_names_the_fin_that_runs_along_it() {
    let mut open = cube();
    let removed = open.geometry.faces.pop().expect("a face of the cube");
    let loops: BTreeSet<LoopId> = removed.loops.stated().cloned().collect();
    open.geometry
        .loops
        .retain(|loop_| !loops.contains(&loop_.id));
    open.geometry
        .coedges
        .retain(|coedge| !loops.contains(&coedge.owner_loop));
    open.geometry.bodies[0].kind = BodyKind::Sheet;
    for ir in [cube(), open] {
        let stream = written(&ir);
        let records = framed(&stream);
        let edges = pointers(&records, kind::EDGE, ["halfedge"]);
        assert_eq!(edges.len(), 12);
        for (edge, [fin]) in edges {
            assert_eq!(sense(&records, fin), b'+');
            assert_eq!(pointers(&records, kind::FIN, ["edge"])[&fin], [edge]);
        }
    }
}

#[test]
fn a_node_without_a_tolerance_holds_the_null_real() {
    let stream = written(&cube());
    let records = framed(&stream);
    for tag in [kind::FACE, kind::EDGE, kind::VERTEX] {
        for node in records.nodes().filter(|node| node.kind() == tag) {
            assert_eq!(
                node.real("tolerance"),
                Some(MISSING_TOLERANCE),
                "type {tag}"
            );
        }
    }
}

#[test]
fn a_solid_lies_in_an_infinite_void_that_its_faces_front() {
    let stream = written(&cube());
    let records = framed(&stream);
    let [head] = body_heads(&records, ["region"]);
    let regions = chain(
        &pointers(&records, kind::REGION, ["next", "previous"]),
        head,
    );
    let types = region_types(&records);
    assert_eq!(
        regions
            .iter()
            .map(|region| types[region])
            .collect::<Vec<_>>(),
        *b"VS"
    );
    let shells = pointers(
        &records,
        kind::SHELL,
        ["region", "body", "face", "front_face"],
    );
    let of_region = pointers(&records, kind::REGION, ["shell"]);
    let [void, solid] = [regions[0], regions[1]].map(|region| of_region[&region][0]);
    let first = shells[&solid][2];
    assert!(first > 1);
    assert_eq!(shells[&void], [regions[0], 1, 1, first]);
    assert_eq!(shells[&solid][3], 1);
    for sides in pointers(&records, kind::FACE, ["shell", "front_shell"]).values() {
        assert_eq!(*sides, [solid, void]);
    }
    for names in [["next", "previous"], ["next_front", "previous_front"]] {
        assert_eq!(
            chain(&pointers(&records, kind::FACE, names), first).len(),
            6
        );
    }
}

#[test]
fn cavities_and_the_exterior_keep_their_roles() {
    let ir = solids_of_shells(&[&[OUTER, CAVITY, SECOND_CAVITY]]).expect("a hollow box");
    let stream = written(&ir);
    let records = framed(&stream);
    let types = region_types(&records);
    assert_eq!(
        types.values().filter(|kind| **kind == b'V').count(),
        3,
        "the infinite void and one region for each cavity"
    );
    let graph = crate::xt::topology::Graph::parse_source(
        &stream,
        &crate::xt::layout_profile::ParasolidFixedLayout,
    )
    .expect("the written stream parses");
    let bodies = pointers::<0>(&records, kind::BODY, [])
        .into_keys()
        .map(|body| (body, BodyKind::Solid))
        .collect();
    let evidence = shell_evidence(&graph, &bodies);
    let solid = types
        .iter()
        .find(|(_, kind)| **kind == b'S')
        .map(|(region, _)| region)
        .expect("a solid REGION");
    let source = &evidence[solid];
    assert!(source.complete);
    assert_eq!(
        source
            .shells
            .iter()
            .map(|(_, role)| *role)
            .collect::<Vec<_>>(),
        [ShellRole::Exterior, ShellRole::Cavity, ShellRole::Cavity].map(Some)
    );
}

#[test]
fn a_sheet_has_one_shell_on_both_sides_of_its_faces() {
    let mut ir = cube();
    ir.geometry.bodies[0].kind = BodyKind::Sheet;
    let stream = written(&ir);
    let records = framed(&stream);
    assert_eq!(
        region_types(&records).into_values().collect::<Vec<_>>(),
        *b"V"
    );
    let shells = pointers(&records, kind::SHELL, ["face", "front_face"]);
    let [(shell, [face, front])] = shells.into_iter().collect::<Vec<_>>()[..] else {
        panic!("one SHELL");
    };
    assert!(face > 1);
    assert_eq!(front, face);
    for sides in pointers(&records, kind::FACE, ["shell", "front_shell"]).values() {
        assert_eq!(*sides, [shell, shell]);
    }
}

#[test]
fn a_vertex_loop_fin_states_no_direction() {
    let mut ir = cube();
    let vertex = ir.geometry.vertices[0].id.clone();
    let face = &mut ir.geometry.faces[0];
    let id = LoopId::mint("test:model:loop#pole").expect("identity grammar");
    let mut loops: Vec<LoopId> = face.loops.stated().cloned().collect();
    loops.push(id.clone());
    face.loops = cadmpeg_ir::topology::FaceLoops::unspecified(loops);
    ir.geometry.loops.push(Loop {
        id,
        face: face.id.clone(),
        boundary: LoopBoundary::Vertex {
            vertex,
            pcurves: Vec::new(),
        },
    });
    let stream = written(&ir);
    let records = framed(&stream);
    let fins = pointers(
        &records,
        kind::FIN,
        ["edge", "other", "forward", "backward", "vertex"],
    );
    let lone: Vec<_> = fins.iter().filter(|(_, fin)| fin[0] == 1).collect();
    assert_eq!(lone.len(), 1);
    let (index, [_, other, forward, backward, end]) = lone[0];
    assert_eq!([*other, *forward, *backward], [1, *index, *index]);
    assert!(*end > 1);
    assert_eq!(sense(&records, *index), b'?');
}
