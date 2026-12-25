// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::ParameterValue;
use crate::feature::node::{Node, NodeKind};
use crate::feature::operation::NO_OPERATIONS;
use crate::feature::tests::{
    raw_parameter, reference, reference_list, segment, test_feature, test_header,
    test_projection_index, test_property,
};
use crate::feature::{PmDcWorkPlane, PmDcWorkPlanePayload, WORK_PLANE_TYPE};
use crate::record_identity::{Located, RecordTypeId};
use crate::test_support::split::{boolean, face_item};
use crate::test_support::test_fixtures::parse;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{Angle, FiniteReal};

/// Ordinals of the operand records. Each control record of slot `n` has
/// ordinal `100 + n`.
const DIRECTION: u32 = 1;
const FACES: u32 = 2;
const EDGES: u32 = 3;
const ANGLE: u32 = 4;
const SELECTION: u32 = 5;
const DIMENSIONS: u32 = 6;
const FACE: u32 = 7;
const PLANE: u32 = 8;
const BODY: u32 = 9;

/// The ordinal of the control or selector record in `slot`.
fn property_ordinal(slot: usize) -> u32 {
    100 + u32::try_from(slot).expect("slot")
}

#[derive(Clone)]
struct Fixture {
    selectors: [(u16, u16); 3],
    held: Option<(usize, u32)>,
    faces: Vec<u32>,
    bodies: Vec<u32>,
    controls: [(usize, bool); 5],
    control_16: u16,
    /// Slots set after the read form is laid out.
    overrides: Vec<(usize, u32)>,
    slots: usize,
}

impl Fixture {
    fn new(selectors: [u16; 3], held: (usize, u32)) -> Self {
        Self {
            selectors: [(3, selectors[0]), (4, selectors[1]), (4, selectors[2])],
            held: Some(held),
            faces: vec![21, 22],
            bodies: vec![BODY + 1],
            controls: [(7, false), (14, true), (17, false), (18, true), (20, true)],
            control_16: 0,
            overrides: Vec::new(),
            slots: 21,
        }
    }

    fn edges() -> Self {
        Self::new([0, 0, 0], (2, EDGES))
    }

    fn source(&self) -> PmDcFeature {
        let mut slots = vec![
            (0, DIRECTION),
            (1, FACES),
            (3, ANGLE),
            (4, SELECTION),
            (5, DIMENSIONS),
        ];
        slots.extend([6, 7, 9, 14, 15, 16, 17, 18, 20].map(|slot| (slot, property_ordinal(slot))));
        slots.extend(self.held);
        slots.extend(&self.overrides);
        slots.retain(|(slot, _)| *slot < self.slots);
        test_feature(0, self.slots, &slots)
    }

    fn properties(&self) -> Vec<PmDcFeatureProperty> {
        let list = |family, items: &[u32]| PmDcFeaturePropertyKind::References {
            family,
            items: reference_list(items),
        };
        let wide = |(type_value, value): (u16, u16)| PmDcFeaturePropertyKind::WideEnumeration {
            type_value: u32::from(type_value) | u32::from(value) << 16,
            value: 0,
        };
        let [construction, hold, (mode_type, mode)] = self.selectors;
        let mut kinds = vec![
            (
                FACES,
                list(PmDcFeatureReferenceFamily::FaceCollection, &self.faces),
            ),
            (
                EDGES,
                list(PmDcFeatureReferenceFamily::EdgeCollection, &[31]),
            ),
            (
                SELECTION,
                list(PmDcFeatureReferenceFamily::BodySelection, &self.bodies),
            ),
            (
                DIMENSIONS,
                list(PmDcFeatureReferenceFamily::FeatureDimensions, &[]),
            ),
            (FACE, face_item(&[667])),
            (
                BODY,
                PmDcFeaturePropertyKind::SurfaceBody { body: reference(1) },
            ),
            (106, wide(construction)),
            (109, wide(hold)),
            (
                115,
                PmDcFeaturePropertyKind::Enumeration {
                    family: PmDcFeatureEnumFamily::Auxiliary,
                    type_value: i16::try_from(mode_type).expect("type"),
                    value: mode,
                },
            ),
            (116, wide((2, self.control_16))),
        ];
        kinds.extend(
            self.controls
                .map(|(slot, value)| (property_ordinal(slot), boolean(value))),
        );
        kinds
            .into_iter()
            .map(|(ordinal, kind)| test_property(ordinal, kind))
            .collect()
    }

