// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::design::feature::OperationFamily;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_test_support::design::bare_feature;

const STREAM: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";

fn parameter(
    index: usize,
    owner_index: u32,
    unit: &str,
    feature: &FeatureId,
) -> (Parameter, (String, OwnerPlace)) {
    let record = format!("{STREAM}:design-parameter#{index}");
    let value = FiniteReal::new(1.0).unwrap();
    (
        Parameter {
            id: ParameterId::mint(format!("synthetic:design:parameter#{index}")).unwrap(),
            record: record.clone(),
            owner: Owner::Feature(feature.clone()),
            ordinal: 0,
            name: format!("scalar{index}"),
            expression: format!("1 {unit}"),
            value: Value::Number {
                value,
                unit: Some(unit.to_owned()),
            },
            display: None,
            dependencies: Vec::new(),
            role: None,
            host: None,
            comment: None,
            driven: None,
        },
        (
            record,
            OwnerPlace {
                list: (STREAM.to_owned(), 100),
                ordinal: 0,
                owner_index,
                evaluated: value,
            },
        ),
    )
}

#[test]
fn constraint_options_require_one_scalar_across_all_candidates() {
    type Case<'a> = (&'a [(u32, &'a str)], &'a [u32]);

    let definition = ProductDefinitionId::mint("synthetic:model:definition#root").unwrap();
    let definitions = BTreeMap::from([(String::new(), definition)]);
    let feature_id = FeatureId::mint("synthetic:design:feature#set").unwrap();
    let side = DesignGeometricSide {
        group: 400,
        group_selection: 410,
        point: 420,
        point_selection: 430,
        point_reference_type: 11,
        position: [0.0; 3],
    };
    let operand = DesignGeometricOperand {
        locator: 201,
        table: 211,
        occurrence_path: Vec::new(),
        pose: None,
    };
    let relationship = DesignGeometricRelationship {
        operands: [operand.clone(), operand],
        constraints: vec![
            DesignGeometricConstraint {
                relation: 300,
                owner: 301,
                form: DesignGeometricForm::Linear {
                    code: 5,
                    flipped: false,
                },
                sides: [side.clone(), side.clone()],
            },
            DesignGeometricConstraint {
                relation: 320,
                owner: 302,
                form: DesignGeometricForm::Angular { word: 2 },
                sides: [side.clone(), side],
            },
        ],
    };
    let cases: &[Case<'_>] = &[
        (&[], &[301, 302]),
        (&[(301, "cm")], &[302]),
        (&[(301, "cm"), (302, "rad")], &[]),
        (&[(301, "cm"), (301, "cm")], &[301, 302]),
        (&[(301, "cm"), (301, "rad"), (302, "rad")], &[301]),
        (&[(301, "rad"), (301, "cm"), (302, "rad")], &[301]),
        (&[(301, "rad"), (302, "cm")], &[301, 302]),
    ];
    for (candidates, omitted) in cases {
        let mut feature = bare_feature(
            feature_id.clone(),
            FeatureOperation::unresolved(OperationFamily::Joint),
        );
        let (stated, places): (Vec<_>, HashMap<_, _>) = candidates
            .iter()
            .enumerate()
            .map(|(index, (owner, unit))| parameter(index, *owner, unit, &feature.id))
            .unzip();
        let inputs = GeometricInputs {
            scalars: collect_scalars(&stated, &places, &definitions),
            ..GeometricInputs::default()
        };
        assert_eq!(
            populate_multi_constraint_options(&mut feature, STREAM, &relationship, &inputs),
            *omitted
        );
        let FeatureOperation::Unresolved { native_options, .. } = &feature.definition.operation
        else {
            panic!("a constraint set")
        };
        for (owner, index, key) in [(301, 0, "offset"), (302, 1, "angle")] {
            let value = native_options
                .get(&super::super::codec_name(&format!("constraint.{index}.{key}")).unwrap());
            if omitted.contains(&owner) {
                assert_eq!(value, None);
            } else {
                let (position, _) = candidates
                    .iter()
                    .enumerate()
                    .find(|(_, (candidate, _))| *candidate == owner)
                    .unwrap();
                let id = stated.get(position).unwrap().id.clone();
                let expected = if key == "offset" {
                    NativeOption::Length(Dimension::Parameter(id))
                } else {
                    NativeOption::Angle(Dimension::Parameter(id))
                };
                assert_eq!(value, Some(&expected));
            }
        }
    }
}
