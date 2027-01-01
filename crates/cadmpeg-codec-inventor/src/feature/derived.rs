// SPDX-License-Identifier: Apache-2.0
//! Stored derived-body source operands.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use serde::Serialize;

use super::{
    parse_property, PmDcFeature, PmDcFeatureProperty, PmDcFeaturePropertyKind,
    PmDcFeaturePropertyPayload,
};
use crate::layout::{
    pm_dc_content_header as header, pm_dc_content_header_v28 as header_v28,
    pm_dc_derived_component_fields as fields, pm_dc_derived_component_suffix as suffix,
    pm_dc_derived_source_field as source_field, pm_dc_derived_source_stamp as stamp,
};
use crate::pmdc::{state_content_header, PmDcReference};
use crate::reader::Cursor;
use crate::reference_names::path_key;
use crate::sketch::PmDcTransform;

pub(crate) const CLASS_ID: crate::label::ClassId =
    crate::label::ClassId(cadmpeg_ir::native::bytes::NativeBytes::new([
        0xee, 0xcb, 0x29, 0x8e, 0x2c, 0x45, 0x65, 0x08, 0x20, 0x10, 0x4e, 0xb5, 0x5d, 0x06, 0x2c,
        0x80,
    ]));

pub(crate) const COMPONENT_RECORD_TYPE: [u8; 16] = [
    0x93, 0xeb, 0xb5, 0xbf, 0xd4, 0x11, 0xe8, 0x43, 0xc0, 0x00, 0x1c, 0x85, 0xe8, 0x9c, 0x6b, 0x4f,
];

const SOURCE_TYPE: [u8; 16] = [
    0x3c, 0xc0, 0x48, 0x21, 0x00, 0x42, 0x42, 0x0b, 0xa6, 0x21, 0x03, 0xb2, 0x0b, 0x7f, 0x48, 0x91,
];
const COMPONENT_TYPE: [u8; 16] = [
    0xa0, 0x34, 0x36, 0x3f, 0xd3, 0x11, 0x91, 0xb5, 0xc0, 0x00, 0x03, 0x85, 0xe8, 0x9c, 0x6b, 0x4f,
];
const COMPONENT_TYPES: [[u8; 16]; 5] = [
    [
        0x9f, 0x34, 0x36, 0x3f, 0xd3, 0x11, 0x91, 0xb5, 0xc0, 0x00, 0x03, 0x85, 0xe8, 0x9c, 0x6b,
        0x4f,
    ],
    [
        0x60, 0x4d, 0x87, 0x90, 0xd0, 0x11, 0xf8, 0xd1, 0x00, 0x08, 0xca, 0xbc, 0x06, 0x63, 0xdc,
        0x09,
    ],
    [
        0x18, 0x4d, 0x87, 0x90, 0xd0, 0x11, 0xf8, 0xd1, 0x00, 0x08, 0xca, 0xbc, 0x06, 0x63, 0xdc,
        0x09,
    ],
    [
        0xd7, 0x7e, 0x5d, 0x25, 0xd3, 0x11, 0xf2, 0xb5, 0xc0, 0x00, 0x03, 0x85, 0xe8, 0x9c, 0x6b,
        0x4f,
    ],
    [
        0xa7, 0xfb, 0xcb, 0x1d, 0xb6, 0x4f, 0x16, 0xcf, 0xe9, 0x79, 0x01, 0x9e, 0xae, 0x94, 0xa4,
        0xdf,
    ],
];
const NULL_REFERENCE: PmDcReference = PmDcReference::from_packed(0);
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Property {
    Source {
        component: PmDcReference,
    },
    Component {
        state: i32,
        references: [PmDcReference; 4],
        terminal: PmDcReference,
    },
}

impl Property {
    pub(crate) fn references(&self) -> Vec<PmDcReference> {
        match self {
            Self::Source { component } => vec![*component],
            Self::Component {
                references,
                terminal,
                ..
            } => references.iter().copied().chain([*terminal]).collect(),
        }
    }
}

