// SPDX-License-Identifier: Apache-2.0
//! Typed Inventor-native structural records.

pub(crate) mod protein;
pub(crate) mod ufrx;

use cadmpeg_ir::native::bytes::NativeBytes;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::{NativeConvertError, NativeNamespace};
use serde::{
    de::Error as _,
    ser::{SerializeSeq, SerializeStruct},
    Deserialize, Serialize,
};
use std::fmt::{Display, Formatter};

use crate::pmdc::{PmDcPairedReferenceList, PmDcReference};
use crate::presentation::RenderingStyleExtension;

/// The one state record of `arena`. The refusal calls the state `name`.
fn single_state_record<T: serde::de::DeserializeOwned>(
    ctx: &DecodeContext<'_>,
    namespace: &NativeNamespace,
    arena: &str,
    name: &str,
) -> Result<T, NativeConvertError> {
    let [record] = <[_; 1]>::try_from(namespace.arena_as_for_decode::<T>(ctx, arena)?).map_err(
        |records: Vec<_>| {
            <serde_json::Error as serde::de::Error>::custom(format!(
                "Inventor native data has {} {name} state records",
                records.len()
            ))
        },
    )?;
    Ok(record)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct VersionTupleRecord {
    pub(crate) revision: u8,
    pub(crate) minor: u8,
    pub(crate) major: u8,
    pub(crate) state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DatabaseRecord {
    pub(crate) id: String,
    pub(crate) band: u32,
    pub(crate) database_id: String,
    pub(crate) schema: u32,
    pub(crate) created_by: VersionTupleRecord,
    pub(crate) created_filetime: u64,
    pub(crate) saved_by: VersionTupleRecord,
    pub(crate) saved_filetime: u64,
    pub(crate) note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DatabaseIssueRecord {
    pub(crate) id: String,
    pub(crate) band: u32,
    pub(crate) detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SegmentRegistryRecord {
    pub(crate) id: String,
    pub(crate) ordinal: u32,
    pub(crate) display_name: String,
    pub(crate) segment_id: String,
    pub(crate) revision_id: String,
    pub(crate) type_name: String,
    pub(crate) object_count: u64,
    pub(crate) node_count: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RevisionPayloadForm {
    None,
    Short,
    Long,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RevisionRecord {
    pub(crate) id: String,
    pub(crate) ordinal: u32,
    pub(crate) revision_id: String,
    pub(crate) flags: u32,
    pub(crate) kind: u16,
    pub(crate) payload_form: RevisionPayloadForm,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StructuralIssueRecord {
    pub(crate) id: String,
    pub(crate) scope: String,
    pub(crate) detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PropertySetRecord {
    pub(crate) id: String,
    pub(crate) path: String,
    pub(crate) directory_id: u32,
    pub(crate) version: u16,
    pub(crate) system_identifier: u32,
    pub(crate) clsid: String,
    pub(crate) section_count: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PropertyValueKind {
    Empty {
        type_code: u16,
    },
    Signed {
        type_code: u16,
    },
    Unsigned {
        type_code: u16,
    },
    Float {
        type_code: u16,
    },
    Bool {
        type_code: u16,
    },
    Filetime {
        type_code: u16,
    },
    String {
        type_code: u16,
    },
    Guid {
        type_code: u16,
    },
    Binary {
        type_code: u16,
        len: usize,
    },
    Clipboard {
        type_code: u16,
        format: u32,
        len: usize,
    },
    Vector {
        type_code: u16,
        len: usize,
    },
    Dictionary,
    Unknown {
        type_code: u16,
    },
}

impl PropertyValueKind {
    fn type_code(&self) -> Option<u16> {
        match self {
            Self::Dictionary => None,
            Self::Empty { type_code }
            | Self::Signed { type_code }
            | Self::Unsigned { type_code }
            | Self::Float { type_code }
            | Self::Bool { type_code }
            | Self::Filetime { type_code }
            | Self::String { type_code }
            | Self::Guid { type_code }
            | Self::Binary { type_code, .. }
            | Self::Clipboard { type_code, .. }
            | Self::Vector { type_code, .. }
            | Self::Unknown { type_code } => Some(*type_code),
        }
    }

    fn from_wire(text: &str, type_code: Option<u16>) -> Result<Self, String> {
        if text == "dictionary" {
            return match type_code {
                None => Ok(Self::Dictionary),
                Some(type_code) => Err(format!(
                    "dictionary property value_kind cannot carry type_code {type_code}"
                )),
            };
        }
        let Some(type_code) = type_code else {
            return Err(format!("property value_kind {text} requires type_code"));
        };
        let expected = crate::property_set::property_kind_name(type_code);
        if text.split(':').next() != Some(expected) {
            return Err(format!("property value_kind {text} disagrees with type_code {type_code}: expected {expected}"));
        }
        match text {
            "empty" => Ok(Self::Empty { type_code }),
            "signed" => Ok(Self::Signed { type_code }),
            "unsigned" => Ok(Self::Unsigned { type_code }),
            "float" => Ok(Self::Float { type_code }),
            "bool" => Ok(Self::Bool { type_code }),
            "filetime" => Ok(Self::Filetime { type_code }),
            "string" => Ok(Self::String { type_code }),
            "guid" => Ok(Self::Guid { type_code }),
            "unknown" => Ok(Self::Unknown { type_code }),
            text => {
                if let Some(len) = text.strip_prefix("binary:") {
                    let len = len
                        .parse()
                        .map_err(|_| format!("property value_kind {text}"))?;
                    return Ok(Self::Binary { type_code, len });
                }
                if let Some(rest) = text.strip_prefix("clipboard:") {
                    let (format, len) = rest
                        .split_once(':')
                        .ok_or_else(|| format!("property value_kind {text}"))?;
                    let format = format
                        .parse()
                        .map_err(|_| format!("property value_kind {text}"))?;
                    let len = len
                        .parse()
                        .map_err(|_| format!("property value_kind {text}"))?;
                    return Ok(Self::Clipboard {
                        type_code,
                        format,
                        len,
                    });
                }
                if let Some(len) = text.strip_prefix("vector:") {
                    let len = len
                        .parse()
                        .map_err(|_| format!("property value_kind {text}"))?;
                    return Ok(Self::Vector { type_code, len });
                }
                Err(format!("property value_kind {text}"))
            }
        }
    }
}

impl Display for PropertyValueKind {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty { .. } => formatter.write_str("empty"),
            Self::Signed { .. } => formatter.write_str("signed"),
            Self::Unsigned { .. } => formatter.write_str("unsigned"),
            Self::Float { .. } => formatter.write_str("float"),
            Self::Bool { .. } => formatter.write_str("bool"),
            Self::Filetime { .. } => formatter.write_str("filetime"),
            Self::String { .. } => formatter.write_str("string"),
            Self::Guid { .. } => formatter.write_str("guid"),
            Self::Binary { len, .. } => write!(formatter, "binary:{len}"),
            Self::Clipboard { format, len, .. } => {
                write!(formatter, "clipboard:{format}:{len}")
            }
            Self::Vector { len, .. } => write!(formatter, "vector:{len}"),
            Self::Dictionary => formatter.write_str("dictionary"),
            Self::Unknown { .. } => formatter.write_str("unknown"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "PropertyRecordWire")]
pub(crate) struct PropertyRecord {
    pub(crate) id: String,
    pub(crate) set_path: String,
    pub(crate) section_ordinal: u32,
    pub(crate) fmtid: String,
    pub(crate) property_id: u32,
    pub(crate) name: Option<String>,
    pub(crate) value_kind: PropertyValueKind,
    pub(crate) scalar_value: Option<String>,
    pub(crate) raw_len: u64,
    pub(crate) raw_sha256: cadmpeg_ir::hash::digest::Sha256Digest,
}

struct DisplayField<'a, T: Display>(&'a T);

impl<T: Display> Serialize for DisplayField<'_, T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self.0)
    }
}

impl Serialize for PropertyRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut fields = serializer.serialize_struct("PropertyRecordWire", 11)?;
        fields.serialize_field("id", &self.id)?;
        fields.serialize_field("set_path", &self.set_path)?;
        fields.serialize_field("section_ordinal", &self.section_ordinal)?;
        fields.serialize_field("fmtid", &self.fmtid)?;
        fields.serialize_field("property_id", &self.property_id)?;
        fields.serialize_field("name", &self.name)?;
        fields.serialize_field("type_code", &self.value_kind.type_code())?;
        fields.serialize_field("value_kind", &DisplayField(&self.value_kind))?;
        fields.serialize_field("scalar_value", &self.scalar_value)?;
        fields.serialize_field("raw_len", &self.raw_len)?;
        fields.serialize_field("raw_sha256", &self.raw_sha256)?;
        fields.end()
    }
}

#[derive(Deserialize)]
struct PropertyRecordWire {
    id: String,
    set_path: String,
    section_ordinal: u32,
    fmtid: String,
    property_id: u32,
    name: Option<String>,
    type_code: Option<u16>,
    value_kind: String,
    scalar_value: Option<String>,
    raw_len: u64,
    raw_sha256: String,
}

impl TryFrom<PropertyRecordWire> for PropertyRecord {
    type Error = String;

    fn try_from(wire: PropertyRecordWire) -> Result<Self, Self::Error> {
        Ok(Self {
            value_kind: PropertyValueKind::from_wire(&wire.value_kind, wire.type_code)?,
            id: wire.id,
            set_path: wire.set_path,
            section_ordinal: wire.section_ordinal,
            fmtid: wire.fmtid,
            property_id: wire.property_id,
            name: wire.name,
            scalar_value: wire.scalar_value,
            raw_len: wire.raw_len,
            raw_sha256: cadmpeg_ir::hash::digest::Sha256Digest::try_from(wire.raw_sha256)
                .map_err(|error| format!("raw_sha256: {error}"))?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PropertySectionRecord {
    pub(crate) id: String,
    pub(crate) set_path: String,
    pub(crate) ordinal: u32,
    pub(crate) fmtid: String,
    pub(crate) code_page: Option<u16>,
    pub(crate) offsets_ordered: bool,
    pub(crate) dictionary_entries: u64,
    pub(crate) property_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PropertySetIssueRecord {
    pub(crate) id: String,
    pub(crate) path: String,
    pub(crate) directory_id: u32,
    pub(crate) detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AssemblyOccurrenceRecord {
    pub(crate) id: String,
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    pub(crate) header_value: u32,
    pub(crate) header_id: u16,
    pub(crate) next_reference: u32,
    pub(crate) flags: u32,
    pub(crate) owner_reference: u32,
    pub(crate) node_index: u32,
    pub(crate) state: [i32; 2],
    pub(crate) ordinal_key: u32,
    pub(crate) related_references: Vec<u32>,
    pub(crate) child_reference: u32,
    pub(crate) occurrence_id: u32,
}

impl AssemblyOccurrenceRecord {
    pub(crate) fn from_occurrence(
        ctx: &DecodeContext<'_>,
        occurrence: &crate::assembly::AssemblyOccurrence,
    ) -> Result<Self, CodecError> {
        ctx.charge_entities(1, "admit Inventor native assembly occurrence")?;
        let id = format!(
            "inventor:assembly:occurrence#{}-{}",
            occurrence.segment_token, occurrence.record_ordinal
        );
        let segment_token = occurrence.segment_token.clone();
        Ok(Self {
            id,
            segment_token,
            record_ordinal: occurrence.record_ordinal,
            header_value: occurrence.header_value,
            header_id: occurrence.header_id,
            next_reference: occurrence.next_reference,
            flags: occurrence.flags,
            owner_reference: occurrence.owner_reference,
            node_index: occurrence.node_index,
            state: occurrence.state,
            ordinal_key: occurrence.ordinal_key,
            related_references: occurrence.related_references.clone(),
            child_reference: occurrence.child_reference,
            occurrence_id: occurrence.occurrence_id,
        })
    }
}

/// One entry of the reference table in a schema-26 `RSeDb` band extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DatabaseReferenceRecord {
    pub(crate) id: String,
    pub(crate) band: u32,
    pub(crate) ordinal: u32,
    /// The one-based index that component reference records select.
    pub(crate) index: u32,
    pub(crate) database_id: String,
    pub(crate) path: String,
    pub(crate) band_label: String,
    pub(crate) name: String,
    pub(crate) values: [u32; 3],
}

impl DatabaseReferenceRecord {
    pub(crate) fn from_reference(
        ctx: &DecodeContext<'_>,
        band: u32,
        ordinal: usize,
        reference: &crate::database::DatabaseReference,
        database_id: String,
    ) -> Result<Self, CodecError> {
        ctx.charge_entities(1, "admit Inventor native database reference")?;
        let ordinal = u32::try_from(ordinal).map_err(|_| {
            CodecError::malformed("Inventor database reference ordinal exceeds u32")
        })?;
        Ok(Self {
            id: format!("inventor:rse:database-reference#v{band}-{ordinal}"),
            band,
            ordinal,
            index: reference.index,
            database_id,
            path: reference.path.clone(),
            band_label: reference.label.clone(),
            name: reference.name.clone(),
            values: reference.values,
        })
    }
}

/// One `AmRx` component instance record: an occurrence of a schema-26
/// assembly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ComponentInstanceRecord {
    pub(crate) id: String,
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    pub(crate) header_id: u16,
    pub(crate) component_reference: u32,
    /// The database-reference index of the component reference record that
    /// `component_reference` selects, when it selects one.
    pub(crate) reference_index: Option<u32>,
    pub(crate) occurrence_id: u32,
    pub(crate) occurrence_key: u32,
    pub(crate) instance_number: u32,
}

impl ComponentInstanceRecord {
    pub(crate) fn from_instance(
        ctx: &DecodeContext<'_>,
        instance: &crate::assembly::ComponentInstance,
    ) -> Result<Self, CodecError> {
        ctx.charge_entities(1, "admit Inventor native component instance")?;
        Ok(Self {
            id: format!(
                "inventor:assembly:component-instance#{}-{}",
                instance.segment_token, instance.record_ordinal
            ),
            segment_token: instance.segment_token.clone(),
            record_ordinal: instance.record_ordinal,
            header_id: instance.header_id,
            component_reference: instance.component_reference,
            reference_index: instance.reference_index,
            occurrence_id: instance.occurrence_id,
            occurrence_key: instance.occurrence_key,
            instance_number: instance.instance_number,
        })
    }
}

/// The hexadecimal text of a record type identifier.
fn hex_type_id(type_id: &[u8; 16]) -> String {
    let mut output = String::with_capacity(32);
    for byte in type_id {
        crate::decode::push_hex(&mut output, *byte);
    }
    output
}

/// One `AmDc` assembly constraint or joint node record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AssemblyConstraintRecord {
    pub(crate) id: String,
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    pub(crate) type_id: String,
    pub(crate) header_value: u32,
    pub(crate) header_id: u16,
    pub(crate) label_reference: u32,
    pub(crate) flags: u32,
    pub(crate) owner_reference: u32,
    pub(crate) index: u32,
    pub(crate) invariant: u32,
    pub(crate) group_reference: u32,
    /// The kind byte of the node.
    pub(crate) kind: u8,
    pub(crate) sides: Vec<AssemblyConstraintSideRecord>,
    pub(crate) holders: Vec<AssemblyConstraintHolderRecord>,
    pub(crate) status: u8,
    /// The number of the node's default name.
    pub(crate) number: u32,
    pub(crate) bits: u32,
    pub(crate) suppressed: bool,
    pub(crate) suffix_len: u64,
    pub(crate) suffix_sha256: String,
}

impl AssemblyConstraintRecord {
    pub(crate) fn from_node(
        ctx: &DecodeContext<'_>,
        node: &crate::assembly::constraints::ConstraintNode<'_>,
    ) -> Result<Self, CodecError> {
        ctx.charge_entities(1, "admit Inventor native assembly constraint")?;
        Ok(Self {
            id: format!(
                "inventor:assembly:constraint#{}-{}",
                node.segment_token, node.record_ordinal
            ),
            segment_token: node.segment_token.clone(),
            record_ordinal: node.record_ordinal,
            type_id: hex_type_id(&node.type_id),
            header_value: node.header_value,
            header_id: node.header_id,
            label_reference: node.label_reference,
            flags: node.flags,
            owner_reference: node.owner_reference,
            index: node.index,
            invariant: node.invariant,
            group_reference: node.group_reference,
            kind: node.kind,
            sides: node.sides.iter().map(Self::from_side).collect(),
            holders: node.holders.iter().map(Self::from_holder).collect(),
            status: node.status,
            number: node.number,
            bits: node.bits,
            suppressed: node.suppressed(),
            suffix_len: cadmpeg_core::decode::u64_from_index(node.suffix.window().len()),
            suffix_sha256: cadmpeg_ir::hash::sha256_hex(node.suffix.window()),
        })
    }

    fn from_side(
        side: &crate::assembly::constraints::ConstraintSide<'_>,
    ) -> AssemblyConstraintSideRecord {
        AssemblyConstraintSideRecord {
            type_id: hex_type_id(&side.type_id),
            header_value: side.header_value,
            header_id: side.header_id,
            occurrence_reference: side.occurrence_reference,
            occurrence_ordinal: side.occurrence_ordinal,
            copy_reference: side.copy_reference,
            copy_ordinal: side.copy_ordinal,
            copy_type_id: hex_type_id(&side.copy_type_id),
            copy_payload_len: cadmpeg_core::decode::u64_from_index(
                side.copy_payload.window().len(),
            ),
            copy_payload_sha256: cadmpeg_ir::hash::sha256_hex(side.copy_payload.window()),
            path: side.path.clone(),
            geometry: Self::from_geometry(&side.geometry),
            suffix_len: cadmpeg_core::decode::u64_from_index(side.suffix.window().len()),
            suffix_sha256: cadmpeg_ir::hash::sha256_hex(side.suffix.window()),
        }
    }

    fn from_holder(
        holder: &crate::assembly::constraints::ParameterHolder,
    ) -> AssemblyConstraintHolderRecord {
        AssemblyConstraintHolderRecord {
            role: holder.role,
            name: holder.parameter.name.clone(),
            nominal: holder.parameter.nominal,
            value: holder.parameter.value,
            unit_reference: holder.parameter.unit_reference,
            formula_reference: holder.parameter.formula_reference,
        }
    }

    fn from_geometry(
        geometry: &crate::assembly::constraints::GeometryCopy,
    ) -> AssemblyConstraintGeometryRecord {
        use crate::assembly::constraints::GeometryCopy;
        match geometry {
            GeometryCopy::Plane { origin, u, v } => AssemblyConstraintGeometryRecord::Plane {
                origin: *origin,
                u: *u,
                v: *v,
            },
            GeometryCopy::Line { point, direction } => AssemblyConstraintGeometryRecord::Line {
                point: *point,
                direction: *direction,
            },
            GeometryCopy::Direction { direction } => AssemblyConstraintGeometryRecord::Direction {
                direction: *direction,
            },
            GeometryCopy::Point { point } => {
                AssemblyConstraintGeometryRecord::Point { point: *point }
            }
            GeometryCopy::Circle {
                centre,
                normal,
                major,
                radius,
            } => AssemblyConstraintGeometryRecord::Circle {
                centre: *centre,
                normal: *normal,
                major: *major,
                radius: *radius,
            },
            GeometryCopy::Cylinder {
                radius,
                point,
                axis,
            } => AssemblyConstraintGeometryRecord::Cylinder {
                radius: *radius,
                point: *point,
                axis: *axis,
            },
            GeometryCopy::Frame {
                origin,
                x_axis,
                y_axis,
                z_axis,
            } => AssemblyConstraintGeometryRecord::Frame {
                origin: *origin,
                x_axis: *x_axis,
                y_axis: *y_axis,
                z_axis: *z_axis,
            },
            GeometryCopy::Unread => AssemblyConstraintGeometryRecord::Unread,
        }
    }
}

/// One side of an `AmDc` assembly constraint node record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AssemblyConstraintSideRecord {
    pub(crate) type_id: String,
    pub(crate) header_value: u32,
    pub(crate) header_id: u16,
    pub(crate) occurrence_reference: u32,
    /// The block ordinal of the occurrence state record, when read.
    pub(crate) occurrence_ordinal: Option<u32>,
    pub(crate) copy_reference: u32,
    /// The block ordinal of the geometry copy record.
    pub(crate) copy_ordinal: u32,
    pub(crate) copy_type_id: String,
    pub(crate) copy_payload_len: u64,
    pub(crate) copy_payload_sha256: String,
    /// The occurrence path of the copy; empty for the assembly's own geometry.
    pub(crate) path: Vec<u32>,
    pub(crate) geometry: AssemblyConstraintGeometryRecord,
    pub(crate) suffix_len: u64,
    pub(crate) suffix_sha256: String,
}

/// The geometry a constraint side's copy stores, in the owner's coordinates,
/// in centimetres.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum AssemblyConstraintGeometryRecord {
    Plane {
        origin: [f64; 3],
        u: [f64; 3],
        v: [f64; 3],
    },
    Line {
        point: [f64; 3],
        direction: [f64; 3],
    },
    Direction {
        direction: [f64; 3],
    },
    Point {
        point: [f64; 3],
    },
    Circle {
        centre: [f64; 3],
        normal: [f64; 3],
        major: [f64; 3],
        radius: f64,
    },
    Cylinder {
        radius: f64,
        point: [f64; 3],
        axis: [f64; 3],
    },
    /// A right-handed frame: origin and the x, y, and z axes.
    Frame {
        origin: [f64; 3],
        x_axis: [f64; 3],
        y_axis: [f64; 3],
        z_axis: [f64; 3],
    },
    /// A copy whose type the reader does not decode.
    Unread,
}

/// One parameter holder of an `AmDc` assembly constraint node record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AssemblyConstraintHolderRecord {
    /// The role of the parameter: the high byte states the value or a limit,
    /// the low byte the unit of the parameter.
    pub(crate) role: u16,
    pub(crate) name: String,
    pub(crate) nominal: f64,
    /// The stored value: centimetres for a length, radians for an angle.
    pub(crate) value: f64,
    pub(crate) unit_reference: u32,
    pub(crate) formula_reference: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "AssemblyPlacementRecordWire")]
pub(crate) struct AssemblyPlacementRecord {
    pub(crate) id: String,
    segment_token: String,
    record_ordinal: u32,
    header_id: u16,
    owner_reference: u32,
    attribute_reference: u32,
    state: u8,
    transform_prefix: bool,
    #[serde(flatten, with = "crate::compact_matrix::assembly_wire")]
    pub(crate) transform: crate::compact_matrix::CompactMatrix,
    branch: u8,
    graphics_state: u8,
    pub(crate) occurrence_id: u32,
    graphics_index: u32,
    object_reference: u32,
    suffix_len: std::num::NonZeroU64,
    suffix_sha256: cadmpeg_ir::hash::digest::Sha256Digest,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct AssemblyPlacementRecordWire {
    pub(crate) id: String,
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    pub(crate) header_id: u16,
    pub(crate) owner_reference: u32,
    pub(crate) attribute_reference: u32,
    pub(crate) state: u8,
    pub(crate) transform_prefix: bool,
    #[serde(flatten, with = "crate::compact_matrix::assembly_wire")]
    pub(crate) transform: crate::compact_matrix::CompactMatrix,
    pub(crate) branch: u8,
    pub(crate) graphics_state: u8,
    pub(crate) occurrence_id: u32,
    pub(crate) graphics_index: u32,
    pub(crate) object_reference: u32,
    pub(crate) suffix_len: u64,
    pub(crate) suffix_sha256: String,
}

impl AssemblyPlacementRecordWire {
    pub(crate) fn from_placement(placement: &crate::assembly::AssemblyPlacement<'_>) -> Self {
        Self {
            id: format!(
                "inventor:assembly:placement#{}-{}",
                placement.segment_token, placement.record_ordinal
            ),
            segment_token: placement.segment_token.clone(),
            record_ordinal: placement.record_ordinal,
            header_id: placement.header_id,
            owner_reference: placement.owner_reference,
            attribute_reference: placement.attribute_reference,
            state: placement.state,
            transform_prefix: placement.transform_prefix,
            transform: placement.transform,
            branch: placement.branch,
            graphics_state: placement.graphics_state,
            occurrence_id: placement.occurrence_id,
            graphics_index: placement.graphics_index,
            object_reference: placement.object_reference,
            suffix_len: cadmpeg_core::decode::u64_from_index(placement.suffix.window().len()),
            suffix_sha256: cadmpeg_ir::hash::sha256_hex(placement.suffix.window()),
        }
    }
}

impl AssemblyPlacementRecord {
    pub(crate) fn component_digest(&self) -> Option<&cadmpeg_ir::hash::digest::Sha256Digest> {
        (self.suffix_len.get() == 4).then_some(&self.suffix_sha256)
    }
}

impl TryFrom<AssemblyPlacementRecordWire> for AssemblyPlacementRecord {
    type Error = String;
    fn try_from(wire: AssemblyPlacementRecordWire) -> Result<Self, Self::Error> {
        Ok(Self {
            id: wire.id,
            segment_token: wire.segment_token,
            record_ordinal: wire.record_ordinal,
            header_id: wire.header_id,
            owner_reference: wire.owner_reference,
            attribute_reference: wire.attribute_reference,
            state: wire.state,
            transform_prefix: wire.transform_prefix,
            transform: wire.transform,
            branch: wire.branch,
            graphics_state: wire.graphics_state,
            occurrence_id: wire.occurrence_id,
            graphics_index: wire.graphics_index,
            object_reference: wire.object_reference,
            suffix_len: std::num::NonZeroU64::new(wire.suffix_len)
                .ok_or("suffix_len must not be zero")?,
            suffix_sha256: cadmpeg_ir::hash::digest::Sha256Digest::try_from(wire.suffix_sha256)
                .map_err(|error| format!("suffix_sha256: {error}"))?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesignViewRepresentationRecord {
    pub(crate) id: String,
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    pub(crate) name: String,
    pub(crate) member_references: Vec<u32>,
    pub(crate) suffix_len: u64,
    pub(crate) suffix_sha256: cadmpeg_ir::hash::digest::Sha256Digest,
}

impl DesignViewRepresentationRecord {
    pub(crate) fn from_representation(
        ctx: &DecodeContext<'_>,
        representation: &crate::assembly::DesignViewRepresentation<'_>,
    ) -> Result<Self, CodecError> {
        ctx.charge_entities(1, "admit Inventor design-view representation")?;
        Ok(Self {
            id: format!(
                "inventor:design-view:representation#{}-{}",
                representation.segment_token, representation.record_ordinal
            ),
            segment_token: representation.segment_token.clone(),
            record_ordinal: representation.record_ordinal,
            name: representation.name.clone(),
            member_references: representation.member_references.clone(),
            suffix_len: cadmpeg_core::decode::u64_from_index(representation.suffix.window().len()),
            suffix_sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(
                representation.suffix.window(),
            ),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesignViewVisibilityOffRecord {
    pub(crate) id: String,
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    pub(crate) occurrence_path: Vec<u32>,
    /// The state byte after the path: 0 hides the occurrence, 1 shows it.
    pub(crate) value: u8,
    /// The bytes after the key list of the occurrence-path node that the
    /// record selects.
    pub(crate) path_tail_len: u64,
    pub(crate) path_tail_sha256: cadmpeg_ir::hash::digest::Sha256Digest,
    pub(crate) suffix_len: u64,
    pub(crate) suffix_sha256: cadmpeg_ir::hash::digest::Sha256Digest,
}

impl DesignViewVisibilityOffRecord {
    pub(crate) fn from_state(
        ctx: &DecodeContext<'_>,
        state: &crate::assembly::DesignViewVisibilityOff<'_>,
    ) -> Result<Self, CodecError> {
        ctx.charge_entities(1, "admit Inventor design-view visibility state")?;
        Ok(Self {
            id: format!(
                "inventor:design-view:visibility#{}-{}",
                state.segment_token, state.record_ordinal
            ),
            segment_token: state.segment_token.clone(),
            record_ordinal: state.record_ordinal,
            occurrence_path: state.occurrence_path.clone(),
            value: state.value,
            path_tail_len: cadmpeg_core::decode::u64_from_index(state.path_tail.window().len()),
            path_tail_sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(
                state.path_tail.window(),
            ),
            suffix_len: cadmpeg_core::decode::u64_from_index(state.suffix.window().len()),
            suffix_sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(state.suffix.window()),
        })
    }
}

cadmpeg_core::named_optional_field!(deserialize_placement_key, u32, "placement_key");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AssemblyGroundingRecord {
    #[serde(
        default,
        deserialize_with = "deserialize_placement_key",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) placement_key: Option<u32>,
    pub(crate) id: String,
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    pub(crate) header_value: u32,
    pub(crate) header_id: u16,
    pub(crate) next_reference: u32,
    pub(crate) flags: u32,
    pub(crate) suffix_len: u64,
    pub(crate) suffix_sha256: cadmpeg_ir::hash::digest::Sha256Digest,
}

impl AssemblyGroundingRecord {
    pub(crate) fn from_grounding(
        ctx: &DecodeContext<'_>,
        grounding: &crate::assembly::OccurrenceGrounding<'_>,
    ) -> Result<Self, CodecError> {
        ctx.charge_entities(1, "admit Inventor assembly grounding")?;
        Ok(Self {
            id: format!(
                "inventor:assembly:grounding#{}-{}",
                grounding.segment_token, grounding.record_ordinal
            ),
            segment_token: grounding.segment_token.clone(),
            record_ordinal: grounding.record_ordinal,
            placement_key: grounding.placement_key,
            header_value: grounding.header_value,
            header_id: grounding.header_id,
            next_reference: grounding.next_reference,
            flags: grounding.flags,
            suffix_len: cadmpeg_core::decode::u64_from_index(grounding.suffix.window().len()),
            suffix_sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(
                grounding.suffix.window(),
            ),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PmAppDefaultStyleRecord {
    pub(crate) id: String,
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    pub(crate) segment_version_major: u8,
    pub(crate) header_value: u32,
    pub(crate) header_id: u16,
    pub(crate) material_reference: u32,
    pub(crate) rendering_style_reference: u32,
    pub(crate) related_references: [u32; 7],
    pub(crate) state: u8,
    pub(crate) terminal_reference: u32,
    pub(crate) suffix_len: u64,
    pub(crate) suffix_sha256: cadmpeg_ir::hash::digest::Sha256Digest,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "PmAppRenderingStyleRecordWire")]
pub(crate) struct PmAppRenderingStyleRecord {
    pub(crate) id: String,
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    segment_version_major: u8,
    header_value: u32,
    header_id: u16,
    state: u8,
    flags: u16,
    values: [u16; 2],
    default_state: u32,
    value: u32,
    name_reference: u32,
    name: String,
    comment: String,
    long_name: String,
    extension: Option<RenderingStyleExtension>,
    suffix_len: u64,
    suffix_sha256: cadmpeg_ir::hash::digest::Sha256Digest,
}

impl Serialize for PmAppRenderingStyleRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let extension = self.extension.as_ref();
        let mut fields = serializer.serialize_struct("PmAppRenderingStyleRecordWire", 24)?;
        fields.serialize_field("id", &self.id)?;
        fields.serialize_field("segment_token", self.segment_token.as_str())?;
        fields.serialize_field("record_ordinal", &self.record_ordinal)?;
        fields.serialize_field("segment_version_major", &self.segment_version_major)?;
        fields.serialize_field("header_value", &self.header_value)?;
        fields.serialize_field("header_id", &self.header_id)?;
        fields.serialize_field("state", &self.state)?;
        fields.serialize_field("flags", &self.flags)?;
        fields.serialize_field("values", &self.values)?;
        fields.serialize_field("default_state", &self.default_state)?;
        fields.serialize_field("value", &self.value)?;
        fields.serialize_field("name_reference", &self.name_reference)?;
        fields.serialize_field("name", &self.name)?;
        fields.serialize_field("comment", &self.comment)?;
        fields.serialize_field("long_name", &self.long_name)?;
        fields.serialize_field("style_state", &extension.map(|value| value.style_state))?;
        fields.serialize_field(
            "style_label",
            &extension.map(|value| value.style_label.as_str()),
        )?;
        fields.serialize_field(
            "asset_guid",
            &extension.map(|value| value.asset_guid.as_str()),
        )?;
        fields.serialize_field(
            "material_id",
            &extension.map(|value| value.material_id.as_str()),
        )?;
        fields.serialize_field(
            "asset_library_id",
            &extension.map(|value| value.asset_library_id.as_str()),
        )?;
        fields.serialize_field("style_values", &extension.map(|value| value.style_values))?;
        fields.serialize_field("guid", &extension.map(|value| value.guid.as_str()))?;
        fields.serialize_field("suffix_len", &self.suffix_len)?;
        fields.serialize_field("suffix_sha256", &self.suffix_sha256)?;
        fields.end()
    }
}

#[derive(Deserialize)]
pub(crate) struct PmAppRenderingStyleRecordWire {
    pub(crate) id: String,
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    pub(crate) segment_version_major: u8,
    pub(crate) header_value: u32,
    pub(crate) header_id: u16,
    pub(crate) state: u8,
    pub(crate) flags: u16,
    pub(crate) values: [u16; 2],
    pub(crate) default_state: u32,
    pub(crate) value: u32,
    pub(crate) name_reference: u32,
    pub(crate) name: String,
    pub(crate) comment: String,
    pub(crate) long_name: String,
    pub(crate) style_state: Option<u16>,
    pub(crate) style_label: Option<String>,
    pub(crate) asset_guid: Option<String>,
    pub(crate) material_id: Option<String>,
    pub(crate) asset_library_id: Option<String>,
    pub(crate) style_values: Option<[u16; 2]>,
    pub(crate) guid: Option<String>,
    pub(crate) suffix_len: u64,
    pub(crate) suffix_sha256: String,
}

impl TryFrom<PmAppRenderingStyleRecordWire> for PmAppRenderingStyleRecord {
    type Error = String;

    fn try_from(wire: PmAppRenderingStyleRecordWire) -> Result<Self, Self::Error> {
        let extension = match (
            wire.style_state,
            wire.style_label,
            wire.asset_guid,
            wire.material_id,
            wire.asset_library_id,
            wire.style_values,
            wire.guid,
        ) {
            (None, None, None, None, None, None, None) => None,
            (
                Some(style_state),
                Some(style_label),
                Some(asset_guid),
                Some(material_id),
                Some(asset_library_id),
                Some(style_values),
                Some(guid),
            ) => Some(RenderingStyleExtension {
                style_state,
                style_label,
                asset_guid,
                material_id,
                asset_library_id,
                style_values,
                guid,
            }),
            _ => {
                return Err("rendering style extension fields must be present together".into());
            }
        };
        if let Some(detail) = rendering_style_issue(
            wire.segment_version_major,
            &wire.comment,
            extension.is_some(),
        ) {
            return Err(detail.into());
        }
        Ok(Self {
            id: wire.id,
            segment_token: wire.segment_token,
            record_ordinal: wire.record_ordinal,
            segment_version_major: wire.segment_version_major,
            header_value: wire.header_value,
            header_id: wire.header_id,
            state: wire.state,
            flags: wire.flags,
            values: wire.values,
            default_state: wire.default_state,
            value: wire.value,
            name_reference: wire.name_reference,
            name: wire.name,
            comment: wire.comment,
            long_name: wire.long_name,
            extension,
            suffix_len: wire.suffix_len,
            suffix_sha256: cadmpeg_ir::hash::digest::Sha256Digest::try_from(wire.suffix_sha256)
                .map_err(|error| format!("suffix_sha256: {error}"))?,
        })
    }
}

fn rendering_style_issue(
    segment_version_major: u8,
    comment: &str,
    has_extension: bool,
) -> Option<&'static str> {
    if has_extension != (segment_version_major >= 17) {
        Some("rendering style extension disagrees with segment_version_major")
    } else if segment_version_major >= 17 && !comment.is_empty() {
        Some("rendering style comment must be empty for segment_version_major >= 17")
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "PmGraphicsFaceRecordWire")]
pub(crate) struct PmGraphicsFaceRecord {
    pub(crate) id: String,
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    pub(crate) segment_version_major: u8,
    pub(crate) header_value: u32,
    pub(crate) header_id: u16,
    pub(crate) flags: u32,
    pub(crate) styles: PmDcReference,
    pub(crate) surface: PmDcReference,
    pub(crate) parent: PmDcReference,
    pub(crate) state: u32,
    pub(crate) edge_references: PmDcPairedReferenceList<[u32; 2]>,
    pub(crate) visibility_state: u8,
    pub(crate) bounds: [cadmpeg_ir::scalar::FiniteReal; 6],
    pub(crate) key: u32,
    pub(crate) values: [u32; 2],
}

struct ReferenceIndexes<'a>(&'a [PmDcReference]);

impl Serialize for ReferenceIndexes<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut items = serializer.serialize_seq(Some(self.0.len()))?;
        for reference in self.0 {
            items.serialize_element(&reference.index())?;
        }
        items.end()
    }
}

struct ReferenceQualifiers<'a>(&'a [PmDcReference]);

impl Serialize for ReferenceQualifiers<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut items = serializer.serialize_seq(Some(self.0.len()))?;
        for reference in self.0 {
            items.serialize_element(&reference.qualified())?;
        }
        items.end()
    }
}

impl Serialize for PmGraphicsFaceRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let references = self.edge_references.references();
        let mut fields = serializer.serialize_struct("PmGraphicsFaceRecordWire", 21)?;
        fields.serialize_field("id", &self.id)?;
        fields.serialize_field("segment_token", self.segment_token.as_str())?;
        fields.serialize_field("record_ordinal", &self.record_ordinal)?;
        fields.serialize_field("segment_version_major", &self.segment_version_major)?;
        fields.serialize_field("header_value", &self.header_value)?;
        fields.serialize_field("header_id", &self.header_id)?;
        fields.serialize_field("flags", &self.flags)?;
        fields.serialize_field("styles_reference", &self.styles.index())?;
        fields.serialize_field("styles_reference_qualified", &self.styles.qualified())?;
        fields.serialize_field("surface_reference", &self.surface.index())?;
        fields.serialize_field("surface_reference_qualified", &self.surface.qualified())?;
        fields.serialize_field("parent_reference", &self.parent.index())?;
        fields.serialize_field("parent_reference_qualified", &self.parent.qualified())?;
        fields.serialize_field("state", &self.state)?;
        fields.serialize_field("edge_references", &ReferenceIndexes(references))?;
        fields.serialize_field(
            "edge_reference_qualifiers",
            &ReferenceQualifiers(references),
        )?;
        fields.serialize_field(
            "edge_list_metadata",
            &self.edge_references.metadata().copied(),
        )?;
        fields.serialize_field("visibility_state", &self.visibility_state)?;
        fields.serialize_field("bounds", &self.bounds)?;
        fields.serialize_field("key", &self.key)?;
        fields.serialize_field("values", &self.values)?;
        fields.end()
    }
}

#[derive(Deserialize)]
struct PmGraphicsFaceRecordWire {
    id: String,
    segment_token: String,
    record_ordinal: u32,
    segment_version_major: u8,
    header_value: u32,
    header_id: u16,
    flags: u32,
    styles_reference: u32,
    styles_reference_qualified: bool,
    surface_reference: u32,
    surface_reference_qualified: bool,
    parent_reference: u32,
    parent_reference_qualified: bool,
    state: u32,
    edge_references: Vec<u32>,
    edge_reference_qualifiers: Vec<bool>,
    edge_list_metadata: Option<[u32; 2]>,
    visibility_state: u8,
    bounds: [cadmpeg_ir::scalar::FiniteReal; 6],
    key: u32,
    values: [u32; 2],
}

impl TryFrom<PmGraphicsFaceRecordWire> for PmGraphicsFaceRecord {
    type Error = String;

    fn try_from(wire: PmGraphicsFaceRecordWire) -> Result<Self, Self::Error> {
        Ok(Self {
            id: wire.id,
            segment_token: wire.segment_token,
            record_ordinal: wire.record_ordinal,
            segment_version_major: wire.segment_version_major,
            header_value: wire.header_value,
            header_id: wire.header_id,
            flags: wire.flags,
            styles: PmDcReference::new(wire.styles_reference, wire.styles_reference_qualified)
                .ok_or("reference index exceeds 31 bits")?,
            surface: PmDcReference::new(wire.surface_reference, wire.surface_reference_qualified)
                .ok_or("reference index exceeds 31 bits")?,
            parent: PmDcReference::new(wire.parent_reference, wire.parent_reference_qualified)
                .ok_or("reference index exceeds 31 bits")?,
            state: wire.state,
            edge_references: PmDcPairedReferenceList::new(
                wire.edge_list_metadata,
                PmDcReference::zip(wire.edge_references, wire.edge_reference_qualifiers)?,
            )
            .ok_or("edge_list_metadata disagrees with edge_references")?,
            visibility_state: wire.visibility_state,
            bounds: wire.bounds,
            key: wire.key,
            values: wire.values,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "PmGraphicsStyleCollectionRecordWire")]
pub(crate) struct PmGraphicsStyleCollectionRecord {
    id: String,
    segment_token: cadmpeg_ir::ids::IdentityKey,
    record_ordinal: u32,
    pub(crate) segment_version_major: u8,
    pub(crate) style_references: PmDcPairedReferenceList<[u32; 2]>,
}

impl PmGraphicsStyleCollectionRecord {
    pub(crate) fn new(
        id: String,
        segment_token: cadmpeg_ir::ids::IdentityKey,
        record_ordinal: u32,
        segment_version_major: u8,
        style_references: PmDcPairedReferenceList<[u32; 2]>,
    ) -> Result<Self, String> {
        let suffix = id
            .strip_prefix("inventor:presentation:graphics-style-collection#")
            .and_then(|value| value.rsplit_once('-'));
        if !suffix.is_some_and(|(token, ordinal)| {
            token == segment_token.as_str()
                && (ordinal == "0" || !ordinal.starts_with('0'))
                && ordinal.bytes().all(|byte| byte.is_ascii_digit())
                && ordinal.parse::<u32>() == Ok(record_ordinal)
        }) {
            return Err("graphics style collection id disagrees with its location".into());
        }
        Ok(Self {
            id,
            segment_token,
            record_ordinal,
            segment_version_major,
            style_references,
        })
    }

    pub(crate) fn id(&self) -> &str {
        &self.id
    }
    pub(crate) fn segment_token(&self) -> &str {
        self.segment_token.as_str()
    }
    pub(crate) fn record_ordinal(&self) -> u32 {
        self.record_ordinal
    }
}

impl Serialize for PmGraphicsStyleCollectionRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let references = self.style_references.references();
        let mut fields = serializer.serialize_struct("PmGraphicsStyleCollectionRecordWire", 7)?;
        fields.serialize_field("id", &self.id)?;
        fields.serialize_field("segment_token", self.segment_token.as_str())?;
        fields.serialize_field("record_ordinal", &self.record_ordinal)?;
        fields.serialize_field("segment_version_major", &self.segment_version_major)?;
        fields.serialize_field("style_references", &ReferenceIndexes(references))?;
        fields.serialize_field(
            "style_reference_qualifiers",
            &ReferenceQualifiers(references),
        )?;
        fields.serialize_field("list_metadata", &self.style_references.metadata().copied())?;
        fields.end()
    }
}

#[derive(Deserialize)]
struct PmGraphicsStyleCollectionRecordWire {
    id: String,
    segment_token: String,
    record_ordinal: u32,
    segment_version_major: u8,
    style_references: Vec<u32>,
    style_reference_qualifiers: Vec<bool>,
    list_metadata: Option<[u32; 2]>,
}

impl TryFrom<PmGraphicsStyleCollectionRecordWire> for PmGraphicsStyleCollectionRecord {
    type Error = String;

    fn try_from(wire: PmGraphicsStyleCollectionRecordWire) -> Result<Self, Self::Error> {
        Self::new(
            wire.id,
            cadmpeg_ir::ids::IdentityKey::try_new(wire.segment_token)
                .map_err(|error| error.to_string())?,
            wire.record_ordinal,
            wire.segment_version_major,
            PmDcPairedReferenceList::new(
                wire.list_metadata,
                PmDcReference::zip(wire.style_references, wire.style_reference_qualifiers)?,
            )
            .ok_or("list_metadata disagrees with style_references")?,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct PmGraphicsPrimaryColorStyleRecord {
    pub(crate) id: String,
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    pub(crate) segment_version_major: u8,
    pub(crate) header_value: u32,
    pub(crate) controls: [u16; 7],
    pub(crate) color_header: NativeBytes<[u8; 2]>,
    pub(crate) colors: [[cadmpeg_ir::scalar::FiniteBinary32; 4]; 4],
    pub(crate) color_tail: [u16; 2],
    pub(crate) state: u8,
    pub(crate) values: [u16; 2],
    pub(crate) terminal_state: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StorageBandRecord {
    pub(crate) id: String,
    pub(crate) band: u32,
    pub(crate) database_directory_id: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SegmentPairRecord {
    pub(crate) id: String,
    pub(crate) token: String,
    pub(crate) metadata_directory_id: u32,
    pub(crate) bulk_directory_id: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum UnpairedMember {
    Bulk,
    Metadata,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct UnpairedSegmentRecord {
    pub(crate) id: String,
    pub(crate) token: String,
    pub(crate) missing_member: UnpairedMember,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SegmentMetaRecord {
    pub(crate) id: String,
    pub(crate) token: String,
    pub(crate) version: u16,
    pub(crate) kind: String,
    pub(crate) display_name: String,
    pub(crate) segment_id: String,
    pub(crate) header_values: [u16; 8],
    pub(crate) state_words: [u32; 3],
    pub(crate) created: String,
    pub(crate) modified: String,
    pub(crate) body_form: u8,
    pub(crate) expanded_body_len: u64,
    pub(crate) expanded_body_sha256: String,
    pub(crate) table_prefix: [u16; 7],
    pub(crate) block_count: u64,
    pub(crate) type_count: u64,
    pub(crate) terminal_id: String,
}

cadmpeg_core::named_optional_field!(deserialize_untyped_payload, NativeBytes, "untyped_payload");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct MetaSectionRecord {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) long_references: Vec<crate::records::long_references::Entry>,
    pub(crate) id: String,
    pub(crate) token: String,
    pub(crate) number: crate::records::MetaSectionNumber,
    pub(crate) discriminator: u32,
    pub(crate) payload_len: u64,
    pub(crate) payload_sha256: String,
    /// Section 5 type-table indexes when the payload is that sequence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) type_indexes: Vec<u32>,
    #[serde(
        default,
        deserialize_with = "deserialize_untyped_payload",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) untyped_payload: Option<NativeBytes>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct MetaTypeRecord {
    pub(crate) id: String,
    pub(crate) token: String,
    pub(crate) index: u32,
    pub(crate) type_id: String,
    pub(crate) fields: [(u16, u32); 2],
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "SegmentMetaIssueRecordWire")]
pub(crate) struct SegmentMetaIssueRecord {
    pub(crate) id: String,
    pub(crate) token: String,
    pub(crate) detail: String,
}

impl Serialize for SegmentMetaIssueRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut fields = serializer.serialize_struct("SegmentMetaIssueRecordWire", 4)?;
        fields.serialize_field("id", &self.id)?;
        fields.serialize_field("token", &self.token)?;
        fields.serialize_field("status", "malformed")?;
        fields.serialize_field("detail", &self.detail)?;
        fields.end()
    }
}

#[derive(Deserialize)]
struct SegmentMetaIssueRecordWire {
    id: String,
    token: String,
    status: String,
    detail: String,
}

impl TryFrom<SegmentMetaIssueRecordWire> for SegmentMetaIssueRecord {
    type Error = String;

    fn try_from(wire: SegmentMetaIssueRecordWire) -> Result<Self, Self::Error> {
        if wire.status != "malformed" {
            return Err(format!("segment meta issue status {}", wire.status));
        }
        Ok(Self {
            id: wire.id,
            token: wire.token,
            detail: wire.detail,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "SegmentBulkRecordWire")]
pub(crate) struct SegmentBulkRecord {
    pub(crate) id: String,
    pub(crate) token: String,
    pub(crate) prefix: String,
    pub(crate) form: u16,
    pub(crate) compressed_len: u64,
    pub(crate) compressed_sha256: String,
    pub(crate) expanded_len: u64,
    pub(crate) expanded_sha256: String,
    pub(crate) records: SegmentBulkFrame,
}

impl Serialize for SegmentBulkRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (record_state, record_count, stream_trailer_len, stream_trailer_sha256, record_detail) =
            match &self.records {
                SegmentBulkFrame::Framed {
                    record_count,
                    stream_trailer_len,
                    stream_trailer_sha256,
                } => (
                    "framed",
                    *record_count,
                    Some(*stream_trailer_len),
                    Some(stream_trailer_sha256.as_str()),
                    None,
                ),
                SegmentBulkFrame::Unavailable { detail } => {
                    ("unavailable", 0, None, None, Some(detail.as_str()))
                }
            };
        let mut fields = serializer.serialize_struct("SegmentBulkRecordWire", 13)?;
        fields.serialize_field("id", &self.id)?;
        fields.serialize_field("token", &self.token)?;
        fields.serialize_field("prefix", &self.prefix)?;
        fields.serialize_field("form", &self.form)?;
        fields.serialize_field("compressed_len", &self.compressed_len)?;
        fields.serialize_field("compressed_sha256", &self.compressed_sha256)?;
        fields.serialize_field("expanded_len", &self.expanded_len)?;
        fields.serialize_field("expanded_sha256", &self.expanded_sha256)?;
        fields.serialize_field("record_state", record_state)?;
        fields.serialize_field("record_count", &record_count)?;
        fields.serialize_field("stream_trailer_len", &stream_trailer_len)?;
        fields.serialize_field("stream_trailer_sha256", &stream_trailer_sha256)?;
        fields.serialize_field("record_detail", &record_detail)?;
        fields.end()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SegmentBulkFrame {
    Framed {
        record_count: u64,
        stream_trailer_len: u64,
        stream_trailer_sha256: String,
    },
    Unavailable {
        detail: String,
    },
}

#[derive(Deserialize)]
struct SegmentBulkRecordWire {
    id: String,
    token: String,
    prefix: String,
    form: u16,
    compressed_len: u64,
    compressed_sha256: String,
    expanded_len: u64,
    expanded_sha256: String,
    record_state: String,
    record_count: u64,
    stream_trailer_len: Option<u64>,
    stream_trailer_sha256: Option<String>,
    record_detail: Option<String>,
}

impl TryFrom<SegmentBulkRecordWire> for SegmentBulkRecord {
    type Error = String;

    fn try_from(wire: SegmentBulkRecordWire) -> Result<Self, Self::Error> {
        let records = match wire.record_state.as_str() {
            "framed" if wire.record_detail.is_none() => SegmentBulkFrame::Framed {
                record_count: wire.record_count,
                stream_trailer_len: wire
                    .stream_trailer_len
                    .ok_or_else(|| "framed bulk requires stream_trailer_len".to_owned())?,
                stream_trailer_sha256: wire
                    .stream_trailer_sha256
                    .ok_or_else(|| "framed bulk requires stream_trailer_sha256".to_owned())?,
            },
            "framed" => return Err("framed bulk cannot carry record_detail".to_owned()),
            "unavailable"
                if wire.record_count == 0
                    && wire.stream_trailer_len.is_none()
                    && wire.stream_trailer_sha256.is_none() =>
            {
                SegmentBulkFrame::Unavailable {
                    detail: wire
                        .record_detail
                        .ok_or_else(|| "unavailable bulk requires record_detail".to_owned())?,
                }
            }
            "unavailable" => {
                return Err("unavailable bulk cannot carry framed record fields".to_owned());
            }
            other => return Err(format!("unknown bulk record_state {other}")),
        };
        Ok(Self {
            id: wire.id,
            token: wire.token,
            prefix: wire.prefix,
            form: wire.form,
            compressed_len: wire.compressed_len,
            compressed_sha256: wire.compressed_sha256,
            expanded_len: wire.expanded_len,
            expanded_sha256: wire.expanded_sha256,
            records,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RseRecordRecordWire")]
pub(crate) struct RseRecordRecord {
    pub(crate) id: String,
    pub(crate) token: String,
    pub(crate) ordinal: u32,
    selector: u32,
    type_index: u32,
    pub(crate) type_id: String,
    pub(crate) payload_offset: u64,
    pub(crate) payload_len: u64,
    payload_sha256: String,
    trailing_payload_len: u32,
    trailer_len: u64,
    trailer_sha256: String,
}

impl RseRecordRecord {
    pub(crate) fn from_frame(
        token: &str,
        frame: &crate::records::RseRecordFrame<'_>,
    ) -> Result<Self, CodecError> {
        Ok(Self {
            id: format!("inventor:rse:record#{token}-{}", frame.ordinal),
            token: token.to_owned(),
            ordinal: frame.ordinal,
            selector: frame.selector,
            type_index: frame.type_index(),
            type_id: { crate::pmdc::type_id_string(frame.type_id) },
            payload_offset: frame.payload_offset,
            payload_len: u64::from(frame.payload_len()?),
            payload_sha256: cadmpeg_ir::hash::sha256_hex(frame.stored().window()),
            trailing_payload_len: frame.trailing_payload_len()?,
            trailer_len: cadmpeg_core::decode::u64_from_index(frame.trailer.window().len()),
            trailer_sha256: cadmpeg_ir::hash::sha256_hex(frame.trailer.window()),
        })
    }
    pub(crate) fn type_index(&self) -> u32 {
        self.type_index
    }
    pub(crate) fn selector(&self) -> u32 {
        self.selector
    }
    pub(crate) fn payload_len(&self) -> u64 {
        self.payload_len
    }
    pub(crate) fn matches_payload(&self, bytes: &[u8]) -> bool {
        self.payload_len == cadmpeg_core::decode::u64_from_index(bytes.len())
            && self.payload_sha256 == cadmpeg_ir::hash::sha256_hex(bytes)
    }
}

#[derive(Serialize, Deserialize)]
struct RseRecordRecordWire {
    id: String,
    token: String,
    ordinal: u32,
    selector: u32,
    type_index: u32,
    type_id: String,
    payload_offset: u64,
    payload_len: u64,
    payload_sha256: String,
    trailing_payload_len: u32,
    trailer_len: u64,
    trailer_sha256: String,
}

impl TryFrom<RseRecordRecordWire> for RseRecordRecord {
    type Error = String;
    fn try_from(wire: RseRecordRecordWire) -> Result<Self, Self::Error> {
        if crate::records::paged_index(wire.selector) != Some(wire.type_index)
            && wire.type_index != wire.selector & 0xff
        {
            return Err("type_index disagrees with selector".into());
        }
        if wire.trailing_payload_len != 0
            && u64::from(wire.trailing_payload_len) != wire.payload_len
        {
            return Err("trailing_payload_len disagrees with payload_len".into());
        }
        Ok(Self {
            id: wire.id,
            token: wire.token,
            ordinal: wire.ordinal,
            selector: wire.selector,
            type_index: wire.type_index,
            type_id: wire.type_id,
            payload_offset: wire.payload_offset,
            payload_len: wire.payload_len,
            payload_sha256: wire.payload_sha256,
            trailing_payload_len: wire.trailing_payload_len,
            trailer_len: wire.trailer_len,
            trailer_sha256: wire.trailer_sha256,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "ActiveCarrierRecordWire")]
pub(crate) enum ActiveCarrierRecord {
    NotApplicable {
        id: String,
    },
    Unavailable {
        id: String,
        detail: String,
    },
    Selected {
        id: String,
        segment_token: String,
        record_ordinal: u32,
        segment_version_major: u8,
        family: crate::kernel::KernelFamily,
        header_state: u32,
        header_kind: u16,
        header_value: u32,
        schema: u32,
        carrier_len: std::num::NonZeroU64,
        carrier_offset: u64,
        carrier_sha256: String,
        selected_key: u32,
        /// The footer's Boolean byte. It is absent exactly when the carrier
        /// head is the class-offset head, whose footer stores none.
        enabled: Option<bool>,
        delta_state: i32,
        history_reference: u32,
    },
}

#[derive(Serialize)]
struct ActiveCarrierRecordView<'a> {
    id: &'a str,
    state: ActiveCarrierRecordState,
    segment_token: Option<&'a str>,
    record_ordinal: Option<u32>,
    segment_version_major: Option<u8>,
    family: Option<&'a str>,
    header_state: Option<u32>,
    header_kind: Option<u16>,
    header_value: Option<u32>,
    schema: Option<u32>,
    carrier_len: Option<u64>,
    carrier_offset: Option<u64>,
    carrier_sha256: Option<&'a str>,
    selected_key: Option<u32>,
    enabled: Option<bool>,
    delta_state: Option<i32>,
    history_reference: Option<u32>,
    detail: Option<&'a str>,
}

impl Serialize for ActiveCarrierRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ActiveCarrierRecordView::from(self).serialize(serializer)
    }
}

#[derive(Deserialize)]
struct ActiveCarrierRecordWire {
    id: String,
    state: ActiveCarrierRecordState,
    segment_token: Option<String>,
    record_ordinal: Option<u32>,
    segment_version_major: Option<u8>,
    family: Option<String>,
    header_state: Option<u32>,
    header_kind: Option<u16>,
    header_value: Option<u32>,
    schema: Option<u32>,
    carrier_len: Option<u64>,
    carrier_offset: Option<u64>,
    carrier_sha256: Option<String>,
    selected_key: Option<u32>,
    enabled: Option<bool>,
    delta_state: Option<i32>,
    history_reference: Option<u32>,
    detail: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ActiveCarrierRecordState {
    NotApplicable,
    Selected,
    Unavailable,
}

impl<'a> From<&'a ActiveCarrierRecord> for ActiveCarrierRecordView<'a> {
    fn from(value: &'a ActiveCarrierRecord) -> Self {
        match value {
            ActiveCarrierRecord::NotApplicable { id } => Self {
                id,
                state: ActiveCarrierRecordState::NotApplicable,
                segment_token: None,
                record_ordinal: None,
                segment_version_major: None,
                family: None,
                header_state: None,
                header_kind: None,
                header_value: None,
                schema: None,
                carrier_len: None,
                carrier_offset: None,
                carrier_sha256: None,
                selected_key: None,
                enabled: None,
                delta_state: None,
                history_reference: None,
                detail: None,
            },
            ActiveCarrierRecord::Unavailable { id, detail } => Self {
                id,
                state: ActiveCarrierRecordState::Unavailable,
                segment_token: None,
                record_ordinal: None,
                segment_version_major: None,
                family: None,
                header_state: None,
                header_kind: None,
                header_value: None,
                schema: None,
                carrier_len: None,
                carrier_offset: None,
                carrier_sha256: None,
                selected_key: None,
                enabled: None,
                delta_state: None,
                history_reference: None,
                detail: Some(detail),
            },
            ActiveCarrierRecord::Selected {
                id,
                segment_token,
                record_ordinal,
                segment_version_major,
                family,
                header_state,
                header_kind,
                header_value,
                schema,
                carrier_len,
                carrier_offset,
                carrier_sha256,
                selected_key,
                enabled,
                delta_state,
                history_reference,
            } => Self {
                id,
                state: ActiveCarrierRecordState::Selected,
                segment_token: Some(segment_token),
                record_ordinal: Some(*record_ordinal),
                segment_version_major: Some(*segment_version_major),
                family: Some(family.label()),
                header_state: Some(*header_state),
                header_kind: Some(*header_kind),
                header_value: Some(*header_value),
                schema: Some(*schema),
                carrier_len: Some(carrier_len.get()),
                carrier_offset: Some(*carrier_offset),
                carrier_sha256: Some(carrier_sha256),
                selected_key: Some(*selected_key),
                enabled: *enabled,
                delta_state: Some(*delta_state),
                history_reference: Some(*history_reference),
                detail: None,
            },
        }
    }
}

impl TryFrom<ActiveCarrierRecordWire> for ActiveCarrierRecord {
    type Error = String;

    fn try_from(wire: ActiveCarrierRecordWire) -> Result<Self, Self::Error> {
        let has_selected_fields = wire.segment_token.is_some()
            || wire.record_ordinal.is_some()
            || wire.segment_version_major.is_some()
            || wire.family.is_some()
            || wire.header_state.is_some()
            || wire.header_kind.is_some()
            || wire.header_value.is_some()
            || wire.schema.is_some()
            || wire.carrier_len.is_some()
            || wire.carrier_offset.is_some()
            || wire.carrier_sha256.is_some()
            || wire.selected_key.is_some()
            || wire.enabled.is_some()
            || wire.delta_state.is_some()
            || wire.history_reference.is_some();
        if !matches!(wire.state, ActiveCarrierRecordState::Selected) && has_selected_fields {
            return Err("inactive carrier cannot carry selected fields".to_owned());
        }
        if !matches!(wire.state, ActiveCarrierRecordState::Unavailable) && wire.detail.is_some() {
            return Err("active carrier detail requires unavailable state".to_owned());
        }
        match wire.state {
            ActiveCarrierRecordState::NotApplicable => Ok(Self::NotApplicable { id: wire.id }),
            ActiveCarrierRecordState::Unavailable => {
                let detail = wire
                    .detail
                    .ok_or_else(|| "unavailable active carrier requires detail".to_owned())?;
                Ok(Self::Unavailable {
                    id: wire.id,
                    detail,
                })
            }
            ActiveCarrierRecordState::Selected => {
                let family = match wire.family.as_deref() {
                    Some("asm") => crate::kernel::KernelFamily::Asm,
                    Some("acis") => crate::kernel::KernelFamily::Acis,
                    other => {
                        return Err(format!(
                            "selected active carrier family must be asm or acis, got {other:?}"
                        ));
                    }
                };
                let carrier_len = std::num::NonZeroU64::new(wire.carrier_len.unwrap_or(0))
                    .ok_or_else(|| "selected active carrier_len must be nonzero".to_owned())?;
                let schema = wire
                    .schema
                    .ok_or_else(|| "selected active carrier requires schema".to_owned())?;
                let segment_version_major = wire.segment_version_major.ok_or_else(|| {
                    "selected active carrier requires segment_version_major".to_owned()
                })?;
                // The class-offset head's footer stores no Boolean byte; the
                // plain head's footer stores one.
                let enabled = match (
                    crate::kernel::footer_stores_enabled(segment_version_major),
                    wire.enabled,
                ) {
                    (true, Some(enabled)) => Some(enabled),
                    (false, None) => None,
                    (true, None) => {
                        return Err("selected active carrier requires enabled".to_owned());
                    }
                    (false, Some(_)) => {
                        return Err(
                            "selected active carrier with a class-offset head has no enabled byte"
                                .to_owned(),
                        );
                    }
                };
                Ok(Self::Selected {
                    id: wire.id,
                    segment_token: wire.segment_token.ok_or_else(|| {
                        "selected active carrier requires segment_token".to_owned()
                    })?,
                    record_ordinal: wire.record_ordinal.ok_or_else(|| {
                        "selected active carrier requires record_ordinal".to_owned()
                    })?,
                    segment_version_major,
                    family,
                    header_state: wire.header_state.ok_or_else(|| {
                        "selected active carrier requires header_state".to_owned()
                    })?,
                    header_kind: wire
                        .header_kind
                        .ok_or_else(|| "selected active carrier requires header_kind".to_owned())?,
                    header_value: wire.header_value.ok_or_else(|| {
                        "selected active carrier requires header_value".to_owned()
                    })?,
                    schema,
                    carrier_len,
                    carrier_offset: wire.carrier_offset.ok_or_else(|| {
                        "selected active carrier requires carrier_offset".to_owned()
                    })?,
                    carrier_sha256: wire.carrier_sha256.ok_or_else(|| {
                        "selected active carrier requires carrier_sha256".to_owned()
                    })?,
                    selected_key: wire.selected_key.ok_or_else(|| {
                        "selected active carrier requires selected_key".to_owned()
                    })?,
                    enabled,
                    delta_state: wire
                        .delta_state
                        .ok_or_else(|| "selected active carrier requires delta_state".to_owned())?,
                    history_reference: wire.history_reference.ok_or_else(|| {
                        "selected active carrier requires history_reference".to_owned()
                    })?,
                })
            }
        }
    }
}

impl ActiveCarrierRecord {
    pub(crate) fn from_state(state: &crate::kernel::ActiveCarrierState<'_>) -> Self {
        let id = "inventor:kernel:active-carrier#root".to_owned();
        match state {
            crate::kernel::ActiveCarrierState::NotApplicable => Self::NotApplicable { id },
            crate::kernel::ActiveCarrierState::Unavailable(detail)
            | crate::kernel::ActiveCarrierState::Unreadable { detail, .. } => Self::Unavailable {
                id,
                detail: detail.to_owned(),
            },
            crate::kernel::ActiveCarrierState::Selected(carrier) => Self::Selected {
                id,
                segment_token: carrier.segment_token.as_str().to_owned(),
                record_ordinal: carrier.record_ordinal,
                segment_version_major: carrier.segment_version_major,
                family: carrier.family,
                header_state: carrier.header_state,
                header_kind: carrier.header_kind,
                header_value: carrier.header_value,
                schema: carrier.schema,
                carrier_len: carrier.carrier_len,
                carrier_offset: carrier.carrier_offset,
                carrier_sha256: cadmpeg_ir::hash::sha256_hex(carrier.bytes.window()),
                selected_key: carrier.selected_key,
                enabled: carrier.enabled,
                delta_state: carrier.delta_state,
                history_reference: carrier.history_reference,
            },
        }
    }

    pub(crate) fn read(namespace: &NativeNamespace) -> Result<Self, NativeConvertError> {
        let [record] = <[_; 1]>::try_from(namespace.arena_as::<Self>("active_carrier")?).map_err(
            |records: Vec<_>| {
                serde_json::Error::custom(format!(
                    "active_carrier must contain exactly one record; found {}",
                    records.len()
                ))
            },
        )?;
        Ok(record)
    }

    pub(crate) fn id(&self) -> &str {
        match self {
            Self::NotApplicable { id }
            | Self::Unavailable { id, .. }
            | Self::Selected { id, .. } => id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SegmentBulkIssueRecord {
    pub(crate) id: String,
    pub(crate) token: String,
    pub(crate) detail: String,
}

#[cfg(test)]
pub(crate) fn test_ctx() -> cadmpeg_core::decode::DecodeContext<'static> {
    let arena = Box::leak(Box::new(cadmpeg_core::decode::DecodeArena::new()));
    cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("empty test input fits the service policy")
    .0
}

#[cfg(test)]
mod tests {
    use super::{
        ActiveCarrierRecord, PmAppRenderingStyleRecord, SegmentBulkFrame, SegmentBulkRecord,
    };
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_test_support::native_serialization::assert_native_limit;

    #[test]
    fn auxiliary_section_retains_exact_payload_bytes() {
        let record = super::MetaSectionRecord {
            id: "inventor:rse:meta-section#synthetic-5".into(),
            token: "synthetic".into(),
            number: crate::records::MetaSectionNumber::Five,
            discriminator: u32::MAX,
            payload_len: 3,
            payload_sha256: cadmpeg_ir::hash::sha256_hex(&[0x35, 0xa2, 0x17]),
            long_references: Vec::new(),
            type_indexes: Vec::new(),
            untyped_payload: Some(vec![0x35, 0xa2, 0x17].into()),
        };
        let wire = json::to_value(&record).expect("serialize section");
        assert!(wire.get("type_indexes").is_none());
        assert_eq!(wire["untyped_payload"], "35a217");
        assert_eq!(
            json::from_value::<super::MetaSectionRecord>(wire).expect("read section"),
            record
        );
    }

    #[test]
    fn metadata_sections_without_long_entries_keep_their_wire_bytes() {
        let wire = r#"{"id":"inventor:rse:meta-section#synthetic-7","token":"synthetic","number":7,"discriminator":0,"payload_len":0,"payload_sha256":"0"}"#;
        let record: super::MetaSectionRecord = json::from_slice(wire.as_bytes()).expect("section");
        assert!(record.long_references.is_empty());
        assert_eq!(json::to_string(&record).expect("wire"), wire);
    }

    #[test]
    fn graphics_style_collection_checks_location_and_reference_indices() {
        let valid = cadmpeg_core::json!({"id": "inventor:presentation:graphics-style-collection#segment-0", "segment_token": "segment", "record_ordinal": 0, "segment_version_major": 26, "style_references": [], "style_reference_qualifiers": [], "list_metadata": null});
        let record: super::PmGraphicsStyleCollectionRecord =
            json::from_value(valid.clone()).expect("valid location");
        assert_eq!(json::to_value(record).expect("wire"), valid);
        for (field, value) in [
            ("id", cadmpeg_core::json!("")),
            (
                "id",
                cadmpeg_core::json!("inventor:presentation:graphics-style-collection#other-0"),
            ),
            ("segment_token", cadmpeg_core::json!("")),
            ("segment_token", cadmpeg_core::json!("has#separator")),
            ("record_ordinal", cadmpeg_core::json!(1)),
        ] {
            let mut wire = valid.clone();
            wire[field] = value;
            assert!(json::from_value::<super::PmGraphicsStyleCollectionRecord>(wire).is_err());
        }
        let mut wire = valid;
        wire["style_references"] = cadmpeg_core::json!([2_147_483_648_u32]);
        wire["style_reference_qualifiers"] = cadmpeg_core::json!([false]);
        wire["list_metadata"] = cadmpeg_core::json!("0000");
        assert!(json::from_value::<super::PmGraphicsStyleCollectionRecord>(wire).is_err());
    }

    #[test]
    fn property_record_streams_once_with_retained_limit() {
        let expected = cadmpeg_core::json!({
            "id": "inventor:property:record#1", "set_path": "SummaryInformation",
            "section_ordinal": 0, "fmtid": "fmtid", "property_id": 2,
            "name": "title", "type_code": 3, "value_kind": "signed",
            "scalar_value": "7", "raw_len": 0, "raw_sha256": "0".repeat(64)
        });
        let record: super::PropertyRecord =
            json::from_value(expected.clone()).expect("valid fixture");
        assert_native_limit(&record, expected);
    }

    #[test]
    fn assembly_placement_streams_once_with_retained_limit() {
        let expected = cadmpeg_core::json!({
            "id": "inventor:pmdc:placement#1", "segment_token": "segment",
            "record_ordinal": 0, "header_id": 0, "owner_reference": 0,
            "attribute_reference": 0, "state": 0, "transform_prefix": false,
            "transform_encoding": [33825, 31710],
            "transform": [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0],
                          [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
            "branch": 0, "graphics_state": 0, "occurrence_id": 0,
            "graphics_index": 0, "object_reference": 0,
            "suffix_len": 48, "suffix_sha256": "0".repeat(64)
        });
        let record: super::AssemblyPlacementRecord =
            json::from_value(expected.clone()).expect("valid fixture");
        assert_native_limit(&record, expected);
    }

    #[test]
    fn rendering_style_streams_once_with_retained_limit() {
        let expected = cadmpeg_core::json!({
            "id": "inventor:pmdc:rendering-style#1", "segment_token": "segment",
            "record_ordinal": 0, "segment_version_major": 16,
            "header_value": 0, "header_id": 0, "state": 0, "flags": 0,
            "values": [0, 0], "default_state": 0, "value": 0,
            "name_reference": 0, "name": "", "comment": "comment",
            "long_name": "", "style_state": null, "style_label": null,
            "asset_guid": null, "material_id": null,
            "asset_library_id": null, "style_values": null,
            "guid": null, "suffix_len": 0,
            "suffix_sha256": "0".repeat(64)
        });
        let record: PmAppRenderingStyleRecord =
            json::from_value(expected.clone()).expect("valid fixture");
        assert_native_limit(&record, expected);
    }

    #[test]
    fn graphics_face_references_stream_once_with_retained_limit() {
        let expected = cadmpeg_core::json!({
            "id": "inventor:pmdc:graphics-face#1", "segment_token": "segment",
            "record_ordinal": 0, "segment_version_major": 17,
            "header_value": 0, "header_id": 0, "flags": 0,
            "styles_reference": 0, "styles_reference_qualified": false,
            "surface_reference": 0, "surface_reference_qualified": false,
            "parent_reference": 0, "parent_reference_qualified": false,
            "state": 0, "edge_references": [], "edge_reference_qualifiers": [],
            "edge_list_metadata": null, "visibility_state": 0,
            "bounds": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0], "key": 0,
            "values": [0, 0]
        });
        let record: super::PmGraphicsFaceRecord =
            json::from_value(expected.clone()).expect("valid fixture");
        assert_native_limit(&record, expected);
    }

    #[test]
    fn graphics_style_references_stream_once_with_retained_limit() {
        let expected = cadmpeg_core::json!({
            "id": "inventor:presentation:graphics-style-collection#segment-0", "segment_token": "segment",
            "record_ordinal": 0, "segment_version_major": 17,
            "style_references": [], "style_reference_qualifiers": [],
            "list_metadata": null
        });
        let record: super::PmGraphicsStyleCollectionRecord =
            json::from_value(expected.clone()).expect("valid fixture");
        assert_native_limit(&record, expected);
    }

    #[test]
    fn segment_meta_issue_streams_once_with_retained_limit() {
        let expected = cadmpeg_core::json!({
            "id": "inventor:rse:meta-issue#1", "token": "segment",
            "status": "malformed", "detail": "short metadata"
        });
        let record: super::SegmentMetaIssueRecord =
            json::from_value(expected.clone()).expect("valid fixture");
        assert_native_limit(&record, expected);
    }

    #[test]
    fn segment_bulk_streams_once_with_retained_limit() {
        let expected = cadmpeg_core::json!({
            "id": "inventor:rse:bulk#1", "token": "segment", "prefix": "RSe",
            "form": 1, "compressed_len": 0, "compressed_sha256": "0".repeat(64),
            "expanded_len": 0, "expanded_sha256": "0".repeat(64),
            "record_state": "framed", "record_count": 0,
            "stream_trailer_len": 0, "stream_trailer_sha256": "0".repeat(64),
            "record_detail": null
        });
        let record: SegmentBulkRecord = json::from_value(expected.clone()).expect("valid fixture");
        assert_native_limit(&record, expected);
    }

    #[test]
    fn rse_record_streams_once_with_retained_limit() {
        let expected = cadmpeg_core::json!({
            "id": "inventor:rse:record#1", "token": "segment", "ordinal": 0,
            "selector": 0, "type_index": 0, "type_id": "type",
            "payload_offset": 0, "payload_len": 0, "payload_sha256": "0",
            "trailing_payload_len": 0, "trailer_len": 0, "trailer_sha256": "0"
        });
        let record: super::RseRecordRecord =
            json::from_value(expected.clone()).expect("valid fixture");
        assert_native_limit(&record, expected);
    }

    #[test]
    fn rse_record_type_index_follows_the_selector_page() {
        let record = |selector: u32, type_index: u32| {
            json::from_value::<super::RseRecordRecord>(cadmpeg_core::json!({
                "id": "inventor:rse:record#1", "token": "segment", "ordinal": 0,
                "selector": selector, "type_index": type_index, "type_id": "type",
                "payload_offset": 0, "payload_len": 0, "payload_sha256": "0",
                "trailing_payload_len": 0, "trailer_len": 0, "trailer_sha256": "0"
            }))
        };
        assert_eq!(record(0x20c, 268).expect("page 2 index").type_index(), 268);
        assert_eq!(
            record(0x20c, 12).expect("assumed low byte").type_index(),
            12
        );
        let error = record(0x20c, 5).expect_err("neither reading gives index 5");
        assert!(error
            .to_string()
            .contains("type_index disagrees with selector"));
    }

    #[test]
    fn active_carrier_streams_once_with_retained_limit() {
        let record = ActiveCarrierRecord::NotApplicable {
            id: "inventor:kernel:active-carrier#root".into(),
        };
        assert_native_limit(
            &record,
            cadmpeg_core::json!({
                "id": "inventor:kernel:active-carrier#root", "state": "not_applicable",
                "segment_token": null, "record_ordinal": null,
                "segment_version_major": null, "family": null,
                "header_state": null, "header_kind": null, "header_value": null,
                "schema": null, "carrier_len": null, "carrier_offset": null,
                "carrier_sha256": null, "selected_key": null,
                "enabled": null, "delta_state": null,
                "history_reference": null, "detail": null
            }),
        );
    }

    #[test]
    fn active_carrier_admission_requires_one_arena_record() {
        let record = ActiveCarrierRecord::NotApplicable {
            id: "inventor:kernel:active-carrier#root".into(),
        };
        let mut namespace = cadmpeg_ir::native::NativeNamespace::default();
        assert!(ActiveCarrierRecord::read(&namespace).is_err());
        namespace
            .set_arena(
                &crate::native::test_ctx(),
                "active_carrier",
                std::slice::from_ref(&record),
            )
            .expect("valid carrier");
        assert_eq!(
            ActiveCarrierRecord::read(&namespace).expect("single carrier"),
            record
        );
        let wire = namespace
            .arena_as::<serde_json::Value>("active_carrier")
            .expect("valid carrier");
        assert_eq!(wire, vec![json::to_value(&record).expect("valid carrier")]);
        for records in [
            vec![],
            vec![
                record,
                ActiveCarrierRecord::NotApplicable {
                    id: "inventor:kernel:active-carrier#other".into(),
                },
            ],
        ] {
            namespace
                .set_arena(&crate::native::test_ctx(), "active_carrier", &records)
                .expect("valid wire records");
            assert!(ActiveCarrierRecord::read(&namespace)
                .expect_err("invalid cardinality")
                .to_string()
                .contains("active_carrier"));
        }
    }

    #[test]
    fn bulk_wire_requires_expansion_and_preserves_exclusive_frame_fields() {
        let record = SegmentBulkRecord {
            id: "inventor:rse:bulk#1".into(),
            token: "segment".into(),
            prefix: "RSe".into(),
            form: 1,
            compressed_len: 0,
            compressed_sha256: cadmpeg_ir::hash::sha256_hex(&[]),
            expanded_len: 0,
            expanded_sha256: cadmpeg_ir::hash::sha256_hex(&[]),
            records: SegmentBulkFrame::Framed {
                record_count: 0,
                stream_trailer_len: 0,
                stream_trailer_sha256: cadmpeg_ir::hash::sha256_hex(&[]),
            },
        };
        let wire = json::to_value(&record).expect("valid test fixture");
        assert_eq!(
            json::from_value::<SegmentBulkRecord>(wire.clone()).expect("valid test fixture"),
            record
        );
        for field in [
            "expanded_len",
            "expanded_sha256",
            "stream_trailer_len",
            "stream_trailer_sha256",
        ] {
            let mut missing = wire.clone();
            missing
                .as_object_mut()
                .expect("valid test fixture")
                .remove(field);
            assert!(
                json::from_value::<SegmentBulkRecord>(missing).is_err(),
                "{field}"
            );
        }
        let mut mixed = wire.clone();
        mixed["record_detail"] = cadmpeg_core::json!("unavailable");
        assert!(json::from_value::<SegmentBulkRecord>(mixed).is_err());
        for state in ["not_expanded", "future"] {
            let mut invalid = wire.clone();
            invalid["record_state"] = cadmpeg_core::json!(state);
            assert!(json::from_value::<SegmentBulkRecord>(invalid).is_err());
        }
        let unavailable = SegmentBulkRecord {
            records: SegmentBulkFrame::Unavailable {
                detail: "no frame".into(),
            },
            ..record
        };
        let mut wire = json::to_value(&unavailable).expect("valid test fixture");
        assert_eq!(
            json::from_value::<SegmentBulkRecord>(wire.clone()).expect("valid test fixture"),
            unavailable
        );
        wire["record_count"] = cadmpeg_core::json!(1);
        assert!(json::from_value::<SegmentBulkRecord>(wire).is_err());
    }

    #[test]
    fn inactive_carrier_wire_rejects_selected_payload_and_unknown_states() {
        let record = ActiveCarrierRecord::NotApplicable {
            id: "inventor:rse:active-carrier#1".into(),
        };
        let wire = json::to_value(&record).expect("valid test fixture");
        assert_eq!(
            json::from_value::<ActiveCarrierRecord>(wire.clone()).expect("valid test fixture"),
            record
        );
        for (field, value) in [
            ("state", cadmpeg_core::json!("not_expanded")),
            ("state", cadmpeg_core::json!("future")),
            ("carrier_len", cadmpeg_core::json!(1)),
            ("detail", cadmpeg_core::json!("unavailable")),
        ] {
            let mut invalid = wire.clone();
            invalid[field] = value;
            assert!(
                json::from_value::<ActiveCarrierRecord>(invalid).is_err(),
                "{field}"
            );
        }
        let unavailable = ActiveCarrierRecord::Unavailable {
            id: "inventor:rse:active-carrier#1".into(),
            detail: "no selection".into(),
        };
        let mut wire = json::to_value(&unavailable).expect("valid test fixture");
        assert_eq!(
            json::from_value::<ActiveCarrierRecord>(wire.clone()).expect("valid test fixture"),
            unavailable
        );
        wire["segment_token"] = cadmpeg_core::json!("segment");
        assert!(json::from_value::<ActiveCarrierRecord>(wire).is_err());
    }
    #[test]
    fn rendering_style_version_controls_comment_and_extension() {
        let legacy = cadmpeg_core::json!({
            "id": "style", "segment_token": "segment", "record_ordinal": 0,
            "segment_version_major": 16, "header_value": 0, "header_id": 0,
            "state": 0, "flags": 0, "values": [0, 0], "default_state": 0,
            "value": 0, "name_reference": 0, "name": "", "comment": "comment",
            "long_name": "", "suffix_len": 0, "suffix_sha256": "0".repeat(64)
        });
        assert!(json::from_value::<PmAppRenderingStyleRecord>(legacy.clone()).is_ok());
        let mut modern = legacy.clone();
        modern["segment_version_major"] = cadmpeg_core::json!(17);
        modern["comment"] = cadmpeg_core::json!("");
        assert!(json::from_value::<PmAppRenderingStyleRecord>(modern.clone()).is_err());
        for (field, value) in [
            ("style_state", cadmpeg_core::json!(0)),
            ("style_label", cadmpeg_core::json!("")),
            ("asset_guid", cadmpeg_core::json!("")),
            ("material_id", cadmpeg_core::json!("")),
            ("asset_library_id", cadmpeg_core::json!("")),
            ("style_values", cadmpeg_core::json!([0, 0])),
            ("guid", cadmpeg_core::json!("")),
        ] {
            modern[field] = value;
        }
        assert!(json::from_value::<PmAppRenderingStyleRecord>(modern.clone()).is_ok());
        let mut invalid = modern.clone();
        invalid["comment"] = cadmpeg_core::json!("comment");
        assert!(json::from_value::<PmAppRenderingStyleRecord>(invalid).is_err());
        modern["segment_version_major"] = cadmpeg_core::json!(16);
        assert!(json::from_value::<PmAppRenderingStyleRecord>(modern).is_err());
    }
    #[test]
    fn property_kind_wire_agrees_with_ole_type_code() {
        for (code, kind) in [
            (0, "empty"),
            (1, "empty"),
            (2, "signed"),
            (3, "signed"),
            (4, "float"),
            (5, "float"),
            (6, "signed"),
            (7, "float"),
            (8, "string"),
            (10, "signed"),
            (11, "bool"),
            (16, "signed"),
            (17, "unsigned"),
            (18, "unsigned"),
            (19, "unsigned"),
            (20, "signed"),
            (21, "unsigned"),
            (22, "signed"),
            (23, "unsigned"),
            (30, "string"),
            (31, "string"),
            (64, "filetime"),
            (65, "binary:8"),
            (70, "binary:0"),
            (71, "clipboard:3:8"),
            (72, "guid"),
            (0x100c, "vector:3"),
            (0x1003, "vector:0"),
            (0x999, "unknown"),
        ] {
            let value = super::PropertyValueKind::from_wire(kind, Some(code))
                .expect("kind matches the OLE type code");
            assert_eq!(value.to_string(), kind);
            assert_eq!(value.type_code(), Some(code));
            let wrong = if kind == "signed" {
                "unsigned"
            } else {
                "signed"
            };
            assert!(super::PropertyValueKind::from_wire(wrong, Some(code)).is_err());
        }
        assert!(super::PropertyValueKind::from_wire("unknown", Some(3)).is_err());
        assert!(super::PropertyValueKind::from_wire("dictionary", Some(0)).is_err());
        assert!(super::PropertyValueKind::from_wire("dictionary", None).is_ok());
    }
    #[test]
    fn assembly_matrix_wire_preserves_keys_and_rejects_mask_disagreement() {
        let mut wire = cadmpeg_core::json!({
            "id": "placement", "segment_token": "segment", "record_ordinal": 0,
            "header_id": 0, "owner_reference": 0, "attribute_reference": 0,
            "state": 0, "transform_prefix": false, "transform_encoding": [33825, 31710],
            "transform": [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0],
                          [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
            "branch": 0, "graphics_state": 0, "occurrence_id": 0,
            "graphics_index": 0, "object_reference": 0, "suffix_len": 48, "suffix_sha256": "0".repeat(64)
        });
        let placement: super::AssemblyPlacementRecord =
            json::from_value(wire.clone()).expect("assembly matrix fixture agrees with its masks");
        assert_eq!(
            json::to_value(placement).expect("assembly matrix fixture agrees with its masks"),
            wire
        );
        let mut empty_suffix = wire.clone();
        empty_suffix["suffix_len"] = cadmpeg_core::json!(0);
        assert!(
            json::from_value::<super::AssemblyPlacementRecord>(empty_suffix)
                .expect_err("empty placement suffix")
                .to_string()
                .contains("suffix_len")
        );
        for len in [1, 48, 49] {
            let mut nonempty_suffix = wire.clone();
            nonempty_suffix["suffix_len"] = cadmpeg_core::json!(len);
            assert_eq!(
                json::from_value::<super::AssemblyPlacementRecord>(nonempty_suffix)
                    .expect("nonempty placement suffix")
                    .suffix_len
                    .get(),
                len
            );
        }
        for digest in ["a".repeat(63), "g".repeat(64)] {
            let mut invalid = wire.clone();
            invalid["suffix_sha256"] = cadmpeg_core::json!(digest);
            assert!(json::from_value::<super::AssemblyPlacementRecord>(invalid)
                .expect_err("invalid digest")
                .to_string()
                .contains("suffix_sha256"));
        }
        let mut nonfinite = wire.clone();
        nonfinite["transform_encoding"] = cadmpeg_core::json!([0, 0]);
        nonfinite["transform"][0][0] = cadmpeg_core::json!("overflow");
        let json = nonfinite.to_string().replace("\"overflow\"", "1e999");
        assert!(serde_json::from_str::<super::AssemblyPlacementRecord>(&json).is_err());
        wire["transform"][0][0] = cadmpeg_core::json!(2.0);
        assert!(json::from_value::<super::AssemblyPlacementRecord>(wire.clone()).is_err());
        wire["transform_encoding"] = cadmpeg_core::json!([0, 0]);
        assert!(json::from_value::<super::AssemblyPlacementRecord>(wire).is_ok());
    }

    #[test]
    fn selected_carrier_enabled_is_present_exactly_for_a_plain_head() {
        let selected = |major: u8, enabled: Option<bool>| {
            cadmpeg_core::json!({
                "id": "inventor:kernel:active-carrier#root", "state": "selected",
                "segment_token": "brep", "record_ordinal": 1,
                "segment_version_major": major, "family": "acis",
                "header_state": 0, "header_kind": 0, "header_value": 0,
                "schema": 31, "carrier_len": 4, "carrier_offset": 22,
                "carrier_sha256": "0".repeat(64), "selected_key": 1,
                "enabled": enabled, "delta_state": 0,
                "history_reference": 0, "detail": null
            })
        };
        for wire in [selected(15, Some(true)), selected(13, None)] {
            let record: ActiveCarrierRecord =
                json::from_value(wire.clone()).expect("valid selected carrier");
            assert_eq!(json::to_value(&record).expect("wire"), wire);
        }
        for wire in [selected(15, None), selected(13, Some(false))] {
            assert!(json::from_value::<ActiveCarrierRecord>(wire).is_err());
        }
    }
}
