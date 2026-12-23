// SPDX-License-Identifier: Apache-2.0
//! The stated wire forms of §2.5, checked against what the design types write
//! and read.

use cadmpeg_core::serde_erase::json;
use std::collections::BTreeSet;
use std::num::NonZeroI8;

use cadmpeg_core::json;

use super::fixtures::{self, feature, id, length, parameter_ref, picked};
use crate::design::construction::SourceMode;
use crate::design::dimension::Dimension;
use crate::design::expr::{self, AddOp, Expression, ExpressionDialect, MulOp, Neutral, Node};
use crate::design::names::{NameTable, SplitSide, TopoName};
use crate::design::ops::sketch::SketchLoop;
use crate::design::options::{Boolean, BooleanOp, Hand};
use crate::design::refs::{EntityRef, Evaluated, StateRef};
use crate::design::selection::{
    BoundaryUse, Keyed, Members, Ordered, PickDomain, PickKey, PickResolution, PickTarget, Picked,
    Picks, Unordered, UnresolvedPick, UnresolvedPickReason, Witness,
};
use crate::design::units::{Duration, Unit, UnitFactor, UnitSymbol};
use crate::geometry::analytic::{CircleCurve, DegenerateCurve, LineCurve};
use crate::geometry::{InlineCurve, SolvedCurveGeometry, SolvedSurfaceGeometry};
use crate::math::{Point3, Vector3};
use crate::scalar::Length;
use crate::test_support::round_trip::{read_desktop, refuses, to_value};
use crate::transform::Transform;
use crate::units::FinitePoint3;
use crate::units::UnitVector3;

#[test]
fn the_examples_of_section_2_5() {
    assert_eq!(to_value(&Hand::Left), json!("left"));
    let literal = Dimension::<Length>::Literal(length(2.5));
    assert_eq!(to_value(&literal), json!({"kind": "literal", "value": 2.5}));
    assert_eq!(
        to_value(&Picks::<Ordered>::Unread),
        json!({"kind": "unread"})
    );
    assert_eq!(
        to_value(&Boolean::Apply {
            op: BooleanOp::Cut,
            targets: None
        }),
        json!({"kind": "apply", "op": {"kind": "cut"}})
    );
}

#[test]
fn a_neutral_expression_is_text_with_side_lists() {
    let reference = parameter_ref(1);
    let tree = Node::add(
        Node::mul(
            Node::Reference(reference.clone()),
            MulOp::Multiply,
            fixtures::number(2.0, Unit::default()),
        ),
        AddOp::Add,
        fixtures::number(10.0, fixtures::mm()),
    );
    let value = to_value(&Expression::Neutral(Neutral(tree)));
    assert_eq!(value["kind"], json!("neutral"));
    assert_eq!(value["value"]["text"], json!("$0 * 2 + 10[mm]"));
    assert_eq!(value["value"]["refs"], json!([to_value(&reference)]));
    assert_eq!(value["value"]["measures"], json!([]));
}

#[test]
fn maps_are_objects_or_sorted_pairs_and_refuse_a_repeated_key() {
    let mode = fixtures::source_mode();
    let written = json::to_string(&mode).unwrap();
    assert!(
        written.contains("\"source_settings\":{}"),
        "string keys write an object: {written}"
    );
    let repeated = written.replace(
        "\"native_options\":{",
        "\"native_options\":{\"sldprt:x\":{\"kind\":\"bool\",\"value\":{\"kind\":\"literal\",\"value\":true}},\"sldprt:x\":{\"kind\":\"bool\",\"value\":{\"kind\":\"literal\",\"value\":true}},",
    );
    assert!(
        refuses::<SourceMode>(&repeated).contains("duplicate key sldprt:x"),
        "{repeated}"
    );

    let table = fixtures::name_tables().remove(1);
    assert!(
        to_value(&table).is_array(),
        "EntityRef keys write [key, value] pairs"
    );
    let key = json!({"kind": "body", "value": "test:design:body#1"});
    let entry = json!({"native": {"codec": "sldprt", "value": {"kind": "text", "value": "Body1"}}});
    let repeated = json!([[key, entry], [key, entry]]).to_string();
    assert!(refuses::<NameTable>(&repeated).contains("twice"));
    let later = json!({"kind": "body", "value": "test:design:body#2"});
    let unsorted = json!([[later, entry], [key, entry]]).to_string();
    assert!(refuses::<NameTable>(&unsorted).contains("out of key order"));
}

