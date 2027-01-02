// SPDX-License-Identifier: Apache-2.0
//! The order of the placement statements in `docs/formats/step.md`.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::report::loss::LossKind;

use crate::loss::StepLossCode;
use crate::test_support::exchange::decode_patched;

/// The child definition has the representation #23 and the root #22, both in
/// the context #21. The usage #12 has the `PRODUCT_DEFINITION_SHAPE` #13, and
/// #34 is the origin.
const ASSEMBLY: &str = include_str!("../../../../tests/fixtures/ap242_assembly.p21");

const CONTRADICTED: StepLossCode = StepLossCode::OccurrencePlacementContradicted;
const INFERRED: StepLossCode = StepLossCode::OccurrencePlacementInferred;
const UNREAD: StepLossCode = StepLossCode::OccurrencePlacementUnread;
const UNRESOLVED: StepLossCode = StepLossCode::NauoPlacementUnresolved;

#[derive(Clone, Copy, Debug)]
enum Source {
    Direct,
    UsageItem,
    Link,
    LinkAcrossContexts,
    AssemblyItem,
    /// A relation from a representation that no link joins to a definition.
    LeadsNowhere,
}
use Source::{AssemblyItem, Direct, LeadsNowhere, Link, LinkAcrossContexts, UsageItem};

/// The records of `source` from number `id`, which state the translation `x`,
/// and the item that they add to the representation of the root.
fn records(source: Source, id: u32, x: f64) -> (String, Option<u32>) {
    let [target, own, link, operator, relation, last] =
        [id + 1, id + 2, id + 3, id + 4, id + 5, id + 6];
    let mut text = format!(
        "#{id}=CARTESIAN_POINT('',({x:?},0.,0.));
#{target}=AXIS2_PLACEMENT_3D('',#{id},#32,#33);\n"
    );
    let mut end = own;
    match source {
        Direct => end = 23,
        LeadsNowhere => writeln!(text, "#{own}=SHAPE_REPRESENTATION('',(),#21);").unwrap(),
        Link | LinkAcrossContexts => {
            let context = if matches!(source, Link) { 21 } else { 39 };
            writeln!(
                text,
                "#{own}=SHAPE_REPRESENTATION('',(),#{context});
#{link}=SHAPE_REPRESENTATION_RELATIONSHIP('','',#23,#{own});"
            )
            .unwrap();
        }
        UsageItem | AssemblyItem => {
            writeln!(
                text,
                "#{own}=REPRESENTATION_MAP(#34,#23);
#{link}=MAPPED_ITEM('',#{own},#{target});"
            )
            .unwrap();
            if matches!(source, AssemblyItem) {
                return (text, Some(link));
            }
            writeln!(
                text,
                "#{relation}=SHAPE_REPRESENTATION('',(#{link}),#21);
#{last}=SHAPE_DEFINITION_REPRESENTATION(#13,#{relation});"
            )
            .unwrap();
            return (text, None);
        }
    }
    writeln!(
        text,
        "#{operator}=ITEM_DEFINED_TRANSFORMATION('','',#34,#{target});
#{relation}=(REPRESENTATION_RELATIONSHIP('','',#{end},#22) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{operator}) SHAPE_REPRESENTATION_RELATIONSHIP());
#{last}=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{relation},#13);"
    )
    .unwrap();
    (text, None)
}

#[derive(Debug, PartialEq)]
enum Placement {
    At(f64),
    Unplaced,
    NoOccurrence,
}
use Placement::{At, NoOccurrence, Unplaced};

fn decode_placement(text: &str, root_items: &[u32]) -> DecodeResult {
    let root_items = root_items
        .iter()
        .map(|item| format!("#{item}"))
        .collect::<Vec<_>>()
        .join(",");
    decode_patched(
        ASSEMBLY,
        &[
            (
                "#38=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#37,#13);",
                "#39=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#20)) REPRESENTATION_CONTEXT('other','3D'));",
            ),
            (
                "#36=ITEM_DEFINED_TRANSFORMATION('','',#34,#35);
#37=(REPRESENTATION_RELATIONSHIP('','',#23,#22) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#36) SHAPE_REPRESENTATION_RELATIONSHIP());\n",
                "",
            ),
            (
                "'root shape',()",
                &format!("'root shape',({root_items})"),
            ),
        ],
        text,
    )
}

