// SPDX-License-Identifier: Apache-2.0

use std::fmt::Write;

use super::{compose, resolve_relative, Resolved, Stage};
use crate::layers::Layers;
use crate::test_support::{parse_layer, with_context};
use crate::text::syntax::{Layer, Value};

fn layer(text: &str) -> Layer {
    with_context(text.as_bytes(), |ctx| {
        parse_layer(ctx, text.as_bytes()).unwrap()
    })
}

fn stage_paths(text: &str) -> Vec<String> {
    let layers = Layers::single(layer(text));
    with_context(text.as_bytes(), |ctx| {
        let stage = compose(ctx, &layers).unwrap();
        stage.prims.iter().map(|prim| prim.path.clone()).collect()
    })
}

fn with_stage<T>(text: &str, run: impl FnOnce(&Stage<'_>) -> T) -> T {
    let layers = Layers::single(layer(text));
    with_context(text.as_bytes(), |ctx| run(&compose(ctx, &layers).unwrap()))
}

#[test]
fn relative_paths_resolve_against_their_prim() {
    assert_eq!(resolve_relative("/A/B", "../C"), "/A/C");
    assert_eq!(resolve_relative("/A/B", "C"), "/A/B/C");
    assert_eq!(resolve_relative("/A/B", ".x"), "/A/B.x");
    assert_eq!(resolve_relative("/A", "../B.x"), "/B.x");
    assert_eq!(resolve_relative("/A", "/Z"), "/Z");
    assert_eq!(resolve_relative("/A/B", "."), "/A/B");
    assert_eq!(resolve_relative("/A/B", "./../C"), "/A/C");
    assert_eq!(resolve_relative("/A/B", ""), "");
}

#[test]
fn the_traversal_holds_defined_active_prims() {
    let paths = stage_paths(
        "#usda 1.0\nclass \"C\" {\n}\nover \"O\" {\n}\ndef \"A\"\n{\n    def \"B\" {\n    }\n    def \"Off\" (\n        active = false\n    )\n    {\n        def \"Child\" {\n        }\n    }\n}\n",
    );
    assert_eq!(paths, ["/A", "/A/B"]);
}

#[test]
fn the_selected_variant_adds_its_opinions() {
    let text = "#usda 1.0\ndef \"A\" (\n    variants = {\n        string shape = \"round\"\n    }\n)\n{\n    float size = 1\n    variantSet \"shape\" = {\n        \"round\" {\n            float size = 2\n            float radius = 3\n            def \"Disc\" {\n            }\n        }\n        \"square\" {\n            def \"Plate\" {\n            }\n        }\n    }\n}\n";
    with_stage(text, |stage| {
        let paths: Vec<_> = stage.prims.iter().map(|prim| prim.path.as_str()).collect();
        assert_eq!(paths, ["/A", "/A/Disc"]);
        let prim = &stage.prims[0];
        let value = |name| match prim.resolve(name) {
            Some(Resolved::Default(Value::Number(number), _)) => number.float,
            other => panic!("{name}: {other:?}"),
        };
        assert_eq!(value("size"), 1.0);
        assert_eq!(value("radius"), 3.0);
        assert_eq!(stage.tally.unselected_variants, 1);
    });
}

#[test]
fn a_selection_in_a_referenced_prim_selects_a_local_variant() {
    let text = "#usda 1.0\nclass \"Base\" (\n    variants = {\n        string v = \"b\"\n    }\n)\n{\n}\ndef \"A\" (\n    references = </Base>\n)\n{\n    variantSet \"v\" = {\n        \"a\" {\n            def \"FromA\" {\n            }\n        }\n        \"b\" {\n            def \"FromB\" {\n            }\n        }\n    }\n}\n";
    assert_eq!(stage_paths(text), ["/A", "/A/FromB"]);
}

#[test]
fn internal_references_compose_and_remap_paths() {
    let text = "#usda 1.0\nclass \"Proto\"\n{\n    rel material:binding = </Proto/Looks/M>\n    def \"Part\" {\n    }\n    def \"Looks\" {\n        def \"M\" {\n        }\n    }\n}\ndef \"A\" (\n    references = </Proto>\n)\n{\n    def \"Local\" {\n    }\n}\n";
    with_stage(text, |stage| {
        let paths: Vec<_> = stage.prims.iter().map(|prim| prim.path.as_str()).collect();
        assert_eq!(
            paths,
            ["/A", "/A/Local", "/A/Part", "/A/Looks", "/A/Looks/M"]
        );
        assert_eq!(
            stage.prims[0].relationship_targets("material:binding"),
            ["/A/Looks/M"]
        );
    });
}

#[test]
fn a_reference_drops_targets_outside_its_root_and_an_inherit_keeps_them() {
    let text = "#usda 1.0\nclass \"Proto\"\n{\n    rel inside = </Proto/Looks>\n    rel outside = </Shared>\n    def \"Looks\" {\n    }\n}\nclass \"Base\"\n{\n    rel outside = </Shared>\n}\ndef \"Shared\" {\n}\ndef \"A\" (\n    references = </Proto>\n)\n{\n}\ndef \"B\" (\n    inherits = </Base>\n)\n{\n}\n";
    with_stage(text, |stage| {
        let a = stage.find("/A").expect("A");
        assert_eq!(a.relationship_targets("inside"), ["/A/Looks"]);
        assert!(a.relationship_targets("outside").is_empty());
        let b = stage.find("/B").expect("B");
        assert_eq!(b.relationship_targets("outside"), ["/Shared"]);
    });
}

#[test]
fn arcs_that_meet_again_add_their_sites_once() {
    const RUNGS: usize = 40;
    let mut text = String::from("#usda 1.0\n");
    for rung in 0..RUNGS {
        for side in ["L", "R"] {
            let next = rung + 1;
            write!(
                text,
                "class \"{side}{rung}\" (\n    inherits = [</L{next}>, </R{next}>]\n)\n{{\n    int v{rung} = 1\n}}\n"
            )
            .unwrap();
        }
    }
    for side in ["L", "R"] {
        write!(
            text,
            "class \"{side}{RUNGS}\"\n{{\n    append rel r = </{side}>\n}}\n"
        )
        .unwrap();
    }
    text.push_str("def \"A\" (\n    inherits = [</L0>, </R0>]\n)\n{\n}\n");
    with_stage(&text, |stage| {
        let prim = stage.find("/A").expect("A");
        assert_eq!(prim.sites.len(), 1 + 2 * (RUNGS + 1));
        assert_eq!(prim.relationship_targets("r"), ["/R", "/L"]);
        assert!(prim.has_attribute(&format!("v{}", RUNGS - 1)));
        assert!(stage.tally.cycles.is_empty());
    });
}

#[test]
fn a_variant_reached_by_two_arcs_counts_once_for_the_prim() {
    let text = "#usda 1.0\nclass \"Base\"\n{\n    variantSet \"v\" = {\n        \"a\" {\n        }\n    }\n}\nclass \"L\" (\n    inherits = </Base>\n)\n{\n}\nclass \"R\" (\n    inherits = </Base>\n)\n{\n}\ndef \"A\" (\n    inherits = [</L>, </R>]\n)\n{\n}\n";
    with_stage(text, |stage| {
        assert_eq!(stage.tally.unselected_variants, 4);
    });
}

#[test]
fn cyclic_inheritance_adds_each_class_once() {
    let mut text = String::from("#usda 1.0\n");
    for (name, parent) in [("B", "T"), ("T", "B")] {
        writeln!(text, "class \"{name}\" (\n    inherits = </{parent}>\n)\n{{\n    append rel r = </{name}>\n    variantSet \"v\" = {{\n        \"a\" {{\n        }}\n    }}\n}}").unwrap();
    }
    text.push_str("def \"A\" (\n    inherits = [</B>, </T>]\n)\n{\n}\n");
    with_stage(&text, |stage| {
        let prim = stage.find("/A").expect("A");
        assert_eq!(prim.sites.len(), 3);
        assert_eq!(prim.relationship_targets("r"), ["/A"]);
        assert_eq!(stage.tally.unselected_variants, 6);
        assert!(stage.tally.cycles.contains("/A"));
    });
}

#[test]
fn a_cycle_below_arcs_that_meet_again_adds_each_site_once() {
    const RUNGS: usize = 40;
    let mut text = String::from("#usda 1.0\n");
    for rung in 0..RUNGS {
        let next = rung + 1;
        for side in ["L", "R"] {
            write!(
                text,
                "class \"{side}{rung}\" (\n    inherits = [</L{next}>, </R{next}>]\n)\n{{\n    variantSet \"v\" = {{\n        \"a\" {{\n        }}\n    }}\n}}\n"
            )
            .unwrap();
        }
    }
    for side in ["L", "R"] {
        write!(
            text,
            "class \"{side}{RUNGS}\" (\n    inherits = </{side}0>\n)\n{{\n}}\n"
        )
        .unwrap();
    }
    text.push_str("def \"A\" (\n    inherits = [</L0>, </R0>]\n)\n{\n}\n");
    with_stage(&text, |stage| {
        let prim = stage.find("/A").expect("A");
        assert_eq!(prim.sites.len(), 1 + 2 * (RUNGS + 1));
        assert!(stage.tally.cycles.contains("/A"));
    });
}

#[test]
fn a_missing_reference_target_is_tallied_after_an_inherit_arc() {
    let text =
        "#usda 1.0\ndef \"A\" (\n    inherits = </Missing>\n    references = </Missing>\n)\n{\n}\n";
    with_stage(text, |stage| {
        assert!(stage.tally.missing_targets.contains("/Missing"));
    });
}

#[test]
fn a_target_that_an_ancestor_arc_can_add_is_unresolved() {
    let text = "#usda 1.0\ndef \"Lib\" (\n    references = </Other>\n)\n{\n}\ndef \"Other\"\n{\n}\ndef \"A\" (\n    references = </Lib/Part>\n    inherits = </Gone>\n)\n{\n}\n";
    with_stage(text, |stage| {
        assert!(stage.tally.unresolved_targets.contains("/Lib/Part"));
        assert!(!stage.tally.unresolved_targets.contains("/Gone"));
        assert!(stage.tally.missing_targets.is_empty());
    });
}

#[test]
fn a_whole_stage_holds_no_prim_outside_its_traversal() {
    let text = "#usda 1.0\ndef \"A\"\n{\n    def \"B\" (\n        active = false\n    )\n    {\n    }\n}\nclass \"C\"\n{\n}\n";
    with_stage(text, |stage| {
        assert!(stage.holds_no_prim("/Missing"));
        assert!(stage.holds_no_prim("/A/Missing"));
        assert!(!stage.holds_no_prim("/A"));
        assert!(!stage.holds_no_prim("/A/B"));
        assert!(!stage.holds_no_prim("/A/B/D"));
        assert!(!stage.holds_no_prim("/C"));
    });
}

#[test]
fn instances_share_a_prototype_key_and_ignore_local_children() {
    let text = "#usda 1.0\nclass \"Proto\"\n{\n    def \"Part\" {\n    }\n}\ndef \"I1\" (\n    instanceable = true\n    references = </Proto>\n)\n{\n    def \"Override\" {\n    }\n}\ndef \"I2\" (\n    instanceable = true\n    references = </Proto>\n)\n{\n}\n";
    with_stage(text, |stage| {
        let paths: Vec<_> = stage.prims.iter().map(|prim| prim.path.as_str()).collect();
        assert_eq!(paths, ["/I1", "/I1/Part", "/I2", "/I2/Part"]);
        assert_eq!(stage.prims[0].instance_key, stage.prims[2].instance_key);
        assert!(stage.prims[0].instance_key.is_some());
        assert_eq!(stage.prims[1].in_instance, Some((0, "Part".to_owned())));
        assert!(stage.tally.instance_overrides.contains("/I1"));
    });
}

#[test]
fn instances_below_an_instance_share_the_key_of_their_prototype() {
    let text = "#usda 1.0\nclass \"Bolt\"\n{\n    def \"Head\" {\n    }\n}\nclass \"Plate\"\n{\n    def \"B1\" (\n        instanceable = true\n        references = </Bolt>\n    )\n    {\n        def \"Override\" {\n        }\n    }\n    def \"B2\" (\n        instanceable = true\n        references = </Bolt>\n    )\n    {\n    }\n}\ndef \"P\" (\n    instanceable = true\n    references = </Plate>\n)\n{\n}\ndef \"B3\" (\n    instanceable = true\n    references = </Bolt>\n)\n{\n}\n";
    with_stage(text, |stage| {
        let nested: Vec<_> = stage
            .prims
            .iter()
            .map(|prim| {
                let below = prim.nested.as_ref().map(|(_, below)| below.as_str());
                (prim.path.as_str(), below)
            })
            .collect();
        assert_eq!(
            nested,
            [
                ("/P", None),
                ("/P/B1", Some("")),
                ("/P/B1/Head", Some("Head")),
                ("/P/B2", Some("")),
                ("/P/B2/Head", Some("Head")),
                ("/B3", None),
                ("/B3/Head", None),
            ]
        );
        let key = |at: usize| stage.prims[at].nested.as_ref().map(|(key, _)| key.clone());
        assert_eq!(key(1), key(4));
        assert_eq!(key(1), stage.prims[5].instance_key);
        assert!(stage.tally.instance_overrides.contains("/P/B1"));
    });
}

#[test]
fn a_time_sampled_attribute_resolves_to_its_default_or_first_sample() {
    let text = "#usda 1.0\ndef \"A\"\n{\n    float a = 5\n    float a.timeSamples = {\n        2: 3,\n        1: 4,\n    }\n    float b.timeSamples = {\n        2: 3,\n        1: 4,\n    }\n    float c = None\n}\n";
    with_stage(text, |stage| {
        let prim = &stage.prims[0];
        assert!(
            matches!(prim.resolve("a"), Some(Resolved::Default(Value::Number(number), _)) if number.float == 5.0)
        );
        assert!(
            matches!(prim.resolve("b"), Some(Resolved::FirstSample(Value::Number(number), _)) if number.float == 4.0)
        );
        assert!(matches!(prim.resolve("c"), Some(Resolved::Blocked)));
        assert!(prim.is_animated("a"));
        assert!(prim.resolve("d").is_none());
    });
}

#[test]
fn reorder_statements_order_children() {
    let paths = stage_paths(
        "#usda 1.0\nreorder rootPrims = [\"B\", \"A\"]\ndef \"A\"\n{\n    reorder nameChildren = [\"Z\", \"Y\"]\n    def \"Y\" {\n    }\n    def \"Z\" {\n    }\n}\ndef \"B\" {\n}\n",
    );
    assert_eq!(paths, ["/B", "/A", "/A/Z", "/A/Y"]);
}

#[test]
fn a_reorder_statement_keeps_an_unnamed_item_behind_its_predecessor() {
    for (order, expected) in [
        ("BA", "XBAY"),
        ("AB", "XAYB"),
        ("YX", "YBXA"),
        ("BZB", "XAYB"),
        ("", "XAYB"),
    ] {
        let order: Vec<String> = order.chars().map(String::from).collect();
        let list: Vec<String> = "XAYB".chars().map(String::from).collect();
        let ordered = super::reorder(list, order.iter().map(String::as_str), String::as_str);
        assert_eq!(ordered.concat(), expected, "{order:?}");
    }
}

fn targets_over_a_class(statements: &str) -> Vec<String> {
    let text = format!("#usda 1.0\nclass \"Base\"\n{{\n    rel r = [</A>, </B>, </C>]\n}}\ndef \"P\" (\n    inherits = </Base>\n)\n{{\n{statements}\n}}\n");
    with_stage(&text, |stage| {
        stage.find("/P").expect("P").relationship_targets("r")
    })
}

#[test]
fn relationship_list_operations_apply_to_the_weaker_targets() {
    for (statements, expected) in [
        ("rel r", "/A /B /C"),
        ("delete rel r = </B>", "/A /C"),
        ("delete rel r = [</A>, </B>, </C>]", ""),
        ("prepend rel r = </C>", "/C /A /B"),
        ("append rel r = </A>", "/B /C /A"),
        ("add rel r = [</A>, </D>]", "/A /B /C /D"),
        ("reorder rel r = [</C>, </A>]", "/C /A /B"),
        ("reorder rel r = [</C>, </B>]", "/A /C /B"),
        ("reorder rel r = [</A>, </C>]", "/A /B /C"),
        ("rel r = </D>", "/D"),
        ("rel r = None", ""),
        (
            "prepend rel r = </D>\ndelete rel r = [</A>, </D>]",
            "/D /B /C",
        ),
    ] {
        assert_eq!(
            targets_over_a_class(statements).join(" "),
            expected,
            "{statements}"
        );
    }
}

#[test]
fn a_deleted_target_is_compared_after_its_path_is_mapped() {
    let text = "#usda 1.0\nclass \"Proto\"\n{\n    rel r = [</Proto/X>, </Proto/Y>]\n}\ndef \"P\" (\n    references = </Proto>\n)\n{\n    delete rel r = </P/X>\n}\n";
    with_stage(text, |stage| {
        let prim = stage.find("/P").expect("P");
        assert_eq!(prim.relationship_targets("r"), ["/P/Y"]);
    });
}

#[test]
fn a_connection_that_a_stronger_site_deletes_or_puts_first_changes_the_source() {
    for (statement, expected) in [
        ("delete float x.connect = </S.a>", vec!["/S.b"]),
        ("prepend float x.connect = </S.b>", vec!["/S.b", "/S.a"]),
        ("float x.connect = None", vec![]),
    ] {
        let text = format!("#usda 1.0\nclass \"Base\"\n{{\n    float x.connect = [</S.a>, </S.b>]\n}}\ndef \"P\" (\n    inherits = </Base>\n)\n{{\n    {statement}\n}}\n");
        with_stage(&text, |stage| {
            let prim = stage.find("/P").expect("P");
            assert_eq!(prim.connections("x"), expected, "{statement}");
        });
    }
}

#[test]
fn a_chain_of_selections_settles() {
    let mut text = String::from("#usda 1.0\ndef \"A\" (\n    variants = {\n        string s0 = \"on\"\n    }\n    variantSets = [");
    text.push_str("\"s0\", \"s1\", \"s2\", \"s3\", \"s4\", \"s5\", \"s6\"]\n)\n{\n");
    for set in 0..6 {
        write!(
            text,
            "    variantSet \"s{set}\" = {{\n        \"on\" (\n            variants = {{\n                string s{} = \"on\"\n            }}\n        ) {{\n        }}\n    }}\n",
            set + 1
        )
        .unwrap();
    }
    text.push_str("    variantSet \"s6\" = {\n        \"on\" {\n            def \"Last\" {\n            }\n        }\n    }\n}\n");
    with_stage(&text, |stage| {
        assert!(stage.find("/A/Last").is_some());
        assert_eq!(stage.tally.unselected_variants, 0);
    });
}

#[test]
fn an_instance_key_holds_the_strongest_choice_of_each_variant_set() {
    let text = "#usda 1.0\nclass \"Proto\" (\n    variants = {\n        string size = \"big\"\n    }\n    variantSets = \"size\"\n)\n{\n    variantSet \"size\" = {\n        \"big\" {\n        }\n        \"small\" {\n        }\n    }\n}\ndef \"I1\" (\n    instanceable = true\n    references = </Proto>\n)\n{\n}\ndef \"I2\" (\n    instanceable = true\n    references = </Proto>\n    variants = {\n        string size = \"small\"\n    }\n)\n{\n}\n";
    with_stage(text, |stage| {
        let key = |path| stage.find(path).unwrap().instance_key.clone();
        assert!(key("/I1").is_some());
        assert_ne!(key("/I1"), key("/I2"));
    });
}

#[test]
fn selections_that_swing_are_tallied() {
    let class = "class \"R\" (\n    variants = {\n        string T = \"a\"\n    }\n    variantSets = \"T\"\n)\n{\n    variantSet \"T\" = {\n        \"a\" (\n            variants = {\n                string S = \"x\"\n            }\n        ) {\n        }\n        \"b\" {\n        }\n    }\n}\n";
    // The choice of `S` goes away with the variant `a` that makes it.
    let swings = "def \"A\" (\n    references = </R>\n    variantSets = \"S\"\n)\n{\n    variantSet \"S\" = {\n        \"x\" (\n            variants = {\n                string T = \"b\"\n            }\n        ) {\n        }\n    }\n}\n";
    let [alone, both] = ["", swings].map(|prim| {
        with_stage(&format!("#usda 1.0\n{class}{prim}"), |stage| {
            stage.tally.unselected_variants
        })
    });
    assert_eq!(alone, 1);
    assert!(both > alone, "{both}");
}
