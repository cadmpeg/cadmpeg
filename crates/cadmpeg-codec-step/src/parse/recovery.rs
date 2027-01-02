// SPDX-License-Identifier: Apache-2.0
//! Bounded exchange statement recovery and DATA dependency closure.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::VecDeque;

use cadmpeg_core::CodecError;
use cadmpeg_ir::unknown::part::Cause;

use super::expansion::{BoundedExpansions, ExpansionBound};
use super::{
    AnchorEntry, BTreeMap, BTreeSet, DataRecords, DecodeContext, GiveUpCause, GivenUpStatement,
    ParseDiagnosticKind, ParseError, Parser, Range, RawRecord, RecordTable, ReferenceEntry,
    TokenKind, Value,
};

fn omitted_for(
    cause: Cause,
    name: impl std::fmt::Display,
    why: impl std::fmt::Display,
) -> GiveUpCause {
    let message = format!("{name} omitted: {why}; exact source retained");
    GiveUpCause::Content(cause, message)
}

fn unresolved_reference(id: u64, value_instance: bool) -> String {
    let prefix = if value_instance { '@' } else { '#' };
    format!("unresolved instance reference {prefix}{id}")
}

impl Parser<'_, '_, '_> {
    pub(super) fn statement_part<T>(
        &mut self,
        parse: impl FnOnce(&mut Self) -> Result<T, ParseError>,
    ) -> Result<Result<T, GiveUpCause>, ParseError> {
        let budget = self.budget;
        match budget.run_part(|| Ok(parse(self)))? {
            Ok(Ok(value)) => Ok(Ok(value)),
            Ok(Err(error @ ParseError::Syntax { .. })) => {
                Ok(Err(GiveUpCause::Syntax(error.to_string())))
            }
            Ok(Err(error @ ParseError::Unrepresentable { .. })) => {
                Ok(Err(GiveUpCause::Unrepresentable(error.to_string())))
            }
            Ok(Err(error)) => Err(error),
            Err(CodecError::ResourceLimit(limit)) => Ok(Err(GiveUpCause::Resource(limit))),
            Err(error) => Err(ParseError::Resource(error)),
        }
    }

    /// Parses one statement. A statement that does not parse is given up
    /// alone, up to its boundary, and its part is the error.
    ///
    /// When `stop_on_unterminated` is true and an open literal or comment
    /// prevents finding a boundary, the span from `start` to EOF is given up
    /// and `self.current` is cleared so prior closed statements survive.
    fn recover_statement<T>(
        &mut self,
        kind: &'static str,
        literals: super::LiteralAdmission,
        stop_on_unterminated: bool,
        parse: impl FnOnce(&mut Self) -> Result<T, ParseError>,
    ) -> Result<Result<T, usize>, ParseError> {
        let start = self.current_offset();
        let diagnostic_start = self.diagnostics.len();
        let cause = match self.statement_part(parse)? {
            Ok(statement) => return Ok(Ok(statement)),
            Err(cause) => cause,
        };
        self.diagnostics.truncate(diagnostic_start);
        let (end, hit_unterminated_eof) = match self.lexer.statement_end(start) {
            Ok(end) => (end, false),
            Err(error) if stop_on_unterminated && error.is_unterminated() => {
                (self.lexer.input().len(), true)
            }
            Err(error) => return Err(ParseError::Lex(error)),
        };
        let part = self.give_up(kind, start..end, cause);
        self.lexer.set_literal_admission(literals);
        self.lexer.seek(end);
        self.last_end = end;
        self.current = if hit_unterminated_eof {
            None
        } else {
            self.lex_next()?
        };
        Ok(Err(part))
    }

    fn give_up(&mut self, kind: &'static str, span: Range<usize>, cause: GiveUpCause) -> usize {
        let index = self.given_up.len();
        self.given_up.push(GivenUpStatement {
            kind,
            span,
            cause,
            dropped: Vec::new(),
            lost: Vec::new(),
        });
        index
    }

    fn give_up_unreadable(
        &mut self,
        kind: &'static str,
        span: Range<usize>,
        name: impl std::fmt::Display,
        why: impl std::fmt::Display,
    ) -> usize {
        self.give_up(kind, span, omitted_for(Cause::Unreadable, name, why))
    }

    fn drop_for_part(
        &mut self,
        part: usize,
        name: String,
        span: Range<usize>,
        omitted: &mut Vec<Range<usize>>,
    ) {
        if let Some(statement) = self.given_up.get_mut(part) {
            statement.dropped.push(super::DroppedStatement {
                name,
                offset: span.start,
            });
        }
        omitted.push(span);
    }

    pub(super) fn diagnostic(
        &mut self,
        offset: usize,
        kind: ParseDiagnosticKind,
        message: std::fmt::Arguments<'_>,
    ) {
        super::push_diagnostic(&mut self.diagnostics, offset, kind, message);
    }

    /// Leaves out a later statement of a name: the first statement stands,
    /// and a copy that states something else is given up.
    fn leave_out_copy(
        &mut self,
        kind: &'static str,
        name: std::fmt::Arguments<'_>,
        same: bool,
        span: Range<usize>,
        omitted: &mut Vec<Range<usize>>,
    ) {
        let message = format!(
            "repeated {name}: the first statement stands; the copy at bytes {}..{} is not stated; exact source retained",
            span.start, span.end
        );
        if same {
            let diagnostic = if kind == "data_record" {
                ParseDiagnosticKind::RecordOmitted
            } else {
                ParseDiagnosticKind::SectionEntryOmitted
            };
            self.diagnostic(span.start, diagnostic, format_args!("{message}"));
            omitted.push(span);
        } else {
            self.give_up(kind, span, GiveUpCause::Content(Cause::Unreadable, message));
        }
    }

    /// Reads the edition-3 section `name`, if it is next, one entry at a time.
    fn entry_section(
        &mut self,
        name: &str,
        mut entry: impl FnMut(&mut Self) -> Result<(), ParseError>,
    ) -> Result<(), ParseError> {
        if !self.peek_name(name) {
            return Ok(());
        }
        self.lexer.set_allow_print_controls(false);
        self.next_kind()?;
        self.defer_lexical_errors = true;
        self.punct(&TokenKind::Semicolon)?;
        while !self.peek_name("ENDSEC") && self.current.is_some() {
            entry(self)?;
        }
        self.defer_lexical_errors = false;
        self.name("ENDSEC")?;
        self.lexer.set_allow_print_controls(true);
        self.punct(&TokenKind::Semicolon)
    }

    pub(super) fn anchor_section(
        &mut self,
        omitted: &mut Vec<Range<usize>>,
    ) -> Result<Vec<AnchorEntry>, ParseError> {
        let mut anchors = Vec::<AnchorEntry>::new();
        let mut stated = BTreeMap::<String, usize>::new();
        self.entry_section("ANCHOR", |parser| {
            let name = match parser.current.as_ref().map(|token| &token.kind) {
                Some(TokenKind::Resource(name)) => Some(name.clone()),
                _ => None,
            };
            let anchor = match parser.recover_statement(
                "anchor_record",
                super::LiteralAdmission::Required,
                false,
                Self::anchor_entry,
            )? {
                Ok(anchor) => anchor,
                Err(part) => {
                    if let Some(name) = name.filter(|name| !stated.contains_key(name)) {
                        parser.given_up_anchors.entry(name).or_insert(part);
                    }
                    return Ok(());
                }
            };
            let first = stated.get(&anchor.name).and_then(|&at| anchors.get(at));
            if first.is_some() || parser.given_up_anchors.contains_key(&anchor.name) {
                parser.leave_out_copy(
                    "anchor_record",
                    format_args!("anchor name <{}>", anchor.name),
                    first.is_some_and(|first| {
                        first.value == anchor.value && first.tags == anchor.tags
                    }),
                    anchor.span,
                    omitted,
                );
            } else {
                stated.insert(anchor.name.clone(), anchors.len());
                anchors.push(anchor);
            }
            Ok(())
        })?;
        Ok(anchors)
    }

    pub(super) fn reference_section(
        &mut self,
        omitted: &mut Vec<Range<usize>>,
    ) -> Result<Vec<ReferenceEntry>, ParseError> {
        let mut references = Vec::<ReferenceEntry>::new();
        let mut stated = BTreeMap::<u64, usize>::new();
        self.entry_section("REFERENCE", |parser| {
            let id = match parser.current.as_ref().map(|token| &token.kind) {
                Some(&(TokenKind::Instance(id) | TokenKind::ValueInstance(id))) => Some(id),
                _ => None,
            };
            let reference = match parser.recover_statement(
                "reference_record",
                super::LiteralAdmission::Required,
                false,
                Self::reference_entry,
            )? {
                Ok(reference) => reference,
                Err(part) => {
                    if let Some(id) = id.filter(|id| !stated.contains_key(id)) {
                        parser.given_up_names.entry(id).or_insert(part);
                    }
                    return Ok(());
                }
            };
            let id = reference.name.id();
            let first = stated.get(&id).and_then(|&at| references.get(at));
            if first.is_some() || parser.given_up_names.contains_key(&id) {
                parser.leave_out_copy(
                    "reference_record",
                    format_args!("reference name {}", reference.name),
                    first.is_some_and(|first| {
                        first.name == reference.name && first.uri == reference.uri
                    }),
                    reference.span,
                    omitted,
                );
            } else {
                stated.insert(id, references.len());
                references.push(reference);
            }
            Ok(())
        })?;
        Ok(references)
    }

    /// Gives up each reference whose integer names a DATA instance: the
    /// instance is what the name stands for.
    pub(super) fn omit_colliding_references(
        &mut self,
        references: &mut Vec<ReferenceEntry>,
        records: &RecordTable,
    ) {
        references.retain(|reference| {
            let id = reference.name.id();
            let collides = records.contains_key(id);
            if collides {
                let part = self.give_up_unreadable(
                    "reference_record",
                    reference.span.clone(),
                    format_args!("reference {}", reference.name),
                    format_args!("DATA instance #{id} has its name"),
                );
                self.given_up_names.entry(id).or_insert(part);
            }
            !collides
        });
    }

    /// Gives up each anchor that names an instance or a value that the
    /// exchange does not state.
    pub(super) fn omit_unresolved_anchors(
        &mut self,
        anchors: &mut Vec<AnchorEntry>,
        records: &RecordTable,
        external: &BTreeSet<u64>,
        external_values: &BTreeSet<u64>,
        omitted: &mut Vec<Range<usize>>,
    ) -> Result<(), ParseError> {
        for anchor in std::mem::take(anchors) {
            let mut missing = None;
            for value in anchor.values() {
                visit_references(value, self.budget, &mut |id, value_instance| {
                    let stated = if value_instance {
                        external_values.contains(&id)
                    } else {
                        records.contains_key(id) || external.contains(&id)
                    };
                    if !stated {
                        missing.get_or_insert((id, value_instance));
                    }
                    Ok(())
                })?;
            }
            let Some((id, value_instance)) = missing else {
                anchors.push(anchor);
                continue;
            };
            let name = format!("<{}>", anchor.name);
            if let Some(&part) = self.given_up_names.get(&id) {
                self.drop_for_part(part, name, anchor.span, omitted);
            } else {
                self.give_up_unreadable(
                    "anchor_record",
                    anchor.span,
                    format_args!("anchor {name}"),
                    unresolved_reference(id, value_instance),
                );
            }
        }
        Ok(())
    }

    /// Gives up each DATA instance that holds a resource value, which only an
    /// anchor may hold, outside its name.
    pub(super) fn omit_resource_values(&mut self, records: &mut RecordTable) {
        let holding = records
            .iter()
            .filter(|(_, record)| super::holds_resource_value(record))
            .map(|(id, _)| id)
            .collect::<Vec<_>>();
        for id in holding {
            self.give_up_record(
                records,
                id,
                Cause::Unreadable,
                "resource values are only valid in edition-3 anchor items",
            );
        }
    }

    fn give_up_record(
        &mut self,
        records: &mut RecordTable,
        id: u64,
        cause: Cause,
        why: impl std::fmt::Display,
    ) {
        if let Some(span) = records.remove(id) {
            let cause = omitted_for(cause, format_args!("instance #{id}"), why);
            let part = self.give_up("data_record", span, cause);
            self.given_up_names.insert(id, part);
        }
    }

    pub(super) fn recover_header_record(
        &mut self,
    ) -> Result<Option<super::HeaderRecord>, ParseError> {
        let start = self.current_offset();
        let record = self.recover_statement(
            "header_record",
            super::LiteralAdmission::Metadata,
            false,
            |parser| {
                let name = parser.take_name()?;
                let parameters = parser.parameter_nesting(Self::parameters_inner)?;
                parser.punct(&TokenKind::Semicolon)?;
                Ok(super::HeaderRecord {
                    name,
                    parameters,
                    offset: start,
                    end: parser.previous_end(),
                })
            },
        )?;
        Ok(record.ok())
    }

    pub(super) fn recover_data_record(
        &mut self,
        records: &mut DataRecords,
        omitted: &mut Vec<Range<usize>>,
    ) -> Result<(), ParseError> {
        let source_id = self.current.as_ref().and_then(|token| match token.kind {
            TokenKind::Instance(id) => Some(id),
            TokenKind::ValueInstance(id) if self.lexer.is_draft() => Some(id),
            _ => None,
        });
        let has_closed = records.has_closed_record();
        let (id, record) = match self.recover_statement(
            "data_record",
            super::LiteralAdmission::Required,
            has_closed,
            Self::record,
        )? {
            Ok(record) => record,
            Err(part) => {
                if let Some(id) = source_id {
                    if records.state_given_up(id) {
                        self.given_up_names.insert(id, part);
                    }
                }
                return Ok(());
            }
        };
        if records.is_stated(id) {
            let same = records
                .get(id)
                .is_some_and(|first| first.partials == record.partials);
            self.leave_out_copy(
                "data_record",
                format_args!("instance name #{id}"),
                same,
                record.span,
                omitted,
            );
            return Ok(());
        }
        records.push(id, record);
        Ok(())
    }

    pub(super) fn omit_bounded_expansions(
        &mut self,
        mut bounded: BoundedExpansions,
        anchors: &mut Vec<AnchorEntry>,
        records: &mut RecordTable,
        omitted: &mut Vec<Range<usize>>,
    ) {
        if !bounded.anchors.is_empty() {
            for anchor in std::mem::take(anchors) {
                let Some(bound) = bounded.anchors.remove(&anchor.name) else {
                    anchors.push(anchor);
                    continue;
                };
                let name = format!("<{}>", anchor.name);
                let part = if let Some(part) = self.anchor_part(&bound) {
                    self.drop_for_part(part, name, anchor.span, omitted);
                    part
                } else {
                    let cause = omitted_for(Cause::Undecoded, format_args!("anchor {name}"), bound);
                    self.give_up("anchor_record", anchor.span, cause)
                };
                self.given_up_anchors.insert(anchor.name, part);
            }
        }
        for (id, bound) in bounded.records {
            if let Some(part) = self.anchor_part(&bound) {
                if let Some(span) = records.remove(id) {
                    self.drop_for_part(part, format!("#{id}"), span, omitted);
                    self.given_up_names.insert(id, part);
                }
            } else {
                self.give_up_record(records, id, Cause::Undecoded, bound);
            }
        }
    }

    fn anchor_part(&self, bound: &ExpansionBound) -> Option<usize> {
        bound
            .omitted_anchor()
            .and_then(|anchor| self.given_up_anchors.get(anchor).copied())
    }

    pub(super) fn omit_unresolved_records(
        &mut self,
        records: &mut RecordTable,
        external: &BTreeSet<u64>,
        external_values: &BTreeSet<u64>,
        omitted: &mut Vec<Range<usize>>,
    ) -> Result<(), ParseError> {
        // Each pending record carries the given-up statement it needs, if its
        // only missing references name one. A record that names a given-up
        // statement only as entries of unordered aggregates is not pending:
        // it loses those entries. An entry of a positional aggregate, or of
        // a set whose classification carries meaning (a face's bounds, a
        // solid's voids), is needed like a direct reference (§3.3).
        let mut unresolved = Vec::new();
        let mut pending = Vec::new();
        let mut listing = BTreeSet::new();
        for (id, record) in records.iter() {
            let mut missing = None;
            let mut given_up = None;
            let mut listed_given_up = false;
            visit_record_references(
                record,
                self.budget,
                &mut |target, value_instance, unordered| {
                    if (value_instance && !external_values.contains(&target))
                        || (!value_instance
                            && !records.contains_key(target)
                            && !external.contains(&target))
                    {
                        match self.given_up_names.get(&target) {
                            Some(_) if !value_instance && unordered => listed_given_up = true,
                            Some(&part) => given_up = Some(part),
                            None => missing = Some((target, value_instance)),
                        }
                    }
                    Ok(())
                },
            )?;
            if let Some((target, value_instance)) = missing {
                unresolved.push((id, unresolved_reference(target, value_instance)));
            } else if let Some(part) = given_up {
                pending.push((id, part));
            } else if listed_given_up {
                listing.insert(id);
            }
        }
        if !(unresolved.is_empty() && pending.is_empty()) {
            self.propagate_omissions(records, unresolved, pending, &mut listing, omitted)?;
        }
        let removed: BTreeMap<u64, usize> = self
            .given_up_names
            .iter()
            .filter(|(id, _)| !records.contains_key(**id) && !external.contains(id))
            .map(|(&id, &part)| (id, part))
            .collect();
        for id in listing {
            let Some(record) = records.get_mut(id) else {
                continue;
            };
            let mut lost = Vec::new();
            drop_unordered_entries(record, &removed, &mut lost);
            for (part, entry) in lost {
                if let Some(statement) = self.given_up.get_mut(part) {
                    statement.lost.push((id, entry));
                }
            }
        }
        Ok(())
    }

    fn propagate_omissions(
        &mut self,
        records: &mut RecordTable,
        unresolved: Vec<(u64, String)>,
        mut queue: Vec<(u64, usize)>,
        listing: &mut BTreeSet<u64>,
        omitted: &mut Vec<Range<usize>>,
    ) -> Result<(), ParseError> {
        let mut reverse = BTreeMap::<u64, Vec<(u64, bool)>>::new();

        for (id, record) in records.iter() {
            visit_record_references(
                record,
                self.budget,
                &mut |target, value_instance, unordered| {
                    if !value_instance {
                        reverse.entry(target).or_default().push((id, unordered));
                    }
                    Ok(())
                },
            )?;
        }
        for (id, why) in unresolved {
            self.give_up_record(records, id, Cause::Unreadable, why);
            if let Some(&part) = self.given_up_names.get(&id) {
                queue.push((id, part));
            }
        }
        let mut queue = VecDeque::from(queue);
        let mut queued = queue.iter().map(|&(id, ..)| id).collect::<BTreeSet<_>>();
        while let Some((id, part)) = queue.pop_front() {
            if let Some(span) = records.remove(id) {
                self.given_up_names.insert(id, part);
                self.drop_for_part(part, format!("#{id}"), span, omitted);
            }
            if let Some(users) = reverse.get(&id) {
                for &(user, unordered) in users {
                    if unordered {
                        listing.insert(user);
                        continue;
                    }
                    if queued.insert(user) && records.contains_key(user) {
                        queue.push_back((user, part));
                    }
                }
            }
        }
        Ok(())
    }
}

