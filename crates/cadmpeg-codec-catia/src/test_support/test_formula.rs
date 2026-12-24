// SPDX-License-Identifier: Apache-2.0
//! Formula CATPart builders.

use crate::test_support::test_object_graph::{
    catalog_stream, entity_table_record_with_definition_and_value, object_graph_from_records,
    object_graph_record,
};

/// Head of the object records in this module.
const HEAD: [u8; 4] = [0x14, 0x01, 0x85, 0x82];

/// Type bytes of a text property.
const TEXT_TYPE: [u8; 2] = [0xc0, 0x12];

/// Value of one payload field.
pub(crate) enum Field<'a> {
    Entity(u8),
    List(&'a [u8]),
    /// An entity of another document, whose number there is the byte.
    Linked(u8),
    /// A list of one entity of another document.
    LinkedList(u8),
}

/// The descriptor of an entity of another document.
const DESCRIPTOR: [u8; 8] = [0xe5, 3, 0, 0, 0, 7, 8, 9];

/// Value of one property.
pub(crate) enum Stored<'a> {
    Text(&'a str),
    Texts(&'a [&'a str]),
    /// A number from 0 through 79.
    Integer(u8),
    Reals(&'a [f64]),
}

/// Paired entity and object records with one catalog. The first record has the
/// identity one.
pub(crate) struct FormulaStream {
    names: Vec<String>,
    entities: Vec<u8>,
    objects: Vec<Vec<u8>>,
}

impl FormulaStream {
    pub(crate) fn new() -> Self {
        Self {
            names: ["CATCatalogManager", "catalogManager", "catalogLinks", ""]
                .map(str::to_string)
                .to_vec(),
            entities: Vec::new(),
            objects: Vec::new(),
        }
    }

    /// The one-byte field token of the catalog entry `name`.
    pub(crate) fn field(&mut self, name: &str) -> u8 {
        let entry = self
            .names
            .iter()
            .position(|known| known == name)
            .unwrap_or_else(|| {
                self.names.push(name.to_string());
                self.names.len() - 1
            });
        0x34 + u8::try_from(entry).expect("bounded catalog entry")
    }

    fn push(
        &mut self,
        lead: u8,
        (class, second): (u8, u8),
        value: &[u8],
        suffix: &[u8],
        object_payload: &[u8],
    ) {
        let entity_id = u32::try_from(self.objects.len() + 1).expect("bounded entity count");
        let mut entity = entity_table_record_with_definition_and_value(
            entity_id,
            &[0x00, 0x08, class, second],
            value,
        );
        entity[6] = lead;
        entity.extend_from_slice(suffix);
        let len = u32::try_from(entity.len()).expect("bounded entity record");
        entity[2..6].copy_from_slice(&len.to_le_bytes());
        self.entities.extend(entity);
        self.objects
            .push(object_graph_record(&HEAD, object_payload));
    }

    /// A formula entity with the texts `body` and `param`.
    fn expression(&mut self, source: &str, signature: &str) {
        self.text("Formula", source, signature);
    }

    /// An entity of `class` with the texts `body` and `param`.
    pub(crate) fn text(&mut self, class: &str, source: &str, signature: &str) {
        let properties = [
            ("body", Stored::Text(source)),
            ("param", Stored::Text(signature)),
        ];
        self.record((class, class), &[], &properties);
    }