pub(super) fn parser(type_id: [u8; 16], version: u8) -> Option<super::PropertyDispatch> {
    match type_id {
        SOURCE_TYPE if version == 16 || Shape::of(version).is_some() => {
            Some(super::PropertyDispatch::Full(parse_source))
        }
        COMPONENT_TYPE if Shape::of(version).is_some() => {
            Some(super::PropertyDispatch::Full(parse_component))
        }
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct Shape {
    source_stamps: usize,
    flags_extension: bool,
    suffix: bool,
}

impl Shape {
    /// Segment majors 18 through 31. Stamps follow the content-header law.
    /// The component suffix is present from version 21, and `flags_extension`
    /// from version 28. Version 16 keeps its separate variable component.
    fn of(version: u8) -> Option<Self> {
        if !(18..=31).contains(&version) {
            return None;
        }
        let source_stamps = match version {
            0..=22 => 0,
            23..=24 => 1,
            _ => 2,
        };
        Some(Self {
            source_stamps,
            flags_extension: version >= 28,
            suffix: version >= 21,
        })
    }

    fn header_len(self) -> usize {
        if self.flags_extension {
            header_v28::LEN
        } else {
            header::LEN
        }
    }

    fn source_len(self) -> Option<usize> {
        self.header_len()
            .checked_add(self.source_stamps.checked_mul(stamp::LEN)?)?
            .checked_add(source_field::LEN)
    }

    fn component_len(self) -> Option<usize> {
        self.header_len()
            .checked_add(fields::LEN)?
            .checked_add(if self.suffix { suffix::LEN } else { 0 })
    }
}

fn local_reference(reference: PmDcReference) -> bool {
    reference.qualified() && reference.index() != 0
}

fn parse_source(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    if version != 16 && Shape::of(version).is_none() {
        return Err(CodecError::malformed(
            "Inventor derived source version is outside the stored-body form",
        ));
    }
    parse_property(source, version, "derived source", |cursor| {
        let component = cursor.reference("derived component")?;
        let null = version != 16 && component == NULL_REFERENCE;
        if !null && !local_reference(component) {
            return Err(CodecError::malformed(
                "Inventor derived source component reference is invalid",
            ));
        }
        Ok(PmDcFeaturePropertyKind::Derived {
            definition: Property::Source { component },
        })
    })
}

fn parse_component(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let Some(shape) = Shape::of(version) else {
        return Err(CodecError::malformed(
            "Inventor derived component version is outside the stored-body form",
        ));
    };
    super::parse_state_property(source, version, "derived component", |cursor| {
        let state = cursor.i32("derived component state")?;
        if state != fields::STATE_VALUE {
            return Err(CodecError::malformed(
                "Inventor derived component state is unsupported",
            ));
        }
        let references = [
            cursor.reference("derived component reference 0")?,
            cursor.reference("derived component reference 1")?,
            cursor.reference("derived transform")?,
            cursor.reference("derived component reference 3")?,
        ];
        let [first, second, transform, fourth] = references;
        let null = second == NULL_REFERENCE;
        if ![first, transform, fourth].into_iter().all(local_reference)
            || (!null && !local_reference(second))
        {
            return Err(CodecError::malformed(
                "Inventor derived component reference is invalid",
            ));
        }
        if cursor.u32("derived component list marker")? != fields::MARKER_VALUE
            || cursor.u32("derived component list count")? != fields::COUNT_VALUE
        {
            return Err(CodecError::malformed(
                "Inventor derived component list is not empty",
            ));
        }
        let terminal = cursor.reference("derived component terminal")?;
        if (null && terminal != NULL_REFERENCE) || (!null && !local_reference(terminal)) {
            return Err(CodecError::malformed(
                "Inventor derived component terminal reference is invalid",
            ));
        }
        if shape.suffix && cursor.u32("derived component suffix state")? != suffix::STATE_VALUE {
            return Err(CodecError::malformed(
                "Inventor derived component suffix state is unsupported",
            ));
        }
        Ok(PmDcFeaturePropertyKind::Derived {
            definition: Property::Component {
                state,
                references,
                terminal,
            },
        })
    })
}

pub(crate) fn component_source_index(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<Option<u32>, CodecError> {
    let read = (|| -> Result<Option<u32>, CodecError> {
        let mut cursor = Cursor::new(source);
        let header = state_content_header(&mut cursor, version)?;
        let _state = cursor.u32("derived component state")?;
        let _value = cursor.u32("derived component value")?;
        let refs = crate::pmdc::reference_list(&mut cursor, 2, "derived component references")?;
        if refs.references().is_empty() || cursor.u32("derived component name prefix")? != 0 {
            return Ok(None);
        }
        let name = cursor.utf16_max(ctx, "derived component name", 4_096)?;
        if name.is_empty() {
            return Ok(None);
        }
        let _tail = cursor.reference("derived component tail reference")?;
        if cursor.u32("derived component trailer")? != 0 {
            return Ok(None);
        }
        cursor.finish("derived component")?;
        Ok(Some(header.source_index))
    })();
    match read {
        Ok(source) => Ok(source),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(_) => Ok(None),
    }
}

pub(crate) fn operands<'a>(
    feature: &PmDcFeature,
    mut property: impl FnMut(u32) -> Option<&'a PmDcFeatureProperty>,
    mut record: impl FnMut(u32) -> Option<(String, u64)>,
    transforms: &'a [PmDcTransform],
) -> Option<(&'a PmDcFeatureProperty, &'a PmDcTransform)> {
    let shape = Shape::of(feature.save_version_major)?;
    let (source_len, component_len) = (shape.source_len()?, shape.component_len()?);
    let slots = feature.properties.references();
    if feature.properties.marker() != 2
        || slots.len() != 3
        || slots.iter().any(|reference| !local_reference(*reference))
    {
        return None;
    }
    let source = property(slots[2].record_ordinal()?)?;
    let source_record = record(source.identity.record_ordinal)?;
    if source.save_version_major != feature.save_version_major
        || source.header.stamps.len() != shape.source_stamps
        || source.header.stamps.iter().any(|stamp| *stamp < -1)
        || source.header.flags_extension.is_some() != shape.flags_extension
        || source.identity.type_id.as_str() != crate::pmdc::type_id_string(SOURCE_TYPE)
        || source_record.0 != source.identity.type_id.as_str()
        || source_record.1 != cadmpeg_core::decode::u64_from_index(source_len)
    {
        return None;
    }
    let PmDcFeaturePropertyKind::Derived {
        definition: Property::Source { component },
    } = source.kind
    else {
        return None;
    };
    if !local_reference(component) {
        return None;
    }
    let source = property(component.record_ordinal()?)?;
    let source_record = record(source.identity.record_ordinal)?;
    if source.save_version_major != feature.save_version_major
        || !source.header.stamps.is_empty()
        || source.header.flags_extension.is_some() != shape.flags_extension
        || source.identity.type_id.as_str() != crate::pmdc::type_id_string(COMPONENT_TYPE)
        || source_record.0 != source.identity.type_id.as_str()
        || source_record.1 != cadmpeg_core::decode::u64_from_index(component_len)
    {
        return None;
    }
    let PmDcFeaturePropertyKind::Derived {
        definition:
            Property::Component {
                state,
                references,
                terminal,
            },
    } = source.kind
    else {
        return None;
    };
    if state != fields::STATE_VALUE {
        return None;
    }
    for (reference, expected) in references
        .into_iter()
        .chain([terminal])
        .zip(COMPONENT_TYPES)
    {
        if !local_reference(reference)
            || !crate::pmdc::type_id_eq(&record(reference.record_ordinal()?)?.0, expected)
        {
            return None;
        }
    }
    let mut matches = transforms.iter().filter(|transform| {
        transform.identity.segment_token == feature.identity.segment_token
            && transform.save_version_major == feature.save_version_major
            && Some(transform.identity.record_ordinal) == references[2].record_ordinal()
    });
    let transform = matches.next()?;
    matches.next().is_none().then_some((source, transform))
}

pub(crate) fn external_document<'a>(
    name: Option<&str>,
    references: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Option<&'a str> {
    let name = name?.trim();
    if name.is_empty() {
        return None;
    }
    let mut candidates = vec![name];
    if let Some((_, tail)) = name.rsplit_once("::") {
        let tail = tail.trim();
        if !tail.is_empty() && tail != name {
            candidates.push(tail);
        }
    }
    let mut found = None;
    for (id, path) in references {
        let leaf = path_leaf(path);
        if candidates
            .iter()
            .any(|candidate| same_leaf(candidate, leaf))
        {
            if found.is_some() {
                return None;
            }
            found = Some(id);
        }
    }
    found
}

fn path_leaf(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path).trim()
}