/// The placement of the usage and the losses about it, in the order of their
/// codes.
fn answer(text: &str, root_items: &[u32]) -> (Placement, BTreeSet<LossKind>) {
    let result = decode_placement(text, root_items);
    let placement = result
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.name.as_deref() == Some("Placed child"))
        .map_or(NoOccurrence, |occurrence| {
            occurrence
                .transform
                .map_or(Unplaced, |transform| At(transform.rows()[0][3]))
        });
    let about_placement = [CONTRADICTED, INFERRED, UNREAD, UNRESOLVED]
        .map(StepLossCode::kind)
        .into_iter()
        .chain([cadmpeg_ir::unknown::part::record_undecoded_kind()])
        .collect::<BTreeSet<_>>();
    let charged = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.clone())
        .filter(|code| about_placement.contains(code))
        .collect();
    (placement, charged)
}

/// Asserts the answer for `stated` in both orders of the records, which are
/// also both orders of the record numbers.
#[track_caller]
fn assert_answer(stated: &[(Source, f64)], placement: &Placement, losses: &[StepLossCode]) {
    let mut expected = losses
        .iter()
        .map(|code| code.kind())
        .collect::<BTreeSet<_>>();
    if *placement == NoOccurrence {
        expected.insert(cadmpeg_ir::unknown::part::record_undecoded_kind());
    }
    let mut ordered = stated.to_vec();
    for _ in 0..2 {
        let mut text = String::new();
        let mut root_items = Vec::new();
        for (id, &(source, x)) in (100..).step_by(10).zip(&ordered) {
            let (records, item) = records(source, id, x);
            text.push_str(&records);
            root_items.extend(item);
        }
        let (found, charged) = answer(&text, &root_items);
        assert_eq!(found, *placement, "{ordered:?}");
        assert_eq!(charged, expected, "{ordered:?}");
        ordered.reverse();
    }
}

/// Each pair of sources: the placement, then the losses where both state 25,
/// and where the second states 40.
#[test]
fn every_pair_of_sources_has_the_answer_of_the_stronger_one() {
    let pairs: [(Source, Source, Placement, &[_], &[_]); 13] = [
        (Direct, Direct, NoOccurrence, &[], &[]),
        (Direct, UsageItem, NoOccurrence, &[], &[]),
        (UsageItem, UsageItem, NoOccurrence, &[], &[]),
        (Direct, Link, At(25.0), &[], &[CONTRADICTED]),
        (Direct, LinkAcrossContexts, At(25.0), &[], &[CONTRADICTED]),
        (Direct, AssemblyItem, At(25.0), &[], &[]),
        (UsageItem, Link, At(25.0), &[], &[CONTRADICTED]),
        (
            UsageItem,
            LinkAcrossContexts,
            At(25.0),
            &[],
            &[CONTRADICTED],
        ),
        (UsageItem, AssemblyItem, At(25.0), &[], &[]),
        (Link, LinkAcrossContexts, At(25.0), &[], &[CONTRADICTED]),
        (Link, AssemblyItem, At(25.0), &[], &[CONTRADICTED]),
        (
            LinkAcrossContexts,
            AssemblyItem,
            At(25.0),
            &[INFERRED],
            &[INFERRED, CONTRADICTED],
        ),
        (
            LeadsNowhere,
            LeadsNowhere,
            Unplaced,
            &[UNRESOLVED],
            &[UNRESOLVED],
        ),
    ];
    for (first, second, placement, agreeing, contradicting) in &pairs {
        assert_answer(&[(*first, 25.0), (*second, 25.0)], placement, agreeing);
        assert_answer(&[(*first, 25.0), (*second, 40.0)], placement, contradicting);
    }
    assert_answer(&[(Link, 25.0), (Link, 25.0)], &At(25.0), &[]);
    assert_answer(&[(Link, 25.0), (Link, 40.0)], &Unplaced, &[UNRESOLVED]);
    assert_answer(
        &[(LinkAcrossContexts, 25.0), (LinkAcrossContexts, 25.0)],
        &At(25.0),
        &[INFERRED],
    );
    assert_answer(
        &[(LinkAcrossContexts, 25.0), (LinkAcrossContexts, 40.0)],
        &Unplaced,
        &[UNRESOLVED],
    );
    assert_answer(
        &[(AssemblyItem, 25.0), (AssemblyItem, 25.0)],
        &At(25.0),
        &[INFERRED],
    );
    assert_answer(
        &[(AssemblyItem, 25.0), (AssemblyItem, 40.0)],
        &Unplaced,
        &[UNRESOLVED],
    );
}

