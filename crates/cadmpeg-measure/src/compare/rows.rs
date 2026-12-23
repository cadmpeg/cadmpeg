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

/// What every tolerance of one comparison reads.
#[derive(Debug, Clone, Copy)]
pub(super) struct Context {
    /// The relative floor.
    pub(super) floor: f64,
    /// The larger document box diagonal.
    pub(super) scale: f64,
}

impl Context {
    /// An upper bound of the tolerance of a length row between values of
    /// magnitude at most `magnitude` whose error terms sum to at most
    /// `errors` on each side.
    pub(super) fn length_bound(&self, magnitude: f64, errors: f64) -> f64 {
        2.0 * errors + self.floor * magnitude.max(self.scale)
    }

    /// `e_a + e_b + u_a + u_b + floor × max(|a|, |b|, L^d)`.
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

/// The two error terms of one value.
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

/// The serialized name of a reading.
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

/// One quantity's measure: its name, unit and dimension.
#[derive(Clone, Copy)]
struct Quantum<'a> {
    name: &'a str,
    unit: Unit,
    dimension: i32,
}

/// An [`Operand`] that borrows its text.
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

/// A [`Row`] that borrows its text. Its quantity is `name`, then the
/// candidate reading it compares, then the component's `suffix`.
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

/// What the rows of two bodies decide, without the rows.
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

/// The component rows of two values within their tolerances, both the main
/// ones or both the candidates of `reading`.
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

/// Whether an unavailable category keeps the value comparable as a fact of
/// the document.
const fn decided(category: Category) -> bool {
    matches!(category, Category::Input | Category::Undefined)
}

/// The row of a value measured on one side and unavailable on the other.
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

/// The rows of one quantity of two bodies or documents.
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

/// The two values to compare: the main values when their readings match,
/// else a value under the other side's reading when one side has it as a
/// candidate.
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

/// The rows of two boxes: equal corners when both are tight, else
/// containment of each side's lower bound in the other side's box. When
/// neither side has a lower bound, containment tests nothing and the row is
/// not compared.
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

/// Whether a body has a measured numeric quantity.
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

/// Whether a body compares by its signature: no measured numeric quantity,
/// and every unavailable value of category `input` or `undefined`.
pub(super) fn signature_only(body: &BodyMeasures) -> bool {
    if has_numeric(body) {
        return false;
    }
    let mut histogram = Histogram::default();
    body.visit(&mut histogram);
    histogram.0.keys().all(|category| decided(*category))
}

/// Whether a body has a quantity another body can compare with.
pub(super) fn measurable(body: &BodyMeasures) -> bool {
    has_numeric(body) || signature_only(body)
}

fn closed(body: &BodyMeasures) -> bool {
    !body.shells().is_empty() && body.shells().iter().all(|shell| *shell.closed())
}

/// The signature rows of two bodies with no measured numeric quantity:
/// kind, counts, vertex box and reason codes.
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

/// The rows of the vertex boxes of two signature bodies, the one row of a
/// signature that depends on position. With no vertex on either side it is
/// not compared.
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

/// Whether two signature bodies of the same kind, counts and reason codes are
/// compatible: whether no row of their signatures disagrees.
pub(super) fn signatures_agree(a: &BodyMeasures, b: &BodyMeasures, context: &Context) -> bool {
    let mut verdict = Verdict::default();
    vertex_box_rows(a, b, context, &mut verdict);
    !verdict.disagrees
}

/// Whether two bodies, of which one is no signature body, are compatible: a
/// row compares a numeric quantity, and none disagrees.
pub(super) fn quantities_agree(a: &BodyMeasures, b: &BodyMeasures, context: &Context) -> bool {
    let mut verdict = Verdict::default();
    numeric_rows(a, b, context, &mut verdict);
    verdict.comparable && !verdict.disagrees
}

/// The compared rows of two bodies.
pub(super) fn body_rows(a: &BodyMeasures, b: &BodyMeasures, context: &Context) -> Vec<Row> {
    if signature_only(a) && signature_only(b) {
        return signature_rows(a, b, context);
    }
    let mut rows = Vec::new();
    numeric_rows(a, b, context, &mut rows);
    rows
}

/// The rows of two bodies of which one is no signature body.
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

/// The document rows: body count, total area, closed volume, union box and
/// occurrence placement. Where a document places bodies by occurrences,
/// `instances` holds the instance rows, and is `None` when an instance
/// enumeration failed.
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
        // The instance rows compare the placements; the classes inform.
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
