// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{AxisLimits, JointKind, JointMotion};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::{construction::FrameAxis, dimension::Dimension};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::FcstdCodec;

const LENGTH_TOLERANCE: f64 = 1.0e-12;
const ANGLE_TOLERANCE: f64 = 1.0e-12;
const DIRECTION_TOLERANCE: f64 = 1.0e-12;
const SCALE_TOLERANCE: f64 = 1.0e-12;

#[test]
fn authored_assembly_keeps_prototypes_occurrences_and_joints() {
    let data = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/product_assembly.FCStd");
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .unwrap();
    let model = &decoded.ir().model;
    let definition = |name: &str| {
        model
            .product_definitions
            .iter()
            .find(|p| p.source_name.as_deref() == Some(name))
            .unwrap()
    };
    for (name, label, part_number) in [
        ("BracketPrototype", "Bracket", "CC0-BRACKET-01"),
        ("PinPrototype", "Pin", "CC0-PIN-01"),
    ] {
        let item = definition(name);
        assert_eq!(item.label.as_deref(), Some(label));
        assert_eq!(item.part_number.as_deref(), Some(part_number));
        assert_eq!(item.bodies.len(), 1);
    }
    let occurrence = |name: &str, suffix: &str| {
        model
            .occurrences
            .iter()
            .find(|item| item.id.as_str() == format!("fcstd:model:occurrence#{name}:{suffix}"))
            .unwrap()
    };
    let owned_at = |owner: &str, item: &Occurrence, position: usize| {
        assert_eq!(
            definition(owner).occurrences.get(position),
            Some(&item.id),
            "{} in {owner}",
            item.id
        );
    };
    let assembly = occurrence("Assembly", "container");
    let group = occurrence("OccurrenceGroup", "container");
    assert!(
        cadmpeg_ir::products::owner(&model.product_definitions, &assembly.id)
            .is_some_and(ProductDefinition::is_root)
    );
    owned_at("Assembly", group, 2);
    for (name, prototype, origin, position) in [
        ("BracketOccurrence", "BracketPrototype", [10.0, 0.0, 0.0], 0),
        ("PinOccurrence", "PinPrototype", [20.0, 6.0, 3.0], 1),
    ] {
        let item = occurrence(name, "instance");
        owned_at("Assembly", item, position);
        assert_eq!(item.prototype, definition(prototype).id);
        for (row, expected) in item.transform.unwrap().affine_rows().iter().zip(origin) {
            assert!((row[3] - expected).abs() < LENGTH_TOLERANCE, "{name}");
        }
    }
    let pin_rows = occurrence("PinOccurrence", "instance")
        .transform
        .unwrap()
        .affine_rows();
    for (row, expected) in pin_rows
        .iter()
        .zip([[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]])
    {
        for (actual, expected) in row[..3].iter().zip(expected) {
            assert!((actual - expected).abs() < DIRECTION_TOLERANCE);
        }
    }
    let nested = occurrence("NestedBracketOccurrence", "instance");
    owned_at("OccurrenceGroup", nested, 0);
    assert_eq!(nested.prototype, definition("BracketPrototype").id);
    let rows = nested.transform.unwrap().affine_rows();
    for (row, expected) in rows.iter().zip([10.0, 20.0, 0.0]) {
        assert!((row[3] - expected).abs() < LENGTH_TOLERANCE);
    }
    let feature = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.id.as_str() == "fcstd:design:feature#NestedBracketOccurrence")
        .expect("nested link feature");
    let FeatureOperation::Place(place) = &feature.definition.operation else {
        panic!("nested link states a Place");
    };
    assert_eq!(place.placement, None);
    assert_eq!(place.base, None);
    let nodes = decoded
        .ir()
        .native
        .namespace_any("fcstd")
        .unwrap()
        .arena_as::<crate::native::ProductNodeRecord>("product_nodes")
        .unwrap();
    let array = nodes
        .iter()
        .find(|node| node.object.ends_with("#PinArray"))
        .unwrap();
    assert_eq!(array.element_transforms().len(), 3);
    assert_eq!(array.element_scales().len(), 3);
    assert_eq!(
        model
            .occurrences
            .iter()
            .filter(|item| item
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some("fcstd:native:object#PinArray"))
            .count(),
        3
    );
    for index in 0..3 {
        let element = format!("fcstd:native:object#PinArray_i{index}");
        assert!(!model.occurrences.iter().any(|item| item
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            == Some(element.as_str())));
    }
    for (index, (x, y, scale)) in [(0.0, 0.0, 1.0), (1.0, 10.0, 1.25), (2.0, 20.0, 1.5)]
        .into_iter()
        .enumerate()
    {
        let saved = array.element_transforms()[index].rows();
        for (row, expected) in saved.iter().take(3).zip([0.0, y, 0.0]) {
            assert!((row[3] - expected).abs() < LENGTH_TOLERANCE);
        }
        for (actual, expected) in array.element_scales()[index]
            .get()
            .into_iter()
            .zip([1.0, scale, 1.0])
        {
            assert!((actual - expected).abs() < SCALE_TOLERANCE);
        }
        let item = occurrence("PinArray", &index.to_string());
        owned_at("OccurrenceGroup", item, index + 1);
        assert_eq!(item.prototype, definition("PinPrototype").id);
        let rows = item.transform.unwrap().affine_rows();
        assert!((rows[0][3] - x).abs() < LENGTH_TOLERANCE);
        assert!(rows[1][3].abs() < LENGTH_TOLERANCE);
        assert!(rows[2][3].abs() < LENGTH_TOLERANCE);
        for (i, (saved_row, row)) in saved.iter().zip(rows.iter()).take(3).enumerate() {
            for (j, (saved_value, value)) in saved_row.iter().zip(row.iter()).take(3).enumerate() {
                let expected = if i == j { 1.0 } else { 0.0 };
                assert!((saved_value - expected).abs() < DIRECTION_TOLERANCE);
                assert!((value - expected).abs() < DIRECTION_TOLERANCE);
            }
        }
    }
    let external = occurrence("ExternalOccurrence", "instance");
    owned_at("OccurrenceGroup", external, 4);
    let external_definition = model
        .product_definitions
        .iter()
        .find(|row| row.id == external.prototype)
        .unwrap();
    assert_eq!(
        external_definition.storage,
        Storage::External(
            ExternalDocument::path("external_component.FCStd").with_object("ExternalPrototype")
        )
    );
    assert!((external.transform.unwrap().affine_rows()[0][3] - 40.0).abs() < LENGTH_TOLERANCE);
    let feature = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, "RevoluteJoint"))
        .expect("revolute joint");
    assert_eq!(feature.suppressed, Some(Dimension::Literal(false)));
    let FeatureOperation::Joint(joint) = &feature.definition.operation else {
        panic!("{:?}", feature.definition.operation);
    };
    let JointKind::Motion {
        motion: JointMotion::Revolute { axis: FrameAxis::Z },
        limits,
        ..
    } = &joint.kind
    else {
        panic!("{:?}", joint.kind);
    };
    let [AxisLimits::Rotation {
        axis: FrameAxis::Z,
        limits: Some(bounds),
        rest: None,
    }] = limits.as_slice()
    else {
        panic!("{limits:?}");
    };
    let degrees = |bound: &Option<Dimension<cadmpeg_ir::scalar::Angle>>| match bound {
        Some(Dimension::Literal(angle)) => angle.get().to_degrees(),
        other => panic!("{other:?}"),
    };
    assert!((degrees(&bounds.min) + 35.0).abs() < ANGLE_TOLERANCE);
    assert!((degrees(&bounds.max) - 55.0).abs() < ANGLE_TOLERANCE);
    let stored_angle = joint
        .source_settings
        .iter()
        .find(|(key, _)| key.as_str() == "fcstd:Angle")
        .map(|(_, option)| option);
    let Some(NativeOption::Angle(Dimension::Literal(angle))) = stored_angle else {
        panic!("{:?}", joint.source_settings);
    };
    assert!((angle.get().to_degrees() - 12.0).abs() < ANGLE_TOLERANCE);
    assert!(decoded
        .ir()
        .design
        .features
        .iter()
        .all(|feature| !crate::test_support::of_object(feature, "GroundBracket")));
    assert_eq!(
        decoded.ir().design.scopes[0]
            .occurrences
            .get(&occurrence("BracketOccurrence", "instance").id)
            .and_then(|state| state.grounded),
        Some(true)
    );
}