#[test]
fn a_relation_that_leads_nowhere_is_named_beside_the_source_that_places_the_usage() {
    for (source, losses) in [
        (Direct, &[UNREAD][..]),
        (UsageItem, &[UNREAD]),
        (Link, &[UNREAD]),
        (LinkAcrossContexts, &[INFERRED, UNREAD]),
        (AssemblyItem, &[INFERRED, UNREAD]),
    ] {
        assert_answer(&[(source, 25.0), (LeadsNowhere, 40.0)], &At(25.0), losses);
    }
}

/// A rank with several statements states nothing, and the next rank places the
/// usage. The statements that differ from the placement are still named.
#[test]
fn a_rank_with_several_statements_leaves_the_usage_to_the_next_rank() {
    let links = [(Link, 25.0), (Link, 40.0)];
    for (next, x, losses) in [
        (LinkAcrossContexts, 60.0, &[INFERRED, CONTRADICTED][..]),
        (AssemblyItem, 25.0, &[INFERRED, CONTRADICTED]),
        (AssemblyItem, 60.0, &[INFERRED, CONTRADICTED]),
    ] {
        assert_answer(&[links[0], links[1], (next, x)], &At(x), losses);
    }
}

#[test]
fn agreeing_links_count_as_one_statement() {
    assert_answer(&[(Link, 25.0), (Link, 25.0), (Link, 25.0)], &At(25.0), &[]);
    assert_answer(
        &[
            (LinkAcrossContexts, 25.0),
            (LinkAcrossContexts, 25.0),
            (LinkAcrossContexts, 25.0),
        ],
        &At(25.0),
        &[INFERRED],
    );
    assert_answer(
        &[(Link, 25.0), (Link, 25.0), (LinkAcrossContexts, 25.0)],
        &At(25.0),
        &[],
    );
    assert_answer(
        &[(Link, 25.0), (Link, 25.0), (LinkAcrossContexts, 40.0)],
        &At(25.0),
        &[CONTRADICTED],
    );
    assert_answer(
        &[(Link, 25.0), (Link, 25.0), (AssemblyItem, 25.0)],
        &At(25.0),
        &[],
    );
    assert_answer(
        &[(Link, 25.0), (Link, 25.0), (AssemblyItem, 40.0)],
        &At(25.0),
        &[CONTRADICTED],
    );
    assert_answer(
        &[
            (LinkAcrossContexts, 25.0),
            (LinkAcrossContexts, 25.0),
            (AssemblyItem, 25.0),
        ],
        &At(25.0),
        &[INFERRED],
    );
    assert_answer(
        &[
            (LinkAcrossContexts, 25.0),
            (LinkAcrossContexts, 25.0),
            (AssemblyItem, 40.0),
        ],
        &At(25.0),
        &[INFERRED, CONTRADICTED],
    );
    assert_answer(
        &[(Link, 25.0), (Link, 25.0), (Link, 40.0)],
        &Unplaced,
        &[UNRESOLVED],
    );
    assert_answer(
        &[
            (Link, 25.0),
            (Link, 25.0),
            (Link, 40.0),
            (AssemblyItem, 25.0),
        ],
        &At(25.0),
        &[INFERRED, CONTRADICTED],
    );
    // All links are checked against the first link in record order; when that
    // group agrees with the placement, no record in it is charged.
    let ordered = |link_x: [f64; 2]| {
        let mut text = String::new();
        for (id, (source, x)) in
            (100..)
                .step_by(10)
                .zip([(Direct, 25.0), (Link, link_x[0]), (Link, link_x[1])])
        {
            text.push_str(&records(source, id, x).0);
        }
        answer(&text, &[])
    };
    assert_eq!(ordered([25.0008, 25.0014]), (At(25.0), BTreeSet::new()));
    assert_eq!(
        ordered([25.0014, 25.0008]),
        (At(25.0), BTreeSet::from([CONTRADICTED.kind()]))
    );
}

