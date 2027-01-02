// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::ids::OccurrenceId;

use super::flexible::two_instances_of_one_part;
use super::{ctx, named_block, synthetic_scan, IDENTITY};
use crate::assembly::flexible_shape::{FlexiblePart, Sections, ShapeReference};
use crate::test_support::stored_face::{
    compressed, curved_sheet, flat_sheet, stored, stored_with_lengths,
};
use crate::test_support::tessellation::descriptor;

const DECLARED: &[u8] = b"\xff\xff\x01\x00\x1a\x00moFlexiblePartExtRefData_c";
/// A reference to a class that the stream has declared.
const DECLARED_BEFORE: &[u8] = &[0x35, 0x80];

fn text(value: &str) -> Vec<u8> {
    let units = value.encode_utf16().collect::<Vec<_>>();
    let mut bytes = vec![0xff, 0xfe, 0xff, u8::try_from(units.len()).unwrap()];
    bytes.extend(units.into_iter().flat_map(u16::to_le_bytes));
    bytes
}

/// The circle block of an edge: its values are in metres.
fn circle(center: [f64; 3], radius: f64) -> Vec<u8> {
    let mut bytes = vec![0; 5];
    bytes.extend([0xff; 8]);
    bytes.extend([0; 6]);
    let [x, y, z] = center;
    for value in [x, y, z, 0.0, 0.0, 1.0, radius] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([1, 0, 0, 0, 0, 0]);
    bytes
}

/// The straight edge block: its values are in metres. The caller appends what
/// ends it.
fn line(range: [f64; 2], point: [f64; 3], direction: [f64; 3]) -> Vec<u8> {
    let mut bytes = vec![0xff; 4];
    let values = range.into_iter().chain(point).chain(direction);
    bytes.extend(values.flat_map(f64::to_le_bytes));
    bytes
}

fn reference(tag: &[u8], feature: &str, entity: &str, geometry: &[u8]) -> Vec<u8> {
    [
        tag,
        &41_u32.to_le_bytes(),
        &text(feature),
        &text(entity),
        &text("Edge of Axle<1>"),
        &text("Axle-1"),
        geometry,
    ]
    .concat()
}

/// The configuration manager's record of a component.
fn component(name: &str, shape: &str, count: u16, references: &[Vec<u8>]) -> Vec<u8> {
    [
        component_without_display_state(name, shape, count, references),
        text("<Default>_Display State 1"),
    ]
    .concat()
}

/// The record of the last component, which can lack the display state name.
fn component_without_display_state(
    name: &str,
    shape: &str,
    count: u16,
    references: &[Vec<u8>],
) -> Vec<u8> {
    [
        text(name),
        vec![0; 4],
        text(""),
        text("Default"),
        vec![0; 8],
        text(shape),
        vec![0; 12],
        count.to_le_bytes().to_vec(),
        references.concat(),
    ]
    .concat()
}

/// A triangle table with the corners given, in metres.
fn face(corners: [f32; 9]) -> Vec<u8> {
    let corners = corners.map(f32::to_le_bytes).concat();
    [
        descriptor(4, 8, 1, &3_u32.to_le_bytes()),
        descriptor(12, 100, 3, &corners),
        descriptor(12, 100, 0, &[]),
        descriptor(4, 8, 0, &[]),
        descriptor(4, 8, 1, &4_u32.to_le_bytes()),
        descriptor(1, 8, 0, &[]),
    ]
    .concat()
}

