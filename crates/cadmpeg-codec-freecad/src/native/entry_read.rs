// SPDX-License-Identifier: Apache-2.0
//! Reading the `entries` arena back from its canonical record text.
//!
//! Each record is read from the canonical text the arena writer produces,
//! its hex decoded on worker threads, and every record's bytes checked
//! against its length and digest on worker threads; a raw-DEFLATE stream is
//! expanded in chunks for the check and not kept. A record of any other
//! spelling is read through the typed record reader, and an arena where a
//! check fails is read again through the typed record reader, which states
//! the refusal.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::DecodeContext;

use cadmpeg_ir::native::bytes::NativeBytes;
use cadmpeg_ir::native::{NativeConvertError, NativeNamespace};

use super::{EntryRecord, StoredEntry};

pub(crate) struct Archived<'a> {
    record: EntryRecord<'a>,
    byte_len: u64,
}

impl super::EntryFacts for Archived<'_> {
    fn id(&self) -> &str {
        self.record.id()
    }
    fn name(&self) -> &str {
        self.record.name()
    }
    fn byte_len(&self) -> u64 {
        self.byte_len
    }
    fn sha256(&self) -> &str {
        self.record.sha256()
    }
}

impl serde::Serialize for Archived<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Some(stream) = &self.record.deflated else {
            return self.record.serialize(serializer);
        };
        super::EntryRecordOut {
            id: self.record.id(),
            byte_len: self.byte_len,
            data: NativeBytes::new(stream.as_ref()),
            encoding: Some(super::EntryEncoding::DEFLATE),
            name: self.record.name(),
            referenced_by: self.record.referenced_by(),
            role: self.record.role.as_str(),
            sha256: self.record.sha256(),
        }
        .serialize(serializer)
    }
}

impl<'a> Archived<'a> {
    /// The bytes that the record states, as the archive stores them.
    pub(crate) fn stored(&self) -> &[u8] {
        self.record
            .deflated
            .as_ref()
            .map_or_else(|| self.record.data(), |stream| stream.as_ref())
    }

    pub(crate) fn add_reference(&mut self, owner: &str) -> Result<(), cadmpeg_core::CodecError> {
        self.record.add_reference(owner)
    }

    /// Keep the original digest and byte count even for entries held only
    /// as the source archive's DEFLATE stream.
    pub(crate) fn split(
        entries: Vec<EntryRecord<'_>>,
        data: &std::collections::BTreeMap<String, cadmpeg_core::decode::View<'a>>,
        deflated: &std::collections::HashMap<String, &'a [u8]>,
        native: bool,
    ) -> (Vec<EntryRecord<'a>>, Vec<Self>) {
        let mut live = Vec::new();
        let mut archived = Vec::new();
        for entry in entries {
            let byte_len = entry.byte_len();
            let bytes = data.get(entry.name()).map(|view| view.window());
            let stream = deflated.get(entry.name()).copied();
            let record = EntryRecord {
                id: entry.id,
                name: entry.name,
                role: entry.role,
                referenced_by: entry.referenced_by,
                data: NativeBytes::new(std::borrow::Cow::Borrowed(bytes.unwrap_or_default())),
                deflated: stream.map(|s| NativeBytes::new(std::borrow::Cow::Borrowed(s))),
                sha256: entry.sha256,
            };
            if native {
                if bytes.is_some() {
                    live.push(record.clone());
                }
                archived.push(Self { record, byte_len });
            } else if bytes.is_some() {
                live.push(record);
            }
        }
        (live, archived)
    }
}

/// The namespace lends canonical text only for the duration of its reader.
/// Keep a bounded batch, with the typed reader for other spellings.
#[derive(serde::Deserialize)]
#[serde(from = "StoredEntry")]
enum Pending {
    Text(String),
    Typed(StoredEntry),
}

impl From<StoredEntry> for Pending {
    fn from(entry: StoredEntry) -> Self {
        Self::Typed(entry)
    }
}

type Checked = (StoredEntry, u32);

