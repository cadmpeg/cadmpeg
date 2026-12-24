// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{parse, Expression, ExpressionDialect, ExpressionToken, Neutral};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition};
use cadmpeg_ir::design::units::{Quantity, ValueKind};

use super::formula::Vocabulary;
use crate::design::parameters::Parameter;
use crate::design_v11::tests::{parameter, parameter_id};

const STREAM: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";

fn projected(parameters: &[Parameter]) -> Vec<DesignParameter> {
    super::project(
        parameters,
        &HashMap::new(),
        &BTreeMap::from([(String::new(), crate::tree::file_root_id())]),
        &BTreeSet::new(),
        &BTreeSet::new(),
        &mut Vec::new(),
    )
}

fn width() -> ParameterRef {
    ParameterRef {
        target: RefTarget::Parameter(parameter_id("Width")),
        through: None,
    }
}

#[test]
fn fusion_arithmetic_uses_typed_chains_calls_and_localized_numbers() {
    let records = projected(&[
        parameter("Width", None, "4 mm", "mm", 0.4),
        parameter("Result", None, "1", "", 1.0),
    ]);
    let vocabulary = Vocabulary::new(&records);
    for (source, canonical, quantity) in [
        ("-2^2 + +2^3^2 - 1", "-2^2 + 2^3^2 - 1", Quantity::REAL),
        ("2(3 + 4) PI / pi", "2 * (3 + 4) * pi / pi", Quantity::REAL),
        ("2Width + 5mm", "2 * $0 + 5[mm]", Quantity::LENGTH),
        ("Width(2 + .5)", "$0 * (2 + 0.5)", Quantity::LENGTH),
        (
            "1,5e-2 cm + 1in + 2 ft + 1 m",
            "0.015[cm] + 1[in] + 2[ft] + 1[m]",
            Quantity::LENGTH,
        ),
        (
            "max(Width, min((0,5 mm), 2 mm), 1 mm)",
            "max($0, min(0.5[mm], 2[mm]), 1[mm])",
            Quantity::LENGTH,
        ),
        ("min(Width)", "$0", Quantity::LENGTH),
        (
            "sqrt(Width^2) + abs(-Width)",
            "sqrt($0^2) + abs(-$0)",
            Quantity::LENGTH,
        ),
        (
            "sin(1 rad)cos(30deg) + tan(0 deg)",
            "sin(1[rad]) * cos(30[deg]) + tan(0[deg])",
            Quantity::REAL,
        ),
        (
            "asin(0) + acos(0) + atan(1)",
            "asin(0) + acos(0) + atan(1)",
            Quantity::ANGLE,
        ),
        (
            "floor(1.5) + ceil(2) + round(3)",
            "floor(1.5) + ceil(2) + round(3)",
            Quantity::REAL,
        ),
    ] {
        let mut result = records[1].clone();
        result.kind = Some(ValueKind::Quantity(quantity));
        let expected = Expression::Neutral(Neutral(parse(canonical, &[width()], &[]).unwrap()));
        assert_eq!(vocabulary.expression(source, &result), expected, "{source}");
        let text = crate::design_v11::configurations::spelled(
            &expected,
            &HashMap::from([(&records[0].id, "Width")]),
        )
        .unwrap();
        assert_eq!(vocabulary.expression(&text, &result), expected, "{text}");
    }
}