/// A mesh section with one block for each item, and its directory.
fn meshes(blocks: &[(&str, u32, Vec<Vec<u8>>)]) -> (Vec<u8>, Vec<u8>) {
    let words = |values: &[u32]| {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect::<Vec<_>>()
    };
    let count = u32::try_from(blocks.len()).unwrap();
    let mut directory = words(&[2, 1, count]);
    let mut section = Vec::new();
    for (ordinal, (path, stated, faces)) in (0_u32..).zip(blocks) {
        let stamp = [
            0x5a,
            0x11,
            0x47,
            0x90,
            0x22,
            0xbf,
            0xbe,
            0x18 + u8::try_from(ordinal).unwrap(),
        ];
        directory.extend(words(&[ordinal + 1]));
        directory.extend(text(path));
        directory.extend(words(&[200, 0, 0, 0, 0]));
        directory.extend(stamp);
        directory.extend(text("000-000-001"));
        directory.extend(words(&[ordinal, 1, 101, 80, 6]));
        section.extend(words(&[ordinal]));
        section.extend(stamp);
        section.extend(words(&[*stated]));
        for face in faces {
            section.extend([0; 24]);
            section.extend(face);
        }
    }
    (directory, section)
}

fn read(manager: Vec<u8>, directory: Vec<u8>, section: Vec<u8>) -> Vec<FlexiblePart> {
    let tree = two_instances_of_one_part("1", "");
    let scan = synthetic_scan(
        vec![
            named_block(crate::assembly::TREE_SECTION, tree.into_bytes()),
            named_block("Contents/CMgr", manager),
            named_block("FaceTessellations/Directory", directory),
            named_block("FaceTessellations/000-000-001", section),
        ],
        Vec::new(),
    );
    crate::assembly::read(&ctx(), &scan)
        .expect("read")
        .expect("an assembly document")
        .flexible_parts
}

/// The component tree gives the first instance of a part the id of its model,
/// also when that instance is flexible.
#[test]
fn the_first_instance_of_a_part_is_flexible_when_its_record_names_a_shape() {
    let edge = |x| reference(DECLARED, "Rim", "Edge", &circle([x, 0.0, 0.0], 0.0625));
    let first = component("Pin-1", "Default-_flexible1", 1, &[edge(0.25)]);
    let second = component("Pin-2", "Default-_flexible2", 1, &[edge(0.5)]);
    let named = |manager: Vec<u8>, second: &str| {
        let tree = two_instances_of_one_part(second, "");
        let scan = synthetic_scan(
            vec![
                named_block(crate::assembly::TREE_SECTION, tree.into_bytes()),
                named_block("Contents/CMgr", manager),
            ],
            Vec::new(),
        );
        crate::assembly::read(&ctx(), &scan)
            .expect("read")
            .expect("an assembly document")
            .flexible_parts
            .iter()
            .map(|part| (part.occurrence.to_string(), part.shape.clone()))
            .collect::<Vec<_>>()
    };
    let part = |id: u32, shape: &str| {
        (
            format!("sldprt:assembly:occurrence#{id}"),
            Some(shape.to_owned()),
        )
    };
    let one = part(4, "Default-_flexible1");
    let two = part(7, "Default-_flexible2");
    assert_eq!(
        named([first.clone(), second].concat(), "1"),
        [one.clone(), two]
    );
    // Only the first is flexible: no instance has another id than its model.
    assert_eq!(named(first.clone(), "0"), [one]);
    // The record that declares the class of the document object names the
    // document after the instance.
    let name = text("Pin-1");
    let document = [
        &b"\xff\xff\x01\x00\x0d\x00moExtObject_c\x17\x80"[..],
        &text("Assem1"),
    ]
    .concat();
    let (head, rest) = first.split_at(name.len());
    let declaring = [head, &document, rest].concat();
    assert_eq!(named(declaring, "0"), [part(4, "Default-_flexible1")]);
    // Two records of one name: the instance is flexible, and which shape it has
    // is not known.
    let unknown = ("sldprt:assembly:occurrence#4".to_owned(), None::<String>);
    assert_eq!(named([first.clone(), first].concat(), "0"), [unknown]);
}