    /// A record of the class and the second name `names`.
    pub(crate) fn record(
        &mut self,
        names: (&str, &str),
        fields: &[(&str, Field<'_>)],
        properties: &[(&str, Stored<'_>)],
    ) {
        let names = (self.field(names.0), self.field(names.1));
        let mut payload = Vec::new();
        for (name, value) in fields {
            payload.push(self.field(name));
            match value {
                Field::Entity(id) => payload.push(0x81 + id),
                Field::Linked(number) => {
                    payload.extend(DESCRIPTOR);
                    payload.push(0x81 + number);
                }
                Field::LinkedList(number) => {
                    payload.extend([0x82, 0x81, 0x05]);
                    payload.extend(DESCRIPTOR);
                    payload.extend([0x81 + number, 0x81]);
                }
                Field::List(members) => {
                    let count = u8::try_from(members.len()).expect("bounded member count");
                    payload.extend([0x81 + count, 0x81]);
                    for member in *members {
                        payload.extend([0x05, 0x81 + member, 0x81]);
                    }
                }
            }
        }
        payload.push(0xfe);
        let table = self.properties(properties);
        self.push(0, names, &table, &[], &payload);
    }

    fn properties(&mut self, properties: &[(&str, Stored<'_>)]) -> Vec<u8> {
        let mut table = Vec::new();
        for (name, value) in properties {
            table.extend([self.field(name), 0x81, 0xe8]);
            let count = |length| 0x81 + u8::try_from(length).expect("bounded item count");
            match value {
                Stored::Text(text) => {
                    table.extend(TEXT_TYPE);
                    table.extend([self.field("value"), self.field(text)]);
                }
                Stored::Texts(texts) => {
                    table.extend([0xe0, 0x12, self.field("value"), count(texts.len()), 0x81]);
                    for text in *texts {
                        table.push(self.field(text));
                    }
                }
                Stored::Integer(value) => {
                    table.extend([0xc0, 0x1c, self.field("value"), 0x81 + value]);
                }
                Stored::Reals(reals) => {
                    table.extend([0xe0, 0x07, self.field("value"), count(reals.len()), 0x81]);
                    for real in *reals {
                        table.push(0xe6);
                        table.extend(real.to_le_bytes());
                    }
                }
            }
            table.push(0xfe);
        }
        table.push(0xfe);
        table
    }

    /// A `String` value with an empty suffix class slot and an unread value.
    pub(crate) fn unread_string(&mut self, name: &str) {
        let class = self.field("String");
        let second = self.field(name);
        self.push(
            2,
            (class, second),
            &[0xfe],
            &[0x85, 0x93, 0x82, 0xfe],
            &[0xfe],
        );
    }

    /// A `String` value with `properties`.
    pub(crate) fn string(&mut self, name: &str, text: &str, properties: &[(&str, Stored<'_>)]) {
        self.typed_text(("String", name), text, properties);
    }

    /// A text value of the type `value_type` with `properties`.
    pub(crate) fn typed_text(
        &mut self,
        (value_type, name): (&str, &str),
        text: &str,
        properties: &[(&str, Stored<'_>)],
    ) {
        let class = self.field(value_type);
        let second = self.field(name);
        let suffix = [0x85, 0x93, 0x82, class, self.field(text), 0x81, 0x52];
        let table = self.properties(properties);
        self.push(2, (class, second), &table, &suffix, &[0xfe]);
    }

    /// A value of the quantity `value_type` with `properties`.
    pub(crate) fn quantity(
        &mut self,
        (value_type, name): (&str, &str),
        value: f64,
        properties: &[(&str, Stored<'_>)],
    ) {
        let class = self.field(value_type);
        let second = self.field(name);
        let mut suffix = vec![0x85, 0x96, 0x82, class, 0xe6];
        suffix.extend(value.to_le_bytes());
        suffix.extend([0x81, 0x52]);
        let table = self.properties(properties);
        self.push(2, (class, second), &table, &suffix, &[0xfe]);
    }

    /// A relation that reads `inputs`, applies the entity `expression` and
    /// drives `output`.
    fn relation(&mut self, expression: u8, inputs: &[u8], output: u8) {
        self.relation_with_activity(expression, inputs, output, None);
    }

    /// The relation of [`Self::relation`] with the entity `active` in its
    /// `active` field.
    fn relation_with_activity(
        &mut self,
        expression: u8,
        inputs: &[u8],
        output: u8,
        active: Option<u8>,
    ) {
        let class = self.field("RelationExpFct");
        let mut payload = vec![self.field("expression"), 0x81 + expression];
        if !inputs.is_empty() {
            payload.extend([
                self.field("paramin"),
                0x81 + u8::try_from(inputs.len()).expect("bounded input count"),
                0x81,
            ]);
            for input in inputs {
                payload.extend([0x05, 0x81 + input, 0x81]);
            }
        }
        payload.extend([
            self.field("paramout"),
            0x82,
            0x81,
            0x05,
            0x81 + output,
            0x81,
        ]);
        if let Some(active) = active {
            payload.extend([self.field("active"), 0x81 + active]);
        }
        payload.push(0xfe);
        self.push(0, (class, class), &[0xfe], &[], &payload);
    }

    /// A named value: an `ANGLE` in degrees, a `LENGTH` in millimetres.
    pub(crate) fn parameter(
        &mut self,
        value_type: &str,
        name: &str,
        value: Option<f64>,
        object_payload: &[u8],
    ) {
        let class = self.field(value_type);
        let second = self.field(name);
        let kind = match value_type {
            "Integer" | "Boolean" => 0x9d,
            "String" => 0x93,
            _ => 0x96,
        };
        let mut suffix = vec![0x85, kind, 0x82, class];
        if let Some(value) = value {
            match value {
                _ if value_type == "Integer" && value.fract() == 0.0 => {
                    let integer = format!("{value}").parse::<i32>().expect("integer value");
                    match u8::try_from(integer) {
                        Ok(small @ 0..=0x4f) => suffix.push(0x81 + small),
                        _ => {
                            suffix.push(0x80);
                            suffix.extend_from_slice(&integer.to_le_bytes());
                        }
                    }
                }
                1.0 => suffix.push(0xe7),
                0.0 => suffix.push(0xe8),
                _ => {
                    suffix.push(0xe6);
                    suffix.extend_from_slice(&value.to_le_bytes());
                }
            }
            suffix.extend_from_slice(&[0x81, 0x52]);
        }
        self.push(2, (class, second), &[0xfe], &suffix, object_payload);
    }

    /// A `Boolean` value.
    pub(crate) fn flag(&mut self, name: &str, value: bool) {
        let class = self.field("Boolean");
        let second = self.field(name);
        let suffix = [0x85, 0x92, 0x82, class, 0x82 + u8::from(value)];
        self.push(2, (class, second), &[0xfe], &suffix, &[0xfe]);
    }

    pub(crate) fn finish(self) -> Vec<u8> {
        let mut stream = self.entities;
        stream.push(0xde);
        stream.extend(object_graph_from_records(&self.objects));
        stream.extend(catalog_stream(
            &self.names.iter().map(String::as_str).collect::<Vec<_>>(),
        ));
        catpart_with_stream(stream)
    }
}

fn catpart_with_stream(stream: Vec<u8>) -> Vec<u8> {
    crate::test_support::test_container::standard_catpart_with_outer_body(stream)
}

/// One formula entity that no relation applies.
pub(crate) fn standard_catpart_with_relation_expression(source: &str, signature: &str) -> Vec<u8> {
    let mut stream = FormulaStream::new();
    stream.expression(source, signature);
    stream.finish()
}

/// One named value of `value_type`.
pub(crate) fn standard_catpart_with_named_value(
    value_type: &str,
    name: &str,
    value: Option<f64>,
) -> Vec<u8> {
    let mut stream = FormulaStream::new();
    stream.parameter(value_type, name, value, &[0xfe]);
    stream.finish()
}

pub(crate) fn standard_catpart_with_formula_relation(
    output_entity_id: u8,
    duplicate_input: bool,
) -> Vec<u8> {
    standard_catpart_with_typed_formula_relation(
        output_entity_id,
        duplicate_input,
        "LENGTH",
        "LENGTH",
        35.0,
        33.0,
        "#1_ -2mm",
    )
}

pub(crate) fn standard_catpart_with_typed_formula_relation(
    output_entity_id: u8,
    duplicate_input: bool,
    input_type: &str,
    result_type: &str,
    input_value: f64,
    output_value: f64,
    source_expression: &str,
) -> Vec<u8> {
    standard_catpart_with_typed_formula_inputs(
        output_entity_id,
        duplicate_input,
        &[("#1_", input_type, "Thickness", input_value)],
        result_type,
        Some(output_value),
        source_expression,
    )
}

pub(crate) fn standard_catpart_with_typed_formula_inputs(
    output_entity_id: u8,
    duplicate_input: bool,
    inputs: &[(&str, &str, &str, f64)],
    result_type: &str,
    output_value: Option<f64>,
    source_expression: &str,
) -> Vec<u8> {
    standard_catpart_with_typed_formula_inputs_and_object_payload(
        output_entity_id,
        duplicate_input,
        inputs,
        result_type,
        output_value,
        source_expression,
        (&[0xfe], None),
    )
}

/// The entities are the relation, its expression, the inputs, a copy of the
/// first input when `duplicate_input`, and the parameter `Result`.
/// `input_options` holds the object payload of the inputs and the index of an
/// input without a value.
pub(crate) fn standard_catpart_with_typed_formula_inputs_and_object_payload(
    output_entity_id: u8,
    duplicate_input: bool,
    inputs: &[(&str, &str, &str, f64)],
    result_type: &str,
    output_value: Option<f64>,
    source_expression: &str,
    input_options: (&[u8], Option<usize>),
) -> Vec<u8> {
    let (input_object_payload, unset_input_index) = input_options;
    let input_signature = inputs
        .iter()
        .map(|(symbol, input_type, _, _)| format!("{symbol} : #In {input_type}"))
        .collect::<Vec<_>>()
        .join(",");
    let input_ids = (3..).take(inputs.len()).collect::<Vec<u8>>();

    let mut stream = FormulaStream::new();
    for name in ["Formula", "body", "value", source_expression, "param"] {
        stream.field(name);
    }
    stream.relation(2, &input_ids, output_entity_id);
    stream.expression(
        source_expression,
        &format!("({input_signature}) : {result_type}"),
    );
    for (index, (_, input_type, name, value)) in inputs.iter().enumerate() {
        stream.parameter(
            input_type,
            name,
            (unset_input_index != Some(index)).then_some(*value),
            input_object_payload,
        );
    }
    if duplicate_input {
        let (_, input_type, name, value) = inputs[0];
        stream.parameter(input_type, name, Some(value), &[0xfe]);
    }
    stream.parameter(result_type, "Result", output_value, &[0xfe]);
    stream.finish()
}

/// The lengths `Input` 1 mm and `Result` 2 mm, with the formulas `#1_+1mm` and
/// `#1_+5mm` for `Result`. `active` holds the activity of each formula.
pub(crate) fn standard_catpart_with_alternative_formulas(active: [bool; 2]) -> Vec<u8> {
    let mut stream = FormulaStream::new();
    stream.relation_with_activity(2, &[3], 4, Some(7));
    stream.expression("#1_+1mm", "(#1_ : #In LENGTH) : LENGTH");
    stream.parameter("LENGTH", "Input", Some(1.0), &[0xfe]);
    stream.parameter("LENGTH", "Result", Some(2.0), &[0xfe]);
    stream.relation_with_activity(6, &[3], 4, Some(8));
    stream.expression("#1_+5mm", "(#1_ : #In LENGTH) : LENGTH");
    for value in active {
        stream.flag("Activity", value);
    }
    stream.finish()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FormulaChainCase {
    Linear,
    Cyclic,
    /// `Cyclic`, and the length `Reader` with a formula of `Intermediate`.
    ReadCycle,
    DuplicateTerminal,
    DuplicateIntermediate,
    IncompatibleDownstream,
}

/// The lengths `Input` 1 mm, `Intermediate` and `Final`, with one formula for
/// each of the last two.
pub(crate) fn standard_catpart_with_formula_chain(case: FormulaChainCase) -> Vec<u8> {
    const TYPED: &str = "(#1_ : #In LENGTH) : LENGTH";
    const INPUT: u8 = 3;
    const INTERMEDIATE: u8 = 4;
    const FINAL: u8 = 7;

    let cyclic = matches!(case, FormulaChainCase::Cyclic | FormulaChainCase::ReadCycle);
    let duplicate_terminal = case == FormulaChainCase::DuplicateTerminal;
    let incompatible = case == FormulaChainCase::IncompatibleDownstream;
    let mut stream = FormulaStream::new();
    stream.relation(2, &[if cyclic { FINAL } else { INPUT }], INTERMEDIATE);
    stream.expression(if cyclic { "#1_ " } else { "#1_ +1mm" }, TYPED);
    stream.parameter("LENGTH", "Input", Some(1.0), &[0xfe]);
    stream.parameter(
        "LENGTH",
        "Intermediate",
        Some(if cyclic { 3.0 } else { 2.0 }),
        &[0xfe],
    );
    if duplicate_terminal {
        stream.relation(6, &[INPUT], INTERMEDIATE);
    } else {
        stream.relation(6, &[INTERMEDIATE], FINAL);
    }
    match case {
        _ if cyclic => stream.expression("#1_ ", TYPED),
        FormulaChainCase::IncompatibleDownstream => {
            stream.expression("#1_ +1", "(#1_ : #In Real) : Real");
        }
        _ => stream.expression("#1_ +1mm", TYPED),
    }
    stream.parameter(
        if incompatible { "Real" } else { "LENGTH" },
        "Final",
        Some(3.0),
        &[0xfe],
    );
    if case == FormulaChainCase::ReadCycle {
        stream.relation(9, &[INTERMEDIATE], 10);
        stream.expression("#1_ +1mm", TYPED);
        stream.parameter("LENGTH", "Reader", Some(4.0), &[0xfe]);
    }
    if case == FormulaChainCase::DuplicateIntermediate {
        stream.relation(9, &[INPUT], INTERMEDIATE);
        stream.expression("#1_ +1mm", TYPED);
    }
    stream.finish()
}