pub(super) fn visit_references(
    value: &Value,
    budget: &DecodeContext<'_>,
    visit: &mut impl FnMut(u64, bool) -> Result<(), ParseError>,
) -> Result<(), ParseError> {
    for reference in super::reference::references_with(value, budget, "step_reference_visit_depth")
    {
        match reference? {
            super::reference::StepRef::Entity(id) => visit(id, false)?,
            super::reference::StepRef::External(id) => visit(id, true)?,
        }
    }
    Ok(())
}

fn visit_record_references(
    record: &RawRecord,
    budget: &DecodeContext<'_>,
    visit: &mut impl FnMut(u64, bool, bool) -> Result<(), ParseError>,
) -> Result<(), ParseError> {
    let simple = record.partials.len() == 1;
    for partial in &record.partials {
        for (index, value) in partial.parameters.iter().enumerate() {
            match value {
                Value::List(entries) if unordered_attribute(&partial.name, index, simple) => {
                    let _depth = budget.enter_nested("step_reference_visit_depth")?;
                    for entry in entries {
                        match untyped(entry) {
                            Value::Reference(id) => visit(*id, false, true)?,
                            Value::ExternalReference(id) => visit(*id, true, true)?,
                            _ => visit_references(entry, budget, &mut |id, value_instance| {
                                visit(id, value_instance, false)
                            })?,
                        }
                    }
                }
                _ => visit_references(value, budget, &mut |id, value_instance| {
                    visit(id, value_instance, false)
                })?,
            }
        }
    }
    Ok(())
}