    /// The operation and the bodies it changes, for a draft by `angle` along
    /// a stored direction of length two.
    fn read_at(&self, angle: f64) -> Option<(Operation, Vec<String>)> {
        let (source, properties) = (self.source(), self.properties());
        let (direction, plane) = (direction(), plane());
        let (parameters, token) = ([raw_parameter(ANGLE)], segment());
        let parameter = parameters[0].id();
        let directions = [direction];
        let mut index = test_projection_index(
            &properties,
            &parameters,
            &[],
            &[],
            &[],
            &directions,
            &[],
            &[],
        );
        index.parameter_values.insert(
            parameter.as_str(),
            ParameterValue::Angle(Angle::new(angle).expect("angle")),
        );
        index
            .work_planes
            .insert((token.as_str(), PLANE), Some(&plane));
        parse(&[], |ctx, _| {
            let result = project(ctx, &source, &index)?.expect("project the draft");
            let operation = index
                .operations
                .borrow_mut()
                .remove(&source.id())
                .expect("operation");
            let bodies = result.bodies.iter().map(|id| id.as_str().to_owned());
            Some((operation, bodies.collect()))
        })
    }

    fn read(&self) -> Option<(Operation, Vec<String>)> {
        self.read_at(-0.25)
    }
}

fn reals(values: [f64; 3]) -> [FiniteReal; 3] {
    values.map(|value| FiniteReal::new(value).expect("finite"))
}

fn direction() -> crate::sketch::PmDcDirection {
    Located::new(
        crate::sketch::PmDcDirectionPayload {
            save_version_major: 16,
            header: test_header(),
            entity_flags: 0,
            parameter: FiniteReal::ZERO,
            extension: None,
            direction: reals([0.0, -2.0, 0.0]),
        },
        RecordTypeId::try_from("40df52ced011d0d20008ccbc0663dc09".to_owned()).expect("type"),
        segment(),
        DIRECTION,
    )
}

fn plane() -> PmDcWorkPlane {
    Located::new(
        PmDcWorkPlanePayload {
            save_version_major: 16,
            header: test_header(),
            entity_flags: 0,
            values: vec![0; 3],
            marker: false,
            origin: reals([0.0, 2.0, 0.0]),
            u_axis: reals([-1.0, 0.0, 0.0]),
            v_axis: reals([0.0, 0.0, 1.0]),
        },
        RecordTypeId::from_bytes(WORK_PLANE_TYPE),
        segment(),
        PLANE,
    )
}

fn id(fixture: &Fixture, ordinal: u32) -> String {
    fixture
        .properties()
        .iter()
        .find(|property| property.identity.record_ordinal == ordinal)
        .expect("property")
        .id()
}

#[test]
fn a_fixed_edge_draft_reads_its_faces_edges_direction_angle_and_body() {
    let fixture = Fixture::edges();
    for stored in [-0.25, 0.25] {
        let (operation, bodies) = fixture.read_at(stored).expect("fixed-edge draft");
        let Operation::Draft {
            faces,
            hold,
            pull,
            angle,
        } = operation
        else {
            panic!("draft")
        };
        assert_eq!(faces, FaceRead::Native(id(&fixture, FACES)));
        assert_eq!(
            hold,
            DraftHold::Edges(EdgeRead::Native(id(&fixture, EDGES)))
        );
        assert_eq!(*pull.as_raw(), Vector3::new(0.0, -1.0, 0.0));
        assert_eq!(angle.get(), stored);
        assert_eq!(bodies, [id(&fixture, BODY)]);
    }
}

#[test]
fn a_fixed_plane_draft_reads_its_work_plane() {
    let (operation, _) = Fixture::new([1, 1, 2], (11, PLANE))
        .read()
        .expect("fixed-plane draft");
    let Operation::Draft {
        hold: DraftHold::Plane(target),
        ..
    } = operation
    else {
        panic!("fixed plane")
    };
    assert_eq!(target.native.as_str(), plane().id());
    assert_eq!(target.source, PlaneSource::WorkPlane);
    assert_eq!(target.plane.origin.as_raw().y, 20.0);
    assert_eq!(target.plane.normal.as_raw().y.abs(), 1.0);
}

