// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::ids::{FeatureId, SketchId};
use cadmpeg_ir::design::options::BodyForm;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use cadmpeg_test_support::losses::charged_kind;

use super::{add_operands, ExtrudeLosses};
use crate::loss::NxLossCode;
use crate::native::attach::datums::EarlierNames;
use crate::native::attach::model_projection::ExtrudeSource;
use crate::native::attach::Earlier;
use crate::native::operation::{CombinedResults, Definition, Extrude, Operation, PickedFace};
use crate::om::datum_definitions::extrudes::{DirectionSource, ExtrudeGap, ExtrudeOperands};
use crate::om::datum_definitions::{DatumGap, DatumTarget};
use crate::om::edge_picks::FaceName;
use crate::om::model_objects::ResolvedSketch;

/// The label of an operation before the extrude.
const EARLIER: u64 = 100;
/// The label of an operation that is not before it.
const LATER: u64 = 200;

fn feature(key: &str) -> FeatureId {
    FeatureId::mint(format!("nx:feature-history:feature#{key}")).expect("an ID")
}

fn sketch_id(label: u64) -> SketchId {
    SketchId::mint(format!("nx:feature-history:sketch#{label}")).expect("an ID")
}

fn earlier() -> Operation {
    Operation {
        id: feature("earlier"),
        label: "BREP".to_owned(),
        native_ref: "nx:feature-history:operation-label#earlier".to_owned(),
        definition: Definition::StoredBrep,
        state: None,
        outputs: Vec::new(),
        parents: Vec::new(),
        uses: Vec::new(),
        combined: CombinedResults::default(),
    }
}

/// A sketch in the XY plane.
fn sketch() -> ResolvedSketch {
    ResolvedSketch {
        name: None,
        plane: FrameValue {
            origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("a point"),
            x_axis: UnitVector3::X_AXIS,
            y_axis: UnitVector3::Y_AXIS,
            z_axis: UnitVector3::Z_AXIS,
        },
        entities: Vec::new(),
        geom_list_decoded: true,
        unprojected_entity_count: 0,
        vertices: Vec::new(),
        constraints: Vec::new(),
        constraint_list_decoded: true,
        unread_constraint_count: 0,
    }
}

fn operands(direction: Option<DirectionSource>, gaps: Vec<ExtrudeGap>) -> ExtrudeOperands {
    ExtrudeOperands {
        direction,
        passes_version: true,
        until: [None, None],
        wall: None,
        taper: None,
        gaps,
    }
}

/// A solid extrude along the Z axis with `operands`, and the numbers of the two
/// losses: an operand that is not read, and a version object that is passed.
fn attached(operands: Option<ExtrudeOperands>) -> (Extrude, [usize; 2]) {
    let source = operands.map(|operands| ExtrudeSource {
        operands,
        operations: [Some(EARLIER), Some(LATER), None].into(),
    });
    let mut extrude = Extrude {
        direction: Some(UnitVector3::Z_AXIS),
        form: Some(BodyForm::Solid),
        ..Extrude::default()
    };
    let mut gaps = ExtrudeLosses::default();
    let both = [EARLIER, LATER];
    add_operands(
        &mut extrude,
        source.as_ref(),
        &EarlierNames {
            features: &BTreeMap::from([(EARLIER, feature("earlier")), (LATER, feature("later"))]),
            operations: source.as_ref().map_or(&[], |source| &source.operations),
            earlier: Earlier {
                operations: &[earlier()],
                places: &BTreeMap::from([(feature("earlier"), 0)]),
            },
        },
        &both.map(|label| (label, sketch_id(label))).into(),
        &both.map(|label| (label, sketch())).into(),
        &mut gaps,
    );
    let mut losses = Vec::new();
    gaps.charge(&mut losses);
    let charged = [
        NxLossCode::FeatureExtrudeOperandUnread,
        NxLossCode::FeatureVersionObjectAssumed,
    ];
    let charged = charged.map(|code| charged_kind(&losses, &code.kind()).len());
    assert_eq!(losses.len(), charged.iter().sum::<usize>());
    (extrude, charged)
}

fn directed(direction: DirectionSource) -> (Extrude, [usize; 2]) {
    attached(Some(operands(Some(direction), Vec::new())))
}

#[test]
fn a_direction_takes_the_sketch_or_the_face_of_an_earlier_feature() {
    let (extrude, losses) = directed(DirectionSource::Sketch {
        sketch: 0,
        against: false,
    });
    let source = DirectionSource::Sketch {
        sketch: sketch_id(EARLIER),
        against: false,
    };
    assert_eq!(extrude.source, Some(source));
    assert!(extrude.operands_read);
    assert_eq!(losses, [0, 1]);

    let face = |operation| DirectionSource::Face {
        face: FaceName {
            operation,
            label: 7,
        },
        against: true,
    };
    let (extrude, losses) = directed(face(0));
    let source = DirectionSource::Face {
        face: PickedFace {
            feature: feature("earlier"),
            label: 7,
            curve: None,
        },
        against: true,
    };
    assert_eq!(extrude.source, Some(source));
    assert_eq!(losses, [0, 1]);
    for operation in 1..4 {
        let (extrude, losses) = directed(face(operation));
        assert_eq!(extrude.source, None);
        assert!(!extrude.operands_read);
        assert_eq!(losses, [1, 0]);
    }
}

#[test]
fn a_direction_that_is_not_the_normal_of_its_sketch_keeps_the_vector_only() {
    for (sketch, against) in [(0, true), (1, false), (2, false)] {
        let (extrude, losses) = directed(DirectionSource::Sketch { sketch, against });
        assert_eq!(extrude.source, None);
        assert_eq!(extrude.direction, Some(UnitVector3::Z_AXIS));
        assert!(!extrude.operands_read);
        assert_eq!(losses, [1, 0]);
    }
}

#[test]
fn a_limit_takes_the_face_of_an_earlier_feature() {
    let until = |operation| {
        let face = FaceName {
            operation,
            label: 7,
        };
        attached(Some(ExtrudeOperands {
            until: [None, Some(DatumTarget::Face(face))],
            passes_version: false,
            ..operands(Some(DirectionSource::Fixed), Vec::new())
        }))
    };
    let (extrude, losses) = until(0);
    assert!(matches!(extrude.until, [None, Some(DatumTarget::Face(_))]));
    assert_eq!(losses, [0, 0]);
    let (extrude, losses) = until(1);
    assert_eq!(extrude.until, [None, None]);
    assert_eq!(losses, [1, 0]);
}

#[test]
fn a_wall_that_is_not_read_leaves_the_result_open() {
    let read = |gap| {
        let direction = Some(DirectionSource::Fixed);
        attached(Some(operands(direction, vec![gap]))).0
    };
    assert_eq!(read(ExtrudeGap::Wall(DatumGap::Form)).form, None);
    let solid = Some(BodyForm::Solid);
    assert_eq!(read(ExtrudeGap::TaperStart).form, solid);
}

#[test]
fn an_extrude_without_class_declarations_is_charged() {
    let (extrude, losses) = attached(None);
    assert!(!extrude.operands_read);
    assert_eq!(losses, [1, 0]);
}
