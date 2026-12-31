// SPDX-License-Identifier: Apache-2.0

use crate::test_support::history::bare_feature;
use cadmpeg_test_support::bytes::push_fields;
use std::collections::BTreeMap;

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

use super::{pattern_operands, PatternDirection, PatternOperands};
use crate::records::{
    Feature, FeatureHistory, FeatureInputClass, FeatureInputComponentPathEntry,
    FeatureInputGeneratedSurfaceIdentity, FeatureInputLane, FeatureInputName, FeatureSource,
    ObjectId,
};
use crate::test_support::history::bare_lane;

const PATTERN: u32 = 10;
const START: usize = 250;
const END: usize = 800;
const FILLER: u8 = 0x11;
const HANDLE: [u8; 4] = [0xc7, 0xcf, 0xff, 0xff];

pub(super) fn feature(source: u32, class: &str) -> Feature {
    Feature {
        source_id: Some(FeatureSource::try_from(source.to_string().as_str()).unwrap()),
        name: format!("Feature{source}"),
        kind: String::new(),
        input_class: Some(class.into()),
        ..bare_feature(&format!("feature-{source}"))
    }
}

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

    fn at(mut self, offset: usize, bytes: &[u8]) -> Self {
        self.payload[offset..offset + bytes.len()].copy_from_slice(bytes);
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
            native_payload: self.payload.clone().into(),
            classes: self.classes,
            names,
            generated_surface_identities: self.identities,
            ..bare_lane("lane")
        };
        let operands = pattern_operands(
            &[],
            std::slice::from_ref(&history),
            std::slice::from_ref(&lane),
            None,
            &mut crate::resolved_features::stream_votes::StreamVotes::new(None),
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

fn head(first: u8, second: u8) -> Vec<u8> {
    let mut bytes = vec![first, second, 0, 0, 0, 0, 0x10, 0x80];
    let entity = b"moCompSketchEntHandle_c";
    bytes.extend([0xff, 0xff, 0x01, 0x00]);
    bytes.extend(u16::try_from(entity.len()).unwrap().to_le_bytes());
    bytes.extend(entity);
    push_fields(&mut bytes, "05 80 u32:2 40 00 00 u32:7 u32:7");
    bytes
}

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

fn pattern_lane(
    id: &str,
    slot: &str,
    payload: Vec<u8>,
    extra_names: Vec<FeatureInputName>,
) -> FeatureInputLane {
    let mut names: Vec<_> = [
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
        parent: id.into(),
        ordinal: 0,
        offset: u64::try_from(offset).unwrap(),
        value: format!("Feature{source}"),
        object_id: ObjectId::try_from(source).ok(),
    })
    .collect();
    names.extend(extra_names);
    FeatureInputLane {
        id: id.into(),
        configuration: Some(slot.into()),
        native_payload: payload.into(),
        names,
        ..bare_lane(id)
    }
}

fn display_direction_lane(id: &str, slot: &str, axis: [f64; 3]) -> FeatureInputLane {
    let mut payload = vec![FILLER; 1000];
    let at = 300;
    payload[at + 32..at + 40].copy_from_slice(&0.01_f64.to_le_bytes());
    for (i, value) in axis.into_iter().enumerate() {
        payload[at + 161 + i * 8..at + 169 + i * 8].copy_from_slice(&value.to_le_bytes());
    }
    let d3 = FeatureInputName {
        id: "d3".into(),
        parent: id.into(),
        ordinal: 0,
        offset: u64::try_from(at).unwrap(),
        value: "D3".into(),
        object_id: Some(ObjectId::Absent),
    };
    pattern_lane(id, slot, payload, vec![d3])
}