#[test]
fn fusion_arithmetic_keeps_unknown_or_ambiguous_text_and_every_known_reference() {
    let mut records = projected(&[
        parameter("Width", None, "4 mm", "mm", 0.4),
        parameter("Depth", None, "1 mm", "mm", 0.1),
    ]);
    records[0].value = None;
    let vocabulary = Vocabulary::new(&records);
    let depth = &records[1];
    assert!(matches!(
        vocabulary.expression("Width - 1 mm", depth),
        Expression::Neutral(_)
    ));
    for text in [
        "min(1,2) * 1 mm",
        "max(0,50 mm, 1,00 mm)",
        "sqrt(0,5) * 1 mm",
        "Width + 1",
        "Width + 1 deg",
        "1e+ mm",
        "1e999 mm",
        "2 furlong",
        "Width / Width",
        "sin(1) * Width",
        "round(Width)",
        "sin(1 deg, 2 deg) * Width",
        "sqrt(Width)",
        "Width^Width",
        "unknown(Width)",
        "Width % 2",
        "1 ? Width : 3",
        "Width +",
        "Width)",
    ] {
        let Expression::Source {
            dialect: ExpressionDialect::Fusion,
            tokens,
            unplaced,
        } = vocabulary.expression(text, depth)
        else {
            panic!("{text}")
        };
        assert!(unplaced.is_empty());
        assert_eq!(
            tokens.iter().filter_map(ExpressionToken::reference).count(),
            text.matches("Width").count()
        );
        let source = Expression::Source {
            dialect: ExpressionDialect::Fusion,
            tokens,
            unplaced,
        };
        assert_eq!(
            crate::design_v11::configurations::spelled(
                &source,
                &HashMap::from([(&records[0].id, "Width")]),
            )
            .as_deref(),
            Some(text)
        );
    }
    for text in [
        format!("{}Width", "-".repeat(64)),
        format!("{}Width", "1 * ".repeat(4096)),
    ] {
        let Expression::Source { tokens, .. } = vocabulary.expression(&text, depth) else {
            panic!("bound")
        };
        assert_eq!(tokens.last().unwrap().reference(), Some(&width()));
    }
    let mut angle = depth.clone();
    angle.kind = Some(ValueKind::Quantity(Quantity::ANGLE));
    assert_eq!(
        vocabulary.expression("Width", &angle),
        Expression::Source {
            dialect: ExpressionDialect::Fusion,
            tokens: vec![ExpressionToken::Text("Width".into())],
            unplaced: vec![width()],
        }
    );
}

#[test]
fn fusion_arithmetic_never_guesses_between_repeated_names() {
    let mut second = parameter("Second", None, "2 mm", "mm", 0.2);
    second.name = "Width".into();
    let mut depth = parameter("Depth", None, "Width - 1 mm", "mm", 0.3);
    depth.dependencies = vec![parameter_id("Width"), second.id.clone()];
    let records = projected(&[parameter("Width", None, "4 mm", "mm", 0.4), second, depth]);
    let expression = Vocabulary::new(&records).expression("Width - 1 mm", &records[2]);
    assert!(matches!(expression, Expression::Source { tokens, .. }
        if matches!(tokens.as_slice(), [ExpressionToken::Text(text)] if text == "Width - 1 mm")));
    assert!(matches!(&records[2].definition,
        ParameterDefinition::Expression(Expression::Source { unplaced, .. }) if unplaced.len() == 2));
}

/// The parameters of a joint origin with no timeline item belong to its
/// joint without a position, and one loss names those that the design states.
#[test]
fn a_joint_origin_parameter_belongs_to_its_joint_with_an_assumed_owner() {
    use super::OwnerPlace;
    use crate::loss::F3dLossCode;
    const JOINT: &str = "f3d:model:feature#joint:10";
    const ORIGIN: &str = "f3d:model:feature#origin:20";
    let hosted = |key: &str| Parameter {
        host: Some(crate::design::parameters::Host::Joint {
            feature: FeatureId::mint(JOINT).unwrap(),
            created_together: false,
        }),
        ..parameter(key, Some(ORIGIN), "0.00 mm", "mm", 0.0)
    };
    let mut blank = hosted("d9");
    blank.name = " ".to_owned();
    let stated = [
        parameter("d3", Some(JOINT), "0.0 deg", "deg", 0.0),
        hosted("d4"),
        hosted("d5"),
        blank,
    ];
    let place = |key: &str, list: u32, ordinal: u32| {
        (
            format!("{STREAM}:design-parameter#{key}"),
            OwnerPlace {
                list: (STREAM.to_owned(), list),
                ordinal,
                owner_index: ordinal,
                evaluated: cadmpeg_ir::scalar::FiniteReal::new(0.0).unwrap(),
            },
        )
    };
    let places = HashMap::from([place("d3", 10, 0), place("d4", 20, 0), place("d5", 20, 1)]);
    let scopes = BTreeMap::from([(String::new(), crate::tree::file_root_id())]);
    let project = |stated: &[Parameter], features: &[&str]| {
        let mut losses = Vec::new();
        let positions = super::project(
            stated,
            &places,
            &scopes,
            &BTreeSet::new(),
            &features.iter().copied().collect(),
            &mut losses,
        )
        .iter()
        .map(|parameter| {
            let Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(owner)) =
                &parameter.owner
            else {
                panic!("a feature owner")
            };
            (owner.as_str().to_owned(), parameter.position)
        })
        .collect::<Vec<_>>();
        (positions, losses)
    };
    let (positions, losses) = project(&stated, &[JOINT]);
    assert_eq!(
        positions,
        [
            (JOINT.to_owned(), Some(0)),
            (JOINT.to_owned(), None),
            (JOINT.to_owned(), None),
        ]
    );
    let assumed = losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::ParameterJointOriginOwnerAssumed.kind())
        .map(|loss| loss.message.split_whitespace().collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let [words] = assumed.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(words[0], "2");
    assert_eq!(
        words[words.len() - 2..],
        [stated[1].id.as_str(), stated[2].id.as_str()]
    );
    let mut together = stated.clone();
    for parameter in &mut together {
        if let Some(crate::design::parameters::Host::Joint {
            created_together, ..
        }) = &mut parameter.host
        {
            *created_together = true;
        }
    }
    let (positions, losses) = project(&together, &[JOINT]);
    assert_eq!(positions[1], (JOINT.to_owned(), None));
    assert!(losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::ParameterJointOriginOwnerAssumed.kind()));
    let (positions, losses) = project(&stated, &[JOINT, ORIGIN]);
    assert_eq!(positions[1], (ORIGIN.to_owned(), Some(0)));
    assert!(losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::ParameterJointOriginOwnerAssumed.kind()));
    for scopes in [&scopes, &BTreeMap::new()] {
        let mut losses = Vec::new();
        let features = scopes.is_empty().then_some(JOINT).into_iter().collect();
        let projected = super::project(
            &stated[1..3],
            &places,
            scopes,
            &BTreeSet::new(),
            &features,
            &mut losses,
        );
        assert!(projected.is_empty());
        assert_eq!(
            crate::test_support::loss_codes(&losses),
            [F3dLossCode::ParameterOwnerUnresolvedOmitted.kind()]
        );
    }
}

