// SPDX-License-Identifier: Apache-2.0
//! Schema-governed `RSe` database, registry, and revision tables.

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::unknown::part::Cause;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RseSchema(u32);

impl RseSchema {
    pub(crate) const SCHEMA_26: Self = Self(26);
    pub(crate) const SCHEMA_30: Self = Self(30);
    pub(crate) const SCHEMA_31: Self = Self(31);

    pub(crate) const fn from_declared(value: u32) -> Self {
        Self(value)
    }

    /// The schema whose database, registry, and storage rules apply to this
    /// declared schema. Schemas 26, 30, and 31 use their own rules. Another
    /// schema has no specified rules, and the schema-31 rules apply to it.
    pub(crate) const fn grammar(self) -> Self {
        if self.0 == Self::SCHEMA_26.0 || self.0 == Self::SCHEMA_30.0 {
            self
        } else {
            Self::SCHEMA_31
        }
    }

    /// Whether the `RSeDb` stream stores the band extension that holds the
    /// segment registry.
    const fn database_holds_registry(self) -> bool {
        self.grammar().0 == Self::SCHEMA_26.0
    }

    /// Whether the segment streams and the revision table are children of the
    /// band storage that holds the `RSeDb` stream.
    pub(crate) const fn keeps_segments_in_band(self) -> bool {
        self.grammar().0 == Self::SCHEMA_26.0
    }

    /// The count of `u16` values in one registry node record.
    const fn registry_node_values(self) -> usize {
        if self.grammar().0 == Self::SCHEMA_26.0 {
            4
        } else {
            6
        }
    }

    /// Whether the two registry key lists hold counted UTF-16 names instead of
    /// 16-byte identifiers.
    const fn registry_keys_are_names(self) -> bool {
        self.grammar().0 != Self::SCHEMA_31.0
    }

    pub(crate) const fn value(self) -> u32 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VersionTuple {
    pub(crate) revision: u8,
    pub(crate) minor: u8,
    pub(crate) major: u8,
    pub(crate) state: [u8; 5],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RseDatabase {
    pub(crate) id: [u8; 16],
    pub(crate) schema: RseSchema,
    pub(crate) created_by: VersionTuple,
    pub(crate) created_filetime: u64,
    pub(crate) saved_by: VersionTuple,
    pub(crate) saved_filetime: u64,
    pub(crate) note: String,
    /// The band extension after the note, where the schema stores one.
    pub(crate) extension: Option<Box<DatabaseExtension>>,
    /// The band extension that did not frame. The database keeps its header
    /// fields and has no extension.
    pub(crate) extension_failure: Option<ExtensionFailure>,
}

/// A band extension that its grammar did not frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExtensionFailure {
    /// The offset of the extension in the `RSeDb` stream.
    pub(crate) offset: usize,
    /// Where the extension grammar stopped.
    pub(crate) detail: String,
}

/// The `RSeDb` remainder after the note in a database that stores its segment
/// registry in the database stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DatabaseExtension {
    pub(crate) first_version: VersionTuple,
    pub(crate) first_value: u64,
    pub(crate) second_version: VersionTuple,
    pub(crate) second_filetime: u64,
    pub(crate) revision_id: [u8; 16],
    pub(crate) state: u16,
    pub(crate) values: [u32; 2],
    pub(crate) label: String,
    pub(crate) label_state: u64,
    pub(crate) path: String,
    pub(crate) path_state: [u32; 2],
    /// The external databases that the document references, in stored order.
    pub(crate) references: Vec<DatabaseReference>,
    pub(crate) closing_value: u32,
    pub(crate) registry: SegmentRegistry,
}