fn same_leaf(candidate: &str, leaf: &str) -> bool {
    !candidate.is_empty() && !leaf.is_empty() && path_key(candidate) == path_key(leaf)
}

pub(crate) fn native_source_loss(
    labels: &[crate::label::PmDcFeatureLabel],
    resolved: usize,
) -> Result<Option<cadmpeg_ir::report::loss::LossNote>, CodecError> {
    let count = labels
        .iter()
        .filter(|label| label.class_id() == CLASS_ID)
        .count();
    let unresolved = count.checked_sub(resolved).ok_or_else(|| {
        CodecError::malformed("Inventor derived source resolutions exceed derived labels")
    })?;
    Ok((unresolved != 0).then(|| {
        let mut message = format!(
            "{unresolved} derived component source construction(s), including external document selection and source placement, remain in native records. Stored result geometry supplies no replayable external construction."
        );
        let variable_count = labels
            .iter()
            .filter(|label| label.class_id() == CLASS_ID && label.save_version_major == 16)
            .count();
        if variable_count != 0 {
            message.push(' ');
            message.push_str(&variable_count.to_string());
            message.push_str(
                " segment-major-16 component(s) retain variable lists with unresolved bounds and roles, source-body selection, and placement.",
            );
        }
        crate::loss::InventorLossCode::FeatureDerivedSourceNative.note(message)
    }))
}

#[cfg(test)]
mod tests;
