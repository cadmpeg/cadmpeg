// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use super::{mirror_plane_tail_end, pattern_operands, PatternDirection, PatternOperands};
use crate::records::{
    Feature, FeatureHistory, FeatureInputClass, FeatureInputComponentPathEntry,
    FeatureInputGeneratedSurfaceIdentity, FeatureInputLane, FeatureInputName, FeatureSource,
    ObjectId,
};
use crate::resolved_features::reference_geometry::explicit_reference_plane_frame;

const PATTERN: u32 = 10;
/// Where the pattern's object starts and where the next object starts.
const START: usize = 250;
const END: usize = 800;
const FILLER: u8 = 0x11;
const HANDLE: [u8; 4] = [0xc7, 0xcf, 0xff, 0xff];

pub(super) fn feature(source: u32, class: &str) -> Feature {
    Feature {
        id: format!("feature-{source}"),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: Some(FeatureSource::try_from(source.to_string().as_str()).unwrap()),
        ordinal: 0,
        name: format!("Feature{source}"),
        kind: String::new(),
        input_class: Some(class.into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    }
}

/// A lane of one part: features of sources 5, 6, 7 and 8, the pattern of
/// source 10 at `START`, and a feature of source 30 at `END`, which a feature
/// of source 40 follows in the history.
struct Part {
    class: &'static str,
    payload: Vec<u8>,
    classes: Vec<FeatureInputClass>,
    identities: Vec<FeatureInputGeneratedSurfaceIdentity>,
}

impl Part {
    fn new(class: &'static str) -> Self {
        Self {
            class,
            payload: vec![FILLER; 1000],
            classes: Vec::new(),
            identities: Vec::new(),
        }
    }

    /// Write `bytes` at `offset` of the payload.
    fn at(mut self, offset: usize, bytes: &[u8]) -> Self {
        self.payload[offset..offset + bytes.len()].copy_from_slice(bytes);
        self
    }

    /// Declare `moLineRef_w` at `offset`.
    fn declared(mut self, offset: usize) -> Self {
        self.classes.push(FeatureInputClass {
            id: format!("class-{offset}"),
            parent: "lane".into(),
            ordinal: 0,
            offset: u64::try_from(offset).unwrap(),
            name: "moLineRef_w".into(),
        });
        self
    }

    fn operands(self, check: impl FnOnce(&PatternOperands<'_>, &[u8])) {
        let features = vec![
            feature(5, "moExtrusion_c"),
            feature(6, "moExtrusion_c"),
            feature(7, "moExtrusion_c"),
            feature(8, "moLPattern_c"),
            feature(PATTERN, self.class),
            feature(30, "moExtrusion_c"),
            feature(40, "moExtrusion_c"),
        ];
        let names = [
            (50, 5),
            (100, 6),
            (150, 7),
            (200, 8),
            (START, PATTERN),
            (END, 30),
            (900, 40),
        ]
        .into_iter()
        .map(|(offset, source): (usize, u32)| FeatureInputName {
            id: format!("name-{offset}"),
            parent: "lane".into(),
            ordinal: 0,
            offset: u64::try_from(offset).unwrap(),
            value: format!("Feature{source}"),
            object_id: ObjectId::try_from(source).ok(),
        })
        .collect();
        let history = FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features,
        };
        let lane = FeatureInputLane {
            id: "lane".into(),
            configuration: None,
            native_payload: self.payload.clone().into(),
            classes: self.classes,
            names,
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: self.identities,
            references: Vec::new(),
            sketch_entities: Vec::new(),
        };
        let operands = pattern_operands(
            &[],
            std::slice::from_ref(&history),
            std::slice::from_ref(&lane),
            None,
        )
        .unwrap();
        check(&operands["feature-10"], &self.payload);
    }

    fn directions(self) -> Vec<PatternDirection> {
        let mut directions = Vec::new();
        self.operands(|operands, _| directions.clone_from(&operands.directions));
        directions
    }
}

/// A generated-surface identity at `offset` whose path holds a component of
/// each of `sources` and ends at face `local` of the last.
fn identity(offset: u64, sources: &[u32], local: u32) -> FeatureInputGeneratedSurfaceIdentity {
    let component = |source: u32| {
        let mut signature = [0; 12];
        signature[4..8].copy_from_slice(&source.to_le_bytes());
        FeatureInputComponentPathEntry {
            instance: Some(0x8001),
            type_signature: signature.into(),
            local_id: Some(local),
        }
    };
    FeatureInputGeneratedSurfaceIdentity {
        id: format!("identity-{offset}"),
        parent: "lane".into(),
        ordinal: 0,
        offset,
        type_prefix: [0; 4].into(),
        feature_source_id: sources.last().copied().unwrap().try_into().unwrap(),
        local_identity: local,
        components: sources.iter().copied().map(component).collect(),
    }
}

fn seed_sources(seeds: &[&Feature]) -> Vec<u32> {
    seeds
        .iter()
        .filter_map(|seed| seed.source_value())
        .collect()
}

/// Copies of faces of sources 6 and 5 and of the pattern of source 8, which
/// itself copies source 6, out of their stream order.
fn copies() -> Vec<FeatureInputGeneratedSurfaceIdentity> {
    vec![
        identity(900, &[PATTERN, 5], 1),
        identity(800, &[PATTERN, 8, 6], 2),
        identity(850, &[PATTERN, 6], 2),
        identity(950, &[8, 6], 2),
        identity(980, &[PATTERN, 7], 3),
    ]
}

#[test]
fn copy_identities_name_the_seeds_of_linear_and_mirror_patterns() {
    let mut copies = copies();
    // The last component of the copy of source 7 names another face.
    copies[4].local_identity = 4;
    for class in ["moLPattern_c", "moMirrorPattern_c"] {
        let mut part = Part::new(class);
        part.identities.clone_from(&copies);
        part.operands(|operands, _| {
            assert_eq!(seed_sources(&operands.copied_seeds), [8, 5]);
            assert!(operands.seeds.is_empty());
        });
    }
    let mut part = Part::new("moMirrorSolid_c");
    part.identities = copies;
    part.operands(|operands, _| assert!(operands.copied_seeds.is_empty()));
}

#[test]
fn a_feature_after_the_pattern_is_no_copied_seed() {
    let mut part = Part::new("moLPattern_c");
    part.identities = vec![
        identity(800, &[PATTERN, 40], 1),
        identity(850, &[PATTERN, 5], 1),
    ];
    part.operands(|operands, _| assert_eq!(seed_sources(&operands.copied_seeds), [5]));
}

/// The reverse-flag word, u16 `0`, and the head of the first direction's
/// reference: its instance token, a declared entity class, a token, u32 `2`,
/// three bytes and two equal u32 values.
fn head(first: u8, second: u8) -> Vec<u8> {
    let mut bytes = vec![first, second, 0, 0, 0, 0, 0x10, 0x80];
    let entity = b"moCompSketchEntHandle_c";
    bytes.extend([0xff, 0xff, 0x01, 0x00]);
    bytes.extend(u16::try_from(entity.len()).unwrap().to_le_bytes());
    bytes.extend(entity);
    bytes.extend([0x05, 0x80]);
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend([0x40, 0, 0]);
    bytes.extend(7_u32.to_le_bytes());
    bytes.extend(7_u32.to_le_bytes());
    bytes
}

/// The reverse-flag word, u16 `0` and the declaration of `moLineRef_w`.
fn declared_head(first: u8, second: u8) -> Vec<u8> {
    let mut bytes = vec![first, second, 0, 0, 0, 0];
    bytes.extend(b"\xff\xff\x01\x00\x0b\x00moLineRef_w");
    bytes
}

/// A line block with `handles` handle words and `lead` zero bytes before a
/// tail whose segment of 0.02 m starts at (0, 0.01, 0) m and runs along
/// `direction`.
fn block(handles: usize, lead: usize, direction: [f64; 3]) -> Vec<u8> {
    let mut bytes = HANDLE.repeat(handles);
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(11000_u32.to_le_bytes());
    bytes.extend(vec![0; lead]);
    for value in [0.02, 0.0, 0.01, 0.0].into_iter().chain(direction) {
        bytes.extend(f64::to_le_bytes(value));
    }
    bytes.push(0);
    bytes
}

fn direction(line: UnitVector3, reversed: Option<bool>) -> PatternDirection {
    PatternDirection {
        line,
        reversed,
        segment: None,
    }
}

/// The direction of a line block of [`block`], with the segment of its tail
/// in millimetres.
fn lined(line: UnitVector3, reversed: Option<bool>) -> PatternDirection {
    let point = |x: f64, y: f64, z: f64| FinitePoint3::new(Point3::new(x, y, z)).unwrap();
    let Vector3 { x, y, z } = *line.as_raw();
    PatternDirection {
        segment: Some((
            point(0.0, 10.0, 0.0),
            point(20.0 * x, 10.0 + 20.0 * y, 20.0 * z),
        )),
        ..direction(line, reversed)
    }
}

fn y_down() -> UnitVector3 {
    UnitVector3::new(Vector3::new(0.0, -1.0, 0.0)).unwrap()
}

#[test]
fn the_line_blocks_give_the_directions_in_order_with_their_flags() {
    let directions = Part::new("moLPattern_c")
        .at(260, &head(1, 0))
        .at(340, &block(2, 8, [1.0, 0.0, 0.0]))
        .at(440, &block(3, 20, [0.0, -1.0, 0.0]))
        .directions();
    assert_eq!(
        directions,
        [
            lined(UnitVector3::X_AXIS, Some(true)),
            lined(y_down(), Some(false))
        ]
    );
}

#[test]
fn a_line_block_keeps_the_segment_of_its_tail_after_one_or_two_zero_values() {
    for lead in [8, 16] {
        let directions = Part::new("moLPattern_c")
            .at(260, &head(0, 0))
            .at(340, &block(2, lead, [0.0, 0.0, -1.0]))
            .directions();
        let down = UnitVector3::new(Vector3::new(0.0, 0.0, -1.0)).unwrap();
        assert_eq!(directions, [lined(down, Some(false))]);
    }
}

#[test]
fn lanes_that_disagree_on_a_segment_leave_it_unread() {
    let mut known = vec![lined(UnitVector3::X_AXIS, Some(false))];
    super::merge_directions(&mut known, vec![lined(UnitVector3::X_AXIS, Some(false))]);
    assert_eq!(known, [lined(UnitVector3::X_AXIS, Some(false))]);
    super::merge_directions(
        &mut known,
        vec![direction(UnitVector3::X_AXIS, Some(false))],
    );
    assert_eq!(known, [direction(UnitVector3::X_AXIS, Some(false))]);
}

#[test]
fn opposite_directions_on_one_line_stay_two_directions() {
    let directions = Part::new("moLPattern_c")
        .at(260, &head(0, 1))
        .at(340, &block(2, 16, [1.0, 0.0, 0.0]))
        .at(440, &block(2, 16, [1.0, 0.0, 0.0]))
        .directions();
    assert_eq!(
        directions,
        [
            lined(UnitVector3::X_AXIS, Some(false)),
            lined(UnitVector3::X_AXIS, Some(true))
        ]
    );
}

#[test]
fn a_reference_head_can_hold_long_instance_tokens() {
    let mut bytes = vec![1, 0, 0, 0, 0, 0];
    bytes.extend([0xff, 0x7f]);
    bytes.extend(0x8000_9000_u32.to_le_bytes());
    bytes.extend([0x11, 0x80]);
    bytes.extend([0xff, 0x7f]);
    bytes.extend(0x8000_9001_u32.to_le_bytes());
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend([0x40, 0, 0]);
    bytes.extend(7_u32.to_le_bytes());
    bytes.extend(7_u32.to_le_bytes());
    let directions = Part::new("moLPattern_c")
        .at(260, &bytes)
        .at(340, &block(2, 8, [1.0, 0.0, 0.0]))
        .directions();
    assert_eq!(directions, [lined(UnitVector3::X_AXIS, Some(true))]);
}

#[test]
fn a_declared_reference_anchors_the_flag_word() {
    let directions = Part::new("moLPattern_c")
        .at(260, &declared_head(1, 1))
        .declared(266)
        .at(340, &block(2, 8, [1.0, 0.0, 0.0]))
        .directions();
    assert_eq!(directions, [lined(UnitVector3::X_AXIS, Some(true))]);
    // Where no flag word precedes the declaration, the line block gives no
    // direction, though the interval holds a reference head.
    let directions = Part::new("moLPattern_c")
        .at(260, &declared_head(1, 1))
        .declared(270)
        .at(300, &head(1, 0))
        .at(360, &block(3, 20, [0.0, 1.0, 0.0]))
        .directions();
    assert!(directions.is_empty());
}

#[test]
fn a_line_block_gives_a_direction_only_after_one_reference_head() {
    let directions = Part::new("moLPattern_c")
        .at(260, &head(1, 0))
        .at(320, &head(0, 0))
        .at(390, &block(3, 20, [0.0, 1.0, 0.0]))
        .directions();
    assert!(directions.is_empty());
    let directions = Part::new("moLPattern_c")
        .at(260, &head(1, 0))
        .at(680, &block(3, 20, [0.0, 1.0, 0.0]))
        .directions();
    assert!(directions.is_empty());
    let mut unequal = head(1, 0);
    let last = unequal.len() - 1;
    unequal[last] = 8;
    for bytes in [unequal, head(2, 0), head(0xff, 0)] {
        let directions = Part::new("moLPattern_c")
            .at(260, &bytes)
            .at(340, &block(3, 20, [0.0, 1.0, 0.0]))
            .directions();
        assert!(directions.is_empty());
    }
}

/// A line block of version `0` whose zero byte four zero bytes and an
/// instance token follow, which the compact line-reference reader also reads.
fn compact_block(direction: [f64; 3]) -> Vec<u8> {
    let mut bytes = block(2, 8, direction);
    bytes[12..16].fill(0);
    bytes.extend([0, 0, 0, 0x05, 0x80]);
    bytes
}

#[test]
fn more_than_two_line_blocks_leave_the_directions_to_the_other_readers() {
    let directions = Part::new("moLPattern_c")
        .at(340, &compact_block([1.0, 0.0, 0.0]))
        .at(440, &compact_block([1.0, 0.0, 0.0]))
        .at(540, &compact_block([0.0, 1.0, 0.0]))
        .directions();
    assert_eq!(
        directions,
        [
            direction(UnitVector3::X_AXIS, None),
            direction(UnitVector3::Y_AXIS, None)
        ]
    );
}

#[test]
fn a_line_block_before_the_reference_head_leaves_the_directions_to_the_framed_readers() {
    // A handle run, zero bytes and a unit tail before the flag word and with
    // no reference head of its own.
    let directions = Part::new("moLPattern_c")
        .at(260, &block(3, 20, [0.0, 1.0, 0.0]))
        .at(360, &head(1, 0))
        .at(440, &compact_block([1.0, 0.0, 0.0]))
        .directions();
    assert_eq!(directions, [direction(UnitVector3::X_AXIS, None)]);
}

#[test]
fn lanes_that_disagree_on_a_flag_leave_its_sense_unread() {
    let x = |reversed| direction(UnitVector3::X_AXIS, reversed);
    let mut known = vec![x(Some(false))];
    super::merge_directions(&mut known, vec![x(Some(true))]);
    assert_eq!(known, [x(None)]);
    let mut known = vec![x(Some(false))];
    super::merge_directions(&mut known, vec![x(None)]);
    assert_eq!(known, [x(None)]);
    let mut known = vec![x(Some(false)), x(Some(true))];
    let lane = known.clone();
    super::merge_directions(&mut known, lane);
    assert_eq!(known, [x(Some(false)), x(Some(true))]);
}

/// A mirror-plane block after its sentinel: the word and version, a box, an
/// origin and a unit normal along z, flag `1` with a rotation whose columns
/// are x, y and z and a zero translation, scale `1.0` and 21 zero bytes.
fn plane_tail() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(11000_u32.to_le_bytes());
    for value in [0.0, 0.0, 0.1, 0.1, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0] {
        bytes.extend(f64::to_le_bytes(value));
    }
    bytes.push(1);
    for value in [
        1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0,
    ] {
        bytes.extend(f64::to_le_bytes(value));
    }
    bytes.extend([0; 21]);
    bytes
}

