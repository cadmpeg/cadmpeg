// SPDX-License-Identifier: Apache-2.0
//! Typed SW Objects document metadata.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod configuration_manager;
pub(crate) mod configuration_properties;
pub(crate) mod default_properties;
pub(crate) mod mass_properties;
pub(crate) mod part;
pub(crate) mod saved_properties;

use std::cell::RefCell;
use std::rc::Rc;

use crate::container::{ContainerScan, Section};
use crate::stored::NATIVE_TO_IR;
use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, View};
use cadmpeg_core::error::readable;
use cadmpeg_core::text::is_decimal_digits;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::AttributeId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::Exactness;

use crate::layout::{
    transformed_reference_enclosure_extent as enclosure_extent,
    transformed_reference_plane_metadata as trans_plane,
};

pub(crate) fn attributes(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    properties: Option<&PropertyReads>,
    annotations: &mut Annotations,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Vec<SourceAttribute>, CodecError> {
    let mut out = Vec::new();
    for section in scan.sections() {
        let undeclared = undeclared_vectors(section);
        scan_vectors(
            section,
            &VectorScan {
                token: BOUNDING_ENVELOPE_CLASS.as_bytes(),
                name: &cadmpeg_ir::identity_component!("bounding_envelope"),
                count: 4,
                skip: 4,
                all_lengths: true,
            },
            &undeclared,
            &mut out,
            annotations,
        )?;
        scan_vectors(
            section,
            &VectorScan {
                token: DEFAULT_REFERENCE_PLANE_CLASS.as_bytes(),
                name: &cadmpeg_ir::identity_component!("default_reference_plane"),
                count: 9,
                skip: 0,
                all_lengths: false,
            },
            &undeclared,
            &mut out,
            annotations,
        )?;
        scan_part(section, &mut out, annotations, losses)?;
        configuration_manager::append(section, &mut out, annotations, losses)?;
        scan_transformed_reference_plane(section, &mut out, annotations)?;
        if properties.is_none() || !is_saved_property_owner(section) {
            scan_units_xml(ctx, section, &mut out, annotations, losses)?;
        }
        saved_properties::append_summary(ctx, section, &mut out, annotations, losses)?;
    }
    if let Some(properties) = properties {
        let saved = properties.read(ctx, scan)?;
        out.extend(saved.rows.iter().cloned());
        annotations
            .append(saved.annotations.clone())
            .map_err(CodecError::malformed)?;
        losses.extend(saved.losses.iter().cloned());
        given_up.extend(saved.given_up.iter().cloned());
    } else {
        default_properties::append(ctx, scan, &mut out, annotations, losses, given_up)?;
        configuration_properties::append(ctx, scan, &mut out, annotations, losses, given_up)?;
    }
    Ok(out)
}

#[derive(PartialEq, Eq)]
struct CarrierIdentity {
    id: cadmpeg_ir::ids::UnknownId,
    stream: cadmpeg_ir::StreamName,
    stored: Sha256Digest,
    payload: Sha256Digest,
}

impl CarrierIdentity {
    fn of(section: Section<'_>) -> Self {
        let payload = Sha256Digest::digest(section.payload());
        let stored = if std::ptr::eq(section.payload(), section.stored_payload()) {
            payload.clone()
        } else {
            Sha256Digest::digest(section.stored_payload())
        };
        Self {
            id: section.native_id(),
            stream: section.source_stream().clone(),
            stored,
            payload,
        }
    }
}

#[derive(Default)]
pub(crate) struct PropertyReads {
    projections: RefCell<Vec<(Vec<CarrierIdentity>, Rc<SavedPropertyProjection>)>>,
}

impl PropertyReads {
    pub(crate) fn read(
        &self,
        ctx: &DecodeContext<'_>,
        scan: &ContainerScan<'_>,
    ) -> Result<Rc<SavedPropertyProjection>, CodecError> {
        let roster = scan
            .sections()
            .filter(|section| is_saved_property_owner(*section))
            .map(CarrierIdentity::of)
            .collect::<Vec<_>>();
        let mut reads = self.projections.borrow_mut();
        if let Some((_, projection)) = reads.iter().find(|(held, _)| held == &roster) {
            return Ok(Rc::clone(projection));
        }
        let projection = Rc::new(saved_property_projection(ctx, scan)?);
        reads.push((roster, Rc::clone(&projection)));
        Ok(projection)
    }
}

#[derive(Default)]
pub(crate) struct SavedPropertyProjection {
    pub(crate) rows: Vec<SourceAttribute>,
    annotations: Annotations,
    losses: Vec<LossNote>,
    given_up: Vec<GivenUpPart>,
}

#[cfg(test)]
pub(crate) fn saved_property_rows(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
) -> Result<Vec<SourceAttribute>, CodecError> {
    saved_property_projection(ctx, scan).map(|projection| projection.rows)
}

fn saved_property_projection(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
) -> Result<SavedPropertyProjection, CodecError> {
    let mut projection = SavedPropertyProjection::default();
    let SavedPropertyProjection {
        rows,
        annotations,
        losses,
        given_up,
    } = &mut projection;
    for section in scan
        .sections()
        .filter(|section| is_saved_property_owner(*section))
    {
        scan_units_xml(ctx, section, rows, annotations, losses)?;
    }
    default_properties::append(ctx, scan, rows, annotations, losses, given_up)?;
    configuration_properties::append(ctx, scan, rows, annotations, losses, given_up)?;
    Ok(projection)
}

const PROPERTY_CARRIER_PART: &str = "property-carrier";

fn give_up_carrier(
    ctx: &DecodeContext<'_>,
    owner: Section<'_>,
    error: CodecError,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<(), CodecError> {
    let cause = cadmpeg_ir::unknown::part::Cause::Unreadable.of(&error);
    owner.give_up_digest_part(
        ctx,
        PROPERTY_CARRIER_PART,
        ArenaClass::Model,
        cause,
        error,
        given_up,
    )
}

fn canonical_decimal(text: &str) -> Option<u32> {
    if !is_decimal_digits(text) || (text.len() > 1 && text.starts_with('0')) {
        return None;
    }
    text.parse().ok()
}

pub(crate) fn is_saved_property_attribute(attribute: &SourceAttribute) -> bool {
    default_properties::is_attribute(attribute) || configuration_properties::is_attribute(attribute)
}

pub(crate) fn is_saved_property_owner(owner: Section<'_>) -> bool {
    default_properties::is_owner(owner) || configuration_properties::is_owner(owner)
}

fn scan_transformed_reference_plane(
    section: Section<'_>,
    out: &mut Vec<SourceAttribute>,
    annotations: &mut Annotations,
) -> Result<(), CodecError> {
    const TOKEN: &[u8] = b"moTransRefPlaneData_c";
    for offset in memchr::memmem::find_iter(section.payload(), TOKEN) {
        let Some(values) = transformed_enclosure(section.payload(), offset) else {
            continue;
        };
        let (Some(center), Some(upper), Some(lower), Some(radius)) = (
            millimetres(&values[..3]),
            millimetres(&values[3..6]),
            millimetres(&values[6..9]),
            AttributeValue::float(values[9] * NATIVE_TO_IR),
        ) else {
            continue;
        };
        out.push(attribute(
            section,
            offset,
            &cadmpeg_ir::identity_component!("transformed_reference_enclosure"),
            TOKEN,
            vec![center, upper, lower, radius],
            annotations,
        )?);
    }
    Ok(())
}

/// Whether the class name at `token` stands in its class declaration with
/// schema 1. A record follows a declaration only.
fn declares_class(payload: &[u8], token: usize, name: &[u8]) -> bool {
    token
        .checked_sub(crate::layout::mfc_new_class_header::LEN)
        .and_then(|at| crate::declaration::declaration_at(payload, at))
        .is_some_and(|found| found.schema == 1 && found.name.as_bytes() == name)
}

pub(crate) fn transformed_enclosure(payload: &[u8], token: usize) -> Option<[f64; 10]> {
    if !declares_class(payload, token, b"moTransRefPlaneData_c") {
        return None;
    }
    let body = token.checked_add(b"moTransRefPlaneData_c".len())?;
    payload.get(body..body.checked_add(trans_plane::LEN)?)?;
    if body
        .checked_add(trans_plane::EXTENT_PRESENT)
        .and_then(|at| payload.get(at))
        != Some(&1)
    {
        return None;
    }
    let start = body.checked_add(trans_plane::LEN)?;
    payload.get(start..start.checked_add(enclosure_extent::LEN)?)?;
    let values = View::finite_f64s_le_at::<10>(payload, start)?;
    valid_transformed_enclosure(&values).then_some(values)
}

pub(crate) fn valid_transformed_enclosure(values: &[f64; 10]) -> bool {
    let [x, y, z, x_max, y_max, z_max, x_min, y_min, z_min, radius] = *values;
    radius >= 0.0
        && x_min <= x
        && x <= x_max
        && y_min <= y
        && y <= y_max
        && z_min <= z
        && z <= z_max
}

fn scan_units_xml(
    ctx: &DecodeContext<'_>,
    section: Section<'_>,
    out: &mut Vec<SourceAttribute>,
    annotations: &mut Annotations,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(decoded) = crate::container::xml_text_checked(section.payload()) else {
        return Ok(());
    };
    if decoded.utf16_damaged {
        losses.push(crate::container::utf16_damage_note(
            section.source_stream().as_str(),
        ));
    }
    let Some(document) = readable(ctx.parse_xml(decoded.text.as_ref(), "decode XML tree"))? else {
        return Ok(());
    };
    for node in document.descendants().filter(roxmltree::Node::is_element) {
        let value = if node.tag_name().name() == "SW_UnitsLinear" {
            node.text()
        } else if node.attribute("Name") == Some("SW_UnitsLinear") {
            node.attribute("Value").or_else(|| node.text())
        } else {
            node.attribute("SW_UnitsLinear")
        };
        let Some(code) = value.and_then(|value| value.trim().parse::<i64>().ok()) else {
            continue;
        };
        out.push(attribute(
            section,
            document.source_range(node.range()).start,
            &cadmpeg_ir::identity_component!("source_linear_unit_code"),
            b"SW_UnitsLinear",
            vec![AttributeValue::Integer(code)],
            annotations,
        )?);
    }
    Ok(())
}

pub(crate) const BOUNDING_ENVELOPE_CLASS: &str = "moBBoxCenterData_c";
pub(crate) const DEFAULT_REFERENCE_PLANE_CLASS: &str = "moDefaultRefPlnData_c";
pub(crate) const DOCUMENT_METADATA_SECTION: &str = "SWObjects/DocumentMetadata";

/// The offsets of the class names in a `SWObjects/DocumentMetadata` section
/// that holds nothing but bounding envelopes and default reference planes with
/// no class declaration, the form earlier releases wrote; empty for any other
/// section.
fn undeclared_vectors(section: Section<'_>) -> Vec<usize> {
    if section.name() != Some(DOCUMENT_METADATA_SECTION) {
        return Vec::new();
    }
    undeclared_records(section.payload()).unwrap_or_default()
}

fn undeclared_records(payload: &[u8]) -> Option<Vec<usize>> {
    let mut offsets = Vec::new();
    let mut rest = payload;
    while !rest.is_empty() {
        offsets.push(payload.len().checked_sub(rest.len())?);
        let envelope = rest
            .strip_prefix(BOUNDING_ENVELOPE_CLASS.as_bytes())
            .and_then(|body| body.strip_prefix(&1u32.to_le_bytes()));
        rest = if let Some(body) = envelope {
            View::finite_f64s_le_at::<4>(body, 0)?;
            body.get(4 * 8..)?
        } else {
            let body = rest.strip_prefix(DEFAULT_REFERENCE_PLANE_CLASS.as_bytes())?;
            View::finite_f64s_le_at::<9>(body, 0)?;
            body.get(9 * 8..)?
        };
    }
    Some(offsets)
}

struct VectorScan<'a> {
    token: &'a [u8],
    name: &'a cadmpeg_ir::ids::IdentityComponent,
    count: usize,
    skip: usize,
    all_lengths: bool,
}

fn scan_vectors(
    section: Section<'_>,
    scan: &VectorScan<'_>,
    undeclared: &[usize],
    out: &mut Vec<SourceAttribute>,
    annotations: &mut Annotations,
) -> Result<(), CodecError> {
    let VectorScan {
        token,
        name,
        count,
        skip,
        all_lengths,
    } = *scan;
    let payload = section.payload();
    let finder = memchr::memmem::Finder::new(token);
    let mut cursor = 0;
    while let Some(rel) = finder.find(&payload[cursor..]) {
        let Some(offset) = cursor.checked_add(rel) else {
            break;
        };
        let Some(next_cursor) = offset.checked_add(1) else {
            break;
        };
        cursor = next_cursor;
        if !declares_class(payload, offset, token) && !undeclared.contains(&offset) {
            continue;
        }
        let Some(start) = offset
            .checked_add(token.len())
            .and_then(|end| end.checked_add(skip))
        else {
            continue;
        };
        let Some(values) = (0..count)
            .map(|index| {
                index
                    .checked_mul(8)
                    .and_then(|byte_offset| start.checked_add(byte_offset))
                    .and_then(|at| View::f64_le_at(payload, at))
            })
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let values = if all_lengths {
            millimetres(&values).map(|lengths| vec![lengths])
        } else {
            millimetres(&values[..3])
                .zip(AttributeValue::vector(values[3..].iter().copied()))
                .map(|(lengths, ratios)| vec![lengths, ratios])
        };
        let Some(values) = values else {
            continue;
        };
        out.push(attribute(
            section,
            offset,
            name,
            token,
            values,
            annotations,
        )?);
    }
    Ok(())
}

fn scan_part(
    section: Section<'_>,
    out: &mut Vec<SourceAttribute>,
    annotations: &mut Annotations,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    match part::parse(section.payload()) {
        part::Root::Absent => {}
        part::Root::Unsupported => losses.push(
            crate::loss::SldprtLossCode::MetadataPartRootUnsupported.note(format!(
                "Part root in {} has an unsupported scalar prefix or continuation",
                section.source_stream().as_str()
            )),
        ),
        part::Root::Supported(prefix) => {
            let mut values = vec![AttributeValue::Integer(i64::from(prefix.first_word))];
            if let Some(word) = prefix.trailing_word {
                values.push(AttributeValue::Integer(i64::from(word)));
            }
            out.push(attribute(
                section,
                prefix.token_offset,
                &cadmpeg_ir::identity_component!("part_record"),
                part::TOKEN,
                values,
                annotations,
            )?);
        }
    }
    Ok(())
}

fn millimetres(values: &[f64]) -> Option<AttributeValue> {
    AttributeValue::vector(values.iter().map(|value| value * NATIVE_TO_IR))
}

fn attribute(
    section: Section<'_>,
    offset: usize,
    name: &cadmpeg_ir::ids::IdentityComponent,
    token: &[u8],
    values: Vec<AttributeValue>,
    annotations: &mut Annotations,
) -> Result<SourceAttribute, CodecError> {
    let id = AttributeId::compose(
        &cadmpeg_ir::ids::IdentityNamespace::from_components(
            cadmpeg_ir::format_id!(crate::dialect::registry_ids::FORMAT),
            &cadmpeg_ir::identity_component!("metadata"),
            name,
        ),
        cadmpeg_ir::ids::IdentityKey::from(section.ordinal()).colon(offset),
    );
    crate::annotations::note(
        annotations,
        &id,
        section.source_stream(),
        u64_from_index(offset),
        std::str::from_utf8(token).unwrap_or(name.as_str()),
        Exactness::ByteExact,
    )?;
    Ok(SourceAttribute {
        values: values.into_iter().map(Some).collect(),
        ..SourceAttribute::new(id, AttributeTarget::Document.into(), name.as_str().into())
    })
}

#[cfg(test)]
mod tests;