fn drop_unordered_entries(
    record: &mut RawRecord,
    removed: &BTreeMap<u64, usize>,
    lost: &mut Vec<(usize, u64)>,
) {
    let simple = record.partials.len() == 1;
    for partial in &mut record.partials {
        let name = partial.name.as_str();
        for (index, value) in (&mut partial.parameters).into_iter().enumerate() {
            let Value::List(entries) = value else {
                continue;
            };
            if !unordered_attribute(name, index, simple) {
                continue;
            }
            let mut kept = std::mem::take(entries).into_vec();
            kept.retain(|entry| match untyped(entry) {
                Value::Reference(id) => match removed.get(id) {
                    Some(&part) => {
                        lost.push((part, *id));
                        false
                    }
                    None => true,
                },
                _ => true,
            });
            *entries = kept.into_boxed_slice();
        }
    }
}

fn untyped(mut value: &Value) -> &Value {
    while let Value::Typed(_, inner) = value {
        value = inner;
    }
    value
}

const UNORDERED_SIMPLE: &[(&str, usize)] = &[
    ("ADVANCED_BREP_SHAPE_REPRESENTATION", 1),
    ("CLOSED_SHELL", 1),
    ("CONNECTED_FACE_SET", 1),
    ("CONSTRUCTIVE_GEOMETRY_REPRESENTATION", 1),
    ("DEFINITIONAL_REPRESENTATION", 1),
    ("DERIVED_UNIT", 0),
    ("DRAUGHTING_MODEL", 1),
    ("EDGE_BASED_WIREFRAME_SHAPE_REPRESENTATION", 1),
    ("FACETED_BREP_SHAPE_REPRESENTATION", 1),
    ("FACE_BASED_SURFACE_MODEL", 1),
    ("FILL_AREA_STYLE", 1),
    ("GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION", 1),
    ("GEOMETRICALLY_BOUNDED_WIREFRAME_SHAPE_REPRESENTATION", 1),
    ("GEOMETRIC_CURVE_SET", 1),
    ("GEOMETRIC_SET", 1),
    ("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT", 2),
    ("GLOBAL_UNIT_ASSIGNED_CONTEXT", 2),
    ("MANIFOLD_SURFACE_SHAPE_REPRESENTATION", 1),
    ("MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION", 1),
    ("OPEN_SHELL", 1),
    ("OVER_RIDING_STYLED_ITEM", 1),
    ("PRESENTATION_LAYER_ASSIGNMENT", 2),
    ("PRESENTATION_STYLE_ASSIGNMENT", 0),
    ("PRODUCT", 3),
    ("PRODUCT_RELATED_PRODUCT_CATEGORY", 2),
    ("REPRESENTATION", 1),
    ("SHAPE_REPRESENTATION", 1),
    ("SHELL_BASED_SURFACE_MODEL", 1),
    ("SHELL_BASED_WIREFRAME_SHAPE_REPRESENTATION", 1),
    ("STYLED_ITEM", 1),
    ("SURFACE_SIDE_STYLE", 1),
    ("TESSELLATED_SHAPE_REPRESENTATION", 1),
    ("TESSELLATED_SHELL", 1),
    ("TESSELLATED_SOLID", 1),
];