/// An embedded mirror-plane block of the feature of source 5: the
/// `moUnitComponent_c` zero block, the feature identifier, its header, the
/// sentinel and the block.
fn plane_block() -> Vec<u8> {
    let mut bytes = vec![2, 0];
    bytes.extend([0; 37]);
    bytes.extend(5_u32.to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend([0, 0]);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0; 20]);
    bytes.extend(HANDLE.repeat(2));
    bytes.extend(plane_tail());
    bytes
}

/// An origin 10 mm along z, a normal along x, flag `1` and a rotation whose
/// columns are y, z and x: a plane frame outside any mirror-plane block.
fn other_frame() -> Vec<u8> {
    let mut bytes = Vec::new();
    for value in [0.0, 0.0, 0.01, 1.0, 0.0, 0.0] {
        bytes.extend(f64::to_le_bytes(value));
    }
    bytes.push(1);
    for value in [0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        bytes.extend(f64::to_le_bytes(value));
    }
    bytes
}

#[test]
fn the_mirror_plane_frame_ends_with_the_plane_block() {
    let block = plane_block();
    let mut part = Part::new("moMirrorPattern_c").at(300, &block);
    part.payload[300 + block.len()..END].fill(0);
    let part = part.at(320 + block.len(), &other_frame());
    part.operands(|operands, payload| {
        assert!(explicit_reference_plane_frame(&payload[START..END]).is_err());
        assert_eq!(
            operands.planes,
            [(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0)
            )]
        );
    });
}

#[test]
fn a_mirror_plane_block_ends_after_its_closing_zero_bytes() {
    let mut tail = plane_tail();
    let end = tail.len();
    tail.extend([0x22; 64]);
    assert_eq!(mirror_plane_tail_end(&tail), Some(end));
    tail[end - 1] = 1;
    assert_eq!(mirror_plane_tail_end(&tail), None);
}
