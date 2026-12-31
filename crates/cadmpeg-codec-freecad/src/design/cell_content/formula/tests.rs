// SPDX-License-Identifier: Apache-2.0
use std::collections::HashMap;

use cadmpeg_ir::design::units::Quantity;

use super::{
    parse, Kind, Node, Origin, Path, Python, Reference, Scope, Unparsed, Value, MAX_NESTING,
    MAX_TOKENS,
};

const REAL: Kind = Kind::Quantity(Quantity::REAL);
const LENGTH: Kind = Kind::Quantity(Quantity::LENGTH);
const ANGLE: Kind = Kind::Quantity(Quantity::ANGLE);
const AREA: Kind = Kind::Quantity(Quantity::AREA);

#[derive(Default)]
struct Names {
    paths: HashMap<String, Value>,
    range: Option<Vec<Value>>,
    assumed: bool,
}

impl Names {
    fn insert(&mut self, name: &str, kind: Kind, python: Python) {
        self.paths.insert(name.to_owned(), Value::new(kind, python));
    }
}

impl Scope for Names {
    fn path(&mut self, path: &Path) -> Value {
        self.paths
            .get(&path.components.join("."))
            .copied()
            .unwrap_or(Value::new(Kind::Unknown, Python::Object))
    }

    fn range(&mut self, _from: &str, _to: &str) -> Option<Vec<Value>> {
        self.range.clone()
    }

    fn assume_integer(&mut self) {
        self.assumed = true;
    }
}

fn kind_in(text: &str, scope: &mut Names) -> Kind {
    parse(text)
        .unwrap_or_else(|unparsed| panic!("{text:?}: {unparsed:?}"))
        .kind(scope)
}

fn kind(text: &str) -> Kind {
    kind_in(text, &mut Names::default())
}

fn path(text: &str) -> Path {
    match parse(text) {
        Ok(Node::Path(path)) => path,
        other => panic!("{text:?} is no path: {other:?}"),
    }
}

#[test]
fn operators_follow_the_unit_rules() {
    assert_eq!(kind("1 mm + 2 mm"), LENGTH);
    assert_eq!(kind("1 mm + 2 °"), Kind::Unknown);
    assert_eq!(kind("(5 mm)^2"), AREA);
    assert_eq!(kind("(5 mm)^0.5"), Kind::Unknown);
    assert_eq!(kind("2^0.5"), REAL);
    assert_eq!(kind("7 mm % 2"), LENGTH);
    assert_eq!(kind("7 % 2 mm"), Kind::Unknown);
    assert_eq!(kind("1 mm < 2 mm"), Kind::Boolean);
    assert_eq!(kind("1 > 2 ? 3 mm : 4 mm"), LENGTH);
    assert_eq!(kind("1 > 2 ? 3 mm : 4"), Kind::Unknown);
}

#[test]
fn text_times_a_number_of_unstated_value_takes_it_as_an_int() {
    for text in [
        "<<a>> * Cell",
        "<<a>> * average(Cell; 3)",
        "<<a>> * max(Cell; 2)",
        "<<a>> * 2^Cell",
        "<<a>> * (Cell > 1 ? 2 : Cell)",
    ] {
        let mut scope = Names::default();
        scope.insert("Cell", REAL, Python::Unsettled);
        assert_eq!(kind_in(text, &mut scope), Kind::Text, "{text:?}");
        assert!(scope.assumed, "{text:?}");
    }
}

#[test]
fn an_aggregate_of_constants_is_its_value() {
    let mut scope = Names::default();
    assert_eq!(kind_in("<<a>> * average(2; 3)", &mut scope), Kind::Unknown);
    for text in [
        "<<a>> * average(2; 4)",
        "<<a>> * sum(1.5; 1.5)",
        "<<a>> * max(1; 2.0)",
    ] {
        assert_eq!(kind_in(text, &mut scope), Kind::Text, "{text:?}");
    }
    assert!(!scope.assumed);
}