/// One entry of the reference table in the band extension: an external
/// database that the document references.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DatabaseReference {
    /// The one-based index that component reference records select.
    pub(crate) index: u32,
    /// The database identifier of the referenced document.
    pub(crate) database_id: [u8; 16],
    pub(crate) path: String,
    /// The decimal storage-band number of the referenced database.
    pub(crate) label: String,
    pub(crate) state: [u8; 16],
    /// The file name of the referenced document.
    pub(crate) name: String,
    pub(crate) values: [u32; 3],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SegmentObject {
    revision_id: [u8; 16],
    state: [u8; 9],
    segment_id: [u8; 16],
    value: u32,
    node_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SegmentNode {
    index: u32,
    segment_list_indexes: [i16; 2],
    values: Vec<u16>,
    number: u16,
}

/// The two key lists after the registry entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RegistryKeys {
    Ids(Vec<[u8; 16]>),
    Names(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SegmentRegistryEntry {
    pub(crate) display_name: String,
    pub(crate) segment_id: [u8; 16],
    pub(crate) revision_id: [u8; 16],
    value: u32,
    state: [u32; 5],
    secondary_count: u32,
    pub(crate) type_name: String,
    type_state: [u32; 2],
    pub(crate) version: VersionTuple,
    trailing_value: u32,
    pub(crate) objects: Vec<SegmentObject>,
    pub(crate) nodes: Vec<SegmentNode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SegmentRegistry {
    pub(crate) entries: Vec<SegmentRegistryEntry>,
    state: [u16; 2],
    primary_keys: RegistryKeys,
    secondary_keys: RegistryKeys,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RevisionPayload {
    None,
    Short([u8; 8]),
    Long([u8; 16]),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RevisionEntry {
    pub(crate) id: [u8; 16],
    pub(crate) flags: u32,
    pub(crate) kind: u16,
    pub(crate) payload: RevisionPayload,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RevisionTable {
    version: u32,
    pub(crate) entries: Vec<RevisionEntry>,
}

/// The outcome of reading an `RSeDb` stream far enough to know its schema.
///
/// The schema is a version declaration, so it survives its own rejection: a
/// stream whose body the schema-31 grammar could not frame still tells the
/// dialect classifier what it declared. Folding that case into an error would
/// leave the declaration readable only by re-parsing the bytes at the report
/// boundary, which is exactly the drift this split exists to prevent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DatabaseHeader {
    /// The body parsed under the schema-31 grammar. `schema` is what the stream
    /// declared, which is not always 31: a foreign schema whose body obeys the
    /// grammar is read, and the declaration it carries is what makes the
    /// document dialect-unverified.
    Supported(RseDatabase),
    /// A body the schema-31 grammar did not frame.
    Unframed {
        /// The schema the stream declared.
        schema: RseSchema,
        /// The give-up cause under the declared grammar.
        cause: Cause,
        /// Where the selected grammar stopped.
        detail: String,
    },
}

impl DatabaseHeader {
    /// The detail an unframed schema reports as a database issue.
    pub(crate) fn unframed_detail(schema: RseSchema, detail: &str) -> String {
        format!(
            "RSe database schema {} was read with the schema {} grammar, which did not frame it: \
             {detail}",
            schema.value(),
            RseSchema::SCHEMA_31.value()
        )
    }
}

pub(crate) fn parse_database(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<DatabaseHeader, CodecError> {
    let mut cursor = Cursor::new(bytes, "RSe database");
    let id = cursor.array("database id")?;
    let schema = RseSchema::from_declared(cursor.u32("schema")?);
    // The schema is a declaration, never a gate (`docs/architecture.md`:
    // "Refusal is structural, never a version allowlist"). A foreign schema is
    // read with the schema-31 grammar, and only that attempt failing
    // structurally leaves the stream unavailable. In schema 26 a nonempty
    // remainder after the note is the band extension that holds the segment
    // registry. The declaration still decides
    // the admission: `DialectRecovery` keys the unverified state and its charge
    // on what the stream said, not on what the parse managed.
    match schema_31_body(ctx, cursor, id, schema) {
        Ok(database) => Ok(DatabaseHeader::Supported(database)),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(error) => {
            let cause = if schema == RseSchema::SCHEMA_31 {
                Cause::Unreadable.of(&error)
            } else {
                Cause::Undecoded
            };
            Ok(DatabaseHeader::Unframed {
                schema,
                cause,
                detail: error.to_string(),
            })
        }
    }
}

/// The `RSeDb` body as schema 31 declares it, from a cursor positioned after
/// the id and schema words.
fn schema_31_body(
    ctx: &DecodeContext<'_>,
    mut cursor: Cursor<'_>,
    id: [u8; 16],
    schema: RseSchema,
) -> Result<RseDatabase, CodecError> {
    let mut database = RseDatabase {
        id,
        schema,
        created_by: cursor.version("creation version")?,
        created_filetime: cursor.u64("creation FILETIME")?,
        saved_by: cursor.version("save version")?,
        saved_filetime: cursor.u64("save FILETIME")?,
        note: cursor.utf16(ctx, "database note", 65_536)?,
        extension: None,
        extension_failure: None,
    };
    if schema.database_holds_registry() && !cursor.source.is_empty() {
        let offset = cursor.source.read_len();
        match database_extension(ctx, &mut cursor, schema) {
            Ok(extension) => database.extension = Some(Box::new(extension)),
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            // The header fields stay. The extension bytes are given up, so
            // the bytes after the failure are not trailing bytes.
            Err(error) => {
                database.extension_failure = Some(ExtensionFailure {
                    offset,
                    detail: error.to_string(),
                });
                return Ok(database);
            }
        }
    }
    cursor.finish()?;
    Ok(database)
}

/// The band extension after the note: two version-stamped values, a
/// revision identifier, a state word, two values, a counted UTF-16 label and
/// its state, a counted UTF-16 path and its state, the reference table, a
/// closing value, and the segment registry.
fn database_extension(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'_>,
    schema: RseSchema,
) -> Result<DatabaseExtension, CodecError> {
    let first_version = cursor.version("extension first version")?;
    let first_value = cursor.u64("extension first value")?;
    let second_version = cursor.version("extension second version")?;
    let second_filetime = cursor.u64("extension second FILETIME")?;
    let revision_id = cursor.array("extension revision id")?;
    let state = cursor.u16("extension state")?;
    let values = cursor.u32_array("extension values")?;
    let label = cursor.utf16(ctx, "extension label", 4_096)?;
    let label_state = cursor.u64("extension label state")?;
    let path = cursor.utf16(ctx, "extension path", 4_096)?;
    let path_state = cursor.u32_array("extension path state")?;
    let references = database_references(ctx, cursor)?;
    Ok(DatabaseExtension {
        first_version,
        first_value,
        second_version,
        second_filetime,
        revision_id,
        state,
        values,
        label,
        label_state,
        path,
        path_state,
        references,
        closing_value: cursor.u32("extension closing value")?,
        registry: registry_body(ctx, cursor, schema)?,
    })
}

/// The reference table of the band extension. Each entry starts with its
/// nonzero one-based index; a zero index ends the table. Each entry stores at
/// least 60 bytes, so the stream length bounds the table.
fn database_references(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'_>,
) -> Result<Vec<DatabaseReference>, CodecError> {
    let mut references = Vec::new();
    loop {
        let index = cursor.u32("database reference index")?;
        if index == 0 {
            return Ok(references);
        }
        references.push(DatabaseReference {
            index,
            database_id: cursor.array("database reference id")?,
            path: cursor.utf16(ctx, "database reference path", 4_096)?,
            label: cursor.utf16(ctx, "database reference label", 4_096)?,
            state: cursor.array("database reference state")?,
            name: cursor.utf16(ctx, "database reference name", 4_096)?,
            values: cursor.u32_array("database reference values")?,
        });
    }
}

/// Reads the `RSeSegInfo` segment registry with the grammar of `schema`.
///
/// The grammar is applied to every stream, whatever schema the `RSeDb`
/// streams declared: the registry is read, or it fails structurally and the
/// caller degrades it to [`ParsedState::Unavailable`]. Declining to try on a
/// foreign schema was a version allowlist, and it also made the document's
/// dialect-unverified message claim a grammar that had never been applied.
/// `schema` selects the node record width and the form of the two closing
/// tables: below schema 31 they store counted UTF-16 class names, and from
/// schema 31 they store 16-byte identifiers.
///
/// [`ParsedState::Unavailable`]: crate::rse::ParsedState::Unavailable
pub(crate) fn parse_registry(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    schema: RseSchema,
) -> Result<SegmentRegistry, CodecError> {
    let mut cursor = Cursor::new(bytes, "RSe segment registry");
    let registry = registry_body(ctx, &mut cursor, schema)?;
    cursor.finish()?;
    Ok(registry)
}

/// The registry grammar of `schema`, from a cursor at the segment count, leaving
/// the cursor after the secondary key list.
fn registry_body(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'_>,
    schema: RseSchema,
) -> Result<SegmentRegistry, CodecError> {
    let node_values = schema.registry_node_values();
    let count = cursor.count("segment count", 65_536)?;
    let mut entries = Vec::new();
    for _ in 0..count {
        let display_name = cursor.utf16(ctx, "segment display name", 4_096)?;
        let segment_id = cursor.array("segment id")?;
        let revision_id = cursor.array("segment revision id")?;
        let value = cursor.u32("segment value")?;
        let object_count = cursor.count("segment object count", 1_000_000)?;
        let state = cursor.u32_array("segment state")?;
        let secondary_count = cursor.u32("segment secondary count")?;
        let type_name = cursor.utf16(ctx, "segment type name", 4_096)?;
        let type_state = cursor.u32_array("segment type state")?;
        let version = cursor.version("segment version")?;
        let trailing_value = cursor.u32("segment trailing value")?;
        let mut objects = Vec::new();
        let mut node_count = None;
        for _ in 0..object_count {
            let object = SegmentObject {
                revision_id: cursor.array("object revision id")?,
                state: cursor.array("object state")?,
                segment_id: cursor.array("object segment id")?,
                value: cursor.u32("object value")?,
                node_count: cursor.u32("object node count")?,
            };
            node_count = Some(object.node_count);
            objects.push(object);
        }
        // The last object stores the node count plus one; zero, like an
        // entry without objects, stores no nodes.
        let node_count = match node_count {
            None | Some(0) => 0,
            Some(count) => count
                .checked_sub(1)
                .ok_or_else(|| CodecError::Malformed("RSe segment node count is invalid".into()))?,
        };
        let node_count = usize::try_from(node_count)
            .map_err(|_| CodecError::Malformed("RSe segment node count is too large".into()))?;
        if node_count > 1_000_000 {
            return Err(CodecError::Malformed(
                "RSe segment node count exceeds 1000000".into(),
            ));
        }
        let mut nodes = Vec::new();
        for _ in 0..node_count {
            nodes.push(SegmentNode {
                index: cursor.u32("node index")?,
                segment_list_indexes: [
                    cursor.i16("node segment-list index")?,
                    cursor.i16("node segment-list index")?,
                ],
                values: (0..node_values)
                    .map(|_| cursor.u16("node values"))
                    .collect::<Result<_, _>>()?,
                number: cursor.u16("node number")?,
            });
        }
        entries.push(SegmentRegistryEntry {
            display_name,
            segment_id,
            revision_id,
            value,
            state,
            secondary_count,
            type_name,
            type_state,
            version,
            trailing_value,
            objects,
            nodes,
        });
    }
    let state = cursor.u16_array("registry state")?;
    let (primary_keys, secondary_keys) = if schema.registry_keys_are_names() {
        (
            RegistryKeys::Names(cursor.name_list(ctx, "primary registry names")?),
            RegistryKeys::Names(cursor.name_list(ctx, "secondary registry names")?),
        )
    } else {
        (
            RegistryKeys::Ids(cursor.id_list("primary registry ids")?),
            RegistryKeys::Ids(cursor.id_list("secondary registry ids")?),
        )
    };
    Ok(SegmentRegistry {
        entries,
        state,
        primary_keys,
        secondary_keys,
    })
}

pub(crate) fn parse_revisions(bytes: &[u8]) -> Result<RevisionTable, CodecError> {
    let mut cursor = Cursor::new(bytes, "RSe revision table");
    // The version word is evidence, kept on the table, and not a gate: the
    // version-3 grammar is attempted at any declared version, and a table that
    // does not obey it fails structurally at the cursor.
    let version = cursor.u32("version")?;
    let count = cursor.count("revision count", 1_000_000)?;
    let mut entries = Vec::new();
    for _ in 0..count {
        let id = cursor.array("revision id")?;
        let flags = cursor.u32("revision flags")?;
        let kind = cursor.u16("revision kind")?;
        let payload = if kind == u16::MAX {
            let enabled = cursor.u8("revision payload selector")? != 0;
            if enabled {
                RevisionPayload::Short(cursor.array("short revision payload")?)
            } else {
                RevisionPayload::Long(cursor.array("long revision payload")?)
            }
        } else {
            RevisionPayload::None
        };
        entries.push(RevisionEntry {
            id,
            flags,
            kind,
            payload,
        });
    }
    cursor.finish()?;
    Ok(RevisionTable { version, entries })
}

struct Cursor<'a> {
    source: View<'a>,
    scope: &'static str,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8], scope: &'static str) -> Self {
        Self {
            source: View::over_retained(bytes),
            scope,
        }
    }

    fn u8(&mut self, field: &'static str) -> Result<u8, CodecError> {
        crate::reader::u8(&mut self.source, field)
    }

    fn u16(&mut self, field: &'static str) -> Result<u16, CodecError> {
        crate::reader::u16(&mut self.source, field)
    }

    fn i16(&mut self, field: &'static str) -> Result<i16, CodecError> {
        crate::reader::i16(&mut self.source, field)
    }

    fn u32(&mut self, field: &'static str) -> Result<u32, CodecError> {
        crate::reader::u32(&mut self.source, field)
    }

    fn u64(&mut self, field: &'static str) -> Result<u64, CodecError> {
        crate::reader::u64(&mut self.source, field)
    }

    fn array<const N: usize>(&mut self, field: &'static str) -> Result<[u8; N], CodecError> {
        self.source
            .array()
            .ok_or_else(|| CodecError::malformed(format_args!("truncated {} {field}", self.scope)))
    }

    fn u16_array<const N: usize>(&mut self, field: &'static str) -> Result<[u16; N], CodecError> {
        crate::reader::u16_array(&mut self.source, field)
    }

    fn u32_array<const N: usize>(&mut self, field: &'static str) -> Result<[u32; N], CodecError> {
        crate::reader::u32_array(&mut self.source, field)
    }

    fn version(&mut self, field: &'static str) -> Result<VersionTuple, CodecError> {
        Ok(VersionTuple {
            revision: self.u8(field)?,
            minor: self.u8(field)?,
            major: self.u8(field)?,
            state: self.array(field)?,
        })
    }

    fn count(&mut self, field: &'static str, maximum: usize) -> Result<usize, CodecError> {
        let count = usize::try_from(self.u32(field)?).map_err(|_| {
            CodecError::malformed(format_args!("{} {field} is too large", self.scope))
        })?;
        if count > maximum {
            return Err(CodecError::malformed(format_args!(
                "{} {field} exceeds {maximum}",
                self.scope
            )));
        }
        Ok(count)
    }

    fn utf16(
        &mut self,
        ctx: &DecodeContext<'_>,
        field: &'static str,
        maximum: usize,
    ) -> Result<String, CodecError> {
        let declared = self.u32(field)?;
        let count = cadmpeg_core::decode::index_from_u32(declared);
        if count > maximum {
            if self.source.counted(u64::from(declared), 2).is_none() {
                return Err(CodecError::truncated(self.source.location(), field));
            }
            return Err(CodecError::NotImplemented(format!(
                "{} {field} {count} exceeds the reader limit {maximum}",
                self.scope
            )));
        }
        crate::reader::utf16_text(
            ctx,
            &mut self.source,
            count,
            field,
            "retain RSe table UTF-16 field",
        )
    }

    fn id_list(&mut self, field: &'static str) -> Result<Vec<[u8; 16]>, CodecError> {
        let count = self.count(field, 1_000_000)?;
        self.source
            .counted(cadmpeg_core::decode::u64_from_index(count), 16)
            .ok_or_else(|| {
                CodecError::malformed(
                    "Inventor registry identifier count exceeds remaining payload",
                )
            })?;
        let mut ids = Vec::new();
        for _ in 0..count {
            ids.push(self.array(field)?);
        }
        Ok(ids)
    }

    /// A u32-counted list of u32-counted UTF-16LE names. Each name takes at
    /// least its four-byte count, which bounds the list by the remaining
    /// payload.
    fn name_list(
        &mut self,
        ctx: &DecodeContext<'_>,
        field: &'static str,
    ) -> Result<Vec<String>, CodecError> {
        let count = self.count(field, 65_536)?;
        self.source
            .counted(cadmpeg_core::decode::u64_from_index(count), 4)
            .ok_or_else(|| {
                CodecError::malformed("Inventor registry name count exceeds remaining payload")
            })?;
        (0..count).map(|_| self.utf16(ctx, field, 4_096)).collect()
    }

    fn finish(self) -> Result<(), CodecError> {
        if self.source.is_empty() {
            Ok(())
        } else {
            Err(CodecError::malformed(format_args!(
                "{} has {} trailing bytes",
                self.scope,
                self.source.remaining()
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::test_support::test_fixtures::push_u32;
    use crate::test_support::test_fixtures::push_utf16;
    use crate::test_support::test_fixtures::push_version;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::unknown::part::Cause;

    use super::{
        parse_database, parse_registry, parse_revisions, DatabaseHeader, RegistryKeys,
        RevisionPayload, RseSchema,
    };

    #[test]
    fn registry_identifiers_prove_extent() {
        let bytes = 1_000_000_u32.to_le_bytes();
        assert!(matches!(
            super::Cursor::new(&bytes, "test").id_list("ids"),
            Err(CodecError::Malformed(_))
        ));
        let mut complete = 1_u32.to_le_bytes().to_vec();
        complete.extend_from_slice(&[0; 16]);
        assert_eq!(
            super::Cursor::new(&complete, "test")
                .id_list("ids")
                .expect("one identifier"),
            [[0; 16]]
        );
    }

    #[test]
    fn truncated_schema_31_database_is_unframed() {
        let mut bytes = database_fixture();
        bytes.truncate(28);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
            .expect("truncated database fits service policy");
        assert!(matches!(
            parse_database(&ctx, &bytes),
            Ok(DatabaseHeader::Unframed { schema, .. }) if schema == RseSchema::SCHEMA_31
        ));
    }

    #[test]
    fn database_note_decodes() {
        let bytes = database_fixture();
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
            .expect("database fits service policy");
        assert!(matches!(
            parse_database(&ctx, &bytes),
            Ok(DatabaseHeader::Supported(database)) if database.note == "synthetic database"
        ));
    }

    #[test]
    fn registry_names_decode() {
        let bytes = registry_fixture(&[2]);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
            .expect("registry fits service policy");
        assert_eq!(
            parse_registry(&ctx, &bytes, RseSchema::SCHEMA_31)
                .expect("registry parses under service policy")
                .entries[0]
                .type_name,
            "PmBRepSegmentType"
        );
    }

    #[test]
    fn schema_31_database_reports_failed_exact_exhaustion_as_unframed() {
        let mut bytes = database_fixture();
        with_context(&bytes, |ctx| {
            let DatabaseHeader::Supported(database) =
                parse_database(ctx, &bytes).expect("schema 31 database parses")
            else {
                panic!("the fixture declares schema 31");
            };
            assert_eq!(database.schema.value(), 31);
            assert_eq!(database.created_by.major, 24);
            assert_eq!(database.saved_by.major, 25);
            assert_eq!(database.note, "synthetic database");
        });
        bytes.push(0);
        with_context(&bytes, |ctx| {
            let DatabaseHeader::Unframed { schema, detail, .. } =
                parse_database(ctx, &bytes).expect("schema declaration survives trailing bytes")
            else {
                panic!("trailing bytes cannot frame");
            };
            assert_eq!(schema, RseSchema::SCHEMA_31);
            assert!(detail.contains("trailing bytes"), "{detail}");
        });
    }

    /// A foreign schema is read with the schema-31 grammar, and the declaration
    /// survives so the dialect classifier reads what the stream said.
    #[test]
    fn a_foreign_schema_is_read_with_the_schema_31_grammar() {
        let mut bytes = database_fixture();
        bytes[16..20].copy_from_slice(&12_u32.to_le_bytes());
        with_context(&bytes, |ctx| {
            let DatabaseHeader::Supported(database) =
                parse_database(ctx, &bytes).expect("a foreign schema is not an error")
            else {
                panic!("the schema-31 grammar frames this body");
            };
            // Read, and still labelled: the declaration is what the dialect
            // classifier keys the unverified admission on.
            assert_eq!(database.schema, RseSchema(12));
            assert_eq!(database.note, "synthetic database");
        });
    }

    /// A foreign schema whose body the substituted grammar cannot frame keeps
    /// its declaration and reports where the attempt stopped.
    #[test]
    fn a_foreign_schema_that_does_not_frame_reports_the_attempt() {
        let mut bytes = database_fixture();
        bytes[16..20].copy_from_slice(&12_u32.to_le_bytes());
        bytes.truncate(28);
        with_context(&bytes, |ctx| {
            let header = parse_database(ctx, &bytes).expect("a foreign schema is not an error");
            let DatabaseHeader::Unframed {
                schema,
                cause,
                detail,
            } = header
            else {
                panic!("a truncated body cannot frame");
            };
            assert_eq!(schema, RseSchema(12));
            assert_eq!(cause, Cause::Undecoded);
            let reported = DatabaseHeader::unframed_detail(schema, &detail);
            assert!(reported.contains("schema 12"), "{reported}");
            assert!(reported.contains("schema 31 grammar"), "{reported}");
        });
    }

    #[test]
    fn schema_31_that_does_not_frame_keeps_its_declaration() {
        let mut bytes = database_fixture();
        bytes.truncate(28);
        with_context(&bytes, |ctx| {
            let header = parse_database(ctx, &bytes).expect("schema 31 degrades after declaration");
            let DatabaseHeader::Unframed {
                schema,
                cause,
                detail,
            } = header
            else {
                panic!("a truncated body cannot frame");
            };
            assert_eq!(schema, RseSchema::SCHEMA_31);
            assert_eq!(cause, Cause::Unreadable);
            let reported = DatabaseHeader::unframed_detail(schema, &detail);
            assert!(reported.contains("schema 31"), "{reported}");
        });
    }

    #[test]
    fn schema_31_registry_uses_declared_object_and_node_counts() {
        let bytes = registry_fixture(&[2]);
        with_context(&bytes, |ctx| {
            let registry = parse_registry(ctx, &bytes, RseSchema::SCHEMA_31)
                .expect("schema 31 registry parses");
            assert_eq!(registry.entries.len(), 1);
            assert_eq!(registry.entries[0].display_name, "PmBRepSegment");
            assert_eq!(registry.entries[0].objects.len(), 1);
            assert_eq!(registry.entries[0].nodes.len(), 1);
            assert_eq!(registry.primary_keys, RegistryKeys::Ids(vec![[0x61; 16]]));
        });
    }

    #[test]
    fn schema_30_registry_closes_with_class_name_tables() {
        let mut bytes = registry_fixture(&[2]);
        bytes.truncate(bytes.len() - 2 * (4 + 16));
        push_u32(&mut bytes, 2);
        push_utf16(&mut bytes, "SyntheticClassA");
        push_utf16(&mut bytes, "SyntheticClassB");
        push_u32(&mut bytes, 1);
        push_utf16(&mut bytes, "SyntheticClassC");
        with_context(&bytes, |ctx| {
            let registry = parse_registry(ctx, &bytes, RseSchema::from_declared(30))
                .expect("schema 30 registry parses");
            assert_eq!(registry.entries.len(), 1);
            assert_eq!(registry.entries[0].nodes.len(), 1);
            assert_eq!(
                registry.primary_keys,
                RegistryKeys::Names(vec![
                    "SyntheticClassA".to_owned(),
                    "SyntheticClassB".to_owned()
                ])
            );
            assert_eq!(
                registry.secondary_keys,
                RegistryKeys::Names(vec!["SyntheticClassC".to_owned()])
            );
            // The identifier form reads the first name as identifier bytes
            // and does not reach the end of the stream.
            assert!(parse_registry(ctx, &bytes, RseSchema::SCHEMA_31).is_err());
        });
    }

    #[test]
    fn registry_class_names_prove_extent() {
        let bytes = 1_000_u32.to_le_bytes();
        with_context(&bytes, |ctx| {
            assert!(matches!(
                super::Cursor::new(&bytes, "test").name_list(ctx, "names"),
                Err(CodecError::Malformed(_))
            ));
        });
    }

    #[test]
    fn registry_framing_reads_the_last_object_count_without_requiring_agreement() {
        let bytes = registry_fixture(&[7, 2]);
        with_context(&bytes, |ctx| {
            let registry = parse_registry(ctx, &bytes, RseSchema::SCHEMA_31)
                .expect("registry fixture follows current count framing");
            assert_eq!(registry.entries[0].objects.len(), 2);
            assert_eq!(registry.entries[0].objects[0].node_count, 7);
            assert_eq!(registry.entries[0].objects[1].node_count, 2);
            assert_eq!(registry.entries[0].nodes.len(), 1);
        });
        for counts in [[2, 1], [2, 3]] {
            let bytes = registry_fixture(&counts);
            with_context(&bytes, |ctx| {
                assert!(parse_registry(ctx, &bytes, RseSchema::SCHEMA_31).is_err());
            });
        }
    }

    #[test]
    fn a_zero_or_one_last_object_node_count_stores_no_nodes() {
        for count in [0, 1] {
            let mut bytes = registry_fixture(&[count]);
            let node = bytes.len() - 2 * 2 - 2 * (4 + 16) - 22;
            bytes.drain(node..node + 22);
            with_context(&bytes, |ctx| {
                let registry = parse_registry(ctx, &bytes, RseSchema::SCHEMA_31)
                    .expect("registry without nodes parses");
                assert!(registry.entries[0].nodes.is_empty());
                assert_eq!(registry.primary_keys, RegistryKeys::Ids(vec![[0x61; 16]]));
            });
        }
    }

    #[test]
    fn registry_framing_rejects_unconsumed_node_sized_suffix() {
        let mut bytes = registry_fixture(&[2]);
        bytes.extend_from_slice(&[0; 22]);
        with_context(&bytes, |ctx| {
            let error = parse_registry(ctx, &bytes, RseSchema::SCHEMA_31)
                .expect_err("trailing node bytes must be rejected")
                .to_string();
            assert!(error.contains("22 trailing bytes"), "{error}");
        });
    }

    #[test]
    fn schema_30_registry_reads_name_key_lists() {
        let bytes = band_registry_fixture(6);
        let schema = RseSchema::from_declared(30);
        with_context(&bytes, |ctx| {
            let registry = parse_registry(ctx, &bytes, schema).expect("schema 30 registry parses");
            assert_eq!(registry.entries[0].nodes.len(), 1);
            assert_eq!(registry.entries[0].nodes[0].values.len(), 6);
            assert_eq!(
                registry.primary_keys,
                RegistryKeys::Names(vec!["ClassA".to_owned(), "LongerClassB".to_owned()])
            );
            assert_eq!(
                registry.secondary_keys,
                RegistryKeys::Names(vec!["C".to_owned()])
            );
        });
        with_context(&bytes, |ctx| {
            assert!(parse_registry(ctx, &bytes, RseSchema::SCHEMA_31).is_err());
        });
    }

    #[test]
    fn schema_26_database_holds_the_registry_in_its_band_extension() {
        let mut bytes = database_fixture();
        bytes[16..20].copy_from_slice(&26_u32.to_le_bytes());
        let mut extension = Vec::new();
        push_version(&mut extension, 1);
        extension.extend_from_slice(&0_u64.to_le_bytes());
        push_version(&mut extension, 10);
        extension.extend_from_slice(&19_u64.to_le_bytes());
        extension.extend_from_slice(&[0x33; 16]);
        extension.extend_from_slice(&0_u16.to_le_bytes());
        push_u32(&mut extension, 1);
        push_u32(&mut extension, 2);
        push_utf16(&mut extension, "12");
        extension.extend_from_slice(&0_u64.to_le_bytes());
        push_utf16(&mut extension, "synthetic path");
        push_u32(&mut extension, 1);
        push_u32(&mut extension, 0);
        // An empty reference table: the zero index ends it.
        push_u32(&mut extension, 0);
        push_u32(&mut extension, 0);
        extension.extend_from_slice(&band_registry_fixture(4));
        bytes.extend_from_slice(&extension);
        with_context(&bytes, |ctx| {
            let DatabaseHeader::Supported(database) =
                parse_database(ctx, &bytes).expect("schema 26 database parses")
            else {
                panic!("the band extension frames");
            };
            let extension = database.extension.expect("schema 26 stores the extension");
            assert_eq!(extension.second_version.major, 10);
            assert_eq!(extension.values, [1, 2]);
            assert_eq!(extension.label, "12");
            assert_eq!(extension.path, "synthetic path");
            assert_eq!(extension.path_state, [1, 0]);
            assert!(extension.references.is_empty());
            assert_eq!(extension.registry.entries.len(), 1);
            assert_eq!(extension.registry.entries[0].nodes[0].values.len(), 4);
            assert!(matches!(
                extension.registry.primary_keys,
                RegistryKeys::Names(ref names) if names.len() == 2
            ));
        });
        // A schema-31 stream ends after its note, so the same bytes do not frame.
        bytes[16..20].copy_from_slice(&31_u32.to_le_bytes());
        with_context(&bytes, |ctx| {
            assert!(matches!(
                parse_database(ctx, &bytes),
                Ok(DatabaseHeader::Unframed { .. })
            ));
        });
    }

    #[test]
    fn schema_26_band_extension_lists_the_referenced_databases() {
        let mut bytes = database_fixture();
        bytes[16..20].copy_from_slice(&26_u32.to_le_bytes());
        push_version(&mut bytes, 1);
        bytes.extend_from_slice(&0_u64.to_le_bytes());
        push_version(&mut bytes, 10);
        bytes.extend_from_slice(&19_u64.to_le_bytes());
        bytes.extend_from_slice(&[0x33; 16]);
        bytes.extend_from_slice(&0_u16.to_le_bytes());
        push_u32(&mut bytes, 3);
        push_u32(&mut bytes, 3);
        push_utf16(&mut bytes, "7");
        bytes.extend_from_slice(&0_u64.to_le_bytes());
        push_utf16(&mut bytes, "synthetic assembly");
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 0);
        for (index, id, band, name) in [(1_u32, 0x51, "4", "first"), (2, 0x52, "5", "second")] {
            push_u32(&mut bytes, index);
            bytes.extend_from_slice(&[id; 16]);
            push_utf16(&mut bytes, &format!("synthetic folder {name}"));
            push_utf16(&mut bytes, band);
            bytes.extend_from_slice(&[0; 16]);
            push_utf16(&mut bytes, name);
            push_u32(&mut bytes, 21);
            push_u32(&mut bytes, 2);
            push_u32(&mut bytes, 0);
        }
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 0);
        bytes.extend_from_slice(&band_registry_fixture(4));
        with_context(&bytes, |ctx| {
            let DatabaseHeader::Supported(database) =
                parse_database(ctx, &bytes).expect("schema 26 database parses")
            else {
                panic!("the band extension frames");
            };
            let extension = database.extension.expect("schema 26 stores the extension");
            assert_eq!(extension.references.len(), 2);
            let second = &extension.references[1];
            assert_eq!(second.index, 2);
            assert_eq!(second.database_id, [0x52; 16]);
            assert_eq!(second.path, "synthetic folder second");
            assert_eq!(second.label, "5");
            assert_eq!(second.name, "second");
            assert_eq!(second.values, [21, 2, 0]);
            assert_eq!(extension.closing_value, 0);
            assert_eq!(extension.registry.entries.len(), 1);
        });
        // Without the zero index that ends the table, the registry count is
        // read as an index and the extension does not frame.
        let end = bytes.len() - band_registry_fixture(4).len();
        let mut unterminated = bytes[..end - 8].to_vec();
        unterminated.extend_from_slice(&band_registry_fixture(4));
        with_context(&unterminated, |ctx| {
            let DatabaseHeader::Supported(database) =
                parse_database(ctx, &unterminated).expect("schema 26 header parses")
            else {
                panic!("the header fields frame");
            };
            assert!(database.extension.is_none());
            assert!(database.extension_failure.is_some());
        });
    }

    #[test]
    fn one_schema_set_selects_the_database_and_registry_rules() {
        for (schema, grammar, holds_registry, node_values, names) in [
            (26, 26, true, 4, true),
            (27, 31, false, 6, false),
            (29, 31, false, 6, false),
            (30, 30, false, 6, true),
            (31, 31, false, 6, false),
            (12, 31, false, 6, false),
        ] {
            let schema = RseSchema::from_declared(schema);
            assert_eq!(schema.grammar(), RseSchema::from_declared(grammar));
            assert_eq!(schema.database_holds_registry(), holds_registry);
            assert_eq!(schema.keeps_segments_in_band(), holds_registry);
            assert_eq!(schema.registry_node_values(), node_values);
            assert_eq!(schema.registry_keys_are_names(), names);
        }
        // A schema-27 stream ends after its note, as schema 31 does.
        let mut bytes = database_fixture();
        bytes[16..20].copy_from_slice(&27_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 8]);
        with_context(&bytes, |ctx| {
            assert!(matches!(
                parse_database(ctx, &bytes),
                Ok(DatabaseHeader::Unframed { .. })
            ));
        });
    }

    #[test]
    fn a_band_extension_that_does_not_frame_leaves_the_database() {
        let mut bytes = database_fixture();
        let note_end = bytes.len();
        bytes[16..20].copy_from_slice(&26_u32.to_le_bytes());
        bytes.extend_from_slice(&[0x11; 12]);
        with_context(&bytes, |ctx| {
            let DatabaseHeader::Supported(database) =
                parse_database(ctx, &bytes).expect("schema 26 header parses")
            else {
                panic!("the header fields frame");
            };
            assert_eq!(database.note, "synthetic database");
            assert!(database.extension.is_none());
            let failure = database
                .extension_failure
                .expect("the extension failure is kept");
            assert_eq!(failure.offset, note_end);
            assert!(!failure.detail.is_empty());
        });
    }

    #[test]
    fn revision_table_frames_selector_payloads() {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 3);
        push_u32(&mut bytes, 2);
        bytes.extend_from_slice(&[0x11; 16]);
        push_u32(&mut bytes, 7);
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&[0x22; 16]);
        push_u32(&mut bytes, 8);
        bytes.extend_from_slice(&u16::MAX.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&[0x33; 8]);
        with_context(&bytes, |_| {
            let table = parse_revisions(&bytes).expect("revision table parses");
            assert_eq!(table.entries.len(), 2);
            assert!(matches!(
                table.entries[1].payload,
                RevisionPayload::Short(..)
            ));
        });
    }

    #[test]
    fn revision_selector_framing_preserves_short_and_long_payload_bytes() {
        for selector in [0, 1, 2, u8::MAX] {
            let mut bytes = Vec::new();
            push_u32(&mut bytes, 3);
            push_u32(&mut bytes, 2);
            bytes.extend_from_slice(&[0x11; 16]);
            push_u32(&mut bytes, 7);
            bytes.extend_from_slice(&u16::MAX.to_le_bytes());
            bytes.push(selector);
            if selector == 0 {
                bytes.extend_from_slice(&[0x5a; 16]);
            } else {
                bytes.extend_from_slice(&[0x5a; 8]);
            }
            bytes.extend_from_slice(&[0x22; 16]);
            push_u32(&mut bytes, 8);
            bytes.extend_from_slice(&2u16.to_le_bytes());
            with_context(&bytes, |_| {
                let table = parse_revisions(&bytes)
                    .expect("revision fixture follows current selector framing");
                assert_eq!(table.entries.len(), 2);
                assert_eq!(
                    table.entries[0].payload,
                    if selector == 0 {
                        RevisionPayload::Long([0x5a; 16])
                    } else {
                        RevisionPayload::Short([0x5a; 8])
                    }
                );
                assert_eq!(table.entries[1].id, [0x22; 16]);
                assert_eq!(table.entries[1].payload, RevisionPayload::None);
            });
            bytes.push(0);
            with_context(&bytes, |_| assert!(parse_revisions(&bytes).is_err()));
        }
    }

    fn with_context(bytes: &[u8], test: impl FnOnce(&DecodeContext<'_>)) {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default())
            .expect("synthetic table fits policy");
        test(&ctx);
    }

    fn database_fixture() -> Vec<u8> {
        let mut bytes = vec![0x42; 16];
        push_u32(&mut bytes, 31);
        push_version(&mut bytes, 24);
        bytes.extend_from_slice(&17_u64.to_le_bytes());
        push_version(&mut bytes, 25);
        bytes.extend_from_slice(&18_u64.to_le_bytes());
        push_utf16(&mut bytes, "synthetic database");
        bytes
    }

    /// One registry entry with one node of `node_values` values and two key
    /// lists of counted UTF-16 class names.
    fn band_registry_fixture(node_values: u16) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 1);
        push_utf16(&mut bytes, "PmBRepSegment");
        bytes.extend_from_slice(&[0x10; 16]);
        bytes.extend_from_slice(&[0x20; 16]);
        push_u32(&mut bytes, 3);
        push_u32(&mut bytes, 1);
        for value in 4..9 {
            push_u32(&mut bytes, value);
        }
        push_u32(&mut bytes, 9);
        push_utf16(&mut bytes, "PmBrepSegmentType");
        push_u32(&mut bytes, 10);
        push_u32(&mut bytes, 11);
        push_version(&mut bytes, 13);
        push_u32(&mut bytes, 12);
        bytes.extend_from_slice(&[0x20; 16]);
        bytes.extend_from_slice(&[0x30; 9]);
        bytes.extend_from_slice(&[0x10; 16]);
        push_u32(&mut bytes, 13);
        push_u32(&mut bytes, 2);
        push_u32(&mut bytes, 14);
        bytes.extend_from_slice(&(-1_i16).to_le_bytes());
        bytes.extend_from_slice(&2_i16.to_le_bytes());
        for value in 15..15 + node_values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&21_u16.to_le_bytes());
        bytes.extend_from_slice(&22_u16.to_le_bytes());
        bytes.extend_from_slice(&23_u16.to_le_bytes());
        push_u32(&mut bytes, 2);
        push_utf16(&mut bytes, "ClassA");
        push_utf16(&mut bytes, "LongerClassB");
        push_u32(&mut bytes, 1);
        push_utf16(&mut bytes, "C");
        bytes
    }

    fn registry_fixture(object_node_counts: &[u32]) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 1);
        push_utf16(&mut bytes, "PmBRepSegment");
        bytes.extend_from_slice(&[0x10; 16]);
        bytes.extend_from_slice(&[0x20; 16]);
        push_u32(&mut bytes, 3);
        push_u32(
            &mut bytes,
            u32::try_from(object_node_counts.len()).expect("fixture value fits u32"),
        );
        for value in 4..9 {
            push_u32(&mut bytes, value);
        }
        push_u32(&mut bytes, 9);
        push_utf16(&mut bytes, "PmBRepSegmentType");
        push_u32(&mut bytes, 10);
        push_u32(&mut bytes, 11);
        push_version(&mut bytes, 24);
        push_u32(&mut bytes, 12);
        for node_count in object_node_counts {
            bytes.extend_from_slice(&[0x20; 16]);
            bytes.extend_from_slice(&[0x30; 9]);
            bytes.extend_from_slice(&[0x10; 16]);
            push_u32(&mut bytes, 13);
            push_u32(&mut bytes, *node_count);
        }
        push_u32(&mut bytes, 14);
        bytes.extend_from_slice(&(-1_i16).to_le_bytes());
        bytes.extend_from_slice(&2_i16.to_le_bytes());
        for value in 15_u16..21 {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&21_u16.to_le_bytes());
        bytes.extend_from_slice(&22_u16.to_le_bytes());
        bytes.extend_from_slice(&23_u16.to_le_bytes());
        push_u32(&mut bytes, 1);
        bytes.extend_from_slice(&[0x61; 16]);
        push_u32(&mut bytes, 1);
        bytes.extend_from_slice(&[0x62; 16]);
        bytes
    }
}
