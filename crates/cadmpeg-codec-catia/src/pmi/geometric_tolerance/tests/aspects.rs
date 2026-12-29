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
    use crate::native::entity_record::CatiaEntityRecordBody;

    let bytes = fixture(Options::default());
    let mut native = CatiaNative::decode_with_record_ranges(&bytes, &[]);
    // 15 bytes before [0x03, 0x81] where BOTH the 15-byte window (key 0x8000_0000)
    // and the 11-byte window (key 0x0000_0080) decode cleanly.
    let dual_suffix: [u8; 17] = [
        0x80, 0x00, 0x00, 0x00, 0x80, 0x80, 0x00, 0x00, 0x00, 0x80, 0x80, 0x00, 0x00, 0x00, 0x81,
        0x03, 0x81,
    ];
    let target_entity = native
        .entity_records
        .iter_mut()
        .find(|entity| matches!(&entity.body, CatiaEntityRecordBody::Nested { .. }))
        .expect("nested entity record");
    let target_id = target_entity.entity_id;
    let target_graph_id = target_entity.object_graph.clone();
    let mut patched = bytes.clone();
    if let CatiaEntityRecordBody::Nested {
        definition_prefix,
        definition_suffix,
        ..
    } = &mut target_entity.body
    {
        assert_eq!(definition_suffix.len(), 13);
        let old_len = definition_suffix.len();
        *definition_suffix = dual_suffix.to_vec();
        let start = usize::try_from(target_entity.byte_offset).expect("offset");
        let def_len_at = start + 1 + 2;
        let new_def_len =
            u32::try_from(definition_prefix.len() + definition_suffix.len() + 11).expect("def len");
        let tail_start = start + 1 + 2 + 4 + definition_prefix.len() + 1 + 4 + old_len;
        let mut rebuilt = Vec::with_capacity(patched.len() + 4);
        rebuilt.extend_from_slice(&patched[..def_len_at]);
        rebuilt.extend_from_slice(&new_def_len.to_le_bytes());
        rebuilt.extend_from_slice(&patched[def_len_at + 4..tail_start - old_len]);
        rebuilt.extend_from_slice(definition_suffix);
        rebuilt.extend_from_slice(&patched[tail_start..]);
        patched = rebuilt;
    }
    let root = native
        .object_graphs
        .iter()
        .find(|graph| graph.id == target_graph_id)
        .expect("graph");
    let catalog = native.catalogs.first().expect("catalog");
    let entities = native
        .entity_records
        .iter()
        .filter(|entity| entity.object_graph == target_graph_id)
        .collect::<Vec<_>>();
    let graph = super::super::Graph {
        root,
        catalog,
        entities,
        source: View::over_retained(&patched),
        targets: &SelectedTargets::default(),
    };
    assert_eq!(graph.parameter_key(target_id, Some(0x0000_0080)), None);
    assert_eq!(graph.parameter_key(target_id, Some(0x8000_0000)), None);
}
