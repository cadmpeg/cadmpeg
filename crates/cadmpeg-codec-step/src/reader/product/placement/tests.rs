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
    let links_only = |link_x: [f64; 3]| {
        let mut text = String::new();
        for (id, x) in (100..).step_by(10).zip(link_x) {
            text.push_str(&records(Link, id, x).0);
        }
        answer(&text, &[])
    };
    assert_eq!(
        links_only([25.0008, 25.0, 25.0014]),
        (At(25.0008), BTreeSet::new())
    );
    assert_eq!(
        links_only([25.0, 25.0008, 25.0014]),
        (Unplaced, BTreeSet::from([UNRESOLVED.kind()]))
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

#[test]
fn unresolvable_usage_mapped_items_are_named_once_per_representation() {
    let unread_item = |id: u32, target_rep: u32, target: u32| {
        format!(
            "#{}=REPRESENTATION_MAP(#34,#{target_rep});\n#{id}=MAPPED_ITEM('',#{},#{target});\n",
            id - 1,
            id - 1
        )
    };
    let loss_messages = |result: &DecodeResult, code: StepLossCode| {
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == code.kind())
            .map(|loss| loss.message.clone())
            .collect::<Vec<_>>()
    };
    let placement_warnings = |result: &DecodeResult| {
        loss_messages(result, StepLossCode::DecodeWarning)
            .into_iter()
            .filter(|message| message.contains("placement"))
            .collect::<Vec<_>>()
    };
    let second_child_rep = "#120=SHAPE_REPRESENTATION('',(#34),#21);\n#121=SHAPE_DEFINITION_REPRESENTATION(#11,#120);\n";
    let bad_point = "#100=CARTESIAN_POINT('',(0.,0.,0.));\n";

    // One unresolvable item, unplaced and placed by a direct relation.
    for with_direct in [false, true] {
        let direct = if with_direct {
            records(Direct, 130, 25.0).0
        } else {
            String::new()
        };
        let text = format!(
            "{bad_point}{}#105=SHAPE_REPRESENTATION('',(#103),#21);\n#106=SHAPE_DEFINITION_REPRESENTATION(#13,#105);\n{direct}",
            unread_item(103, 23, 100)
        );
        let result = decode_placement(&text, &[]);
        let warnings = placement_warnings(&result);
        assert_eq!(warnings.len(), 1, "with_direct {with_direct}: {warnings:?}");
        assert!(warnings[0].contains("#105") && warnings[0].contains("#103"));
        let code = if with_direct { UNREAD } else { UNRESOLVED };
        let usage_losses = loss_messages(&result, code);
        assert_eq!(usage_losses.len(), 1, "{usage_losses:?}");
        assert!(usage_losses[0].contains("#106") && !usage_losses[0].contains("#103"));
    }

    // Several unresolvable items in one representation, shared by two usages,
    // both unplaced and placed by direct relations.
    for with_direct in [false, true] {
        let direct = if with_direct {
            format!(
                "{}{}",
                records(Direct, 130, 25.0).0,
                records(Direct, 140, 40.0).0.replace("#13", "#201")
            )
        } else {
            String::new()
        };
        let text = format!(
            "{bad_point}{second_child_rep}{}{}#105=SHAPE_REPRESENTATION('',(#103,#113),#21);\n#106=SHAPE_DEFINITION_REPRESENTATION(#13,#105);\n#200=NEXT_ASSEMBLY_USAGE_OCCURRENCE('occ-2','Second child','',#6,#10,$);\n#201=PRODUCT_DEFINITION_SHAPE('','',#200);\n#206=SHAPE_DEFINITION_REPRESENTATION(#201,#105);\n{direct}",
            unread_item(103, 23, 100),
            unread_item(113, 120, 100),
        );
        let result = decode_placement(&text, &[]);
        let warnings = placement_warnings(&result);
        assert_eq!(warnings.len(), 1, "with_direct {with_direct}: {warnings:?}");
        assert!(
            warnings[0].contains("#105")
                && warnings[0].contains("#103")
                && warnings[0].contains("#113"),
            "{warnings:?}"
        );
        let code = if with_direct { UNREAD } else { UNRESOLVED };
        let usage_losses = loss_messages(&result, code);
        assert_eq!(usage_losses.len(), 2, "{usage_losses:?}");
        for (sdr, other_sdr) in [("#106", "#206"), ("#206", "#106")] {
            let entry = usage_losses
                .iter()
                .find(|msg| msg.contains(sdr))
                .expect("usage loss names its SDR");
            assert!(
                !entry.contains("#103") && !entry.contains("#113") && !entry.contains(other_sdr),
                "{entry}"
            );
        }
    }

    // One valid item and one unresolvable item in the same representation.
    let valid_item = records(AssemblyItem, 110, 25.0).0.replace("#23", "#120");
    let text = format!(
        "{bad_point}{second_child_rep}{}{valid_item}#105=SHAPE_REPRESENTATION('',(#103,#113),#21);\n#106=SHAPE_DEFINITION_REPRESENTATION(#13,#105);\n",
        unread_item(103, 23, 100),
    );
    let result = decode_placement(&text, &[]);
    let placed = result
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.name.as_deref() == Some("Placed child"))
        .and_then(|occurrence| occurrence.transform)
        .map(|transform| transform.rows()[0][3]);
    assert_eq!(placed, Some(25.0));
    let warnings = placement_warnings(&result);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("#105") && warnings[0].contains("#103"));
    let unread = loss_messages(&result, UNREAD);
    assert_eq!(unread.len(), 1, "{unread:?}");
    assert!(unread[0].contains("#106") && !unread[0].contains("#103"));

    // An item with an invalid placement is already reported once and is not
    // repeated in a representation warning.
    let overflowing_item = concat!(
        "#100=CARTESIAN_POINT('',(1.0E308,0.,0.));\n",
        "#101=AXIS2_PLACEMENT_3D('',#100,#32,#33);\n",
        "#104=CARTESIAN_POINT('',(-1.0E308,0.,0.));\n",
        "#107=AXIS2_PLACEMENT_3D('',#104,#32,#33);\n",
        "#102=REPRESENTATION_MAP(#101,#23);\n",
        "#103=MAPPED_ITEM('',#102,#107);\n",
    );
    let text = format!(
        "{overflowing_item}#105=SHAPE_REPRESENTATION('',(#103),#21);\n#106=SHAPE_DEFINITION_REPRESENTATION(#13,#105);\n"
    );
    let result = decode_placement(&text, &[]);
    let warnings = placement_warnings(&result);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("#103") && !warnings[0].contains("#105"));
    let unresolved = loss_messages(&result, UNRESOLVED);
    assert_eq!(unresolved.len(), 1, "{unresolved:?}");
    assert!(unresolved[0].contains("#106") && !unresolved[0].contains("#103"));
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
