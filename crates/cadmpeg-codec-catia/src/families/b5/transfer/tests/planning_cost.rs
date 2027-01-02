// SPDX-License-Identifier: Apache-2.0
//! Planning a body allocates for that body, not for the record tables of the
//! whole stream.

use super::{closed_triangle, payload_id};
use crate::families::b5::graph::body_groups::B5BodyGroup;
use crate::families::b5::graph::{B5Graph, B5Surface};

const BODIES: u32 = 8;
const UNRELATED: u16 = 4096;

/// A closed triangle whose carrier states no admitted sense, so that every
/// group that names its face is planned, withholds that face, and leaves it for
/// the next group.
fn withheld_triangle() -> B5Graph {
    let mut graph = closed_triangle();
    let surface = graph.topology.faces[0].surface;
    let Some(B5Surface::Plane { direction_v, .. }) = graph.surfaces.get_mut(&surface) else {
        panic!("plane carrier");
    };
    let [x, y, z] = direction_v.get();
    *direction_v = crate::checked::ExactUnitVector3::new([-x, -y, -z]).expect("unit vector");
    graph
}

/// Return the bytes that `transfer_groups` allocates for `BODIES` groups.
fn allocated(graph: &mut B5Graph) -> u64 {
    let face = graph.topology.faces[0].object_id;
    let groups: Vec<B5BodyGroup> = (0..BODIES)
        .map(|body| B5BodyGroup {
            object_id: 9000 + body,
            faces: vec![face],
            complete: true,
            shown: true,
            solid: false,
            chart_senses: std::collections::BTreeMap::new(),
        })
        .collect();
    let groups = groups.iter().collect::<Vec<_>>();
    crate::test_support::with_service_context(|ctx| {
        let mut ir = cadmpeg_ir::CadIr::empty();
        let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
        let mut admission = crate::admission::FamilyEntityAdmission::new(ctx);
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let payload = payload_id();
        let mut refused = 0;
        let info = allocation_counter::measure(|| {
            refused = super::super::transfer_groups(
                &mut ir,
                &mut annotations,
                graph,
                &groups,
                &payload,
                &mut refusal,
                &mut admission,
            )
            .expect("source limits admit the graph")
            .refused
            .len();
        });
        assert_eq!(refused, groups.len(), "every group reaches planning");
        info.bytes_total
    })
}

#[test]
fn planning_a_body_does_not_copy_the_record_tables_of_the_stream() {
    let small = allocated(&mut withheld_triangle());

    let mut graph = withheld_triangle();
    let template = graph.pcurves.values().next().expect("a pcurve").clone();
    for object_id in (1_000_000_u32..).take(usize::from(UNRELATED)) {
        let mut unrelated = template.clone();
        unrelated.object_id = object_id;
        graph.pcurves.insert(object_id, unrelated);
    }
    let large = allocated(&mut graph);

    let one_copy = u64::from(UNRELATED)
        * u64::try_from(std::mem::size_of::<crate::families::b5::graph::B5Pcurve>())
            .expect("record size");
    assert!(
        large.saturating_sub(small) < one_copy,
        "unrelated records add {} bytes over {BODIES} bodies",
        large.saturating_sub(small)
    );
}
