// SPDX-License-Identifier: Apache-2.0
//! Conservative compound property-value scrubbing.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_container::compound::{CompoundEntry, CompoundSnapshot};
use cadmpeg_container::property_set::frame::Section;
use cadmpeg_container::property_set::value::{unit_width, Form, StoredText, Value, ValueHeader};
use cadmpeg_container::property_set::{
    DOCUMENT_SUMMARY_INFORMATION, PID_CODE_PAGE, PID_DICTIONARY, SUMMARY_INFORMATION,
    USER_DEFINED_PROPERTIES,
};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
use cadmpeg_core::CodecError;
use serde::Serialize;

use crate::property_sections::{open, stated_code_page};
use crate::sole::sole;

/// An audit that deliberately excludes source values.
#[derive(Debug, Serialize)]
pub struct ScrubReport {
    /// True only when no unchecked content remains.
    pub clean: bool,
    /// Changed field addresses.
    pub changed: Vec<String>,
    /// Content that was not checked for identifying data.
    pub unchecked: Vec<String>,
}

/// Patch supported property values under `policy` without reallocating model streams.
pub fn scrub_with_policy(
    bytes: &[u8],
    policy: &DecodePolicy,
) -> Result<(Vec<u8>, ScrubReport), CodecError> {
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, policy)?;
    let snapshot = CompoundSnapshot::new(&ctx, root)?;
    snapshot.require_canonical()?;
    let mut output = bytes.to_vec();
    let mut report = ScrubReport {
        clean: false,
        changed: Vec::new(),
        unchecked: vec!["container headers, directory, slack and free sectors".into()],
    };
    for entry in snapshot.entries() {
        let CompoundEntry::Stream(stream) = entry else {
            continue;
        };
        let name = stream.path();
        let is_xml = xml_carrier(name);
        if is_xml
            || matches!(
                name.trim_start_matches('\u{5}'),
                "SummaryInformation" | "DocumentSummaryInformation"
            )
        {
            let original = snapshot.open(&ctx, stream)?;
            let mut patched = original.window().to_vec();
            let opened = open(original);
            let is_binary_header = matches!(original.window().get(..2), Some([0xfe, 0xff]));
            if is_xml && opened.is_err() && !is_binary_header {
                xml_properties(&ctx, &mut patched, name, &mut report);
            } else {
                let start = report.changed.len();
                let read = ctx.run_part(|| match opened {
                    Ok(set) => properties(&ctx, original, set, &mut patched, name, &mut report),
                    Err(error) => Err(error),
                })?;
                if read.is_err() {
                    report.changed.truncate(start);
                    report
                        .unchecked
                        .push(format!("{name}: malformed property set"));
                    continue;
                }
                report
                    .unchecked
                    .push(format!("{name}: header and unused bytes"));
            }
            let mut offset = 0_usize;
            for chunk in snapshot.stream_chunks(stream)? {
                let end = offset
                    .checked_add(chunk.window().len())
                    .ok_or_else(|| CodecError::malformed("scrub stream chunk offset overflow"))?;
                cadmpeg_core::bytes::overwrite(&mut output, chunk.start(), &patched[offset..end])
                    .map_err(|_| CodecError::malformed("scrub stream chunk offset overflow"))?;
                offset = end;
            }
            continue;
        }
        report.unchecked.push(name.to_owned());
    }
    report.clean = report.unchecked.is_empty();
    Ok((output, report))
}

/// Patch supported property values under [`DecodePolicy::service`] without
/// reallocating model streams.
pub fn scrub(bytes: &[u8]) -> Result<(Vec<u8>, ScrubReport), CodecError> {
    scrub_with_policy(bytes, &DecodePolicy::service())
}

fn properties(
    ctx: &DecodeContext<'_>,
    stream: View<'_>,
    set: cadmpeg_container::property_set::frame::PropertySetStream<'_>,
    patched: &mut [u8],
    name: &str,
    report: &mut ScrubReport,
) -> Result<(), CodecError> {
    for (index, entry) in set.sections().enumerate() {
        if !matches!(
            entry.fmtid,
            SUMMARY_INFORMATION | DOCUMENT_SUMMARY_INFORMATION | USER_DEFINED_PROPERTIES
        ) {
            report
                .unchecked
                .push(format!("{name}: section {index}: unknown FMTID"));
            continue;
        }
        let slots = Section::read(stream, entry.offset)?.slots(ctx)?;
        let code_page = stated_code_page(&slots)?;
        for slot in slots.iter() {
            let field = format!("{name}: section {index}: PID {}", slot.id);
            if slot.id == PID_DICTIONARY {
                report.unchecked.push(format!(
                    "{field}: dictionary; design name dependencies not proven absent"
                ));
                continue;
            }
            if slot.id == PID_CODE_PAGE {
                report
                    .unchecked
                    .push(format!("{field}: codepage control retained"));
                continue;
            }
            let mut cursor = slot.view;
            let type_code = ValueHeader::read_padded(&mut cursor)?.type_code;
            match Form::of(type_code) {
                Form::Binary | Form::Clipboard | Form::Guid | Form::Vector | Form::Unknown => {
                    report.unchecked.push(format!("{field}: unsupported type"));
                    continue;
                }
                _ => {}
            }
            let start = cursor.position();
            let (start, width, units) = match Value::read(&mut cursor, type_code, code_page)? {
                Value::Text(StoredText { view, code_page }) => {
                    let width = unit_width(code_page);
                    let units = view
                        .window()
                        .len()
                        .checked_div(width)
                        .ok_or_else(|| CodecError::malformed("zero text unit width"))?;
                    (view.start(), width, units)
                }
                _ => (start, 1, 0),
            };
            let range_start = start
                .checked_sub(stream.start())
                .ok_or_else(|| CodecError::malformed("property value before stream start"))?;
            let range_end =
                slot.view.end().checked_sub(stream.start()).ok_or_else(|| {
                    CodecError::malformed("property slot end before stream start")
                })?;
            let range = range_start..range_end;
            let bytes = &mut patched[range.clone()];
            bytes.fill(0);
            for (index, unit) in bytes.chunks_exact_mut(width).take(units).enumerate() {
                if units.checked_sub(1).is_some_and(|last| index < last) {
                    unit[0] = b' ';
                }
            }
            if patched[range.clone()] != stream.window()[range] {
                report.changed.push(field);
            }
        }
    }
    Ok(())
}

