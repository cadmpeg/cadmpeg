// SPDX-License-Identifier: Apache-2.0
//! Conservative compound property-value scrubbing.

use cadmpeg_container::compound::{CompoundEntry, CompoundSnapshot};
use cadmpeg_container::property_set::frame::{PropertySetStream, Section};
use cadmpeg_container::property_set::value::{
    code_page, reads_code_page, unit_width, Form, Value, ValueHeader,
};
use cadmpeg_container::property_set::{
    DOCUMENT_SUMMARY_INFORMATION, PID_CODE_PAGE, PID_DICTIONARY, SUMMARY_INFORMATION,
    USER_DEFINED_PROPERTIES,
};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
use cadmpeg_core::CodecError;
use serde::Serialize;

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

/// Patch supported property values without reallocating model streams.
pub fn scrub(bytes: &[u8]) -> Result<(Vec<u8>, ScrubReport), CodecError> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &policy)?;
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
        if xml_carrier(name) {
            let original = snapshot.open(&ctx, stream)?;
            let mut patched = original.window().to_vec();
            xml_properties(&ctx, &mut patched, name, &mut report);
            let mut offset = 0;
            for chunk in snapshot.stream_chunks(stream)? {
                let end = offset + chunk.window().len();
                output[chunk.start()..chunk.end()].copy_from_slice(&patched[offset..end]);
                offset = end;
            }
            continue;
        }
        if !matches!(
            name.trim_start_matches('\u{5}'),
            "SummaryInformation" | "DocumentSummaryInformation"
        ) {
            report.unchecked.push(name.to_owned());
            continue;
        }
        let original = snapshot.open(&ctx, stream)?;
        let mut patched = original.window().to_vec();
        let start = report.changed.len();
        let read = ctx.run_part(|| properties(&ctx, original, &mut patched, name, &mut report))?;
        if read.is_err() {
            report.changed.truncate(start);
            report
                .unchecked
                .push(format!("{name}: malformed property set"));
            continue;
        }
        let mut offset = 0;
        for chunk in snapshot.stream_chunks(stream)? {
            let end = offset + chunk.window().len();
            output[chunk.start()..chunk.end()].copy_from_slice(&patched[offset..end]);
            offset = end;
        }
        report
            .unchecked
            .push(format!("{name}: header and unused bytes"));
    }
    report.clean = report.unchecked.is_empty();
    Ok((output, report))
}

/// Blanks the values of the property-set stream `stream` in `patched`, its
/// copy.
fn properties(
    ctx: &DecodeContext<'_>,
    stream: View<'_>,
    patched: &mut [u8],
    name: &str,
    report: &mut ScrubReport,
) -> Result<(), CodecError> {
    let header = PropertySetStream::read(stream)?;
    if header.version > 1 || !(1..=2).contains(&header.section_count()) {
        return Err(CodecError::malformed(
            "property-set version or section count",
        ));
    }
    let mut previous_end = header.list_end();
    for (index, entry) in header.sections().enumerate() {
        let extent = Section::extent(stream, entry.offset)?;
        if entry.offset < previous_end {
            return Err(CodecError::malformed("overlapping property-set sections"));
        }
        previous_end = extent.end() - stream.start();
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
        let mut controls = slots.iter().filter(|slot| slot.id == PID_CODE_PAGE);
        let (Some(control), None) = (controls.next(), controls.next()) else {
            return Err(CodecError::malformed("property-set code page identity"));
        };
        let Some(code_page) = code_page(control.view)?.filter(|page| reads_code_page(*page)) else {
            return Err(CodecError::malformed("property-set code page"));
        };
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
                Form::Empty => continue,
                Form::Binary | Form::Clipboard | Form::Guid | Form::Vector | Form::Unknown => {
                    report.unchecked.push(format!("{field}: unsupported type"));
                    continue;
                }
                _ => {}
            }
            let start = cursor.position();
            let value = Value::read(&mut cursor, type_code, code_page)?;
            let text = match value {
                Value::Text(text) => Some((text.view, unit_width(text.code_page))),
                _ => None,
            };
            let (start, end) = text.map_or((start, cursor.position()), |(view, _)| {
                (view.start(), view.end())
            });
            let range = start - stream.start()..end - stream.start();
            let bytes = &mut patched[range.clone()];
            bytes.fill(0);
            if let Some((_, width)) = text {
                if !bytes.len().is_multiple_of(width) {
                    return Err(CodecError::malformed("property-set string size"));
                }
                if let Some(letters) = bytes.len().checked_sub(width) {
                    for unit in bytes[..letters].chunks_exact_mut(width) {
                        unit[0] = b' ';
                    }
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
    // A document type declaration can declare entities whose replacement text
    // differs from the bytes in the stream, and its recovery path parses a
    // rewritten copy, so no value range is proven to be the stored string.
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
        let mut values = property.children().filter(roxmltree::Node::is_element);
        let value = values.next();
        let equation = property.attributes().any(|attribute| {
            !matches!(attribute.name(), "name" | "pid" | "fmtid" | "IsEquation")
                || (attribute.name() == "IsEquation" && attribute.value() != "False")
        });
        let Some(value) = value.filter(|_| !equation && values.next().is_none()) else {
            report
                .unchecked
                .push(format!("{name}: XML formula or unsupported property"));
            continue;
        };
        if value.tag_name().namespace()
            != Some("http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes")
            || !matches!(value.tag_name().name(), "lpstr" | "lpwstr" | "bstr")
            || value.attributes().len() != 0
            || value.children().any(|node| !node.is_text())
        {
            report
                .unchecked
                .push(format!("{name}: unsupported XML value"));
            continue;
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

#[cfg(test)]
mod tests;
