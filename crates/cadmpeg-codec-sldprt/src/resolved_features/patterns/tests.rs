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
            &crate::resolved_features::stream_votes::StreamVotes::new(None),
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

#[test]
fn lanes_that_disagree_on_a_segment_leave_it_unread() {
    use crate::resolved_features::stream_votes::StreamVotes;
    let first = crate::test_support::history::bare_lane("0");
    let second = crate::test_support::history::bare_lane("1");
    let votes = StreamVotes::new(None);
    assert_eq!(
        super::settle_directions(
            &votes,
            &[
                (&first, vec![lined(UnitVector3::X_AXIS, Some(false))]),
                (&second, vec![lined(UnitVector3::X_AXIS, Some(false))]),
            ]
        ),
        [lined(UnitVector3::X_AXIS, Some(false))]
    );
    assert_eq!(
        super::settle_directions(
            &votes,
            &[
                (&first, vec![lined(UnitVector3::X_AXIS, Some(false))]),
                (&second, vec![direction(UnitVector3::X_AXIS, Some(false))]),
            ]
        ),
        [direction(UnitVector3::X_AXIS, Some(false))]
    );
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
    use crate::resolved_features::stream_votes::StreamVotes;
    let x = |reversed| direction(UnitVector3::X_AXIS, reversed);
    let first = crate::test_support::history::bare_lane("0");
    let second = crate::test_support::history::bare_lane("1");
    let votes = StreamVotes::new(None);
    assert_eq!(
        super::settle_directions(
            &votes,
            &[
                (&first, vec![x(Some(false))]),
                (&second, vec![x(Some(true))])
            ]
        ),
        [x(None)]
    );
    assert_eq!(
        super::settle_directions(
            &votes,
            &[(&first, vec![x(Some(false))]), (&second, vec![x(None)])]
        ),
        [x(None)]
    );
    let both = vec![x(Some(false)), x(Some(true))];
    assert_eq!(
        super::settle_directions(&votes, &[(&first, both.clone()), (&second, both.clone())]),
        both
    );
}

#[test]
fn lanes_with_different_pattern_lines_do_not_make_a_second_run() {
    use crate::resolved_features::stream_votes::StreamVotes;
    let stream = |slot: &str| crate::records::FeatureInputLane {
        configuration: Some(slot.to_owned()),
        ..crate::test_support::history::bare_lane(slot)
    };
    let (first, second) = (stream("0"), stream("1"));
    let readings = [
        (&first, vec![direction(UnitVector3::X_AXIS, Some(false))]),
        (&second, vec![direction(UnitVector3::Y_AXIS, Some(false))]),
    ];
    assert!(super::settle_directions(&StreamVotes::new(None), &readings).is_empty());
    assert_eq!(
        super::settle_directions(&StreamVotes::new(Some(0)), &readings),
        [direction(UnitVector3::X_AXIS, Some(false))]
    );
    assert_eq!(
        super::settle_directions(&StreamVotes::new(Some(1)), &readings),
        [direction(UnitVector3::Y_AXIS, Some(false))]
    );
}