#[test]
fn an_omitted_optional_field_refuses_null_and_unknown_fields_are_refused() {
    let tool = json!({"kind": "tool", "value": "test:design:feature#1"});
    let state = StateRef {
        configuration: None,
        of: Evaluated::Tool(feature(1)),
    };
    assert_eq!(to_value(&state), json!({"of": tool}));
    refuses::<StateRef>(&json!({"configuration": null, "of": tool}).to_string());
    refuses::<StateRef>(&json!({"of": tool, "colour": 3}).to_string());
    // An internally tagged enum.
    refuses::<Boolean>(r#"{"kind": "apply", "op": {"kind": "cut"}, "targets": null}"#);
    refuses::<Boolean>(r#"{"kind": "apply", "op": {"kind": "cut"}, "extra": 1}"#);
    refuses::<Boolean>(r#"{"kind": "new_body", "extra": 1}"#);
    // An adjacently tagged enum.
    refuses::<TopoName>(
        r#"{"kind": "root", "value": {"container": "test:design:container#1"}, "extra": 1}"#,
    );
    assert_eq!(
        read_desktop::<Boolean>(r#"{"kind": "apply", "op": {"kind": "join"}}"#).unwrap(),
        Boolean::Apply {
            op: BooleanOp::Join,
            targets: None
        }
    );
}

#[test]
fn a_set_refuses_a_repeated_member_and_an_unsorted_array() {
    let leaf = to_value(&fixtures::generated(1));
    let merged = json!({"kind": "merged", "value": {"from": [leaf, leaf]}}).to_string();
    assert!(refuses::<TopoName>(&merged).contains("twice"), "{merged}");
    let mut merged = to_value(&TopoName::Merged {
        feature: None,
        from: BTreeSet::from([fixtures::generated(1), fixtures::generated(2)]),
    });
    merged["value"]["from"].as_array_mut().unwrap().reverse();
    let merged = merged.to_string();
    assert!(
        refuses::<TopoName>(&merged).contains("out of order"),
        "{merged}"
    );
}

/// Every `Option` field is omitted for `None` and refuses `null`, and every
/// list, map, and set field is always written and refuses omission.
#[test]
fn an_option_field_is_omitted_and_a_list_field_is_always_written() {
    let merged = TopoName::Merged {
        feature: None,
        from: BTreeSet::new(),
    };
    assert_eq!(
        to_value(&merged),
        json!({"kind": "merged", "value": {"from": []}})
    );
    refuses::<TopoName>(r#"{"kind": "merged", "value": {"from": [], "feature": null}}"#);
    refuses::<TopoName>(r#"{"kind": "merged", "value": {}}"#);
    let entity = to_value(&fixtures::generated(1));
    assert_eq!(
        to_value(&picked(1)),
        json!({"target": {"kind": "entity", "value": entity}})
    );
}

/// `side` and `piece` are separate keys. Each may be present alone, both may
/// be present, and neither key is written when absent. An omitted `side`
/// reads as absence. An explicit null is refused, and under a permissive
/// read it is repaired to absence, on the same rule as `piece`.
#[test]
fn a_split_states_side_and_piece_as_separate_keys() {
    const NULL_RULE: &str = "this key states a value or is left out; it does not state null";
    let from = to_value(&fixtures::generated(1));
    for (piece, side) in [
        (None, None),
        (Some(3), None),
        (None, Some(SplitSide::Left)),
        (Some(3), Some(SplitSide::Positive)),
    ] {
        let name = TopoName::Split {
            feature: None,
            from: Box::new(fixtures::generated(1)),
            piece,
            side,
        };
        let value = to_value(&name);
        assert_eq!(
            value["value"].get("piece").is_some(),
            piece.is_some(),
            "{value}"
        );
        assert_eq!(
            value["value"].get("side").is_some(),
            side.is_some(),
            "{value}"
        );
        assert_eq!(read_desktop::<TopoName>(&value.to_string()).unwrap(), name);
    }
    let omitted = json!({"kind": "split", "value": {"from": from.clone(), "piece": 4}});
    let TopoName::Split {
        piece: Some(4),
        side: None,
        ..
    } = read_desktop::<TopoName>(&omitted.to_string()).unwrap()
    else {
        panic!("an omitted side is absent");
    };
    let piece_null = json!({"kind": "split", "value": {"from": from.clone(), "piece": null}});
    let side_null = json!({"kind": "split", "value": {"from": from, "side": null}});
    let piece_refusal = refuses::<TopoName>(&piece_null.to_string());
    let side_refusal = refuses::<TopoName>(&side_null.to_string());
    assert!(
        piece_refusal.contains(&format!("piece: {NULL_RULE}")),
        "{piece_refusal}"
    );
    assert!(
        side_refusal.contains(&format!("side: {NULL_RULE}")),
        "{side_refusal}"
    );
    let (piece_read, piece_repairs) =
        cadmpeg_core::read_session::run(|| read_desktop::<TopoName>(&piece_null.to_string()));
    let (side_read, side_repairs) =
        cadmpeg_core::read_session::run(|| read_desktop::<TopoName>(&side_null.to_string()));
    assert!(matches!(
        piece_read,
        Ok(TopoName::Split {
            piece: None,
            side: None,
            ..
        })
    ));
    assert!(matches!(
        side_read,
        Ok(TopoName::Split {
            piece: None,
            side: None,
            ..
        })
    ));
    assert_eq!(piece_repairs.len(), 1);
    assert_eq!(side_repairs.len(), 1);
    assert_eq!(
        piece_repairs[0].repair,
        cadmpeg_core::read_session::Repair::Spelling
    );
    assert_eq!(piece_repairs[0].repair, side_repairs[0].repair);
    assert_eq!(
        piece_repairs[0].what.replace("`piece`", "`field`"),
        side_repairs[0].what.replace("`side`", "`field`")
    );
}

/// "A number has one zero: −0 equals 0, a float zero is written `0.0`, and a
/// writer never writes −0."
#[test]
fn negative_zero_is_never_written() {
    for zero in [0.0, -0.0] {
        assert_eq!(
            json::to_string(&Duration::new(zero).unwrap()).unwrap(),
            "0.0"
        );
    }
    let read_back: Duration = read_desktop("-0.0").unwrap();
    assert_eq!(json::to_string(&read_back).unwrap(), "0.0");
}

/// "A `symbol` is the wire name of a `UnitSymbol` variant". Every variant's
/// wire name has no underscore and is the symbol the text prints.
#[test]
fn a_unit_symbol_has_one_spelling() {
    for &symbol in UnitSymbol::ALL {
        let wire = to_value(&symbol).as_str().unwrap().to_owned();
        assert!(!wire.contains('_'), "{wire}");
        assert_eq!(wire, symbol.name());
        let unit = Unit(vec![UnitFactor {
            symbol,
            power: NonZeroI8::new(1).unwrap(),
        }]);
        let number = fixtures::number(30.0, unit);
        assert_eq!(expr::print(&number).unwrap().text, format!("30[{wire}]"));
    }
}

/// Members are distinct by identity, `(target, context, native, domain)`; two
/// picks that differ only in their witness are one member. Equality reads the
/// whole pick and order reads only its key, so a pick has no order of its own
/// and every sort and set of picks goes through the key.
#[test]
fn members_are_distinct_by_identity_not_by_witness() {
    let pick = fixtures::picks_full().remove(1);
    let mut other = pick.clone();
    other.witness = None;
    other.resolved = None;
    assert!(pick.witness.is_some() && pick != other);
    assert_eq!(pick.key(), other.key());
    assert!(Members::<Picked, Unordered>::new(vec![pick.clone(), other.clone()]).is_err());
    assert!(Members::<Picked, Ordered>::new(vec![other.clone(), pick.clone()]).is_err());

    let limited = |end: &Picked| Picked {
        domain: Some(PickDomain::Limits {
            start: None,
            end: Some(Box::new(end.clone())),
        }),
        ..picked(3)
    };
    assert_ne!(limited(&pick), limited(&other));
    assert_eq!(limited(&pick).key(), limited(&other).key());
    assert!(Members::<Picked, Unordered>::new(vec![limited(&pick), limited(&other)]).is_err());

    let picks = fixtures::picks_full();
    for left in &picks {
        for right in &picks {
            if left == right {
                assert_eq!(left.key(), right.key(), "{left:?}");
            }
            assert_eq!(
                left.key().cmp(&right.key()).is_eq(),
                left.key() == right.key()
            );
        }
    }
    let keys: BTreeSet<PickKey<'_>> = picks.iter().map(Picked::key).collect();
    let set = Members::<Picked, Unordered>::new(picks.clone()).unwrap();
    assert_eq!(keys.len(), picks.len());
    assert!(set
        .as_slice()
        .iter()
        .map(Picked::key)
        .eq(keys.iter().copied()));
}

/// A `Native` pick that carries no native name is stated by its witness, so the
/// witness joins its identity key (§5.8) and orders it in §2.5's derived
/// structural order: declared variant order, where a line precedes a circle
/// although `"circle"` precedes `"line"` as written, and declared field order,
/// where `point` precedes `direction` although `"direction"` precedes
/// `"point"` as written.
#[test]
fn a_native_pick_with_no_name_is_identified_by_its_witness() {
    let native = |witness: Witness| Picked {
        target: PickTarget::Native { within: None },
        witness: Some(witness),
        ..picked(1)
    };
    let empty = fixtures::witnesses().remove(1);
    let line = Witness {
        curves: vec![InlineCurve::Line(LineCurve::new(
            FinitePoint3::ZERO,
            UnitVector3::X_AXIS,
        ))],
        ..empty.clone()
    };
    let circle_curve = CircleCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
    )
    .unwrap();
    let circle = Witness {
        curves: vec![InlineCurve::Circle(circle_curve)],
        ..empty.clone()
    };
    let set = Members::<Picked, Unordered>::new(vec![native(circle.clone()), native(line.clone())])
        .unwrap();
    assert_eq!(set.as_slice()[0].witness.as_ref(), Some(&line));
    assert!(Members::<Picked, Unordered>::try_from(vec![
        native(circle.clone()),
        native(line.clone())
    ])
    .is_err());
    assert!(
        Members::<Picked, Unordered>::new(vec![native(line.clone()), native(line.clone())])
            .is_err()
    );

    let at_point = Witness {
        point: Some(fixtures::point(1.0, 0.0, 0.0)),
        ..empty.clone()
    };
    let along = Witness {
        direction: Some(UnitVector3::X_AXIS),
        ..empty.clone()
    };
    let set =
        Members::<Picked, Unordered>::new(vec![native(at_point.clone()), native(along.clone())])
            .unwrap();
    assert_eq!(set.as_slice()[0].witness.as_ref(), Some(&along));

    let at_zero = Witness {
        point: Some(fixtures::point(0.0, 0.0, 0.0)),
        ..empty.clone()
    };
    let at_negative_zero = Witness {
        point: Some(fixtures::point(-0.0, 0.0, 0.0)),
        ..empty.clone()
    };
    assert_eq!(
        native(at_zero.clone()).key(),
        native(at_negative_zero).key()
    );

    let named = |witness: Witness| Picked {
        native: Some(fixtures::native_name()),
        ..native(witness)
    };
    assert_eq!(named(line.clone()).key(), named(circle.clone()).key());
    let entity = |witness: Witness| Picked {
        witness: Some(witness),
        ..picked(1)
    };
    assert_eq!(entity(line.clone()).key(), entity(circle.clone()).key());

    let limited = |end: Picked| Picked {
        domain: Some(PickDomain::Limits {
            start: None,
            end: Some(Box::new(end)),
        }),
        ..picked(3)
    };
    assert_ne!(
        limited(native(line.clone())).key(),
        limited(native(circle)).key()
    );
    assert_eq!(
        limited(named(line.clone())).key(),
        limited(named(at_zero)).key()
    );
}

/// A carrier written through another form orders as written: a circle
/// compares its `axis` before its `radius`, the order of its wire fields.
#[test]
fn a_witness_carrier_orders_by_its_written_fields() {
    let circle = |axis_z: f64, radius: f64| Witness {
        curves: vec![InlineCurve::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, axis_z),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .unwrap(),
        )],
        ..fixtures::witnesses().remove(1)
    };
    let native = |witness: Witness| Picked {
        target: PickTarget::Native { within: None },
        witness: Some(witness),
        ..picked(1)
    };
    let (up, down) = (circle(1.0, 1.0), circle(-1.0, 2.0));
    let set = Members::<Picked, Unordered>::new(vec![native(up), native(down.clone())]).unwrap();
    assert_eq!(set.as_slice()[0].witness.as_ref(), Some(&down));
}

/// An unordered member list sorts by `(target, context, native, domain)` and
/// reads only in that order; an ordered one keeps source order.
#[test]
fn unordered_members_sort_by_identity_and_ordered_members_keep_order() {
    let mut late = picked(1);
    late.native = Some(fixtures::native_name());
    let first = picked(1);
    let other = Picked {
        target: PickTarget::Feature(feature(1)),
        ..picked(1)
    };
    let given = vec![late.clone(), other.clone(), first.clone()];
    let set = Members::<Picked, Unordered>::new(given.clone()).unwrap();
    let mut sorted = given.clone();
    sorted.sort_by(|left, right| left.key().cmp(&right.key()));
    assert_eq!(set.as_slice(), sorted.as_slice());
    assert_eq!(set.as_slice()[0].target, first.target);
    assert!(set.as_slice()[0].native.is_none() && set.as_slice()[1].native.is_some());
    let list = Members::<Picked, Ordered>::new(given.clone()).unwrap();
    assert_eq!(list.as_slice(), given.as_slice());

    let written = json::to_string(&Picks::<Unordered>::Named(set)).unwrap();
    let back: Picks<Unordered> = read_desktop(&written).unwrap();
    assert_eq!(json::to_string(&back).unwrap(), written);
    let unsorted = json::to_string(&given).unwrap();
    assert!(refuses::<Members<Picked, Unordered>>(&unsorted).contains("identity-key order"));
    let read_list: Members<Picked, Ordered> = read_desktop(&unsorted).unwrap();
    assert_eq!(read_list.as_slice(), given.as_slice());
    let doubled = json::to_string(&vec![first.clone(), first]).unwrap();
    assert!(refuses::<Members<Picked, Unordered>>(&doubled).contains("twice"));
    assert!(refuses::<Members<Picked, Ordered>>(&doubled).contains("twice"));
}

/// A witness body is the document's `Topology`: it writes the document's
/// form, and reading it attaches each procedural carrier to its owner.
#[test]
fn a_witness_body_is_the_document_topology() {
    let body = fixtures::witness_body();
    let witness = Witness {
        body: Some(Box::new(body.clone())),
        ..fixtures::witnesses().remove(1)
    };
    let value = to_value(&witness);
    assert_eq!(value["body"], to_value(&body));
    assert_eq!(
        value["body"]["procedural_curves"].as_array().map(Vec::len),
        Some(1)
    );
    let back: Witness = read_desktop(&value.to_string()).unwrap();
    assert_eq!(back.body.as_deref(), Some(&body));
    assert!(back.body.unwrap().curves[0]
        .geometry
        .procedural_construction()
        .is_some());
}

/// A witness carrier names no record and has one spelling (§5.6): a leaf
/// carrier and a placement of one read, and a degenerate curve, a composite
/// and an opaque carrier do not.
#[test]
fn a_witness_carrier_is_an_inline_carrier() {
    let line = LineCurve::new(FinitePoint3::ZERO, UnitVector3::X_AXIS);
    let witness = Witness {
        curves: vec![InlineCurve::Transformed {
            basis: Box::new(InlineCurve::Line(line)),
            transform: Transform::default(),
        }],
        ..fixtures::witnesses().remove(1)
    };
    let value = to_value(&witness);
    assert_eq!(value["curves"][0]["kind"], json!("transformed"));
    assert_eq!(value["curves"][0]["basis"]["kind"], json!("line"));
    let back: Witness = read_desktop(&value.to_string()).unwrap();
    assert_eq!(back, witness);

    let degenerate = SolvedCurveGeometry::Degenerate(DegenerateCurve::new(FinitePoint3::ZERO));
    let mut refused = value.clone();
    refused["curves"] = json!([to_value(&degenerate)]);
    refuses::<Witness>(&refused.to_string());
    let mut refused = value;
    refused["surface"] = to_value(&SolvedSurfaceGeometry::Unknown { record: None });
    refuses::<Witness>(&refused.to_string());
}

#[test]
fn a_dimension_binds_a_parameter_or_its_negation() {
    let parameter = Dimension::<Length>::Parameter(id("parameter", 1));
    assert_eq!(
        to_value(&parameter),
        json!({"kind": "parameter", "value": "test:design:parameter#1"})
    );
    let negated = Dimension::<bool>::Negated(id("parameter", 1));
    assert_eq!(to_value(&negated)["kind"], json!("negated"));
    assert_eq!(
        to_value(&ExpressionDialect::SolidWorks),
        json!({"kind": "solid_works"})
    );
    assert_eq!(to_value(&crate::codec_id!("sldprt")), json!("sldprt"));
}

#[test]
fn a_codec_id_is_lower_case_letters_and_digits() {
    use crate::design::names::CodecId;
    for id in ["3dm", "fcstd", "sldprt"] {
        let read: CodecId = read_desktop(&format!("{id:?}")).unwrap();
        assert_eq!(read.as_str(), id);
    }
    for id in [r#""""#, r#""Step""#, r#""st-ep""#, r#""f3d ""#] {
        refuses::<CodecId>(id);
    }
}

#[test]
fn a_codec_name_is_a_codec_id_a_colon_and_a_name() {
    use crate::design::names::CodecName;
    for text in [
        "fcstd:Transition",
        "sldprt:auto_select",
        "rhino:loft:3",
        "f3d: a",
    ] {
        let read: CodecName = read_desktop(&format!("{text:?}")).unwrap();
        assert_eq!(to_value(&read), json!(text));
    }
    for text in [
        r#""thickness""#,
        r#"":thickness""#,
        r#""Sldprt:flag""#,
        r#""sldprt:""#,
        r#""sldprt: \u00a0""#,
        r#""sld prt:flag""#,
    ] {
        refuses::<CodecName>(text);
    }
    assert_eq!(
        CodecName::new(&crate::codec_id!("f3d"), "distance"),
        Some(crate::codec_name!("f3d:distance"))
    );
    assert_eq!(CodecName::new(&crate::codec_id!("f3d"), " "), None);
}

#[test]
fn a_native_arm_that_holds_a_codec_name_refuses_other_text() {
    use crate::design::names::GenerationRole;
    use crate::design::options::NativeOptions;
    use crate::design::selection::SelectionRule;
    refuses::<SelectionRule>(r#"{"kind": "native", "value": "tangent_curves"}"#);
    refuses::<GenerationRole>(r#"{"kind": "other", "value": "lip"}"#);
    refuses::<NativeOptions>(
        r#"{"thickness": {"kind": "bool", "value": {"kind": "literal", "value": true}}}"#,
    );
    let rule: SelectionRule =
        read_desktop(r#"{"kind": "native", "value": "nx:tangent_curves"}"#).unwrap();
    assert_eq!(
        rule,
        SelectionRule::Native(crate::codec_name!("nx:tangent_curves"))
    );
}

#[test]
fn unit_system_omits_an_unstated_angle_and_refuses_null() {
    use crate::design::units::{UnitSymbol, UnitSystem};
    let units = UnitSystem {
        length: UnitSymbol::In,
        angle: None,
        mass: None,
        time: None,
    };
    let value = cadmpeg_core::serde_erase::json::to_value(&units).unwrap();
    assert_eq!(value, cadmpeg_core::json!({"length": "in"}));
    assert_eq!(
        cadmpeg_core::serde_erase::json::from_value::<UnitSystem>(value).unwrap(),
        units
    );
    refuses::<UnitSystem>(r#"{"length":"in","angle":null}"#);
}

/// A boundary use states its direction and its ends only where the source
/// gives them, and refuses `null` for either.
#[test]
fn a_boundary_use_omits_an_unstated_direction_and_fragment_ends() {
    let whole = BoundaryUse::whole(id("sketch-entity", 1));
    let entity = to_value(&whole.entity);
    assert_eq!(to_value(&whole), json!({"entity": entity}));
    let piece = fixtures::sketch_region().outer.remove(1);
    let written = to_value(&piece);
    assert_eq!(written["reversed"], json!(true));
    assert_eq!(
        written["fragment"],
        json!({"index": 0, "count": 2, "ends": [{"u": 1.0, "v": 0.0}, {"u": 1.0, "v": 2.0}]})
    );
    assert_eq!(
        read_desktop::<BoundaryUse>(&written.to_string()).unwrap(),
        piece
    );
    refuses::<BoundaryUse>(&json!({"entity": entity, "reversed": null}).to_string());
    refuses::<BoundaryUse>(&json!({"entity": entity, "direction": "reverse"}).to_string());
    let point = json!({"u": 1.0, "v": 0.0});
    refuses::<BoundaryUse>(&json!({"entity": entity, "ends": [point, point]}).to_string());
    let fragment = |ends: serde_json::Value| {
        json!({"entity": entity, "fragment": {"index": 0, "count": 2, "ends": ends}}).to_string()
    };
    refuses::<BoundaryUse>(&fragment(serde_json::Value::Null));
    refuses::<BoundaryUse>(&fragment(json!([point])));
}

/// A loop of a sketch's inventory is `unread` with no value, or its boundary.
#[test]
fn a_sketch_loop_is_unread_or_a_boundary() {
    assert_eq!(to_value(&SketchLoop::Unread), json!({"kind": "unread"}));
    let entity = to_value(&id::<crate::design::ids::SketchEntityId>(
        "sketch-entity",
        1,
    ));
    assert_eq!(
        to_value(&SketchLoop::Boundary(vec![BoundaryUse::whole(id(
            "sketch-entity",
            1
        ))])),
        json!({"kind": "boundary", "value": [{"entity": entity}]})
    );
    refuses::<SketchLoop>(r#"{"kind": "unread", "value": []}"#);
    refuses::<SketchLoop>(r#"{"kind": "unread", "value": null}"#);
    refuses::<SketchLoop>(r#"{"kind": "boundary"}"#);
    refuses::<SketchLoop>(r#"{"kind": "boundary", "value": [], "extra": 1}"#);
}

/// A region picked by loop index writes every index list, also an empty one.
#[test]
fn a_loop_region_pick_names_its_loops_by_index() {
    let sketch = id::<crate::design::ids::SketchId>("sketch", 1);
    let target = PickTarget::SketchLoopRegion {
        sketch: sketch.clone(),
        outer: 0,
        holes: Vec::new(),
    };
    let sketch = to_value(&sketch);
    assert_eq!(
        to_value(&target),
        json!({"kind": "sketch_loop_region", "value": {"sketch": sketch, "outer": 0, "holes": []}})
    );
    refuses::<PickTarget>(
        &json!({"kind": "sketch_loop_region", "value": {"sketch": sketch, "outer": 0}}).to_string(),
    );
    refuses::<PickTarget>(
        &json!({"kind": "sketch_loop_region", "value": {"sketch": sketch, "outer": -1, "holes": []}})
            .to_string(),
    );
    refuses::<PickTarget>(
        &json!({"kind": "sketch_loop_region", "value": {"sketch": sketch, "outer": 0, "holes": [], "loops": []}})
            .to_string(),
    );
}

/// `Picked.resolution` records alias and structured unresolved evidence, and
/// rejects null fields or extra payloads.
#[test]
fn a_pick_resolution_keeps_structured_alias_and_unresolved_forms() {
    let edge = EntityRef::Edge(id("edge", 1));
    let mut alias = picked(1);
    alias.resolved = Some(vec![edge.clone()]);
    alias.resolution = Some(PickResolution::Alias);
    let alias_json = json::to_string(&alias).unwrap();
    let back: Picked = read_desktop(&alias_json).unwrap();
    assert_eq!(back, alias);

    for reason in [
        UnresolvedPickReason::NotFound,
        UnresolvedPickReason::ConflictingIdentities,
        UnresolvedPickReason::MultipleCandidates,
        UnresolvedPickReason::DifferentEvaluation,
    ] {
        let mut unresolved = picked(2);
        unresolved.resolution = Some(PickResolution::Unresolved(UnresolvedPick {
            reason,
            candidates: (reason == UnresolvedPickReason::MultipleCandidates)
                .then(|| vec![edge.clone()]),
        }));
        let written = json::to_string(&unresolved).unwrap();
        let back: Picked = read_desktop(&written).unwrap();
        assert_eq!(back, unresolved);
    }

    let base = to_value(&picked(3));
    let with_resolution = |value: serde_json::Value| {
        let mut object = base.as_object().unwrap().clone();
        object.insert("resolution".to_owned(), value);
        serde_json::Value::Object(object).to_string()
    };
    assert!(refuses::<Picked>(&with_resolution(json!(null))).contains("null"));
    refuses::<Picked>(&with_resolution(json!({"kind": "alias", "value": null})));
    refuses::<Picked>(&with_resolution(
        json!({"kind": "unresolved", "reason": "other"}),
    ));
    assert!(refuses::<Picked>(&with_resolution(
        json!({"kind": "unresolved", "reason": "not_found", "candidates": null})
    ))
    .contains("null"));
}
