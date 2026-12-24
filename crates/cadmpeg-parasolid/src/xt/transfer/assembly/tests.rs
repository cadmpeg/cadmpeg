// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the assembly transfer.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::topology::{Body, BodyKind};

use super::{
    attach_assembly, stream_assembly, AssemblyFact, AssemblyIssue, AssumedCause, InstanceFact,
    RootReading, StreamAssembly, TransformFact, UnplacedCause,
};
use crate::test_support::transmit::{
    finish_transmit_stream, push_assembly, push_instance, push_transform, transferable_wire_stream,
    InstanceNode,
};
use crate::test_support::with_decode_context;
use crate::xt::identity::{ParasolidAnnotationProfile, ParasolidIdentityProfile, XtProfiles};

const PROFILES: XtProfiles<'static> = XtProfiles::new(
    &ParasolidIdentityProfile::new("xt"),
    &ParasolidAnnotationProfile,
);

/// The identity, type, part, transform, and assembly of one INSTANCE.
type InstanceRow = (u32, Option<u8>, Option<u32>, Option<u32>, Option<u32>);

const IDENTITY: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

/// A quarter turn about +Z, row-major.
const QUARTER_TURN_Z: [f64; 9] = [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

fn transform(rotation: [f64; 9], translation: [f64; 3], scale: f64) -> TransformFact {
    TransformFact {
        rotation,
        translation,
        scale,
        perspective: None,
    }
}

fn instance(xmt: u32, part: Option<u32>, transform: Option<u32>, assembly: u32) -> InstanceFact {
    InstanceFact {
        xmt,
        pos: usize::try_from(xmt).unwrap() * 100,
        kind: Some(1),
        part,
        transform,
        assembly: Some(assembly),
    }
}

fn body(ir: &mut CadIr, xmt: u32) {
    ir.geometry.bodies.push(Body {
        id: BodyId::mint(format!("xt:s0:body#{xmt}")).unwrap(),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
}

/// One occurrence's identity, owning part, position there, and placement rows.
type OccurrenceRow<'a> = (&'a str, Option<&'a str>, usize, [[f64; 4]; 3]);

/// The definitions of the parts the pass states, without the root definition.
fn parts(ir: &CadIr) -> Vec<&ProductDefinition> {
    ir.model
        .product_definitions
        .iter()
        .filter(|definition| !definition.is_root())
        .collect()
}

/// Each occurrence's identity, the part definition that owns it (`None` for
/// the root definition), and its position among that definition's
/// occurrences.
fn occurrence_rows(ir: &CadIr) -> Vec<(&str, Option<&str>, usize)> {
    ir.model
        .occurrences
        .iter()
        .map(|row| {
            let (owner, position) = ir
                .model
                .product_definitions
                .iter()
                .find_map(|definition| {
                    definition
                        .occurrences
                        .iter()
                        .position(|id| id == &row.id)
                        .map(|position| (definition, position))
                })
                .expect("a definition owns the occurrence");
            (
                row.id.as_str(),
                (!owner.is_root()).then(|| owner.id.as_str()),
                position,
            )
        })
        .collect()
}

fn attach(ir: &mut CadIr, stream: StreamAssembly) -> Vec<AssemblyIssue> {
    with_decode_context(|ctx| {
        let mut admitted = 0;
        attach_assembly(
            ctx,
            ir,
            PROFILES,
            vec![stream],
            &BTreeMap::new(),
            &mut admitted,
        )
        .unwrap()
    })
}

#[test]
fn a_stream_states_its_assembly_chain_instances_and_transforms() {
    let mut stream = transferable_wire_stream();
    push_assembly(&mut stream, true, 20, 21);
    push_instance(
        &mut stream,
        true,
        InstanceNode {
            xmt: 21,
            kind: 1,
            part: 2,
            transform: 22,
            assembly: 20,
            next_in_part: 23,
        },
    );
    push_transform(
        &mut stream,
        true,
        22,
        QUARTER_TURN_Z,
        [0.5, 0.0, -0.25],
        1.0,
        None,
    );
    push_instance(
        &mut stream,
        false,
        InstanceNode {
            xmt: 23,
            kind: 1,
            part: 2,
            transform: 1,
            assembly: 20,
            next_in_part: 1,
        },
    );
    let stream = finish_transmit_stream(stream);
    let read = stream_assembly(&stream, 0);
    assert_eq!(read.assemblies.len(), 1);
    assert_eq!(read.assemblies[0].xmt, 20);
    assert_eq!(read.assemblies[0].chain, [21, 23]);
    let rows: Vec<InstanceRow> = read
        .instances
        .iter()
        .map(|row| (row.xmt, row.kind, row.part, row.transform, row.assembly))
        .collect();
    assert_eq!(
        rows,
        [
            (21, Some(1), Some(2), Some(22), Some(20)),
            (23, Some(1), Some(2), None, Some(20)),
        ]
    );
    assert_eq!(
        read.transforms.get(&22),
        Some(&Ok(transform(QUARTER_TURN_Z, [0.5, 0.0, -0.25], 1.0)))
    );
    assert!(read.bodies.contains(&2));
}

#[test]
fn a_set_perspective_vector_is_read_and_a_null_one_is_absent() {
    let mut stream = transferable_wire_stream();
    push_transform(&mut stream, true, 22, IDENTITY, [0.0; 3], 1.0, None);
    push_transform(
        &mut stream,
        false,
        23,
        IDENTITY,
        [0.0; 3],
        1.0,
        Some([0.0, 0.0, 2.0]),
    );
    let read = stream_assembly(&finish_transmit_stream(stream), 0);
    assert_eq!(read.transforms[&22].unwrap().perspective, None);
    assert_eq!(
        read.transforms[&23].unwrap().perspective,
        Some([0.0, 0.0, 2.0])
    );
}

#[test]
fn a_placement_scales_the_metre_translation_to_millimetres() {
    let rows = transform(QUARTER_TURN_Z, [0.5, 0.0, -0.25], 2.0)
        .placement()
        .unwrap()
        .affine_rows();
    assert_eq!(
        rows,
        [
            [0.0, -2.0, 0.0, 500.0],
            [2.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 2.0, -250.0],
        ]
    );
}

#[test]
fn a_zero_scale_states_no_placement() {
    assert!(transform(IDENTITY, [0.0; 3], 0.0).placement().is_err());
}

#[test]
fn an_unreferenced_assembly_places_its_instances_under_one_root() {
    let mut ir = CadIr::empty();
    body(&mut ir, 9);
    let stream = StreamAssembly {
        ordinal: 0,
        assemblies: vec![AssemblyFact {
            xmt: 2,
            pos: 0,
            chain: vec![3, 5],
        }],
        instances: vec![
            instance(3, Some(9), Some(4), 2),
            instance(5, Some(9), None, 2),
        ],
        transforms: BTreeMap::from([(4, Ok(transform(IDENTITY, [0.1, 0.2, 0.3], 1.0)))]),
        bodies: BTreeSet::from([9]),
    };
    let issues = attach(&mut ir, stream);
    assert_eq!(issues, []);
    let definitions: Vec<(&str, Vec<&str>)> = parts(&ir)
        .into_iter()
        .map(|row| {
            (
                row.id.as_str(),
                row.bodies.iter().map(BodyId::as_str).collect(),
            )
        })
        .collect();
    assert_eq!(
        definitions,
        [
            ("xt:s0:part#2", vec![]),
            ("xt:s0:part#9", vec!["xt:s0:body#9"])
        ]
    );
    let root = None;
    let child = Some("xt:s0:part#2");
    let occurrences: Vec<OccurrenceRow<'_>> = occurrence_rows(&ir)
        .into_iter()
        .zip(&ir.model.occurrences)
        .map(|((id, owner, position), row)| {
            (id, owner, position, row.transform.unwrap().affine_rows())
        })
        .collect();
    let identity = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    let shifted = [
        [1.0, 0.0, 0.0, 100.0],
        [0.0, 1.0, 0.0, 200.0],
        [0.0, 0.0, 1.0, 300.0],
    ];
    assert_eq!(
        occurrences,
        [
            ("xt:s0:root#2", root, 0, identity),
            ("xt:s0:instance#3", child, 0, shifted),
            ("xt:s0:instance#5", child, 1, identity),
        ]
    );
    assert_eq!(ir.model.occurrences[1].prototype.as_str(), "xt:s0:part#9");
}

#[test]
fn a_nested_assembly_places_its_instances_once_per_enclosing_occurrence() {
    let mut ir = CadIr::empty();
    body(&mut ir, 9);
    let stream = StreamAssembly {
        ordinal: 0,
        assemblies: vec![
            AssemblyFact {
                xmt: 2,
                pos: 0,
                chain: vec![3, 4],
            },
            AssemblyFact {
                xmt: 6,
                pos: 0,
                chain: vec![7],
            },
        ],
        instances: vec![
            instance(3, Some(6), None, 2),
            instance(4, Some(6), None, 2),
            instance(7, Some(9), Some(8), 6),
        ],
        transforms: BTreeMap::from([(8, Ok(transform(IDENTITY, [0.0; 3], 1.0)))]),
        bodies: BTreeSet::from([9]),
    };
    assert_eq!(attach(&mut ir, stream), []);
    let rows: Vec<(&str, Option<&str>)> = occurrence_rows(&ir)
        .into_iter()
        .map(|(id, owner, _)| (id, owner))
        .collect();
    assert_eq!(
        rows,
        [
            ("xt:s0:root#2", None),
            ("xt:s0:instance#3", Some("xt:s0:part#2")),
            ("xt:s0:instance#7", Some("xt:s0:part#6")),
            ("xt:s0:instance#4", Some("xt:s0:part#2")),
        ]
    );
}

#[test]
fn every_unplaced_instance_charges_one_issue() {
    let mut ir = CadIr::empty();
    let stream = StreamAssembly {
        ordinal: 0,
        assemblies: vec![AssemblyFact {
            xmt: 2,
            pos: 0,
            chain: vec![3, 4, 5, 6],
        }],
        instances: vec![
            instance(3, None, None, 2),
            instance(4, Some(9), None, 2),
            instance(5, Some(8), None, 2),
            instance(6, Some(9), Some(11), 2),
            instance(7, Some(9), None, 30),
        ],
        transforms: BTreeMap::new(),
        bodies: BTreeSet::from([9]),
    };
    let causes: Vec<(usize, UnplacedCause)> = attach(&mut ir, stream)
        .into_iter()
        .map(|issue| match issue {
            AssemblyIssue::Unplaced { offset, cause, .. } => (offset, cause),
            AssemblyIssue::Assumed { .. }
            | AssemblyIssue::RootAssumed { .. }
            | AssemblyIssue::PartBodiesAssumed { .. } => {
                panic!("no assumption expected")
            }
        })
        .collect();
    assert_eq!(
        causes,
        [
            (300, UnplacedCause::PartNull),
            (400, UnplacedCause::BodyNotTransferred(9)),
            (500, UnplacedCause::PartUnresolved(8)),
            (600, UnplacedCause::TransformUnresolved(11)),
            (700, UnplacedCause::AssemblyUnreached),
        ]
    );
    assert_eq!(ir.model.occurrences.len(), 1);
}

#[test]
fn a_self_referencing_assembly_places_no_root() {
    let mut ir = CadIr::empty();
    let stream = StreamAssembly {
        ordinal: 0,
        assemblies: vec![AssemblyFact {
            xmt: 2,
            pos: 0,
            chain: vec![3],
        }],
        instances: vec![instance(3, Some(2), None, 2)],
        transforms: BTreeMap::new(),
        bodies: BTreeSet::new(),
    };
    assert_eq!(
        attach(&mut ir, stream),
        [AssemblyIssue::Unplaced {
            stream: 0,
            offset: 300,
            cause: UnplacedCause::AssemblyUnreached,
        }]
    );
    assert!(ir.model.occurrences.is_empty());
}

#[test]
fn an_instance_that_closes_a_loop_is_not_placed_whichever_route_reaches_it() {
    let mut ir = CadIr::empty();
    let assembly = |xmt, chain| AssemblyFact { xmt, pos: 0, chain };
    let stream = StreamAssembly {
        ordinal: 0,
        assemblies: vec![
            assembly(2, vec![3, 4]),
            assembly(6, vec![7]),
            assembly(10, vec![11]),
        ],
        instances: vec![
            instance(3, Some(6), None, 2),
            instance(4, Some(10), None, 2),
            instance(7, Some(10), None, 6),
            instance(11, Some(6), None, 10),
        ],
        transforms: BTreeMap::new(),
        bodies: BTreeSet::new(),
    };
    assert_eq!(
        attach(&mut ir, stream),
        [AssemblyIssue::Unplaced {
            stream: 0,
            offset: 1100,
            cause: UnplacedCause::Cycle(6),
        }]
    );
    assert_eq!(
        occurrence_rows(&ir),
        [
            ("xt:s0:root#2", None, 0),
            ("xt:s0:instance#3", Some("xt:s0:part#2"), 0),
            ("xt:s0:instance#7", Some("xt:s0:part#6"), 0),
            ("xt:s0:instance#4", Some("xt:s0:part#2"), 1),
        ]
    );
}

#[test]
fn a_scaled_instance_is_placed_and_charges_each_assumption() {
    let mut ir = CadIr::empty();
    body(&mut ir, 9);
    let mut row = instance(3, Some(9), Some(4), 2);
    row.kind = Some(2);
    let stream = StreamAssembly {
        ordinal: 0,
        assemblies: vec![AssemblyFact {
            xmt: 2,
            pos: 0,
            chain: vec![3],
        }],
        instances: vec![row],
        transforms: BTreeMap::from([(
            4,
            Ok(TransformFact {
                perspective: Some([0.0, 0.0, 1.0]),
                ..transform(IDENTITY, [0.0; 3], 2.0)
            }),
        )]),
        bodies: BTreeSet::from([9]),
    };
    let causes: Vec<AssumedCause> = attach(&mut ir, stream)
        .into_iter()
        .map(|issue| match issue {
            AssemblyIssue::Assumed { cause, .. } => cause,
            AssemblyIssue::Unplaced { .. }
            | AssemblyIssue::RootAssumed { .. }
            | AssemblyIssue::PartBodiesAssumed { .. } => {
                panic!("the instance is placed under its own assumptions")
            }
        })
        .collect();
    assert_eq!(
        causes,
        [
            AssumedCause::InstanceType(2),
            AssumedCause::Scale(2.0),
            AssumedCause::Perspective([0.0, 0.0, 1.0]),
        ]
    );
    assert_eq!(
        ir.model.occurrences[1].transform.unwrap().affine_rows()[0][0],
        2.0
    );
}

/// One unreferenced ASSEMBLY 2 at byte 40 whose one INSTANCE 3 places BODY 9
/// by `transform`.
fn one_instance_root(transform_xmt: Option<u32>) -> (CadIr, StreamAssembly) {
    let mut ir = CadIr::empty();
    body(&mut ir, 9);
    let stream = StreamAssembly {
        ordinal: 0,
        assemblies: vec![AssemblyFact {
            xmt: 2,
            pos: 40,
            chain: vec![3],
        }],
        instances: vec![instance(3, Some(9), transform_xmt, 2)],
        transforms: BTreeMap::from([(4, Ok(transform(QUARTER_TURN_Z, [0.1, 0.0, 0.0], 1.0)))]),
        bodies: BTreeSet::from([9]),
    };
    (ir, stream)
}

#[test]
fn a_root_assembly_of_one_identity_body_reads_as_a_root_part_by_assumption() {
    let (mut ir, stream) = one_instance_root(None);
    assert_eq!(
        attach(&mut ir, stream),
        [AssemblyIssue::RootAssumed {
            stream: 0,
            offset: 40,
            reading: RootReading::Part,
        }]
    );
    let [(_, None, 0)] = occurrence_rows(&ir).as_slice() else {
        panic!("one root occurrence");
    };
    let parts = parts(&ir);
    let [definition] = parts.as_slice() else {
        panic!("one product definition");
    };
    assert_eq!(definition.bodies.len(), 1);
}

#[test]
fn a_root_assembly_of_one_placed_part_reads_as_a_placed_root_by_assumption() {
    let (mut ir, stream) = one_instance_root(Some(4));
    assert_eq!(
        attach(&mut ir, stream),
        [AssemblyIssue::RootAssumed {
            stream: 0,
            offset: 40,
            reading: RootReading::Placement,
        }]
    );
    let [(_, None, 0)] = occurrence_rows(&ir).as_slice() else {
        panic!("one root occurrence");
    };
    assert_eq!(
        ir.model.occurrences[0].transform.unwrap().affine_rows()[0][3],
        100.0
    );
}

#[test]
fn a_root_assembly_of_two_identity_bodies_reads_as_one_root_part_by_assumption() {
    let (mut ir, mut stream) = one_instance_root(None);
    body(&mut ir, 8);
    stream.bodies.insert(8);
    stream.assemblies[0].chain.push(5);
    stream.instances.push(instance(5, Some(8), None, 2));
    assert_eq!(
        attach(&mut ir, stream),
        [AssemblyIssue::RootAssumed {
            stream: 0,
            offset: 40,
            reading: RootReading::Part,
        }]
    );
    assert_eq!(ir.model.occurrences.len(), 1);
    let parts = parts(&ir);
    let [definition] = parts.as_slice() else {
        panic!("one product definition");
    };
    let bodies: Vec<&str> = definition.bodies.iter().map(BodyId::as_str).collect();
    assert_eq!(bodies, ["xt:s0:body#9", "xt:s0:body#8"]);
}

#[test]
fn a_root_assembly_of_an_identity_body_and_a_placed_body_holds_the_identity_body_by_assumption() {
    let (mut ir, mut stream) = one_instance_root(None);
    body(&mut ir, 8);
    stream.bodies.insert(8);
    stream.assemblies[0].chain.push(5);
    stream.instances.push(instance(5, Some(8), Some(4), 2));
    assert_eq!(
        attach(&mut ir, stream),
        [AssemblyIssue::PartBodiesAssumed {
            stream: 0,
            offset: 40,
            instances: 1,
        }]
    );
    let definitions: Vec<(&str, Vec<&str>)> = parts(&ir)
        .into_iter()
        .map(|row| {
            (
                row.id.as_str(),
                row.bodies.iter().map(BodyId::as_str).collect(),
            )
        })
        .collect();
    assert_eq!(
        definitions,
        [
            ("xt:s0:part#2", vec!["xt:s0:body#9"]),
            ("xt:s0:part#8", vec!["xt:s0:body#8"])
        ]
    );
    let rows: Vec<(&str, usize)> = occurrence_rows(&ir)
        .into_iter()
        .map(|(id, _, position)| (id, position))
        .collect();
    assert_eq!(rows, [("xt:s0:root#2", 0), ("xt:s0:instance#5", 0)]);
}

/// A root ASSEMBLY 2 that places ASSEMBLY 6 twice; ASSEMBLY 6 places BODYs 9
/// and 8 by the identity and BODY 12 by TRANSFORM 13.
fn held_body_stream(ir: &mut CadIr) -> StreamAssembly {
    for xmt in [8, 9, 12] {
        body(ir, xmt);
    }
    StreamAssembly {
        ordinal: 0,
        assemblies: vec![
            AssemblyFact {
                xmt: 2,
                pos: 20,
                chain: vec![3, 4],
            },
            AssemblyFact {
                xmt: 6,
                pos: 60,
                chain: vec![7, 10, 11],
            },
        ],
        instances: vec![
            instance(3, Some(6), Some(5), 2),
            instance(4, Some(6), None, 2),
            instance(7, Some(9), None, 6),
            instance(10, Some(8), None, 6),
            instance(11, Some(12), Some(13), 6),
        ],
        transforms: BTreeMap::from([
            (5, Ok(transform(QUARTER_TURN_Z, [0.1, 0.0, 0.0], 1.0))),
            (13, Ok(transform(IDENTITY, [0.0; 3], 1.0))),
        ]),
        bodies: BTreeSet::from([8, 9, 12]),
    }
}

#[test]
fn a_nested_assembly_holds_its_leading_identity_bodies_by_assumption() {
    let mut ir = CadIr::empty();
    let stream = held_body_stream(&mut ir);
    assert_eq!(
        attach(&mut ir, stream),
        [AssemblyIssue::PartBodiesAssumed {
            stream: 0,
            offset: 60,
            instances: 2,
        }]
    );
    let held = parts(&ir)
        .into_iter()
        .find(|row| row.id.as_str() == "xt:s0:part#6")
        .unwrap();
    let bodies: Vec<&str> = held.bodies.iter().map(BodyId::as_str).collect();
    assert_eq!(bodies, ["xt:s0:body#9", "xt:s0:body#8"]);
    assert_eq!(
        occurrence_rows(&ir),
        [
            ("xt:s0:root#2", None, 0),
            ("xt:s0:instance#3", Some("xt:s0:part#2"), 0),
            ("xt:s0:instance#11", Some("xt:s0:part#6"), 0),
            ("xt:s0:instance#4", Some("xt:s0:part#2"), 1),
        ]
    );
}

#[test]
fn a_body_that_another_instance_places_stays_a_child_occurrence() {
    let mut ir = CadIr::empty();
    let mut stream = held_body_stream(&mut ir);
    stream.assemblies[0].chain.push(14);
    stream.instances.push(instance(14, Some(9), Some(5), 2));
    assert_eq!(attach(&mut ir, stream), []);
    let held = ir
        .model
        .product_definitions
        .iter()
        .find(|row| row.id.as_str() == "xt:s0:part#6")
        .unwrap();
    assert!(held.bodies.is_empty());
    let children: Vec<&str> = occurrence_rows(&ir)
        .into_iter()
        .filter(|(_, owner, _)| *owner == Some("xt:s0:part#6"))
        .map(|(id, _, _)| id)
        .collect();
    assert_eq!(
        children,
        ["xt:s0:instance#7", "xt:s0:instance#10", "xt:s0:instance#11"]
    );
}