/// Six decimals of a direction move a point one metre away by 0.001 mm.
#[test]
fn placements_that_differ_by_rounding_are_no_contradiction() {
    assert_answer(&[(Direct, 25.0), (Link, 25.0005)], &At(25.0), &[]);
    assert_answer(
        &[(Direct, 25.0), (Link, 25.002)],
        &At(25.0),
        &[CONTRADICTED],
    );
}

/// Two placements each compose two directions rounded to six decimals, giving
/// about 3.5e-6 across four directions; the axis limit is 4e-6.
#[test]
fn placements_that_differ_only_by_a_turn_respect_the_axis_limit() {
    for (angle, expected) in [
        (3.0e-6_f64, BTreeSet::new()),
        (5.0e-6_f64, BTreeSet::from([CONTRADICTED.kind()])),
    ] {
        let (direct, _) = records(Direct, 100, 25.0);
        let (link, _) = records(Link, 110, 25.0);
        let link = link.replace(
            "#111=AXIS2_PLACEMENT_3D('',#110,#32,#33);",
            &format!(
                "#118=DIRECTION('',({:.15},{:.15},0.));\n#111=AXIS2_PLACEMENT_3D('',#110,#32,#118);",
                angle.cos(),
                angle.sin()
            ),
        );
        for text in [format!("{direct}{link}"), format!("{link}{direct}")] {
            assert_eq!(
                answer(&text, &[]),
                (At(25.0), expected.clone()),
                "angle {angle}"
            );
        }
    }
}

#[test]
fn near_equal_assembly_items_count_as_one_and_keep_a_third_different_item() {
    for (first, second, expected) in [(25.0, 25.0005, 25.0), (25.0005, 25.0, 25.0005)] {
        let (a, item_a) = records(AssemblyItem, 100, first);
        let (b, item_b) = records(AssemblyItem, 110, second);
        let text = format!("{a}{b}");
        let items = [item_a.unwrap(), item_b.unwrap()];
        assert_eq!(
            answer(&text, &items),
            (At(expected), BTreeSet::from([INFERRED.kind()])),
            "({first}, {second})"
        );
    }
    assert_answer(
        &[
            (AssemblyItem, 25.0),
            (AssemblyItem, 25.0),
            (AssemblyItem, 40.0),
        ],
        &Unplaced,
        &[UNRESOLVED],
    );
    assert_answer(
        &[
            (AssemblyItem, 25.0),
            (AssemblyItem, 25.0005),
            (AssemblyItem, 40.0),
        ],
        &Unplaced,
        &[UNRESOLVED],
    );
    assert_answer(
        &[
            (AssemblyItem, 25.0),
            (AssemblyItem, 25.0005),
            (AssemblyItem, 25.0012),
        ],
        &Unplaced,
        &[UNRESOLVED],
    );
}