pub(crate) fn checked_entries(
    ctx: &DecodeContext<'_>,
    namespace: &NativeNamespace,
) -> Result<Option<Vec<Checked>>, NativeConvertError> {
    let mut records = namespace.arena_iter_as_for_decode_fast(ctx, "entries", |text| {
        text.starts_with("{\"id\":")
            .then(|| Pending::Text(text.to_owned()))
    });
    let count = namespace.arenas().get("entries").map_or(0, Vec::len);
    let mut output = Vec::new();
    let width = cadmpeg_core::parallelism()
        .min(count)
        .checked_mul(2)
        .unwrap_or(count);
    loop {
        let batch = records
            .by_ref()
            .take(width)
            .collect::<Result<Vec<_>, _>>()?;
        if batch.is_empty() {
            return Ok(Some(output));
        }
        let schedule = cadmpeg_core::parallelism::Schedule {
            serial_span: std::time::Duration::ZERO,
            ..Default::default()
        };
        let checked = ctx.map_ordered_with(schedule, &batch, |worker, item| {
            let entry = match item {
                Pending::Text(text) => Canonical::new(text)
                    .entry(worker)
                    .or_else(|| cadmpeg_core::serde_erase::from_json_str(text).ok())?,
                Pending::Typed(entry) => entry.clone(),
            };
            let crc = entry.check()?;
            Some((entry, crc))
        });
        for item in checked {
            let Some(item) = item else {
                return Ok(None);
            };
            output.push(item);
        }
    }
}

pub(crate) fn read_entries(
    ctx: &DecodeContext<'_>,
    namespace: &NativeNamespace,
) -> Result<Vec<Checked>, NativeConvertError> {
    if let Some(entries) = checked_entries(ctx, namespace)? {
        return Ok(entries);
    }
    namespace.arena_as_for_decode::<EntryRecord>(ctx, "entries")?;
    Err(NativeConvertError::ConversionMessage(
        "entry byte_len/sha256 disagrees with data".into(),
    ))
}

struct Canonical<'a> {
    text: &'a str,
}

impl<'a> Canonical<'a> {
    fn new(text: &'a str) -> Self {
        Self { text }
    }

    fn entry(mut self, ctx: &DecodeContext<'_>) -> Option<StoredEntry> {
        self.literal("{\"id\":")?;
        let id = self.string()?;
        self.literal(",\"byte_len\":")?;
        let byte_len = self.integer()?;
        self.literal(",\"data\":\"")?;
        let hex = self.hex()?;
        let encoding = if self.literal_if(",\"encoding\":") {
            Some(self.string()?)
        } else {
            None
        };
        self.literal(",\"name\":")?;
        let name = self.string()?;
        self.literal(",\"referenced_by\":[")?;
        let mut referenced_by = Vec::new();
        if !self.literal_if("]") {
            loop {
                referenced_by.push(self.string()?.to_owned());
                if self.literal_if("]") {
                    break;
                }
                self.literal(",")?;
            }
        }
        self.literal(",\"role\":")?;
        let role = self.string()?;
        self.literal(",\"sha256\":")?;
        let sha256 = self.string()?;
        self.literal("}")?;
        if !self.text.is_empty() {
            return None;
        }
        let data = decode_lower_hex(ctx, hex)?;
        StoredEntry::try_from(super::EntryRecordWire {
            id: id.to_owned(),
            name: name.to_owned(),
            role: role.to_owned(),
            byte_len,
            sha256: sha256.to_owned(),
            referenced_by,
            data: NativeBytes::new(data),
            encoding: encoding.map(str::to_owned),
        })
        .ok()
    }

    fn literal(&mut self, literal: &str) -> Option<()> {
        self.literal_if(literal).then_some(())
    }

    fn literal_if(&mut self, literal: &str) -> bool {
        match self.text.strip_prefix(literal) {
            Some(rest) => {
                self.text = rest;
                true
            }
            None => false,
        }
    }

    fn hex(&mut self) -> Option<&'a [u8]> {
        let end = self.text.find('"')?;
        let hex = self.text.as_bytes().get(..end)?;
        self.text = self.text.get(end.checked_add(1)?..)?;
        Some(hex)
    }

    fn string(&mut self) -> Option<&'a str> {
        let body = self.text.strip_prefix('"')?;
        let end = body.find(|c: char| c == '"' || c == '\\' || c < ' ')?;
        if !body.get(end..)?.starts_with('"') {
            return None;
        }
        self.text = body.get(end.checked_add(1)?..)?;
        body.get(..end)
    }

    fn integer(&mut self) -> Option<u64> {
        let end = self
            .text
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(self.text.len());
        let digits = &self.text[..end];
        if digits.is_empty() || (digits.len() > 1 && digits.starts_with('0')) {
            return None;
        }
        self.text = &self.text[end..];
        digits.parse().ok()
    }
}