fn xml_carrier(name: &str) -> bool {
    matches!(
        name,
        "ISolidWorksInformation"
            | "docProps/ISolidWorksInformation.xml"
            | "docProps/custom.xml"
            | "Contents/CusProps"
    ) || name
        .strip_prefix("docProps/")
        .unwrap_or(name)
        .strip_prefix("Config-")
        .and_then(|name| {
            name.strip_suffix("-Properties.xml")
                .or_else(|| name.strip_suffix("-Properties"))
        })
        .is_some_and(|number| {
            !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
        })
}

fn xml_properties(ctx: &DecodeContext<'_>, bytes: &mut [u8], name: &str, report: &mut ScrubReport) {
    let Ok(text) = std::str::from_utf8(bytes) else {
        report
            .unchecked
            .push(format!("{name}: unsupported XML encoding"));
        return;
    };
    if text.contains("<!DOCTYPE") {
        report
            .unchecked
            .push(format!("{name}: XML document type declaration"));
        return;
    }
    let Ok(document) = ctx.parse_xml(text, "scrub property XML") else {
        report.unchecked.push(format!("{name}: malformed XML"));
        return;
    };
    let root = document.root_element();
    if !matches!(root.tag_name().name(), "Properties" | "ConfigProperties") {
        report
            .unchecked
            .push(format!("{name}: unsupported XML root"));
        return;
    }
    let mut ranges = Vec::new();
    for property in document
        .descendants()
        .filter(|node| node.is_element() && node.tag_name().name() == "property")
    {
        let mut fpvals = Vec::new();
        let value = sole(
            property
                .children()
                .filter(roxmltree::Node::is_element)
                .filter(|child| {
                    if child.tag_name().name() == "FPVals" && child.tag_name().namespace().is_none()
                    {
                        fpvals.push(*child);
                        false
                    } else {
                        true
                    }
                }),
        );
        let equation = property.attributes().any(|attribute| {
            !matches!(attribute.name(), "name" | "pid" | "fmtid" | "IsEquation")
                || (attribute.name() == "IsEquation" && attribute.value() != "False")
        });
        let Some(value) = value.filter(|_| !equation) else {
            report
                .unchecked
                .push(format!("{name}: XML formula or unsupported property"));
            continue;
        };
        push_xml_value_ranges(&document, text, name, value, false, &mut ranges, report);
        for cache in fpvals {
            for child in cache.children().filter(roxmltree::Node::is_element) {
                push_xml_value_ranges(&document, text, name, child, true, &mut ranges, report);
            }
        }
    }
    drop(document);
    for range in ranges {
        if bytes[range.clone()].iter().any(|byte| *byte != b' ') {
            bytes[range].fill(b' ');
            report.changed.push(format!("{name}: XML string value"));
        }
    }
    report
        .unchecked
        .push(format!("{name}: XML names, dependencies and other content"));
}

fn push_xml_value_ranges(
    document: &cadmpeg_core::decode::tree::XmlDocument<'_>,
    text: &str,
    name: &str,
    value: roxmltree::Node<'_, '_>,
    allow_fpval: bool,
    ranges: &mut Vec<std::ops::Range<usize>>,
    report: &mut ScrubReport,
) {
    let is_vtype_string = value.tag_name().namespace()
        == Some("http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes")
        && matches!(value.tag_name().name(), "lpstr" | "lpwstr" | "bstr");
    let is_fpval =
        allow_fpval && value.tag_name().namespace().is_none() && value.tag_name().name() == "FPVal";
    if (!is_vtype_string && !is_fpval)
        || value.attributes().len() != 0
        || value.children().any(|node| !node.is_text())
    {
        report
            .unchecked
            .push(format!("{name}: unsupported XML value"));
        return;
    }
    for node in value.children() {
        let range = document.source_range(node.range());
        match text.get(range.clone()) {
            Some(raw) if !raw.contains(['<', '>']) => ranges.push(range),
            Some(_) => report.unchecked.push(format!("{name}: XML CDATA retained")),
            None => report
                .unchecked
                .push(format!("{name}: XML value outside the stream")),
        }
    }
}

#[cfg(test)]
mod tests;
