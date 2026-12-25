// SPDX-License-Identifier: Apache-2.0
//! Compared rows of two bodies and of two documents.
//!
//! A value measured on both sides compares within its tolerance. A value
//! measured on one side and unavailable on the other disagrees when the
//! unavailable category is `input` or `undefined`, and is not compared for
//! `budget`, `unsupported` or `placement`. Values unavailable on both sides
//! compare by their candidates of the same reading, else by their reason
//! codes when both categories are `input` or `undefined`.

use cadmpeg_ir::topology::BodyKind;

use super::{Operand, PlacementClass, Placements, Row, Rule};
use crate::aggregate::{corners, lower_bound};
use crate::reason::{Category, CompareCause};
use crate::report::{BodyMeasures, Histogram, MeasureReport};
use crate::value::{
    BoxKind, BoxValue, Candidate, Measured, Point, Quantity, Reading, Scalar, Unavailable, Unit,
};

#[derive(Debug, Clone, Copy)]
pub(super) struct Context {
    pub(super) floor: f64,
    pub(super) scale: f64,
}

impl Context {
    pub(super) fn length_bound(&self, magnitude: f64, errors: f64) -> f64 {
        2.0 * errors + self.floor * magnitude.max(self.scale)
    }

    fn tolerance(&self, dimension: i32, values: [f64; 2], errors: [Errors; 2]) -> f64 {
        let [a, b] = values;
        let magnitude = a.abs().max(b.abs()).max(self.scale.powi(dimension));
        errors[0].numeric
            + errors[0].model
            + errors[1].numeric
            + errors[1].model
            + self.floor * magnitude
    }
}

#[derive(Debug, Clone, Copy)]
struct Errors {
    numeric: f64,
    model: f64,
}

fn measured_errors<T>(value: &Measured<T>) -> Errors {
    Errors {
        numeric: value.numeric_error().get(),
        model: value.model_uncertainty().get(),
    }
}

fn candidate_errors<T>(value: &Candidate<T>) -> Errors {
    Errors {
        numeric: value.numeric_error().get(),
        model: value.model_uncertainty().get(),
    }
}

/// The scalar components a value compares by, with the suffix of each one's
/// quantity name.
trait Components {
    const SUFFIXES: &'static [&'static str];

    fn component(&self, index: usize) -> f64;
}

impl Components for Scalar {
    const SUFFIXES: &'static [&'static str] = &[""];

    fn component(&self, _: usize) -> f64 {
        self.value.get()
    }
}

impl Components for Point {
    const SUFFIXES: &'static [&'static str] = &[".x", ".y", ".z"];

    fn component(&self, index: usize) -> f64 {
        let point = self.value.get();
        [point.x, point.y, point.z][index]
    }
}

impl Components for BoxValue {
    const SUFFIXES: &'static [&'static str] =
        &[".min.x", ".min.y", ".min.z", ".max.x", ".max.y", ".max.z"];

    fn component(&self, index: usize) -> f64 {
        let (low, high) = (self.min.get(), self.max.get());
        [low.x, low.y, low.z, high.x, high.y, high.z][index]
    }
}

const fn reading_name(reading: Reading) -> &'static str {
    match reading {
        Reading::FaceSense => "face_sense",
        Reading::LoopWinding => "loop_winding",
        Reading::Declared => "declared",
        Reading::Complement => "complement",
    }
}

pub(super) const fn kind_name(kind: BodyKind) -> &'static str {
    match kind {
        BodyKind::Solid => "solid",
        BodyKind::Sheet => "sheet",
        BodyKind::Wire => "wire",
        BodyKind::General => "general",
    }
}

const fn box_kind_name(kind: BoxKind) -> &'static str {
    match kind {
        BoxKind::Tight => "tight",
        BoxKind::Conservative => "conservative",
    }
}

#[derive(Clone, Copy)]
struct Quantum<'a> {
    name: &'a str,
    unit: Unit,
    dimension: i32,
}

#[derive(Clone, Copy, PartialEq)]
enum Fact<'a> {
    Number(f64),
    Flag(bool),
    Count(usize),
    Text(&'a str),
    Texts(&'a [&'static str]),
}