const UNORDERED_PARTIAL: &[(&str, usize)] = &[
    ("CONNECTED_FACE_SET", 0),
    ("DERIVED_UNIT", 0),
    ("FACE_BASED_SURFACE_MODEL", 0),
    ("FILL_AREA_STYLE", 1),
    ("GEOMETRIC_SET", 0),
    ("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT", 0),
    ("GLOBAL_UNIT_ASSIGNED_CONTEXT", 0),
    ("PRESENTATION_LAYER_ASSIGNMENT", 2),
    ("PRESENTATION_STYLE_ASSIGNMENT", 0),
    ("PRODUCT", 3),
    ("PRODUCT_RELATED_PRODUCT_CATEGORY", 0),
    ("REPRESENTATION", 1),
    ("SHELL_BASED_SURFACE_MODEL", 0),
    ("STYLED_ITEM", 0),
    ("SURFACE_SIDE_STYLE", 1),
    ("TESSELLATED_SHELL", 0),
    ("TESSELLATED_SOLID", 0),
];

/// Whether parameter `index` of a partial record named `entity` is a SET or
/// BAG attribute in the integrated resources of ISO 10303 (parts 41, 42, 43
/// and 46) whose entries carry no meaning by classification. `simple`
/// selects the external mapping of a simple instance, whose parameters
/// include inherited attributes; a partial of a complex instance holds its
/// entity's own attributes only. Every other aggregate is needed whole: a
/// positional one would shift its later entries, and a face without one of
/// its bounds or a solid without one of its voids is another face or solid.
fn unordered_attribute(entity: &str, index: usize, simple: bool) -> bool {
    let table = if simple {
        UNORDERED_SIMPLE
    } else {
        UNORDERED_PARTIAL
    };
    table
        .binary_search_by(|&(name, _)| name.cmp(entity))
        .ok()
        .and_then(|at| table.get(at))
        .is_some_and(|entry| entry.1 == index)
}

#[cfg(test)]
mod tests;