fn settled_pattern(
    active: Option<usize>,
    lanes: &[FeatureInputLane],
) -> (
    Vec<PatternDirection>,
    Option<cadmpeg_ir::report::loss::LossNote>,
) {
    let mut pattern = feature(PATTERN, "moLPattern_c");
    pattern
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("D3"), "10mm".into());
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            feature(5, "moExtrusion_c"),
            feature(6, "moExtrusion_c"),
            feature(7, "moExtrusion_c"),
            feature(8, "moLPattern_c"),
            pattern,
            feature(30, "moExtrusion_c"),
            feature(40, "moExtrusion_c"),
        ],
    };
    let mut votes = crate::resolved_features::stream_votes::StreamVotes::new(active);
    let operands =
        pattern_operands(&[], std::slice::from_ref(&history), lanes, None, &mut votes).unwrap();
    let directions = operands
        .get("feature-10")
        .map(|op| op.directions.clone())
        .unwrap_or_default();
    (directions, votes.loss())
}

fn block_lane(id: &str, slot: &str, flags: Option<[u8; 2]>, axis: [f64; 3]) -> FeatureInputLane {
    let mut part = Part::new("moLPattern_c").at(340, &block(2, 16, axis));
    if let Some([first, second]) = flags {
        part = part.at(260, &head(first, second));
    }
    pattern_lane(id, slot, part.payload, Vec::new())
}

#[test]
fn lanes_that_disagree_on_a_segment_leave_it_unread() {
    let lanes = [
        block_lane("0", "0", Some([0, 1]), [1.0, 0.0, 0.0]),
        display_direction_lane("1", "1", [1.0, 0.0, 0.0]),
    ];
    let (both_block, loss) = settled_pattern(None, &lanes[..1]);
    assert_eq!(both_block, [lined(UnitVector3::X_AXIS, Some(false))]);
    assert!(loss.is_none());
    let (mixed, loss) = settled_pattern(None, &lanes);
    assert_eq!(mixed, [direction(UnitVector3::X_AXIS, None)]);
    assert!(loss.is_none());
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
fn lanes_that_disagree_on_a_flag_leave_its_sense_unread() {
    let (dirs, loss) = settled_pattern(
        None,
        &[
            block_lane("0", "0", Some([0, 1]), [1.0, 0.0, 0.0]),
            block_lane("1", "1", Some([1, 0]), [1.0, 0.0, 0.0]),
        ],
    );
    assert_eq!(dirs, [lined(UnitVector3::X_AXIS, None)]);
    assert!(loss.is_none());
    let (dirs, loss) = settled_pattern(
        None,
        &[
            block_lane("0", "0", Some([0, 1]), [1.0, 0.0, 0.0]),
            block_lane("1", "1", None, [1.0, 0.0, 0.0]),
        ],
    );
    assert_eq!(dirs, [lined(UnitVector3::X_AXIS, None)]);
    assert!(loss.is_none());
}

#[test]
fn conflicting_readings_inside_the_active_stream_leave_directions_empty() {
    let lanes = [
        block_lane("0", "0", Some([0, 1]), [1.0, 0.0, 0.0]),
        block_lane("0", "0", Some([0, 1]), [0.0, 1.0, 0.0]),
        block_lane("1", "1", Some([0, 1]), [1.0, 0.0, 0.0]),
    ];
    let (dirs, loss) = settled_pattern(Some(0), &lanes);
    assert!(dirs.is_empty(), "{dirs:?}");
    assert!(loss.is_none());
}

#[test]
fn lanes_with_different_pattern_lines_assume_the_first_and_charge_a_loss() {
    let lanes = [
        block_lane("0", "0", Some([0, 1]), [1.0, 0.0, 0.0]),
        block_lane("1", "1", Some([0, 1]), [0.0, 1.0, 0.0]),
    ];
    let (dirs, loss) = settled_pattern(None, &lanes);
    assert_eq!(dirs, [lined(UnitVector3::X_AXIS, Some(false))]);
    assert!(
        loss.as_ref().is_some_and(|loss| {
            loss.code == crate::loss::SldprtLossCode::FeatureStreamReadingAssumed.kind()
        }),
        "{loss:?}"
    );
    let (dirs, loss) = settled_pattern(Some(1), &lanes);
    assert_eq!(dirs, [lined(UnitVector3::Y_AXIS, Some(false))]);
    assert!(loss.is_none());
}