/// An expression that names a parameter which the design omits keeps the name
/// as source text and refers to no parameter, for each host and as if the name
/// had bound to nothing. It refers to the parameter that the design states.
#[test]
fn an_expression_refers_to_no_parameter_that_the_design_omits() {
    use crate::design::parameters::{Host, Owner};
    const HOST: &str = "f3d:model:feature#host:10";
    const OWNER: &str = "f3d:model:feature#owner:20";
    let host = || FeatureId::mint(HOST).unwrap();
    let scopes = BTreeMap::from([(String::new(), crate::tree::file_root_id())]);
    let definition = |parameters: &[Parameter], features: &[&str]| {
        let projected = super::project(
            parameters,
            &HashMap::new(),
            &scopes,
            &BTreeSet::new(),
            &features.iter().copied().collect(),
            &mut Vec::new(),
        );
        let stated = projected.len();
        let referring = projected
            .into_iter()
            .find(|parameter| parameter.id == parameter_id("d8"))
            .unwrap();
        (stated, referring.definition)
    };
    let joint = Host::Joint {
        feature: host(),
        created_together: true,
    };
    for host in [joint, Host::Hole(host())] {
        let named = Parameter {
            host: Some(host),
            ..parameter("d4", Some(OWNER), "0.00 mm", "mm", 0.0)
        };
        let referring = Parameter {
            dependencies: vec![named.id.clone()],
            ..parameter("d8", None, "d4 + 1 mm", "mm", 0.1)
        };
        let unbound = [
            Parameter {
                owner: Owner::Unresolved(20),
                host: None,
                ..named.clone()
            },
            parameter("d8", None, "d4 + 1 mm", "mm", 0.1),
        ];
        let bound = [named, referring];
        let text = ParameterDefinition::Expression(Expression::Source {
            dialect: ExpressionDialect::Fusion,
            tokens: vec![ExpressionToken::Text("d4 + 1 mm".to_owned())],
            unplaced: Vec::new(),
        });
        assert_eq!(definition(&bound, &[]), (1, text.clone()));
        assert_eq!(definition(&unbound, &[]), (1, text));
        let (stated, ParameterDefinition::Expression(Expression::Neutral(Neutral(node)))) =
            definition(&bound, &[HOST])
        else {
            panic!("a neutral expression")
        };
        assert_eq!(stated, 2);
        assert!(
            format!("{node:?}").contains(bound[0].id.as_str()),
            "{node:?}"
        );
    }
}