#[test]
fn several_mapped_items_in_one_usage_record_are_ambiguous() {
    for second_x in [25.0, 40.0] {
        let first = records(AssemblyItem, 100, 25.0).0;
        let second = records(AssemblyItem, 110, second_x).0;
        let text = format!(
            "{first}{second}#105=SHAPE_REPRESENTATION('',(#103,#113),#21);\n#106=SHAPE_DEFINITION_REPRESENTATION(#13,#105);\n"
        );
        assert_eq!(
            answer(&text, &[]),
            (
                NoOccurrence,
                BTreeSet::from([cadmpeg_ir::unknown::part::record_undecoded_kind()])
            ),
            "second_x {second_x}"
        );
    }
    // Two records in the same rank: even when the first has two items, both
    // competing records remain opaque.
    let first = records(AssemblyItem, 100, 25.0).0;
    let second = records(AssemblyItem, 110, 40.0).0;
    let other = records(UsageItem, 120, 60.0).0;
    let text = format!(
        "{first}{second}{other}#105=SHAPE_REPRESENTATION('',(#103,#113),#21);\n#106=SHAPE_DEFINITION_REPRESENTATION(#13,#105);\n"
    );
    let result = decode_placement(&text, &[]);
    assert!(result
        .ir()
        .model
        .occurrences
        .iter()
        .all(|occurrence| occurrence.name.as_deref() != Some("Placed child")));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind()));
    let unknowns = result.ir().native_unknowns("step").unwrap();
    let unknown_ids = unknowns
        .iter()
        .map(|record| record.id.as_str())
        .collect::<BTreeSet<_>>();
    assert!(unknown_ids.contains("step:data:shape_definition_representation#106"));
    assert!(unknown_ids.contains("step:data:shape_definition_representation#126"));
}

/// A representation that a plain relationship joins to itself has no second
/// path to another member of its group.
#[test]
fn a_self_link_is_no_cycle() {
    let (text, _) = records(Link, 100, 25.0);
    for member in [23, 102] {
        let text =
            format!("{text}#110=SHAPE_REPRESENTATION_RELATIONSHIP('','',#{member},#{member});");
        assert_eq!(answer(&text, &[]), (At(25.0), BTreeSet::new()), "#{member}");
    }
}

/// The relation of a second usage joins the child's own representation #23 and
/// #102, which the plain link puts in one frame.
#[test]
fn the_relation_of_another_usage_between_two_linked_representations_is_a_transformation() {
    let (text, _) = records(Link, 100, 25.0);
    let text = format!(
        "{text}#110=NEXT_ASSEMBLY_USAGE_OCCURRENCE('occ-2','Second child','',#6,#10,$);
#111=PRODUCT_DEFINITION_SHAPE('','',#110);
#112=ITEM_DEFINED_TRANSFORMATION('','',#34,#35);
#113=(REPRESENTATION_RELATIONSHIP('','',#102,#23) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#112) SHAPE_REPRESENTATION_RELATIONSHIP());
#114=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#113,#111);"
    );
    assert_eq!(
        answer(&text, &[]),
        (Unplaced, BTreeSet::from([UNRESOLVED.kind()]))
    );
}

/// The mapped item of the assembly does not tell which of two usages of the
/// child it places.
#[test]
fn an_assembly_item_places_no_usage_of_a_component_that_the_assembly_uses_twice() {
    let (text, item) = records(AssemblyItem, 100, 25.0);
    let text =
        format!("{text}#110=NEXT_ASSEMBLY_USAGE_OCCURRENCE('occ-2','Second child','',#6,#10,$);");
    assert_eq!(
        answer(&text, item.as_slice()),
        (Unplaced, BTreeSet::from([UNRESOLVED.kind()]))
    );
}

