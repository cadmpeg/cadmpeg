// SPDX-License-Identifier: Apache-2.0
//! The qualifiers that a `MEASURE_QUALIFICATION` states of a measure.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::pmi::PmiDefinition;
use cadmpeg_ir::report::loss::LossNote;

use super::super::{decode_text, named_parameter, RecordExt, ValueExt};
use super::{tolerance_kind, Annotations};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, Value};

/// The qualifiers of one `MEASURE_QUALIFICATION`.
pub(super) struct Qualification<'a> {
    pub(super) id: u64,
    qualifiers: &'a [Value],
}

impl Qualification<'_> {
    pub(super) fn qualifiers(&self) -> impl Iterator<Item = u64> + '_ {
        self.qualifiers.iter().filter_map(ValueExt::reference)
    }

    /// Claims the record where every qualifier it names is read.
    pub(super) fn claim(&self, typed: &mut HashSet<u64>) {
        if self
            .qualifiers
            .iter()
            .all(|qualifier| qualifier.reference().is_some_and(|id| typed.contains(&id)))
        {
            typed.insert(self.id);
        }
    }
}

/// The qualifications by the measure that they qualify.
pub(super) type Qualifications<'a> = BTreeMap<u64, Vec<Qualification<'a>>>;

pub(super) fn by_measure(exchange: &Exchange) -> Qualifications<'_> {
    let mut all = Qualifications::new();
    for (id, record) in exchange.entities("MEASURE_QUALIFICATION") {
        let measure = named_parameter(record, "MEASURE_QUALIFICATION", 2);
        let qualifiers = named_parameter(record, "MEASURE_QUALIFICATION", 3);
        if let (Some(measure), Some(qualifiers)) = (
            measure.and_then(ValueExt::reference),
            qualifiers.and_then(ValueExt::list),
        ) {
            let of_measure = all.entry(measure).or_default();
            of_measure.push(Qualification { id, qualifiers });
        }
    }
    all
}

/// States the qualifiers of the magnitude of each geometric tolerance and of
/// the deviations of each dimension as settings of the annotation.
pub(super) fn state(
    qualifications: &Qualifications<'_>,
    exchange: &Exchange,
    annotations: &Annotations,
    ir: &mut CadIr,
    typed: &mut HashSet<u64>,
    losses: &mut Vec<LossNote>,
) {
    if qualifications.is_empty() {
        return;
    }
    let mut measured = Vec::new();
    for id in exchange.matching_entity_ids(|name| tolerance_kind(Some(name)).is_some()) {
        let magnitude = exchange.records().get(id).and_then(|record| {
            named_parameter(record, "GEOMETRIC_TOLERANCE", 2).or_else(|| record.parameter(2))
        });
        measured.push((id, magnitude.into_iter().collect::<Vec<_>>()));
    }
    for (id, tolerance) in exchange.entities("PLUS_MINUS_TOLERANCE") {
        let range = tolerance.parameter(0).and_then(ValueExt::reference);
        let range = range.and_then(|range| exchange.records().get(range));
        let dimension = tolerance.parameter(1).and_then(ValueExt::reference);
        if let (true, Some(range), Some(dimension)) = (typed.contains(&id), range, dimension) {
            if range.simple_name() == Some("TOLERANCE_VALUE") {
                measured.push((dimension, range.parameters().iter().collect()));
            }
        }
    }
    for (id, measures) in measured {
        let Some(index) = annotations.get(id) else {
            continue;
        };
        let of_annotation = measures
            .into_iter()
            .filter_map(ValueExt::reference)
            .filter_map(|measure| qualifications.get(&measure))
            .flatten()
            .collect::<Vec<_>>();
        let mut formats = BTreeMap::new();
        let mut types = BTreeMap::new();
        for qualifier in of_annotation.iter().flat_map(|held| held.qualifiers()) {
            let Some(record) = exchange.records().get(qualifier) else {
                continue;
            };
            let (texts, field) = match record.simple_name() {
                Some("VALUE_FORMAT_TYPE_QUALIFIER") => (&mut formats, "value format"),
                Some("TYPE_QUALIFIER") => (&mut types, "type qualifier"),
                _ => continue,
            };
            let text = record.parameter(0).and_then(|value| {
                decode_text(
                    exchange,
                    value,
                    losses,
                    qualifier,
                    field,
                    StepLossCode::MetadataStringInvalid,
                )
            });
            if let Some(text) = text.and_then(|text| NonBlankString::new(text.trim())) {
                texts.insert(qualifier, text);
            }
        }
        let annotation = &mut ir.model.pmi[index.get()];
        let (format_name, type_name) = match &annotation.definition {
            PmiDefinition::Dimension(_) => (
                cadmpeg_ir::codec_name!("step:tolerance_value_format"),
                cadmpeg_ir::codec_name!("step:tolerance_type_qualifier"),
            ),
            _ => (
                cadmpeg_ir::codec_name!("step:value_format"),
                cadmpeg_ir::codec_name!("step:type_qualifier"),
            ),
        };
        for (name, texts, code) in [
            (format_name, formats, StepLossCode::PmiValueFormatDisagreed),
            (type_name, types, StepLossCode::PmiTypeQualifierUnread),
        ] {
            match sole(&texts) {
                Ok(None) => {}
                Ok(Some(text)) => {
                    let text = NativeOption::Text(Dimension::Literal(text));
                    annotation.source_settings.insert(name, text);
                    typed.extend(texts.into_keys());
                }
                Err(count) => losses.push(code.note(format!(
                    "the measures of the tolerance on #{id} have {count} texts for {}; it keeps none",
                    name.as_str()
                ))),
            }
        }
        for qualification in of_annotation {
            qualification.claim(typed);
        }
    }
}

/// The one text that `texts` agree on, or the number of texts.
fn sole(texts: &BTreeMap<u64, NonBlankString>) -> Result<Option<NonBlankString>, usize> {
    let distinct = texts
        .values()
        .map(NonBlankString::as_str)
        .collect::<BTreeSet<_>>();
    if distinct.len() > 1 {
        return Err(distinct.len());
    }
    Ok(texts.values().next().cloned())
}