/// A parameter whose owner is a Thread with no timeline item belongs to the
/// Hole that the Thread names, without a position; the Hole's own parameters
/// keep theirs, and a Thread with a timeline item keeps its parameters.
#[test]
fn a_hole_thread_parameter_takes_no_place_in_the_list_of_its_hole() {
    use super::OwnerPlace;
    const HOLE: &str = "f3d:model:feature#hole:10";
    const THREAD: &str = "f3d:model:feature#thread:40";
    let threaded = |key: &str| Parameter {
        host: Some(crate::design::parameters::Host::Hole(
            FeatureId::mint(HOLE).unwrap(),
        )),
        ..parameter(key, Some(THREAD), "4 mm", "mm", 0.4)
    };
    let legacy = [
        parameter("d3", Some(HOLE), "3.3 mm", "mm", 0.33),
        parameter("d4", Some(HOLE), "118 deg", "deg", 2.0),
        threaded("d5"),
        threaded("d6"),
    ];
    let place = |key: &str, list: u32, ordinal: u32| {
        (
            format!("{STREAM}:design-parameter#{key}"),
            OwnerPlace {
                list: (STREAM.to_owned(), list),
                ordinal,
                owner_index: ordinal,
                evaluated: cadmpeg_ir::scalar::FiniteReal::new(0.0).unwrap(),
            },
        )
    };
    let places = HashMap::from([
        place("d3", 10, 0),
        place("d4", 10, 1),
        place("d5", 40, 0),
        place("d6", 40, 1),
    ]);
    let scopes = BTreeMap::from([(String::new(), crate::tree::file_root_id())]);
    let project = |features: BTreeSet<&str>| {
        let mut losses = Vec::new();
        let projected = super::project(
            &legacy,
            &places,
            &scopes,
            &BTreeSet::new(),
            &features,
            &mut losses,
        );
        assert!(losses.is_empty(), "{losses:?}");
        projected
            .iter()
            .map(|parameter| {
                let Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(owner)) =
                    &parameter.owner
                else {
                    panic!("a feature owner")
                };
                (
                    parameter.name.as_ref().unwrap().as_str().to_owned(),
                    (owner.as_str().to_owned(), parameter.position),
                )
            })
            .collect::<BTreeMap<_, _>>()
    };
    let at = |owner: &str, position: Option<u32>| (owner.to_owned(), position);
    assert_eq!(
        project(BTreeSet::from([HOLE])),
        BTreeMap::from([
            ("d3".to_owned(), at(HOLE, Some(0))),
            ("d4".to_owned(), at(HOLE, Some(1))),
            ("d5".to_owned(), at(HOLE, None)),
            ("d6".to_owned(), at(HOLE, None)),
        ])
    );
    assert_eq!(
        project(BTreeSet::from([HOLE, THREAD])),
        BTreeMap::from([
            ("d3".to_owned(), at(HOLE, Some(0))),
            ("d4".to_owned(), at(HOLE, Some(1))),
            ("d5".to_owned(), at(THREAD, Some(0))),
            ("d6".to_owned(), at(THREAD, Some(1))),
        ])
    );
    let mut losses = Vec::new();
    let projected = super::project(
        &legacy[2..],
        &places,
        &scopes,
        &BTreeSet::new(),
        &BTreeSet::from(["f3d:model:feature#extrude:20"]),
        &mut losses,
    );
    assert!(projected.is_empty(), "{projected:?}");
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::ParameterOwnerOutsideTimeline.kind()
    );
    assert!(loss.message.starts_with("2 "), "{}", loss.message);
    let unresolved = [Parameter {
        owner: crate::design::parameters::Owner::Unresolved(42),
        ..threaded("d5")
    }];
    let mut losses = Vec::new();
    let projected = super::project(
        &unresolved,
        &places,
        &scopes,
        &BTreeSet::new(),
        &BTreeSet::from([HOLE]),
        &mut losses,
    );
    assert!(projected.is_empty(), "{projected:?}");
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::ParameterOwnerUnresolvedOmitted.kind()
    );
}