fn decode_crossed(
    root_items: &str,
    child_items: &str,
    ends: &str,
    idt_items: &str,
    extra: &str,
) -> (Option<[[f64; 4]; 4]>, BTreeSet<LossKind>) {
    let result = decode_patched(
        ASSEMBLY,
        &[
            (
                "SHAPE_REPRESENTATION('root shape',(),#21)",
                &format!("SHAPE_REPRESENTATION('root shape',{root_items},#21)"),
            ),
            (
                "SHAPE_REPRESENTATION('child shape',(),#21)",
                &format!("SHAPE_REPRESENTATION('child shape',{child_items},#21)"),
            ),
            (
                "REPRESENTATION_RELATIONSHIP('','',#23,#22)",
                &format!("REPRESENTATION_RELATIONSHIP('','',{ends})"),
            ),
            (
                "ITEM_DEFINED_TRANSFORMATION('','',#34,#35)",
                &format!("ITEM_DEFINED_TRANSFORMATION('','',{idt_items})"),
            ),
        ],
        extra,
    );
    let matrix = result
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.name.as_deref() == Some("Placed child"))
        .and_then(|occurrence| occurrence.transform)
        .map(cadmpeg_ir::transform::Transform::rows);
    let about_placement = [CONTRADICTED, INFERRED, UNREAD, UNRESOLVED]
        .map(StepLossCode::kind)
        .into_iter()
        .collect::<BTreeSet<_>>();
    let charged = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.clone())
        .filter(|code| about_placement.contains(code))
        .collect();
    (matrix, charged)
}

fn assert_matrix_close(actual: [[f64; 4]; 4], expected: [[f64; 4]; 4], context: &str) {
    for row in 0..4 {
        for column in 0..4 {
            assert!(
                (actual[row][column] - expected[row][column]).abs() < 1.0e-12,
                "{context}: [{row}][{column}] actual {} expected {}",
                actual[row][column],
                expected[row][column]
            );
        }
    }
}

