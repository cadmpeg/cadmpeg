// SPDX-License-Identifier: Apache-2.0
//! Conservative compound property-value scrubbing.

use cadmpeg_container::compound::{CompoundEntry, CompoundSnapshot};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
use cadmpeg_core::CodecError;
use serde::Serialize;

use crate::layout::{
    oleps_property_identifier_offset as directory, oleps_property_set_header as set_header,
    oleps_section_descriptor as descriptor, oleps_stream_header as header,
    oleps_typed_value_header as typed,
};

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
        if properties(&mut patched, name, &mut report).is_none() {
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

fn word(bytes: &[u8], offset: usize) -> Option<usize> {
    let mut view = View::over_retained(bytes);
    view.skip(offset)?;
    usize::try_from(view.u32_le()?).ok()
}

fn short(bytes: &[u8], offset: usize) -> Option<u16> {
    let mut view = View::over_retained(bytes);
    view.skip(offset)?;
    view.u16_le()
}

fn properties(bytes: &mut [u8], name: &str, report: &mut ScrubReport) -> Option<()> {
    if short(bytes, header::BYTE_ORDER)? != header::BYTE_ORDER_VALUE
        || short(bytes, header::VERSION)? > 1
    {
        return None;
    }
    let sections = word(bytes, header::SECTION_COUNT)?;
    if !(1..=2).contains(&sections) {
        return None;
    }
    let mut previous_end = header::LEN + sections * descriptor::LEN;
    for section in 0..sections {
        let descriptor = header::LEN + section * descriptor::LEN;
        let guid =
            bytes.get(descriptor + descriptor::FMTID..descriptor + descriptor::SECTION_OFFSET)?;
        let known =
            guid == [
                0xe0, 0x85, 0x9f, 0xf2, 0xf9, 0x4f, 0x68, 0x10, 0xab, 0x91, 0x08, 0x00, 0x2b, 0x27,
                0xb3, 0xd9,
            ] || guid
                == [
                    0x02, 0xd5, 0xcd, 0xd5, 0x9c, 0x2e, 0x1b, 0x10, 0x93, 0x97, 0x08, 0x00, 0x2b,
                    0x2c, 0xf9, 0xae,
                ]
                || guid
                    == [
                        0x05, 0xd5, 0xcd, 0xd5, 0x9c, 0x2e, 0x1b, 0x10, 0x93, 0x97, 0x08, 0x00,
                        0x2b, 0x2c, 0xf9, 0xae,
                    ];
        let base = word(bytes, descriptor + descriptor::SECTION_OFFSET)?;
        let size = word(bytes, base + set_header::SIZE)?;
        let end = base.checked_add(size)?;
        if base < previous_end || end > bytes.len() || size < set_header::LEN {
            return None;
        }
        previous_end = end;
        if !known {
            report
                .unchecked
                .push(format!("{name}: section {section}: unknown FMTID"));
            continue;
        }
        let set = bytes.get_mut(base..end)?;
        let count = word(set, set_header::PROPERTY_COUNT)?;
        View::over_retained(set).counted(u64::try_from(count).ok()?, directory::LEN)?;
        let directory_end = set_header::LEN.checked_add(count.checked_mul(directory::LEN)?)?;
        let entry_offset = |index| set_header::LEN + index * directory::LEN;
        let mut previous = directory_end;
        let mut codepage = None;
        for index in 0..count {
            let entry = entry_offset(index);
            let pid = word(set, entry + directory::PID)?;
            let offset = word(set, entry + directory::VALUE_OFFSET)?;
            let next = if index + 1 == count {
                size
            } else {
                word(set, entry_offset(index + 1) + directory::VALUE_OFFSET)?
            };
            if offset < previous
                || !offset.is_multiple_of(typed::LEN)
                || next <= offset
                || next > size
            {
                return None;
            }
            previous = next;
            if pid == 1 {
                let control = set.get(offset..next)?;
                if codepage.is_some()
                    || short(control, typed::TYPE)? != 2
                    || short(control, typed::PADDING)? != typed::PADDING_VALUE
                {
                    return None;
                }
                let encoding = short(control, typed::LEN)?;
                if !matches!(encoding, 65001 | 1200) {
                    return None;
                }
                codepage = Some(encoding);
            }
        }
        let codepage = codepage?;
        for index in 0..count {
            let entry = entry_offset(index);
            let pid = word(set, entry + directory::PID)?;
            let offset = word(set, entry + directory::VALUE_OFFSET)?;
            let next = if index + 1 == count {
                size
            } else {
                word(set, entry_offset(index + 1) + directory::VALUE_OFFSET)?
            };
            let value = set.get_mut(offset..next)?;
            let field = format!("{name}: section {section}: PID {pid}");
            if pid == 0 {
                report.unchecked.push(format!(
                    "{field}: dictionary; design name dependencies not proven absent"
                ));
                continue;
            }
            if pid == 1 {
                report
                    .unchecked
                    .push(format!("{field}: codepage control retained"));
                continue;
            }
            let kind = short(value, typed::TYPE)?;
            if short(value, typed::PADDING)? != typed::PADDING_VALUE {
                return None;
            }
            let length = match kind {
                0 | 1 => continue,
                2 | 11 => 2,
                3 | 4 | 19 => 4,
                5 | 7 | 20 | 21 | 64 => 8,
                30 | 31 => {
                    let count = word(value, typed::LEN)?;
                    let width = if kind == 31 || codepage == 1200 { 2 } else { 1 };
                    let length = count.checked_mul(width)?;
                    if count == 0 {
                        return None;
                    }
                    let payload = typed::LEN + size_of::<u32>();
                    let data = value.get_mut(payload..payload.checked_add(length)?)?;
                    let before = data.to_vec();
                    for character in data.chunks_exact_mut(width) {
                        character.fill(0);
                        character[0] = b' ';
                    }
                    data[length - width..].fill(0);
                    if data != before {
                        report.changed.push(field);
                    }
                    continue;
                }
                _ => {
                    report.unchecked.push(format!("{field}: unsupported type"));
                    continue;
                }
            };
            let payload = value.get_mut(typed::LEN..typed::LEN + length)?;
            if payload.iter().any(|byte| *byte != 0) {
                payload.fill(0);
                report.changed.push(field);
            }
        }
    }
    Some(())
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