impl From<Fact<'_>> for Operand {
    fn from(fact: Fact<'_>) -> Self {
        match fact {
            Fact::Number(value) => Self::Number(value),
            Fact::Flag(value) => Self::Flag(value),
            Fact::Count(value) => Self::Count(value),
            Fact::Text(text) => Self::Text(text.to_owned()),
            Fact::Texts(texts) => {
                Self::Texts(texts.iter().map(|text| (*text).to_owned()).collect())
            }
        }
    }
}

struct Line<'a> {
    name: &'a str,
    reading: Option<Reading>,
    suffix: &'static str,
    unit: Option<Unit>,
    a: Option<Fact<'a>>,
    b: Option<Fact<'a>>,
    difference: Option<f64>,
    tolerance: Option<f64>,
    rule: Rule,
    agrees: Option<bool>,
    cause: Option<CompareCause>,
}

impl From<Line<'_>> for Row {
    fn from(line: Line<'_>) -> Self {
        let mut quantity = line.name.to_owned();
        if let Some(reading) = line.reading {
            quantity.push('.');
            quantity.push_str(reading_name(reading));
        }
        quantity.push_str(line.suffix);
        Self {
            quantity,
            unit: line.unit,
            a: line.a.map(Operand::from),
            b: line.b.map(Operand::from),
            difference: line.difference,
            tolerance: line.tolerance,
            rule: line.rule,
            agrees: line.agrees,
            cause: line.cause,
        }
    }
}

/// What receives the rows of a comparison.
trait Rows {
    fn put(&mut self, line: Line<'_>);
}

impl Rows for Vec<Row> {
    fn put(&mut self, line: Line<'_>) {
        self.push(line.into());
    }
}

#[derive(Default)]
struct Verdict {
    /// A row compares a numeric quantity.
    comparable: bool,
    /// A row disagrees.
    disagrees: bool,
}

impl Rows for Verdict {
    fn put(&mut self, line: Line<'_>) {
        self.comparable |= line.rule.numeric() && line.agrees.is_some();
        self.disagrees |= line.agrees == Some(false);
    }
}

fn not_compared(name: &str, unit: Option<Unit>, cause: CompareCause) -> Line<'_> {
    Line {
        name,
        reading: None,
        suffix: "",
        unit,
        a: None,
        b: None,
        difference: None,
        tolerance: None,
        rule: Rule::NotCompared,
        agrees: None,
        cause: Some(cause),
    }
}

fn exact<'a>(name: &'a str, a: Fact<'a>, b: Fact<'a>) -> Line<'a> {
    Line {
        name,
        reading: None,
        suffix: "",
        unit: None,
        a: Some(a),
        b: Some(b),
        difference: None,
        tolerance: None,
        rule: Rule::Exact,
        agrees: Some(a == b),
        cause: None,
    }
}

fn equal_rows<T: Components>(
    quantum: Quantum<'_>,
    reading: Option<Reading>,
    values: [&T; 2],
    errors: [Errors; 2],
    context: &Context,
    rows: &mut impl Rows,
) {
    for (index, suffix) in T::SUFFIXES.iter().enumerate() {
        let [a, b] = values.map(|value| value.component(index));
        let tolerance = context.tolerance(quantum.dimension, [a, b], errors);
        let difference = (a - b).abs();
        rows.put(Line {
            name: quantum.name,
            reading,
            suffix,
            unit: Some(quantum.unit),
            a: Some(Fact::Number(a)),
            b: Some(Fact::Number(b)),
            difference: Some(difference),
            tolerance: Some(tolerance),
            rule: Rule::Equal,
            agrees: Some(difference <= tolerance),
            cause: None,
        });
    }
}

const fn decided(category: Category) -> bool {
    matches!(category, Category::Input | Category::Undefined)
}

fn one_sided<'a, T>(
    quantum: Quantum<'a>,
    unavailable: &'a Unavailable<T>,
    measured_first: bool,
) -> Line<'a> {
    if !decided(unavailable.category()) {
        return not_compared(quantum.name, Some(quantum.unit), CompareCause::Unavailable);
    }
    let measured = Fact::Text("measured");
    let code = Fact::Text(unavailable.reason().code());
    if measured_first {
        exact(quantum.name, measured, code)
    } else {
        exact(quantum.name, code, measured)
    }
}