fn decode_lower_hex(ctx: &DecodeContext<'_>, hex: &[u8]) -> Option<Vec<u8>> {
    let chunks = hex.chunks_exact(2);
    if !chunks.remainder().is_empty() {
        return None;
    }
    let mut bytes = ctx
        .alloc_filled(chunks.len(), 0_u8, "decode FCStd entry hex")
        .ok()?;
    decode_chunk(hex, &mut bytes).then_some(bytes)
}

fn decode_chunk(hex: &[u8], bytes: &mut [u8]) -> bool {
    let mut valid = true;
    for (pair, byte) in hex.chunks_exact(2).zip(bytes) {
        let high = digit(pair[0]);
        let low = digit(pair[1]);
        valid &= high < 16 && low < 16;
        *byte = (high << 4) | (low & 15);
    }
    valid
}

fn digit(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte.checked_sub(b'0').unwrap_or(16),
        b'a'..=b'f' => byte
            .checked_sub(b'a')
            .and_then(|offset| offset.checked_add(10))
            .unwrap_or(16),
        _ => 16,
    }
}

#[cfg(test)]
mod tests {
    use super::{decode_lower_hex, Canonical};
    use crate::native::StoredEntry;
    use cadmpeg_core::decode::test_support::desktop_decode_context;

    #[test]
    fn canonical_entry_text_reads_as_the_typed_reader_reads_it() {
        let bytes = (0..=255).cycle().take(3000).collect::<Vec<u8>>();
        let stream = crate::test_support::deflate(&bytes);
        let record = crate::test_support::entry_record(
            "fcstd:native:entry#Payload.bin".into(),
            "Payload.bin".into(),
            cadmpeg_core::container::ContainerRole::Auxiliary,
            vec!["fcstd:native:property#A:Shape".into()],
            bytes.clone(),
        );
        let deflated = record.clone().deflated_as(stream);
        for record in [record, deflated] {
            let text = cadmpeg_core::serde_erase::json::to_string(&record).unwrap();
            let read = Canonical::new(&text).entry(&desktop_decode_context());
            assert_eq!(read, serde_json::from_str::<StoredEntry>(&text).ok());
            assert_eq!(
                read.and_then(|read| read.check()),
                Some(crc32fast::hash(&bytes))
            );
        }
    }

    #[test]
    fn a_record_whose_bytes_disagree_with_its_length_fails_its_check() {
        let text = r#"{"id":"fcstd:native:entry#A","byte_len":2,"data":"ab","name":"A","referenced_by":[],"role":"auxiliary","sha256":"x"}"#;
        let read = Canonical::new(text)
            .entry(&desktop_decode_context())
            .expect("canonical text");
        assert_eq!(read.check(), None);
    }

    #[test]
    fn other_spellings_are_left_to_the_typed_reader() {
        for text in [
            r#"{"id":"fcstd:native:entry#A","byte_len":1,"data":"AB","name":"A","referenced_by":[],"role":"auxiliary","sha256":"x"}"#,
            r#"{"id":"fcstd:native:entry#A","byte_len":01,"data":"ab","name":"A","referenced_by":[],"role":"auxiliary","sha256":"x"}"#,
            r#"{"id":"fcstd:native:entry#A","byte_len":1,"data":"ab","name":"A\u0041","referenced_by":[],"role":"auxiliary","sha256":"x"}"#,
            r#"{"id":"fcstd:native:entry#A","byte_len":1,"data":"ab","encoding":"zstd","name":"A","referenced_by":[],"role":"auxiliary","sha256":"x"}"#,
            r#"{"id":"fcstd:native:entry#A","byte_len":1,"data":"ab","extra":1,"name":"A","referenced_by":[],"role":"auxiliary","sha256":"x"}"#,
        ] {
            assert_eq!(
                Canonical::new(text).entry(&desktop_decode_context()),
                None,
                "{text}"
            );
        }
    }

    #[test]
    fn hex_decodes_across_chunk_boundaries() {
        let ctx = desktop_decode_context();
        let bytes = (0..=255_u8).cycle().take(7 << 20).collect::<Vec<_>>();
        let hex = cadmpeg_ir::native::bytes::NativeBytes::new(&bytes[..]).to_string();
        assert_eq!(decode_lower_hex(&ctx, hex.as_bytes()), Some(bytes));
        let mut odd = hex.into_bytes();
        odd[(3 << 22) + 1] = b'G';
        assert_eq!(decode_lower_hex(&ctx, &odd), None);
    }
}