/// Pose #41 translates by (10, 20, 30) and turns +90 degrees about z (z =
/// (0, 0, 1), x = (0, 1, 0), so y = z x x = (-1, 0, 0)). When items are crossed
/// and the other item is the identity (explicit or omitted axes), #41 is taken
/// as the pose for both endpoint orders and both item positions.
#[test]
fn crossed_items_with_one_identity_take_the_other_item_as_the_pose() {
    let expected = [
        [0.0, -1.0, 0.0, 10.0],
        [1.0, 0.0, 0.0, 20.0],
        [0.0, 0.0, 1.0, 30.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    for (label, id_axes) in [("explicit", "#32,#33"), ("omitted", "$,$")] {
        let extra = format!(
            "#40=CARTESIAN_POINT('',(10.,20.,30.));
#41=AXIS2_PLACEMENT_3D('',#40,#32,#43);
#42=AXIS2_PLACEMENT_3D('',#30,{id_axes});
#43=DIRECTION('',(0.,1.,0.));"
        );
        for (case, root, child, ends, idt) in [
            (
                "parent_first_id_first",
                "(#41)",
                "(#42)",
                "#22,#23",
                "#42,#41",
            ),
            (
                "parent_first_id_second",
                "(#42)",
                "(#41)",
                "#22,#23",
                "#41,#42",
            ),
            (
                "child_first_id_second",
                "(#41)",
                "(#42)",
                "#23,#22",
                "#41,#42",
            ),
            (
                "child_first_id_first",
                "(#42)",
                "(#41)",
                "#23,#22",
                "#42,#41",
            ),
        ] {
            let (matrix, losses) = decode_crossed(root, child, ends, idt, &extra);
            assert_matrix_close(
                matrix.expect("placement"),
                expected,
                &format!("{label}/{case}"),
            );
            assert_eq!(losses, BTreeSet::from([INFERRED.kind()]), "{label}/{case}");
        }
    }
}

/// A displacement below `TRANSLATION_ROUNDING` (0.001 mm) or a rotation below
/// `AXIS_ROUNDING` (4e-6 rad) is a pose, not the identity, so endpoint order
/// stays.
#[test]
fn crossed_items_with_a_small_displacement_or_turn_are_not_treated_as_identity() {
    let shift = "#40=CARTESIAN_POINT('',(0.0005,0.,0.));
#41=AXIS2_PLACEMENT_3D('',#40,#32,#33);";
    let (matrix, losses) = decode_crossed("(#35)", "(#41)", "#22,#23", "#41,#35", shift);
    assert_matrix_close(
        matrix.expect("placement"),
        [
            [1.0, 0.0, 0.0, -24.9995],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
        "small shift",
    );
    assert_eq!(losses, BTreeSet::from([INFERRED.kind()]));

    let angle = 3.0e-6_f64;
    let turn = format!(
        "#40=DIRECTION('',({:.15},{:.15},0.));
#41=AXIS2_PLACEMENT_3D('',#30,#32,#40);",
        angle.cos(),
        angle.sin()
    );
    let (matrix, losses) = decode_crossed("(#35)", "(#41)", "#22,#23", "#41,#35", &turn);
    // rep_1 is parent with #35 = T(25, 0, 0), rep_2 is child with #41 = R_z(angle).
    // Endpoint order gives R_z(angle) * T(-25, 0, 0).
    assert_matrix_close(
        matrix.expect("placement"),
        [
            [angle.cos(), -angle.sin(), 0.0, -25.0 * angle.cos()],
            [angle.sin(), angle.cos(), 0.0, -25.0 * angle.sin()],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
        "small turn",
    );
    assert_eq!(losses, BTreeSet::from([INFERRED.kind()]));
}

/// With two non-identity poses (#41 at x = 10 and #35 at x = 25), crossed items
/// keep the endpoint order and report an inferred placement.
#[test]
fn crossed_items_with_two_poses_keep_endpoint_order() {
    let extra = "#40=CARTESIAN_POINT('',(10.,0.,0.));
#41=AXIS2_PLACEMENT_3D('',#40,#32,#33);";
    for (case, root, child, ends, expected_x) in [
        ("parent_first", "(#35)", "(#41)", "#22,#23", -15.0),
        ("child_first", "(#41)", "(#35)", "#23,#22", 15.0),
    ] {
        let (matrix, losses) = decode_crossed(root, child, ends, "#41,#35", extra);
        assert_eq!(matrix.expect("placement")[0][3], expected_x, "{case}");
        assert_eq!(losses, BTreeSet::from([INFERRED.kind()]), "{case}");
    }
}

/// A half turn equals its own inverse, yet one item is the identity and the
/// other is a non-identity pose, so the assumption loss is still charged.
#[test]
fn crossed_items_with_a_half_turn_and_identity_still_charge_the_assumption() {
    let extra = "#40=CARTESIAN_POINT('',(0.,-14.,0.));
#41=DIRECTION('',(0.,0.,-1.));
#42=AXIS2_PLACEMENT_3D('',#40,#41,#33);";
    let (matrix, losses) = decode_crossed("(#34)", "(#42)", "#22,#23", "#42,#34", extra);
    assert_matrix_close(
        matrix.expect("placement"),
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, -1.0, 0.0, -14.0],
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
        "half turn",
    );
    assert_eq!(losses, BTreeSet::from([INFERRED.kind()]));
}

/// When items are not crossed (in order, or listed by both ends or neither),
/// the crossed-identity rule does not apply even when one item is the identity.
#[test]
fn non_crossed_items_with_one_identity_follow_endpoint_order() {
    for (case, root, child, ends, idt) in [
        (
            "parent_first_ordered",
            "(#34)",
            "(#35)",
            "#22,#23",
            "#34,#35",
        ),
        (
            "child_first_ordered",
            "(#34)",
            "(#35)",
            "#23,#22",
            "#35,#34",
        ),
        (
            "parent_first_both_list_item1",
            "(#34,#35)",
            "(#34)",
            "#22,#23",
            "#34,#35",
        ),
        (
            "parent_first_neither_lists_item1",
            "(#35)",
            "()",
            "#22,#23",
            "#34,#35",
        ),
        (
            "child_first_both_list_item2",
            "(#34)",
            "(#34,#35)",
            "#23,#22",
            "#35,#34",
        ),
        (
            "child_first_neither_lists_item2",
            "()",
            "(#34)",
            "#23,#22",
            "#35,#34",
        ),
    ] {
        let (matrix, losses) = decode_crossed(root, child, ends, idt, "");
        assert_eq!(matrix.expect("placement")[0][3], -25.0, "{case}");
        assert_eq!(losses, BTreeSet::new(), "{case}");
    }
}

/// The crossed-identity rule runs before `decide` compares statements.
#[test]
fn crossed_items_change_agreement_and_contradiction_before_decide() {
    // Direct (rank 1) is crossed with #34 (identity) and #35 (25):
    // endpoint order gave -25; crossed-identity gives +25 with INFERRED.
    for (case, link_x, expected_losses) in [
        (
            "contradiction_goes_away",
            25.0,
            BTreeSet::from([INFERRED.kind()]),
        ),
        (
            "contradiction_appears",
            -25.0,
            BTreeSet::from([INFERRED.kind(), CONTRADICTED.kind()]),
        ),
    ] {
        let (link, _) = records(Link, 100, link_x);
        let (matrix, losses) = decode_crossed("(#35)", "(#34)", "#22,#23", "#34,#35", &link);
        assert_eq!(matrix.expect("placement")[0][3], 25.0, "{case}");
        assert_eq!(losses, expected_losses, "{case}");
    }

    // Two links of rank 2: crossed link gives +25 (was -25), matching the
    // uncrossed link at +25, so they agree and place the usage in both orders.
    // Entity order decides which agreeing link `decide` keeps first.
    let crossed_link = |id: u32| {
        format!(
            "#{id}=SHAPE_REPRESENTATION('',(#34),#21);
#{srr}=SHAPE_REPRESENTATION_RELATIONSHIP('','',#23,#{id});
#{idt}=ITEM_DEFINED_TRANSFORMATION('','',#34,#35);
#{rrwt}=(REPRESENTATION_RELATIONSHIP('','',#22,#{id}) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{idt}) SHAPE_REPRESENTATION_RELATIONSHIP());
#{cdsr}=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{rrwt},#13);",
            srr = id + 1,
            idt = id + 2,
            rrwt = id + 3,
            cdsr = id + 4,
        )
    };
    let (uncrossed_link, _) = records(Link, 110, 25.0);
    for (case, extra, expected_losses) in [
        (
            "crossed_first",
            format!("{}\n{uncrossed_link}", crossed_link(102)),
            BTreeSet::from([INFERRED.kind()]),
        ),
        (
            "uncrossed_first",
            format!("{uncrossed_link}\n{}", crossed_link(122)),
            BTreeSet::new(),
        ),
    ] {
        let result = decode_patched(
            ASSEMBLY,
            &[
                (
                    "#38=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#37,#13);",
                    "",
                ),
                (
                    "#36=ITEM_DEFINED_TRANSFORMATION('','',#34,#35);
#37=(REPRESENTATION_RELATIONSHIP('','',#23,#22) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#36) SHAPE_REPRESENTATION_RELATIONSHIP());\n",
                    "",
                ),
                (
                    "SHAPE_REPRESENTATION('root shape',(),#21)",
                    "SHAPE_REPRESENTATION('root shape',(#35),#21)",
                ),
            ],
            &extra,
        );
        let x = result
            .ir()
            .model
            .occurrences
            .iter()
            .find(|occurrence| occurrence.name.as_deref() == Some("Placed child"))
            .and_then(|occurrence| occurrence.transform)
            .expect("placed occurrence")
            .rows()[0][3];
        assert_eq!(x, 25.0, "{case}");
        let about_placement = [CONTRADICTED, INFERRED, UNREAD, UNRESOLVED]
            .map(StepLossCode::kind)
            .into_iter()
            .collect::<BTreeSet<_>>();
        let charged: BTreeSet<_> = result
            .report()
            .losses
            .iter()
            .map(|loss| loss.code.clone())
            .filter(|code| about_placement.contains(code))
            .collect();
        assert_eq!(charged, expected_losses, "{case}");
    }
}