fn quantity_rows<T: Components>(
    quantum: Quantum<'_>,
    pair: [Option<&Quantity<T>>; 2],
    context: &Context,
    rows: &mut impl Rows,
) {
    match pair {
        [None, None] => {}
        [Some(_), None] | [None, Some(_)] => rows.put(exact(
            quantum.name,
            Fact::Flag(pair[0].is_some()),
            Fact::Flag(pair[1].is_some()),
        )),
        [Some(Quantity::Measured(a)), Some(Quantity::Measured(b))] => {
            let (first, second, errors) = same_reading(a, b);
            equal_rows(quantum, None, [first, second], errors, context, rows);
        }
        [Some(Quantity::Measured(_)), Some(Quantity::Unavailable(b))] => {
            rows.put(one_sided(quantum, b, true));
        }
        [Some(Quantity::Unavailable(a)), Some(Quantity::Measured(_))] => {
            rows.put(one_sided(quantum, a, false));
        }
        [Some(Quantity::Unavailable(a)), Some(Quantity::Unavailable(b))] => {
            let mut found = false;
            for candidate in a.candidates() {
                let Some(other) = b
                    .candidates()
                    .iter()
                    .find(|other| other.reading() == candidate.reading())
                else {
                    continue;
                };
                found = true;
                equal_rows(
                    quantum,
                    Some(candidate.reading()),
                    [candidate.value(), other.value()],
                    [candidate_errors(candidate), candidate_errors(other)],
                    context,
                    rows,
                );
            }
            if found {
                return;
            }
            if decided(a.category()) && decided(b.category()) {
                rows.put(exact(
                    quantum.name,
                    Fact::Text(a.reason().code()),
                    Fact::Text(b.reason().code()),
                ));
            } else {
                rows.put(not_compared(
                    quantum.name,
                    Some(quantum.unit),
                    CompareCause::Unavailable,
                ));
            }
        }
    }
}

fn same_reading<'a, T>(a: &'a Measured<T>, b: &'a Measured<T>) -> (&'a T, &'a T, [Errors; 2]) {
    let main = (
        a.value(),
        b.value(),
        [measured_errors(a), measured_errors(b)],
    );
    if a.reading() == b.reading() {
        return main;
    }
    if let Some(reading) = a.reading() {
        if let Some(other) = b.candidates().iter().find(|c| c.reading() == reading) {
            return (
                a.value(),
                other.value(),
                [measured_errors(a), candidate_errors(other)],
            );
        }
    }
    if let Some(reading) = b.reading() {
        if let Some(other) = a.candidates().iter().find(|c| c.reading() == reading) {
            return (
                other.value(),
                b.value(),
                [candidate_errors(other), measured_errors(b)],
            );
        }
    }
    main
}

fn bbox_rows(pair: [&Quantity<BoxValue>; 2], context: &Context, rows: &mut impl Rows) {
    let quantum = Quantum {
        name: "bbox",
        unit: Unit::Millimeter,
        dimension: 1,
    };
    let [Quantity::Measured(a), Quantity::Measured(b)] = pair else {
        quantity_rows(quantum, [Some(pair[0]), Some(pair[1])], context, rows);
        return;
    };
    let (a, b, errors) = same_reading(a, b);
    if a.kind == BoxKind::Tight && b.kind == BoxKind::Tight {
        equal_rows(quantum, None, [a, b], errors, context, rows);
        return;
    }
    let [kind_a, kind_b] = [a.kind, b.kind].map(|kind| Fact::Text(box_kind_name(kind)));
    let lower = [lower_bound(a), lower_bound(b)];
    if lower.iter().all(Option::is_none) {
        let mut row = not_compared("bbox", Some(Unit::Millimeter), CompareCause::NoLowerBound);
        row.a = Some(kind_a);
        row.b = Some(kind_b);
        rows.put(row);
        return;
    }
    let mut violation: f64 = 0.0;
    let mut magnitude: f64 = 0.0;
    for (inner, other) in [(lower[0], b), (lower[1], a)] {
        let Some(inner) = inner else {
            continue;
        };
        let outer = corners(other);
        for axis in 0..3 {
            violation = violation
                .max(outer.min[axis] - inner.min[axis])
                .max(inner.max[axis] - outer.max[axis]);
            magnitude = magnitude
                .max(outer.min[axis].abs())
                .max(outer.max[axis].abs());
        }
    }
    let tolerance = context.tolerance(1, [magnitude, 0.0], errors);
    rows.put(Line {
        name: "bbox",
        reading: None,
        suffix: "",
        unit: Some(Unit::Millimeter),
        a: Some(kind_a),
        b: Some(kind_b),
        difference: Some(violation),
        tolerance: Some(tolerance),
        rule: Rule::Containment,
        agrees: Some(violation <= tolerance),
        cause: None,
    });
}