/// A shape in the configuration manager that no instance is found for leaves a
/// flexible part unknown, also when another one is recognized.
#[test]
fn a_shape_without_its_instance_is_reported_beside_a_recognized_one() {
    let edge = reference(DECLARED, "Rim", "Edge", &circle([0.25, 0.0, 0.0], 0.0625));
    let first = component(
        "Pin-1",
        "Default-_flexible1",
        1,
        std::slice::from_ref(&edge),
    );
    let tags_in = |tree: String, managers: &[Vec<u8>]| {
        let mut blocks = vec![named_block(
            crate::assembly::TREE_SECTION,
            tree.into_bytes(),
        )];
        blocks.extend(
            managers
                .iter()
                .map(|manager| named_block("Contents/CMgr", manager.clone())),
        );
        let scan = synthetic_scan(blocks, Vec::new());
        let code = crate::loss::SldprtLossCode::AssemblyFlexiblePartShapeNotTransferred.kind();
        crate::assembly::read(&ctx(), &scan)
            .expect("read")
            .expect("an assembly document")
            .losses()
            .iter()
            .filter(|loss| loss.code == code)
            .map(|loss| loss.provenance.as_ref().and_then(|at| at.tag.clone()))
            .collect::<Vec<_>>()
    };
    let tags = |managers: &[Vec<u8>]| tags_in(two_instances_of_one_part("0", ""), managers);
    let named = Some("sldprt:assembly:occurrence#4".to_owned());
    let only = std::slice::from_ref(&named);
    assert_eq!(tags(std::slice::from_ref(&first)), only);
    // No instance has the name.
    let other = component(
        "Pin-9",
        "Default-_flexible2",
        1,
        std::slice::from_ref(&edge),
    );
    assert_eq!(
        tags(&[[first.clone(), other].concat()]),
        [None, named.clone()]
    );
    // The name of the configuration does not come before the shape.
    let unread = [text("Pin-2"), text("Long"), text("Default-_flexible2")].concat();
    assert_eq!(
        tags(&[[first.clone(), unread].concat()]),
        [None, named.clone()]
    );
    // The instance is in a sub-assembly.
    let nested = two_instances_of_one_part("0", "")
        .replace(r#"id="14" swName="Pin""#, r#"id="14" swName="Bolt""#);
    let bolt = component(
        "Bolt-1",
        "Default-_flexible2",
        1,
        std::slice::from_ref(&edge),
    );
    assert_eq!(
        tags_in(nested, &[[first.clone(), bolt].concat()]),
        [None, named.clone()]
    );
    // A suppressed instance places nothing.
    let second = component(
        "Pin-2",
        "Default-_flexible2",
        1,
        std::slice::from_ref(&edge),
    );
    assert_eq!(
        tags_in(
            two_instances_of_one_part("0", r#" swSuppressed="YES""#),
            &[[first.clone(), second].concat()]
        ),
        only
    );
    // Two sections that differ.
    assert_eq!(tags(&[first, b"moMate".to_vec()]), only);
}

/// The only flexible part places nothing in the active configuration. Its record
/// still names an instance of the document, so no shape is without one.
#[test]
fn a_record_that_names_an_instance_without_an_occurrence_is_no_loss() {
    let losses = |tree: &str, name: &str| {
        let edge = reference(DECLARED, "Rim", "Edge", &circle([0.25, 0.0, 0.0], 0.0625));
        let scan = synthetic_scan(
            vec![
                named_block(crate::assembly::TREE_SECTION, tree.as_bytes().to_vec()),
                named_block(
                    "Contents/CMgr",
                    component(name, "Default-_flexible1", 1, &[edge]),
                ),
            ],
            Vec::new(),
        );
        let code = crate::loss::SldprtLossCode::AssemblyFlexiblePartShapeNotTransferred.kind();
        crate::assembly::read(&ctx(), &scan)
            .expect("read")
            .expect("an assembly document")
            .losses()
            .iter()
            .filter(|loss| loss.code == code)
            .count()
    };
    let suppressed = two_instances_of_one_part("0", r#" swSuppressed="YES""#);
    assert_eq!(losses(&suppressed, "Pin-2"), 0);

    // The placement of the instance is not read.
    let placed = two_instances_of_one_part("0", r#" swHidden="NO""#);
    let unplaced = placed.replace(
        &format!(r#"swHidden="NO" swTransform="{IDENTITY}""#),
        r#"swHidden="NO" swTransform="1 0""#,
    );
    assert_ne!(unplaced, placed);
    assert_eq!(losses(&unplaced, "Pin-2"), 0);

    // Only the root model of another configuration places the instance.
    let model = format!(
        r#"<swModel id="21" swFileRef="3" swConfigurationId="1"><swReference id="22" swName="Pin" swReferenceNumber="3" swModelRef="8" swConfigurationId="0" swTransform="{IDENTITY}"/></swModel></swModelList>"#
    );
    let other = two_instances_of_one_part("0", "")
        .replace("</swModelList>", &model)
        .replace(
            "</swConfigurationList>",
            r#"<swConfiguration id="2" swName="Long" swMostRecentConfiguration="NO" swModelRef="21"/></swConfigurationList>"#,
        );
    assert_eq!(losses(&other, "Pin-3"), 0);

    // No model of the document places an instance of this name.
    for tree in [&suppressed, &unplaced, &other] {
        assert_eq!(losses(tree, "Pin-9"), 1);
    }
}

const FLAT: [f32; 9] = [0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.25, 0.0];
const RAISED: [f32; 9] = [0.0, 0.0, 0.125, 0.5, 0.0, 0.125, 0.0, 0.25, 0.125];

#[test]
fn a_flexible_part_states_its_new_edge_and_its_own_mesh() {
    let edge = circle([0.25, -0.5, 0.125], 0.0625);
    let manager = [
        text("Pin-1"),
        text("Default"),
        component(
            "Pin-2",
            "Default-_flexible1",
            1,
            &[reference(DECLARED, "Rim", "Edge", &edge)],
        ),
    ]
    .concat();
    let (directory, section) = meshes(&[
        ("Pin-1@Top", 1, vec![face(FLAT)]),
        ("Pin-2@Top", 2, vec![face(FLAT), face(RAISED)]),
    ]);
    let parts = read(manager, directory, section);
    let [part] = parts.as_slice() else {
        panic!("one flexible part: {parts:#?}")
    };
    assert_eq!(
        cadmpeg_core::serde_erase::json::to_value(part).unwrap(),
        cadmpeg_core::json!({
            "id": "sldprt:assembly:flexible-part#7",
            "occurrence": "sldprt:assembly:occurrence#7",
            "shape": "Default-_flexible1",
            "references": [{
                "feature_source_id": 41,
                "feature": "Rim",
                "entity": "Edge",
                "circle": {
                    "center": {"x": 250.0, "y": -500.0, "z": 125.0},
                    "axis": {"x": 0.0, "y": 0.0, "z": 1.0},
                    "radius": 62.5,
                },
            }],
            "mesh": [
                {
                    "vertices": [
                        {"x": 0.0, "y": 0.0, "z": 0.0},
                        {"x": 500.0, "y": 0.0, "z": 0.0},
                        {"x": 0.0, "y": 250.0, "z": 0.0},
                    ],
                    "triangles": [[0, 1, 2]],
                },
                {
                    "vertices": [
                        {"x": 0.0, "y": 0.0, "z": 125.0},
                        {"x": 500.0, "y": 0.0, "z": 125.0},
                        {"x": 0.0, "y": 250.0, "z": 125.0},
                    ],
                    "triangles": [[0, 1, 2]],
                },
            ],
        })
    );
}

#[test]
fn each_reference_of_a_flexible_part_keeps_its_own_edge() {
    let references = [
        reference(DECLARED, "Rim", "Edge", &circle([0.0; 3], 0.5)),
        reference(DECLARED_BEFORE, "Bore", "Edge", &circle([0.0; 3], 0.25)),
        reference(DECLARED_BEFORE, "Side", "Face", &[0; 40]),
    ];
    let radii = |count| {
        let manager = component("Pin-2", "Default-_flexible1", count, &references);
        let parts = read(manager, Vec::new(), Vec::new());
        parts[0].references.as_ref().map(|references| {
            references
                .iter()
                .map(|reference| {
                    let radius = reference.circle.as_ref().map(|circle| circle.radius.get());
                    (reference.feature.clone(), radius)
                })
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        radii(3),
        Some(vec![
            ("Rim".to_owned(), Some(500.0)),
            ("Bore".to_owned(), Some(250.0)),
            ("Side".to_owned(), None),
        ])
    );
    // A record that states another number of references than it holds is not
    // read in part.
    assert_eq!(radii(2), None);
    assert_eq!(radii(4), None);
}

#[test]
fn a_record_of_another_instance_gives_a_flexible_part_no_references() {
    let edge = reference(DECLARED, "Rim", "Edge", &circle([0.0; 3], 0.5));
    let manager = component("Pin-3", "Default-_flexible1", 1, &[edge]);
    let parts = read(manager, Vec::new(), Vec::new());
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].shape, None);
    assert_eq!(parts[0].references, None);
}

#[test]
fn a_mesh_with_another_number_of_faces_than_it_states_is_not_read() {
    let mesh = |stated, faces: Vec<Vec<u8>>| {
        let (directory, section) = meshes(&[("Pin-2@Top", stated, faces)]);
        read(Vec::new(), directory, section)[0].mesh.is_some()
    };
    assert!(mesh(1, vec![face(FLAT)]));
    assert!(!mesh(2, vec![face(FLAT)]));
    assert!(!mesh(1, vec![face(FLAT), face(RAISED)]));
    assert!(!mesh(0, Vec::new()));
}

#[test]
fn the_block_of_an_instance_in_a_sub_assembly_ends_the_block_before_it() {
    let (directory, section) = meshes(&[
        ("Pin-2@Top", 1, vec![face(RAISED)]),
        ("Sub-1@Top/Bolt-1@Sub", 2, vec![face(FLAT), face(FLAT)]),
    ]);
    let parts = read(Vec::new(), directory, section);
    let [part] = parts.as_slice() else {
        panic!("one flexible part: {parts:#?}")
    };
    assert_eq!(part.mesh.as_ref().map(Vec::len), Some(1));
}

#[test]
fn the_search_for_the_meshes_grows_with_the_section_and_not_with_its_square() {
    let paths = |count: usize| {
        (1..=count)
            .map(|number| format!("Pin-{number}@Top"))
            .collect::<Vec<_>>()
    };
    let read_parts = |count: usize, limit: usize| {
        let paths = paths(count);
        let blocks = paths
            .iter()
            .map(|path| (path.as_str(), 1, vec![face(FLAT)]))
            .collect::<Vec<_>>();
        let (directory, section) = meshes(&blocks);
        let mut sections = Sections::default();
        sections.push_mesh("Directory", &directory);
        sections.push_mesh("000-000-001", &section);
        let ids = (1..=count)
            .map(|number| OccurrenceId::mint(format!("test:model:occurrence#{number}")).unwrap())
            .collect::<Vec<_>>();
        let names = (1..=count)
            .map(|number| format!("Pin-{number}"))
            .collect::<Vec<_>>();
        let instances = ids
            .iter()
            .zip(names.iter().map(String::as_str))
            .collect::<Vec<_>>();
        let work = WorkBudget::new(limit);
        let parts = sections
            .read_within(&ctx(), &instances, &work, &WorkBudget::new(0))
            .expect("read");
        assert_eq!(parts.len(), count);
        let meshes = parts.iter().filter(|part| part.mesh.is_some()).count();
        (meshes, section.len())
    };
    let count = 100;
    let (found, length) = read_parts(count, usize::MAX);
    assert_eq!(found, count);
    // One pass over the section, one over the blocks, and the directory once
    // for each part.
    let enough = 2 * length + count * count;
    assert_eq!(read_parts(count, enough).0, count);
    // A part that is not reached has no mesh.
    assert_eq!(read_parts(count, length / 2).0, 0);
}

/// The scan for the geometry of the references has its own budget: it does not
/// change how many parts the search reaches.
#[test]
fn the_scan_of_the_references_leaves_the_search_budget_alone() {
    let count = 3;
    let names = (1..=count)
        .map(|number| format!("Pin-{number}"))
        .collect::<Vec<_>>();
    let edge = circle([0.25, -0.5, 0.125], 0.0625);
    let manager = names
        .iter()
        .flat_map(|name| {
            component(
                name,
                "Default-_flexible1",
                1,
                &[reference(DECLARED, "Rim", "Edge", &edge)],
            )
        })
        .collect::<Vec<_>>();
    let ids = (1..=count)
        .map(|number| OccurrenceId::mint(format!("test:model:occurrence#{number}")).unwrap())
        .collect::<Vec<_>>();
    let instances = ids
        .iter()
        .zip(names.iter().map(String::as_str))
        .collect::<Vec<_>>();
    let mut sections = Sections::default();
    sections.push_manager(&manager);
    let found = |work: usize, scan: usize| {
        let parts = sections
            .read_within(
                &ctx(),
                &instances,
                &WorkBudget::new(work),
                &WorkBudget::new(scan),
            )
            .expect("read");
        let shapes = parts.iter().filter(|part| part.shape.is_some()).count();
        let references = parts.iter().filter(|part| part.references.is_some());
        (shapes, references.count())
    };
    let mut reached = Vec::new();
    for work in 0..200 {
        let (shapes, references) = found(work, usize::MAX);
        assert_eq!(references, shapes);
        assert_eq!(found(work, 0), (shapes, 0));
        reached.push(shapes);
    }
    reached.dedup();
    assert_eq!(reached, [0, 1, 2, 3]);
}

/// The references of the one flexible part of `manager`.
fn references_of(manager: Vec<u8>) -> Vec<ShapeReference> {
    let mut parts = read(manager, Vec::new(), Vec::new());
    assert_eq!(parts.len(), 1);
    parts.remove(0).references.expect("references")
}

/// The ends of the straight edge of `reference`, in millimetres.
fn ends(reference: &ShapeReference) -> Option<[[f64; 3]; 2]> {
    let line = reference.line.as_ref()?;
    Some([&line.start, &line.end].map(|end| {
        let end = end.get();
        [end.x, end.y, end.z]
    }))
}

/// The ends of the edge that a reference of the kind `entity` states with
/// `geometry`, before the name of the display state.
fn only_ends(entity: &str, geometry: &[u8]) -> Option<[[f64; 3]; 2]> {
    let references = references_of(component(
        "Pin-2",
        "Default-_flexible1",
        1,
        &[reference(DECLARED, "Rail", entity, geometry)],
    ));
    ends(&references[0])
}

const RAIL: [[f64; 3]; 2] = [[250.0, -500.0, 250.0], [250.0, -500.0, 625.0]];

fn rail(range: [f64; 2]) -> Vec<u8> {
    line(range, [0.25, -0.5, 0.125], [0.0, 0.0, 1.0])
}

#[test]
fn a_reference_to_an_edge_or_a_face_states_a_straight_edge() {
    let block = [vec![0; 5], rail([0.125, 0.5]), vec![0; 4]].concat();
    assert_eq!(only_ends("Edge", &block), Some(RAIL));
    assert_eq!(only_ends("Face", &block), Some(RAIL));
    assert_eq!(only_ends("Vertex", &block), None);
}

#[test]
fn a_reversed_range_keeps_the_stated_order_of_the_ends() {
    let block = [rail([0.5, 0.125]), vec![0; 4]].concat();
    assert_eq!(only_ends("Edge", &block), Some([RAIL[1], RAIL[0]]));
}

#[test]
fn a_range_that_starts_with_ff_bytes_is_read() {
    let start = f64::from_le_bytes([0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xbf, 0x3f]);
    let block = [rail([start, 0.5]), vec![0; 4]].concat();
    let [first, second] = only_ends("Edge", &block).expect("a straight edge");
    assert!((first[2] - 250.0).abs() < 1.0e-9);
    assert_eq!(second, RAIL[1]);
}

#[test]
fn a_block_that_is_no_straight_edge_gives_none() {
    let point = [0.25, -0.5, 0.125];
    let slanted = line([0.125, 0.5], point, [0.0, 0.5, 1.0]);
    let empty = rail([0.5, 0.5]);
    let infinite = rail([0.125, f64::INFINITY]);
    for block in [slanted, empty, infinite] {
        assert_eq!(only_ends("Edge", &[block, vec![0; 4]].concat()), None);
    }
    // Another word than zero ends the block, or the record ends in it.
    let rail = rail([0.125, 0.5]);
    assert_eq!(
        only_ends("Edge", &[&rail[..], &[0, 1, 0, 0]].concat()),
        None
    );
    assert_eq!(only_ends("Edge", &[&rail[..], &[0]].concat()), None);
}

#[test]
fn one_zero_byte_ends_a_straight_edge_where_the_next_reference_follows() {
    let read_first = |tail: &[u8]| {
        let first = [&rail([0.125, 0.5])[..], tail].concat();
        let last = [rail([0.125, 0.5]), vec![0; 4]].concat();
        let references = references_of(component(
            "Pin-2",
            "Default-_flexible1",
            2,
            &[
                reference(DECLARED, "Rail", "Edge", &first),
                reference(DECLARED_BEFORE, "Guide", "Edge", &last),
            ],
        ));
        assert_eq!(ends(&references[1]), Some(RAIL));
        ends(&references[0])
    };
    assert_eq!(read_first(&[0]), Some(RAIL));
    assert_eq!(read_first(&[0; 4]), Some(RAIL));
    assert_eq!(read_first(&[1]), None);
    assert_eq!(read_first(&[]), None);
}

#[test]
fn an_edge_with_a_circle_and_a_straight_edge_gives_neither() {
    let block = [circle([0.0; 3], 0.5), rail([0.125, 0.5]), vec![0; 4]].concat();
    let references = references_of(component(
        "Pin-2",
        "Default-_flexible1",
        1,
        &[reference(DECLARED, "Rim", "Edge", &block)],
    ));
    assert_eq!(references[0].circle, None);
    assert_eq!(references[0].line, None);
}

#[test]
fn a_circle_whose_radius_completes_a_unit_direction_stays_a_circle() {
    let mut block = circle([0.0; 3], 1.0);
    // The axis is +x, and the flag after the radius is zero.
    block[43..51].copy_from_slice(&1.0_f64.to_le_bytes());
    block[59..67].copy_from_slice(&0.0_f64.to_le_bytes());
    block[75] = 0;
    let references = references_of(component(
        "Pin-2",
        "Default-_flexible1",
        1,
        &[reference(DECLARED, "Rim", "Edge", &block)],
    ));
    assert_eq!(references[0].line, None);
    let circle = references[0].circle.as_ref().expect("a circle");
    assert_eq!(circle.radius.get(), 1000.0);
}

/// The z coordinate of the plane that the one reference to a face states.
fn plane_height(manager: Vec<u8>) -> Option<f64> {
    let references = references_of(manager);
    assert_eq!(references.len(), 1);
    let plane = references[0].plane.as_ref()?;
    Some(plane.origin().get().z)
}

#[test]
fn a_reference_to_a_face_states_the_plane_of_a_flat_face() {
    let height = |entity, geometry: &[u8]| {
        plane_height(component(
            "Pin-2",
            "Default-_flexible1",
            1,
            &[reference(DECLARED, "Side", entity, geometry)],
        ))
    };
    let flat = flat_sheet([0.0, 0.0, 0.25]);
    assert_eq!(height("Face", &stored(&flat)), Some(250.0));
    assert_eq!(height("Edge", &stored(&flat)), None);
    assert_eq!(height("Face", &stored(&curved_sheet())), None);
    let twice = [stored(&flat), stored(&flat)].concat();
    assert_eq!(height("Face", &twice), None);
    let stream = compressed(&flat);
    let length = u32::try_from(stream.len()).unwrap();
    let uneven = stored_with_lengths(&stream, length + 4, length);
    assert_eq!(height("Face", &uneven), None);
}

#[test]
fn the_last_record_without_a_display_state_name_reads_its_only_geometry() {
    let last = |entity, geometry: &[u8], rest: &[u8]| {
        let record = component_without_display_state(
            "Pin-2",
            "Default-_flexible1",
            1,
            &[reference(DECLARED, "Side", entity, geometry)],
        );
        [&record[..], rest].concat()
    };
    let edge = [rail([0.125, 0.5]), vec![0; 4]].concat();
    let face = stored(&flat_sheet([0.0, 0.0, 0.25]));
    let edge_of = |manager| ends(&references_of(manager)[0]);

    assert_eq!(edge_of(last("Edge", &edge, &[0; 90])), Some(RAIL));
    assert_eq!(plane_height(last("Face", &face, &[0; 90])), Some(250.0));
    let rim = references_of(last("Edge", &circle([0.0; 3], 0.5), &[0; 90]));
    assert!(rim[0].circle.is_some());

    // A second block in the rest of the section can be the geometry too.
    assert_eq!(edge_of(last("Edge", &edge, &edge)), None);
    assert_eq!(edge_of(last("Edge", &edge, &circle([0.0; 3], 0.5))), None);
    assert_eq!(edge_of(last("Edge", &edge, &face)), None);
    assert_eq!(plane_height(last("Face", &face, &edge)), None);
    assert_eq!(plane_height(last("Face", &face, &face)), None);
}

#[test]
fn the_arena_states_the_ends_of_an_edge_and_the_plane_of_a_face() {
    let edge = [rail([0.125, 0.5]), vec![0; 4]].concat();
    let face = stored(&flat_sheet([0.0, 0.0, 0.25]));
    let references = references_of(component(
        "Pin-2",
        "Default-_flexible1",
        2,
        &[
            reference(DECLARED, "Rail", "Edge", &edge),
            reference(DECLARED_BEFORE, "Side", "Face", &face),
        ],
    ));
    assert_eq!(
        cadmpeg_core::serde_erase::json::to_value(&references).unwrap(),
        cadmpeg_core::json!([
            {
                "feature_source_id": 41,
                "feature": "Rail",
                "entity": "Edge",
                "line": {
                    "start": {"x": 250.0, "y": -500.0, "z": 250.0},
                    "end": {"x": 250.0, "y": -500.0, "z": 625.0},
                },
            },
            {
                "feature_source_id": 41,
                "feature": "Side",
                "entity": "Face",
                "plane": {
                    "origin": {"x": 0.0, "y": 0.0, "z": 250.0},
                    "normal": {"x": 0.0, "y": 0.0, "z": 1.0},
                    "u_axis": {"x": 1.0, "y": 0.0, "z": 0.0},
                },
            },
        ])
    );
}

#[test]
fn a_reference_to_a_face_states_its_edge_beside_its_plane() {
    let face = stored(&flat_sheet([0.0, 0.0, 0.25]));
    let block = [rail([0.125, 0.5]), vec![0; 4], face].concat();
    let references = references_of(component(
        "Pin-2",
        "Default-_flexible1",
        1,
        &[reference(DECLARED, "Side", "Face", &block)],
    ));
    assert_eq!(ends(&references[0]), Some(RAIL));
    let plane = references[0].plane.as_ref().expect("a plane");
    assert_eq!(plane.origin().get().z, 250.0);
}

#[test]
fn an_ambiguous_last_reference_leaves_the_references_before_it_read() {
    let edge = [rail([0.125, 0.5]), vec![0; 4]].concat();
    let record = component_without_display_state(
        "Pin-2",
        "Default-_flexible1",
        2,
        &[
            reference(DECLARED, "Rail", "Edge", &edge),
            reference(DECLARED_BEFORE, "Guide", "Edge", &edge),
        ],
    );
    let references = references_of([record, edge].concat());
    assert_eq!(references.len(), 2);
    assert_eq!(ends(&references[0]), Some(RAIL));
    assert_eq!(ends(&references[1]), None);
}