#[test]
fn authored_assembly_prototypes_match_source_dimensions() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_measure::{MeasureInput, MeasureOptions, Measurer, Selection};
    const VOLUME_TOLERANCE: f64 = 1.0e-5;
    const AREA_TOLERANCE: f64 = 1.0e-5;
    const BOX_TOLERANCE: f64 = 1.0e-6;
    let data = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/product_assembly.FCStd");
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .unwrap();
    let model = &decoded.ir().model;
    let pi = std::f64::consts::PI;
    let expected = [
        (
            "BracketPrototype",
            20.0 * 12.0 * 6.0,
            2.0 * (20.0 * 12.0 + 20.0 * 6.0 + 12.0 * 6.0),
            [0.0, 0.0, 0.0, 20.0, 12.0, 6.0],
        ),
        (
            "PinPrototype",
            pi * 3.0 * 3.0 * 20.0,
            2.0 * pi * 3.0 * (3.0 + 20.0),
            [-3.0, -3.0, 0.0, 3.0, 3.0, 20.0],
        ),
    ];
    let bodies = expected
        .iter()
        .map(|(name, _, _, _)| {
            let prototype = model
                .product_definitions
                .iter()
                .find(|p| p.source_name.as_deref() == Some(name))
                .unwrap();
            let [body] = prototype.bodies.as_slice() else {
                panic!("{name}: body")
            };
            body.clone()
        })
        .collect::<Vec<_>>();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
    let report = Measurer::new(
        MeasureInput {
            ir: decoded.ir(),
            fidelity: None,
            geometry_transferred: true,
        },
        MeasureOptions::default(),
    )
    .measure(
        &ctx,
        &Selection {
            bodies: bodies.clone(),
            ..Selection::default()
        },
    )
    .unwrap();
    for ((name, volume, area, bounds), id) in expected.into_iter().zip(bodies) {
        let body = report
            .bodies()
            .iter()
            .find(|body| body.body() == id.as_str())
            .unwrap();
        assert!(
            (body
                .volume()
                .as_ref()
                .unwrap()
                .measured()
                .unwrap()
                .value()
                .value
                .get()
                - volume)
                .abs()
                < VOLUME_TOLERANCE,
            "{name}"
        );
        assert!(
            (body
                .area()
                .as_ref()
                .unwrap()
                .measured()
                .unwrap()
                .value()
                .value
                .get()
                - area)
                .abs()
                < AREA_TOLERANCE,
            "{name}"
        );
        let bbox = body.bbox().measured().unwrap().value();
        for (actual, expected) in bbox
            .min
            .coordinates()
            .into_iter()
            .chain(bbox.max.coordinates())
            .zip(bounds)
        {
            assert!((actual.get() - expected).abs() < BOX_TOLERANCE, "{name}");
        }
    }
    ctx.finish_session().unwrap();
}