fn has_numeric(body: &BodyMeasures) -> bool {
    let measured =
        |quantity: Option<&Quantity<Scalar>>| quantity.is_some_and(|q| q.measured().is_some());
    let point =
        |quantity: Option<&Quantity<Point>>| quantity.is_some_and(|q| q.measured().is_some());
    measured(body.area().as_ref())
        || measured(body.volume().as_ref())
        || measured(body.length().as_ref())
        || point(body.centroid().as_ref())
        || point(body.area_centroid().as_ref())
        || body.bbox().measured().is_some()
}

pub(super) fn signature_only(body: &BodyMeasures) -> bool {
    if has_numeric(body) {
        return false;
    }
    let mut histogram = Histogram::default();
    body.visit(&mut histogram);
    histogram.0.keys().all(|category| decided(*category))
}

pub(super) fn measurable(body: &BodyMeasures) -> bool {
    has_numeric(body) || signature_only(body)
}

fn closed(body: &BodyMeasures) -> bool {
    !body.shells().is_empty() && body.shells().iter().all(|shell| *shell.closed())
}

fn signature_rows(a: &BodyMeasures, b: &BodyMeasures, context: &Context) -> Vec<Row> {
    let row = |name: &'static str, a: Fact<'_>, b: Fact<'_>| {
        Row::from(Line {
            rule: Rule::Signature,
            ..exact(name, a, b)
        })
    };
    let mut rows = vec![
        row(
            "signature.kind",
            Fact::Text(kind_name(*a.kind())),
            Fact::Text(kind_name(*b.kind())),
        ),
        row(
            "signature.faces",
            Fact::Count(*a.faces()),
            Fact::Count(*b.faces()),
        ),
        row(
            "signature.edges",
            Fact::Count(*a.edges()),
            Fact::Count(*b.edges()),
        ),
        row(
            "signature.vertices",
            Fact::Count(*a.vertices()),
            Fact::Count(*b.vertices()),
        ),
    ];
    vertex_box_rows(a, b, context, &mut rows);
    rows.push(row(
        "signature.reasons",
        Fact::Texts(&a.unavailable_codes()),
        Fact::Texts(&b.unavailable_codes()),
    ));
    rows
}

fn vertex_box_rows(a: &BodyMeasures, b: &BodyMeasures, context: &Context, rows: &mut impl Rows) {
    let vertex_box = Quantum {
        name: "signature.vertex_box",
        unit: Unit::Millimeter,
        dimension: 1,
    };
    match [a.vertex_box().as_ref(), b.vertex_box().as_ref()] {
        [None, None] => rows.put(not_compared(
            vertex_box.name,
            Some(vertex_box.unit),
            CompareCause::SignatureUnplaced,
        )),
        pair => quantity_rows(vertex_box, pair, context, rows),
    }
}

pub(super) fn signatures_agree(a: &BodyMeasures, b: &BodyMeasures, context: &Context) -> bool {
    let mut verdict = Verdict::default();
    vertex_box_rows(a, b, context, &mut verdict);
    !verdict.disagrees
}

pub(super) fn quantities_agree(a: &BodyMeasures, b: &BodyMeasures, context: &Context) -> bool {
    let mut verdict = Verdict::default();
    numeric_rows(a, b, context, &mut verdict);
    verdict.comparable && !verdict.disagrees
}