#[test]
fn a_draft_that_holds_a_face_keeps_its_face_item() {
    let fixture = Fixture::new([1, 2, 3], (10, FACE));
    let (operation, _) = fixture.read().expect("held-face draft");
    assert!(
        matches!(operation, Operation::Draft { hold: DraftHold::Face { native }, .. }
            if native == id(&fixture, FACE))
    );
}

#[test]
fn a_draft_refuses_selectors_that_disagree_with_each_other_or_the_filled_slot() {
    for selectors in [
        [0, 0, 2],
        [0, 1, 0],
        [1, 0, 0],
        [1, 1, 3],
        [2, 0, 0],
        [0, 0, 1],
    ] {
        for held in [(2, EDGES), (10, FACE), (11, PLANE)] {
            assert!(
                Fixture::new(selectors, held).read().is_none(),
                "{selectors:?} {held:?}"
            );
        }
    }
    for (selectors, held) in [
        ([0, 0, 0], (11, PLANE)),
        ([1, 1, 2], (2, EDGES)),
        ([1, 1, 2], (10, FACE)),
        ([1, 2, 3], (11, PLANE)),
    ] {
        assert!(Fixture::new(selectors, held).read().is_none());
    }
    // Another enumeration type, a second held operand, and none.
    for position in 0..3 {
        let mut fixture = Fixture::edges();
        fixture.selectors[position].0 += 1;
        assert!(fixture.read().is_none(), "{position}");
    }
    let mut fixture = Fixture::edges();
    fixture.overrides = vec![(11, PLANE)];
    assert!(fixture.read().is_none());
    fixture.overrides.clear();
    fixture.held = None;
    assert!(fixture.read().is_none());
}

#[test]
fn a_draft_refuses_other_controls_operands_and_slot_counts() {
    let refused = |change: &dyn Fn(&mut Fixture)| {
        let mut fixture = Fixture::edges();
        change(&mut fixture);
        fixture.read().is_none()
    };
    assert!(!refused(&|_| {}));
    for control in 0..5 {
        assert!(refused(&|fixture| {
            fixture.controls[control].1 = !fixture.controls[control].1;
        }));
    }
    assert!(refused(&|fixture| fixture.control_16 = 1));
    assert!(refused(&|fixture| fixture.slots = 20));
    assert!(refused(&|fixture| fixture.slots = 22));
    for slot in NULL_SLOTS {
        assert!(refused(&|fixture| fixture.overrides = vec![(slot, BODY)]));
    }
    for faces in [vec![], vec![0], vec![21, 21]] {
        assert!(refused(&|fixture| fixture.faces.clone_from(&faces)));
    }
    for bodies in [vec![], vec![BODY + 1, BODY + 1], vec![FACE + 1]] {
        assert!(refused(&|fixture| fixture.bodies.clone_from(&bodies)));
    }
    assert!(refused(&|fixture| fixture.overrides = vec![(0, FACES)]));
    assert!(refused(&|fixture| fixture.overrides = vec![(3, FACES)]));
    assert!(Fixture::edges()
        .read_at(std::f64::consts::FRAC_PI_2)
        .is_none());
}

#[test]
fn unread_drafts_and_native_selections_each_have_one_note() {
    let source = Fixture::edges().source();
    let node = Node::new(
        &source.identity,
        source.id(),
        0,
        None,
        NodeKind::Feature(KIND.to_owned()),
    )
    .expect("node");
    let unread = native_losses(Nodes {
        nodes: std::slice::from_ref(&node),
        operations: &NO_OPERATIONS,
    });
    let [unread] = unread.as_slice() else {
        panic!("one note: {unread:?}")
    };
    assert_eq!(
        unread.code.local_code(),
        "feature.face-draft-operands-native"
    );

    let (operation, _) = Fixture::edges().read().expect("draft");
    let operations = [(source.id(), operation)].into_iter().collect();
    let selection = native_losses(Nodes {
        nodes: &[node],
        operations: &operations,
    });
    let [selection] = selection.as_slice() else {
        panic!("one note: {selection:?}")
    };
    assert_eq!(selection.code, unread.code);
    assert_ne!(selection.message, unread.message);
}

#[test]
fn the_selector_records_read_as_wide_enumerations() {
    for type_id in [CONSTRUCTION_TYPE, HOLD_TYPE, CONTROL_16_TYPE] {
        assert!(crate::feature::feature_property_parser(type_id).is_some());
    }
}