#[test]
fn functions_follow_the_unit_rules() {
    assert_eq!(kind("abs(-5 mm)"), LENGTH);
    assert_eq!(kind("trunc(5.5)"), REAL);
    assert_eq!(kind("tan(30 °)"), REAL);
    assert_eq!(kind("tan(30 mm)"), Kind::Unknown);
    assert_eq!(kind("atan(1)"), ANGLE);
    assert_eq!(kind("atan2(1 mm; 2 mm)"), ANGLE);
    assert_eq!(kind("sqrt(4 mm^2)"), LENGTH);
    assert_eq!(kind("sqrt(4 mm)"), Kind::Unknown);
    assert_eq!(kind("mod(7 mm, 2)"), LENGTH);
    assert_eq!(kind("mod(7 mm; 2 mm)"), REAL);
    assert_eq!(
        kind("mod(7; 2 mm)"),
        Kind::Quantity(Quantity::of(-1, 0, 0, 0))
    );
    assert_eq!(
        kind("pow(2 mm; 3)"),
        Kind::Quantity(Quantity::of(3, 0, 0, 0))
    );
    assert_eq!(kind("hypot(3 mm; 4 mm)"), LENGTH);
    assert_eq!(kind("max(3 mm; 4 mm)"), LENGTH);
    assert_eq!(kind("max(3 mm; 4 °)"), Kind::Unknown);
    assert_eq!(kind("unknownfn(3)"), Kind::Unknown);
}

#[test]
fn a_path_records_its_object_and_property() {
    let own = path(".A1");
    assert_eq!(own.origin, Origin::Own);
    assert_eq!(own.components, ["A1"]);

    let other = path("Sheet.w");
    assert_eq!(other.origin, Origin::Named);
    assert_eq!(other.components, ["Sheet", "w"]);

    let labelled = path("<<My sheet\\>>>.w");
    assert_eq!(labelled.origin, Origin::Label);
    assert_eq!(labelled.components, ["My sheet", "w"]);

    assert_eq!(path("Doc#Sheet.w").origin, Origin::Outside);
    assert_eq!(path("Doc#<<My sheet>>.w").origin, Origin::Outside);
    assert_eq!(path("Sheet.<<Sub.>>.w").origin, Origin::Outside);
    assert_eq!(path(".<<Sub.>>.w").origin, Origin::Outside);
    assert!(path("Sheet.w[0]").indexed);
    assert_eq!(
        path("Box.Placement.Base.x").components,
        ["Box", "Placement", "Base", "x"]
    );
    assert_eq!(path("$A$1").components, ["$A$1"]);

    let unit_alias = path("<<Data>>.H");
    assert_eq!(unit_alias.origin, Origin::Label);
    assert_eq!(unit_alias.components, ["Data", "H"]);
    assert_eq!(path("Sheet.H").components, ["Sheet", "H"]);
    assert_eq!(path("Sheet.H.Value").components, ["Sheet", "H", "Value"]);
    assert_eq!(path("Obj.Sub.m").components, ["Obj", "Sub", "m"]);
    assert_eq!(path(".H").origin, Origin::Own);
    assert_eq!(path(".H").components, ["H"]);
    assert_eq!(path("Sheet.e").components, ["Sheet", "e"]);
    assert_eq!(path("Sheet.pi").components, ["Sheet", "pi"]);
    assert!(path("<<Data>>.H[0]").indexed);
    assert_eq!(path("<<Data>>.H[0]").components, ["Data", "H"]);
    for rejected in ["<<Data>>.°", "<<Data>>.'", "<<Data>>.\""] {
        assert_eq!(
            parse(rejected).err(),
            Some(Unparsed::Syntax),
            "{rejected:?}"
        );
    }
    assert!(matches!(parse("H").unwrap(), Node::Unit(_)));
    assert!(matches!(
        parse("2 H").unwrap(),
        Node::Number {
            text: "2",
            unit: Some(_)
        }
    ));
}

#[test]
fn a_path_spans_its_text() {
    let text = "2 * Sheet.w + 1";
    let node = parse(text).unwrap();
    let [Reference::Path(path)] = node.references()[..] else {
        panic!("one path");
    };
    assert_eq!(&text[path.span.clone()], "Sheet.w");
}

#[test]
fn text_the_parser_refuses_is_unparsed() {
    for text in ["2 +", "(2", "a b", "$", "2 mm mm", "f()", "1 ? 2"] {
        assert_eq!(parse(text).err(), Some(Unparsed::Syntax), "{text:?}");
    }
    let deep = format!("{}1{}", "(".repeat(100), ")".repeat(100));
    assert_eq!(parse(&deep).err(), Some(Unparsed::Limit));
}

#[test]
fn formula_limits_cover_unit_groups_and_token_collection() {
    let groups = "(".repeat(MAX_NESTING);
    let closes = ")".repeat(MAX_NESTING);
    assert_eq!(
        parse(&format!("1 {groups}mm{closes}")).err(),
        Some(Unparsed::Limit)
    );
    let long = format!("{}1", "1+".repeat(MAX_TOKENS / 2));
    assert_eq!(parse(&long).err(), Some(Unparsed::Limit));
}