pub(super) fn body_rows(a: &BodyMeasures, b: &BodyMeasures, context: &Context) -> Vec<Row> {
    if signature_only(a) && signature_only(b) {
        return signature_rows(a, b, context);
    }
    let mut rows = Vec::new();
    numeric_rows(a, b, context, &mut rows);
    rows
}

fn numeric_rows(a: &BodyMeasures, b: &BodyMeasures, context: &Context, rows: &mut impl Rows) {
    let area = Quantum {
        name: "area",
        unit: Unit::SquareMillimeter,
        dimension: 2,
    };
    quantity_rows(area, [a.area().as_ref(), b.area().as_ref()], context, rows);
    let volume = Quantum {
        name: "volume",
        unit: Unit::CubicMillimeter,
        dimension: 3,
    };
    quantity_rows(
        volume,
        [a.volume().as_ref(), b.volume().as_ref()],
        context,
        rows,
    );
    for (name, pair) in [
        ("centroid", [a.centroid().as_ref(), b.centroid().as_ref()]),
        (
            "area_centroid",
            [a.area_centroid().as_ref(), b.area_centroid().as_ref()],
        ),
    ] {
        let quantum = Quantum {
            name,
            unit: Unit::Millimeter,
            dimension: 1,
        };
        quantity_rows(quantum, pair, context, rows);
    }
    let length = Quantum {
        name: "length",
        unit: Unit::Millimeter,
        dimension: 1,
    };
    quantity_rows(
        length,
        [a.length().as_ref(), b.length().as_ref()],
        context,
        rows,
    );
    bbox_rows([a.bbox(), b.bbox()], context, rows);
    rows.put(exact(
        "closed",
        Fact::Flag(closed(a)),
        Fact::Flag(closed(b)),
    ));
    if let (Some(first), Some(second)) =
        (*a.orientation().consistent(), *b.orientation().consistent())
    {
        rows.put(exact(
            "orientation.consistent",
            Fact::Flag(first),
            Fact::Flag(second),
        ));
    }
}

pub(super) fn document_rows(
    a: &MeasureReport,
    b: &MeasureReport,
    context: &Context,
    placement: Placements,
    instances: Option<Vec<Row>>,
) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    rows.put(exact(
        "body_count",
        Fact::Count(a.bodies().len()),
        Fact::Count(b.bodies().len()),
    ));
    let (first, second) = (a.document(), b.document());
    if let (Some(left), Some(right)) = (first.area().as_ref(), second.area().as_ref()) {
        if left.measured().is_some() && right.measured().is_some() {
            let quantum = Quantum {
                name: "area",
                unit: Unit::SquareMillimeter,
                dimension: 2,
            };
            quantity_rows(quantum, [Some(left), Some(right)], context, &mut rows);
        }
    }
    if let (Some(left), Some(right)) = (
        first.closed_volume().as_ref(),
        second.closed_volume().as_ref(),
    ) {
        if left.measured().is_some() && right.measured().is_some() {
            let quantum = Quantum {
                name: "closed_volume",
                unit: Unit::CubicMillimeter,
                dimension: 3,
            };
            quantity_rows(quantum, [Some(left), Some(right)], context, &mut rows);
        }
    }
    if let (Some(left), Some(right)) = (first.bbox().as_ref(), second.bbox().as_ref()) {
        bbox_rows([left, right], context, &mut rows);
    }
    let class = |class: PlacementClass| match class {
        PlacementClass::Trivial => "trivial",
        PlacementClass::Occurrences => "occurrences",
    };
    if placement.a == PlacementClass::Trivial && placement.b == PlacementClass::Trivial {
        rows.put(exact(
            "occurrences",
            Fact::Text(class(placement.a)),
            Fact::Text(class(placement.b)),
        ));
    } else if let Some(instances) = instances {
        let mut row = exact(
            "occurrences",
            Fact::Text(class(placement.a)),
            Fact::Text(class(placement.b)),
        );
        row.agrees = None;
        rows.put(row);
        rows.extend(instances);
    } else {
        let mut row = not_compared("occurrences", None, CompareCause::OccurrencePlacement);
        row.a = Some(Fact::Text(class(placement.a)));
        row.b = Some(Fact::Text(class(placement.b)));
        rows.put(row);
    }
    rows
}

#[cfg(test)]
mod tests;
