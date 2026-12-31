// SPDX-License-Identifier: Apache-2.0
//! The targets of synthetic shape aspects (`catia.md` §7.3.1).

use super::*;

/// A record of the source graph and the entities and parameters of its fields.
type Grouped = (
    u32,
    &'static str,
    Vec<([&'static str; 2], Vec<u32>, Vec<u32>)>,
);

const GROUP: [&str; 2] = ["Components", "RGESpecObject"];
const SELECTION: [&str; 2] = ["AgregatedGeom", "RGEComponent"];

fn group(id: u32, members: &[u32]) -> Grouped {
    (id, "CATMmrTTRS", vec![(GROUP, members.to_vec(), vec![])])
}

fn component(id: u32, selection: u32) -> Grouped {
    (id, "CATMmrRGE", vec![(SELECTION, vec![], vec![selection])])
}

/// The targets of the tolerance, where `grouped` states its shape aspect as
/// record 11 and the members of the aspect.
fn aspect_targets(
    grouped: &[Grouped],
    targets: impl FnOnce(u64) -> SelectedTargets,
) -> (Vec<PmiTarget>, Transfer) {
    let options = Options::default();
    let mut records = source_records(options);
    for (id, class, fields) in grouped {
        let some = |ids: &[u32]| ids.iter().copied().map(Some).collect::<Vec<_>>();
        let body = fields.iter().flat_map(|(names, references, parameters)| {
            instance_field(*names, &some(references), &some(parameters), options)
        });
        let count = u8::try_from(fields.len()).expect("few fields");
        let schema = if *class == "CATMmrTTRS" {
            "aspect"
        } else {
            "component"
        };
        // Shape aspects have no owner.
        let mut object = vec![0, 0x81 + count];
        object.extend(body);
        let record = (
            inline_entity(*id, [schema, class], Vec::new(), options),
            object,
        );
        match records.get_mut(usize::try_from(*id).expect("small id") - 1) {
            Some(stored) => *stored = record,
            None => records.push(record),
        }
    }
    let bytes = stream(records);
    let native = CatiaNative::decode_with_record_ranges(&bytes, &[]);
    let targets = targets(native.object_graphs[0].byte_offset);
    let (ir, stats) = decode_with(&bytes, &targets, &[]);
    let tolerance = ir
        .model
        .pmi
        .iter()
        .find(|p| matches!(p.definition, PmiDefinition::GeometricTolerance { .. }));
    let targets = tolerance.expect("a tolerance").targets.iter();
    (targets.map(|it| it.entity.clone()).collect(), stats)
}

fn face(name: &str) -> PmiTarget {
    PmiTarget::Face {
        face: cadmpeg_ir::ids::FaceId::mint(format!("test:model:face#{name}")).expect("an id"),
    }
}

fn selected(graph: u64, faces: &[(u32, &[&str])]) -> SelectedTargets {
    let key = |id| crate::native::display::record_key(graph, id);
    faces
        .iter()
        .map(|(id, names)| (key(*id), names.iter().map(|name| face(name)).collect()))
        .collect()
}

#[test]
fn a_shape_aspect_targets_the_geometry_of_its_groups_once() {
    let grouped = [
        group(11, &[14, 15, 16]),
        component(14, 90),
        group(15, &[17, 14]),
        component(16, 92),
        component(17, 91),
    ];
    let (targets, stats) = aspect_targets(&grouped, |graph| {
        selected(graph, &[(90, &["a"]), (91, &["b", "a"]), (92, &["c"])])
    });
    assert_eq!(targets, ["a", "b", "c"].map(face));
    assert_eq!(stats.unresolved_bindings, 0);
    assert_eq!(stats.unresolved_target_bindings, 0);
}

#[test]
fn a_component_without_current_geometry_keeps_its_own_identity() {
    for other in [
        component(15, 91),
        // A constructed element has no selection.
        (15, "CATMmrRGE", vec![(SELECTION, vec![], vec![])]),
    ] {
        let grouped = [group(11, &[14, 15]), component(14, 90), other];
        let (targets, stats) = aspect_targets(&grouped, |graph| selected(graph, &[(90, &["a"])]));
        let [resolved, unresolved] = targets.as_slice() else {
            panic!("two targets: {targets:?}");
        };
        assert_eq!(*resolved, face("a"));
        assert!(unresolved
            .unresolved_text()
            .is_some_and(|id| id.starts_with("catia:")));
        // The three datums and the tolerance share the aspect.
        assert_eq!(stats.unresolved_bindings, 4);
    }
}

#[test]
fn a_shape_aspect_that_contains_itself_ends() {
    let grouped = [group(11, &[14, 15]), group(14, &[11]), component(15, 90)];
    let (targets, _) = aspect_targets(&grouped, |graph| selected(graph, &[(90, &["a"])]));
    assert_eq!(targets, [face("a")]);
}

#[test]
fn parameter_key_rejects_ambiguous_dual_15_and_11_byte_suffix() {
    // The 15 bytes before the class read as three words with the key 0x8000_0000. Their last 11
    // bytes read as two words with the key 0x0000_0080.
    const DUAL_KEY: [u8; 15] = [
        0x80, 0x00, 0x00, 0x00, 0x80, 0x80, 0x00, 0x00, 0x00, 0x80, 0x80, 0x00, 0x00, 0x00, 0x81,
    ];
    let options = Options::default();
    let id = options.base + 2;
    let mut records = source_records(options);
    let entity = &mut records[1].0;
    let mut identity = vec![0xea];
    identity.extend(id.to_le_bytes());
    let key_at = entity
        .windows(identity.len())
        .position(|window| window == identity.as_slice())
        .expect("parameter identity")
        + identity.len();
    entity.splice(key_at..key_at + 11, DUAL_KEY);
    // The length of the `7C06` definition frame stands after the lead byte and the marker.
    let length = u32::from_le_bytes(entity[3..7].try_into().expect("frame length"));
    entity[3..7].copy_from_slice(&(length + 4).to_le_bytes());

    let bytes = stream(records);
    let native = CatiaNative::decode_with_record_ranges(&bytes, &[]);
    let parameter = native
        .entity_records
        .iter()
        .find(|entity| entity.entity_id == id)
        .expect("parameter");
    let entities: Vec<_> = native.entity_records.iter().collect();
    let graph = super::super::Graph {
        root: native
            .object_graphs
            .iter()
            .find(|graph| graph.id == parameter.object_graph)
            .expect("graph"),
        catalog: native.catalogs.first().expect("catalog"),
        entities: &entities,
        source: View::over_retained(&bytes),
        targets: &SelectedTargets::default(),
    };
    assert!(graph.record(id).is_some());
    assert_eq!(graph.parameter_key(id, None), Some(()));
    assert_eq!(graph.parameter_key(id, Some(0x0000_0080)), None);
    assert_eq!(graph.parameter_key(id, Some(0x8000_0000)), None);
}