/// The feature of a timeline item without a parameter scope owns each
/// parameter whose owner record the item names.
#[test]
fn a_parameter_owner_that_an_unscoped_item_names_belongs_to_the_feature_of_the_item() {
    use super::OwnerPlace;
    use crate::design::parameters::Owner;
    use crate::records::entity_header::DesignTimelineItemTail;
    const ITEM: &str = "f3d:model:feature#item:215";
    let stated = [
        Parameter {
            owner: Owner::Unresolved(216),
            ..parameter("d1", None, "1.57 mm", "mm", 0.157)
        },
        Parameter {
            owner: Owner::Unresolved(219),
            ..parameter("d2", None, "2 mm", "mm", 0.2)
        },
    ];
    let place = |key: &str, owner_index: u32| {
        (
            format!("{STREAM}:design-parameter#{key}"),
            OwnerPlace {
                list: (STREAM.to_owned(), 215),
                ordinal: 0,
                owner_index,
                evaluated: cadmpeg_ir::scalar::FiniteReal::new(0.0).unwrap(),
            },
        )
    };
    let places = HashMap::from([place("d1", 216), place("d2", 219)]);
    let timeline = crate::design_v11::tests::timeline(STREAM, 0, &[215])
        .with_item_tails(vec![DesignTimelineItemTail {
            record_index: 215,
            flags: crate::records::feature::scope::DesignScopeTailFlags {
                suppression: [false; 2],
                unevaluated: false,
                wide_state: None,
                state_offset: 0,
                no_result: false,
                rolled_back: false,
                no_result_offset: 0,
                envelope_offset: None,
            },
            parameter_owner_record_indices: vec![216],
            unlinked_derive: false,
        }])
        .unwrap();
    let items = BTreeMap::from([(FeatureId::mint(ITEM).unwrap(), (STREAM.to_owned(), 215))]);
    let owned = super::with_item_owners(&stated, &places, &[timeline], items.iter());
    assert_eq!(
        owned[0].owner,
        Owner::Feature(FeatureId::mint(ITEM).unwrap())
    );
    assert_eq!(owned[1].owner, Owner::Unresolved(219));
    let mut losses = Vec::new();
    let projected = super::project(
        &owned,
        &places,
        &BTreeMap::from([(String::new(), crate::tree::file_root_id())]),
        &BTreeSet::new(),
        &BTreeSet::from([ITEM]),
        &mut losses,
    );
    let [height] = projected.as_slice() else {
        panic!("one parameter: {projected:?}")
    };
    assert_eq!(
        height.owner,
        Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(
            FeatureId::mint(ITEM).unwrap()
        ))
    );
    assert_eq!(height.position, Some(0));
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::ParameterOwnerUnresolvedOmitted.kind()
    );
    assert!(loss.message.ends_with(owned[1].id.as_str()));
}

/// The feature that holds a sketch owns the parameter of a dimension whose
/// owner record has no scope and whose frame names the sketch.
#[test]
fn a_dimension_owner_without_a_scope_belongs_to_the_feature_of_its_sketch() {
    use super::OwnerPlace;
    use crate::design::parameters::Owner;
    const SKETCH: &str = "f3d:design:sketch-owner#5:225";
    const SUFFIX: u32 = 225;
    let unresolved = |key: &str, owner| Parameter {
        owner: Owner::Unresolved(owner),
        ..parameter(key, None, "4 mm", "mm", 0.4)
    };
    let stated = [
        Parameter {
            owner: Owner::Document,
            ..unresolved("d1", 238)
        },
        unresolved("d2", 248),
        parameter("d3", Some(SKETCH), "4 mm", "mm", 0.4),
    ];
    let place = |key: &str, scope, ordinal, owner_index| {
        (
            format!("{STREAM}:design-parameter#{key}"),
            OwnerPlace {
                list: (STREAM.to_owned(), scope),
                ordinal,
                owner_index,
                evaluated: cadmpeg_ir::scalar::FiniteReal::new(0.4).unwrap(),
            },
        )
    };
    let places = HashMap::from([
        place("d1", 0, 0, 238),
        place("d2", 0, 0, 248),
        place("d3", 230, 0, 258),
    ]);
    let feature = FeatureId::mint(SKETCH).unwrap();
    let owned = super::with_sketch_owners(
        std::borrow::Cow::Borrowed(&stated[..]),
        &places,
        &HashMap::from([((STREAM, 238), SUFFIX)]),
        &HashMap::from([((STREAM, u64::from(SUFFIX)), &feature)]),
    );
    assert_eq!(owned[0].owner, Owner::Feature(feature.clone()));
    assert_eq!(owned[1].owner, Owner::Unresolved(248));
    let mut losses = Vec::new();
    let projected = super::project(
        &owned,
        &places,
        &BTreeMap::from([(String::new(), crate::tree::file_root_id())]),
        &BTreeSet::new(),
        &BTreeSet::from([SKETCH]),
        &mut losses,
    );
    let of_sketch = Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(
        feature,
    ));
    // The owner without a scope stores no local ordinal.
    assert_eq!(
        projected
            .iter()
            .map(|parameter| (parameter.id.as_str(), &parameter.owner, parameter.position))
            .collect::<Vec<_>>(),
        [
            (stated[0].id.as_str(), &of_sketch, None),
            (stated[2].id.as_str(), &of_sketch, Some(0)),
        ]
    );
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::ParameterOwnerUnresolvedOmitted.kind()
    );
    assert!(loss.message.ends_with(stated[1].id.as_str()));
}
