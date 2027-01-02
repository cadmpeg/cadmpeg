// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::{FrameValue, Relation, Subject};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use cadmpeg_test_support::losses::charged_kind;

use super::{constructed, DatumGaps};
use crate::loss::NxLossCode;
use crate::native::attach::model_projection::DatumSource;
use crate::native::attach::Earlier;
use crate::native::operation::{CombinedResults, DatumKind, Definition, Operation, PickedFace};
use crate::om::datum_definitions::{
    DatumConstruction, DatumDefinition, DatumGap, DatumInput, DatumSense, DatumTarget,
};
use crate::om::edge_picks::FaceName;

const MAKER_LABEL: u64 = 100;
const UNLISTED_LABEL: u64 = 200;

fn feature(key: &str) -> FeatureId {
    FeatureId::mint(format!("nx:feature-history:feature#{key}")).expect("an ID")
}

fn maker() -> Operation {
    Operation {
        id: feature("maker"),
        label: "BREP".to_owned(),
        native_ref: "nx:feature-history:operation-label#maker".to_owned(),
        definition: Definition::StoredBrep,
        state: None,
        outputs: Vec::new(),
        parents: Vec::new(),
        uses: Vec::new(),
        combined: CombinedResults::default(),
    }
}

fn on_face(operation: usize) -> DatumInput {
    DatumInput {
        subject: Subject::Whole,
        relation: Relation::Coincident,
        target: Ok(DatumTarget::Face(FaceName {
            operation,
            label: 7,
        })),
        sense: DatumSense::Same,
        offset: None,
    }
}

fn frame() -> FrameValue {
    FrameValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("a point"),
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    }
}

/// The definition of a coordinate system with `definition`, whose history has
/// the maker of a face, a feature that is not before it, and an operation
/// without a feature. The second value is the number of losses.
fn attached(definition: DatumDefinition, value: Option<FrameValue>) -> (Definition, usize) {
    let features = BTreeMap::from([
        (MAKER_LABEL, feature("maker")),
        (UNLISTED_LABEL, feature("later")),
    ]);
    let source = DatumSource {
        definition,
        operations: [Some(MAKER_LABEL), Some(UNLISTED_LABEL), Some(300), None].into(),
    };
    let mut gaps = DatumGaps::default();
    let definition = constructed(
        Definition::Datum(DatumKind::CoordinateSystem(value)),
        "DATUM_CSYS",
        Some(&source),
        &features,
        Earlier {
            operations: &[maker()],
            places: &BTreeMap::from([(feature("maker"), 0)]),
        },
        &mut gaps,
    );
    let mut losses = Vec::new();
    gaps.charge(&mut losses);
    let charged = charged_kind(&losses, &NxLossCode::FeatureDatumInputUnread.kind());
    (definition, charged.len())
}

fn construction(inputs: Vec<DatumInput>) -> DatumConstruction {
    DatumConstruction {
        inputs,
        gaps: Vec::new(),
    }
}

#[test]
fn a_face_of_an_earlier_feature_is_picked_by_it() {
    let (definition, losses) = attached(Ok(construction(vec![on_face(0)])), Some(frame()));
    let Definition::ConstructedDatum(datum) = definition else {
        panic!("the inputs of a datum");
    };
    let face = PickedFace {
        feature: feature("maker"),
        label: 7,
        curve: None,
    };
    assert_eq!(datum.inputs[0].target, Ok(DatumTarget::Face(face)));
    assert_eq!(losses, 0);
}

#[test]
fn a_face_of_another_operation_is_an_unread_input() {
    for operation in 1..=4 {
        let inputs = vec![on_face(operation)];
        let (definition, losses) = attached(Ok(construction(inputs)), Some(frame()));
        let Definition::ConstructedDatum(datum) = definition else {
            panic!("the inputs of a datum");
        };
        let target = &datum.inputs[0].target;
        assert_eq!(*target, Err(DatumGap::Feature), "{operation}");
        assert_eq!(losses, 1);
    }
}

#[test]
fn a_datum_is_picked_where_it_is_an_earlier_feature() {
    for (operation, expected) in [(0, Ok(feature("maker"))), (1, Err(DatumGap::Feature))] {
        let input = DatumInput {
            target: Ok(DatumTarget::Datum {
                operation,
                part: None,
            }),
            ..on_face(0)
        };
        let (definition, _) = attached(Ok(construction(vec![input])), Some(frame()));
        let Definition::ConstructedDatum(datum) = definition else {
            panic!("the inputs of a datum");
        };
        let expected = expected.map(|operation| DatumTarget::Datum {
            operation,
            part: None,
        });
        assert_eq!(datum.inputs[0].target, expected);
    }
}

#[test]
fn what_is_not_read_is_charged() {
    let unread = Definition::Datum(DatumKind::CoordinateSystem(Some(frame())));
    let (definition, losses) = attached(Err(DatumGap::NoRule), Some(frame()));
    assert_eq!((definition, losses), (unread, 1));

    // A scale that the document does not hold.
    let scaled = DatumConstruction {
        inputs: Vec::new(),
        gaps: vec![DatumGap::Scale],
    };
    let (definition, losses) = attached(Ok(scaled), Some(frame()));
    assert!(matches!(definition, Definition::ConstructedDatum(_)));
    assert_eq!(losses, 1);

    // Nothing states where a fixed system is.
    let (definition, losses) = attached(Ok(construction(Vec::new())), None);
    let unplaced = Definition::Datum(DatumKind::CoordinateSystem(None));
    assert_eq!((definition, losses), (unplaced, 1));

    let (definition, losses) = attached(Ok(construction(Vec::new())), Some(frame()));
    assert!(matches!(definition, Definition::ConstructedDatum(_)));
    assert_eq!(losses, 0);
}

#[test]
fn a_datum_without_a_definition_is_charged() {
    let system = Definition::Datum(DatumKind::CoordinateSystem(Some(frame())));
    for (label, expected) in [("DATUM_CSYS", 1), ("DATUM_PLANE", 1), ("DATUM_AXIS", 0)] {
        let mut gaps = DatumGaps::default();
        let earlier = Earlier {
            operations: &[],
            places: &BTreeMap::new(),
        };
        let features = BTreeMap::new();
        let definition = constructed(system.clone(), label, None, &features, earlier, &mut gaps);
        assert_eq!(definition, system);
        let mut losses = Vec::new();
        gaps.charge(&mut losses);
        let charged = charged_kind(&losses, &NxLossCode::FeatureDatumInputUnread.kind());
        assert_eq!(charged.len(), expected, "{label}");
    }
}
