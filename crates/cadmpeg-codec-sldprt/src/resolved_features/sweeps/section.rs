// SPDX-License-Identifier: Apache-2.0
//! The cross-section that the object of a sweep references.

use super::super::scalars::FeatureObjectNames;
use super::super::selections::{
    compact_child_prefix_at, compact_general_curve_ref_at, compact_profile_general_curve_ref_at,
    declared_general_curve_profile_prefix, identified_section_prefix_at, section_profile_source_at,
    sweep_section_source_at,
};
use super::read::wire_contact_bodies;
use crate::records::{Feature, FeatureInputLane, ObjectId};
use crate::sole::unanimous;
use std::ops::Range;

/// The cross-section that a sweep object references before its wire contact.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::resolved_features) struct Section {
    /// The offset that names the reference: its child prefix where a
    /// declaration states one, else its record.
    pub(in crate::resolved_features) offset: usize,
    /// The component source record of the reference, where one reads.
    pub(in crate::resolved_features) source: Option<Source>,
    /// Whether the declared reference stands over a candidate that states no
    /// class and whose record states a source at another offset.
    pub(in crate::resolved_features) preferred: bool,
}

/// The component source record of a cross-section.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::resolved_features) struct Source {
    /// The child prefix that places the record.
    pub(in crate::resolved_features) prefix: usize,
    /// The number of the feature that holds the cross-section.
    pub(in crate::resolved_features) feature: u32,
    /// Whether the reference word of the record holds a feature identifier.
    pub(in crate::resolved_features) identified: bool,
}

/// One reference that can be the cross-section of a sweep object.
struct Candidate {
    offset: usize,
    prefix: Option<usize>,
}

impl Candidate {
    fn source(&self, payload: &[u8]) -> Option<Source> {
        let prefix = self.prefix?;
        let (feature, identified) = sweep_section_source_at(payload, prefix)?;
        Some(Source {
            prefix,
            feature,
            identified,
        })
    }
}

/// The bytes of `lane` that hold the references of the sweep `record`: from
/// its name to the next name that another object writes.
pub(in crate::resolved_features) fn reference_span(
    record: &Feature,
    lane: &FeatureInputLane,
    names: &FeatureObjectNames<'_>,
) -> Option<Range<usize>> {
    let start = names.start(record)?;
    let source = record.source_value();
    let end = lane
        .names
        .iter()
        .filter(|name| source.is_none() || name.object_id.and_then(ObjectId::value) != source)
        .filter_map(|name| usize::try_from(name.offset).ok())
        .filter(|end| *end > start)
        .min()
        .unwrap_or(lane.native_payload.len());
    (start < end && end <= lane.native_payload.len()).then_some(start..end)
}

/// The one cross-section of the sweep object whose references are the bytes
/// `object` of `lane`. References at several offsets give none.
///
/// A declaration whose source record reads as a component profile states the
/// cross-section, so a reference that states no class cannot withdraw it.
pub(in crate::resolved_features) fn section(
    lane: &FeatureInputLane,
    object: Range<usize>,
) -> Option<Section> {
    let declared = |class: &'static str, within: Range<usize>| {
        lane.classes
            .iter()
            .filter(move |declared| declared.name == class)
            .filter_map(|declared| usize::try_from(declared.offset).ok())
            .filter(move |offset| within.contains(offset))
    };
    let contact = declared("moWireContact_c", object.clone())
        .min()
        .unwrap_or(object.end);
    let payload = lane.native_payload.get(..contact)?;
    let declarations = declared("moGeneralCurveRef_w", object.start..contact)
        .map(|offset| {
            let prefix = declared_general_curve_profile_prefix(payload, offset);
            Candidate {
                offset: prefix.unwrap_or(offset),
                prefix,
            }
        })
        .collect::<Vec<_>>();
    let stated = declarations
        .iter()
        .filter_map(|declaration| declaration.prefix)
        .filter(|prefix| section_profile_source_at(payload, *prefix).is_some())
        .collect::<Vec<_>>();
    let unclassed = unclassed(payload, object.start);
    let preferred = !stated.is_empty()
        && unclassed
            .iter()
            .filter_map(|candidate| candidate.source(payload))
            .any(|source| !stated.contains(&source.prefix));
    let used = declarations
        .iter()
        .chain(unclassed.iter().filter(|_| stated.is_empty()))
        .collect::<Vec<_>>();
    let offset = unanimous(used.iter().map(|candidate| candidate.offset))?;
    let sources = used
        .iter()
        .filter_map(|candidate| candidate.source(payload))
        .collect::<Vec<_>>();
    let source = match sources.split_first() {
        Some((first, rest)) if rest.iter().all(|other| other.feature == first.feature) => {
            Some(*first)
        }
        Some(_) => return None,
        None => None,
    };
    Some(Section {
        offset,
        source,
        preferred,
    })
}

/// The references of a sweep object from `start` to the end of `payload` that
/// state no class, in byte order of each form: the compact forms, and the bare
/// child prefix of the feature-identifier form before the wire contact body.
fn unclassed(payload: &[u8], start: usize) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    for offset in start..payload.len() {
        if compact_general_curve_ref_at(payload, offset) {
            candidates.push(Candidate {
                offset,
                prefix: None,
            });
        }
        if compact_profile_general_curve_ref_at(payload, offset) {
            candidates.push(Candidate {
                offset,
                prefix: Some(offset + 6),
            });
        }
    }
    let end = wire_contact_bodies(payload, start..payload.len())
        .next()
        .unwrap_or(payload.len());
    for offset in start..end {
        if !compact_child_prefix_at(payload, offset)
            && identified_section_prefix_at(payload, offset)
        {
            candidates.push(Candidate {
                offset,
                prefix: Some(offset),
            });
        }
    }
    candidates
}
