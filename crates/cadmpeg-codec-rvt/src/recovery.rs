// SPDX-License-Identifier: Apache-2.0
//! Damage classification, resynchronized partition recovery, and
//! deterministic corruption tests for Autodesk Revit files.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::RvtLossCode;
use crate::pages::{
    gzip_header_len, inflate_member, GZIP_MAGIC, MAX_MEMBER_INFLATED_BYTES, PAGE_DATA_LEN,
    PAGE_UNIT_LEN,
};
use crate::partitions::MAX_PARTITION_GROUP_BYTES;

// resource-cap: MAX_DAMAGE_RECORDS = 2
const MAX_DAMAGE_RECORDS: usize = 1024;
// resource-cap: MAX_RESYNC_MEMBERS = 2
const MAX_RESYNC_MEMBERS: usize = 65_536;

/// Named damage condition detected while decoding a Revit file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DamageKind {
    TruncatedStream,
    MissingOrShortPage,
    WrongChecksum,
    WrongInflatedLength,
    CorruptMember,
}

impl DamageKind {
    pub(crate) const fn loss_code(self) -> RvtLossCode {
        match self {
            Self::TruncatedStream | Self::CorruptMember => RvtLossCode::MemberInflateFailed,
            Self::MissingOrShortPage => RvtLossCode::PageLayoutInvalid,
            Self::WrongChecksum | Self::WrongInflatedLength => RvtLossCode::MemberChecksumMismatch,
        }
    }

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::TruncatedStream => "truncated_stream",
            Self::MissingOrShortPage => "missing_or_short_page",
            Self::WrongChecksum => "wrong_checksum",
            Self::WrongInflatedLength => "wrong_inflated_length",
            Self::CorruptMember => "corrupt_member",
        }
    }
}

/// One bounded diagnostic record emitted during recovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DamageRecord {
    pub(crate) kind: DamageKind,
    pub(crate) stream: String,
    pub(crate) detail: String,
}

/// Bounded accumulator of damage events convertible into `LossNote`s.
#[derive(Debug, Default, Clone)]
pub(crate) struct RecoveryReport {
    pub(crate) records: Vec<DamageRecord>,
    pub(crate) suppressed: usize,
}

impl RecoveryReport {
    pub(crate) fn push(
        &mut self,
        kind: DamageKind,
        stream: impl Into<String>,
        detail: impl Into<String>,
    ) {
        if self.records.len() >= MAX_DAMAGE_RECORDS {
            if let Some(next) = self.suppressed.checked_add(1) {
                self.suppressed = next;
            }
            return;
        }
        self.records.push(DamageRecord {
            kind,
            stream: stream.into(),
            detail: detail.into(),
        });
    }

    pub(crate) fn into_loss_notes(self, out: &mut Vec<LossNote>) {
        for rec in self.records {
            out.push(rec.kind.loss_code().note(format!(
                "{} in `{}`: {}",
                rec.kind.as_str(),
                rec.stream,
                rec.detail
            )));
        }
        if self.suppressed > 0 {
            out.push(RvtLossCode::ContainerNoncanonical.note(format!(
                "{} additional damage diagnostic(s) suppressed",
                self.suppressed
            )));
        }
    }
}

/// Outcome of scanning a damaged partition stream for surviving gzip members.
#[derive(Debug, Default)]
pub(crate) struct ResyncScanResult {
    pub(crate) recovered_members: usize,
    pub(crate) bad_checksum_members: usize,
    pub(crate) failed_members: usize,
    pub(crate) truncated_tail: bool,
}

/// Checks whether a stored paged stream ends inside a truncated page gap,
/// indicating a cut-off file or missing page trailer.
pub(crate) fn has_truncated_page_gap(stored_len: usize) -> bool {
    stored_len > PAGE_DATA_LEN && (stored_len % PAGE_UNIT_LEN) > PAGE_DATA_LEN
}

/// Resynchronizes across an already page-stripped damaged partition stream by
/// scanning for RFC 1952 gzip member headers (`1f 8b 08`), inflating every
/// surviving member, and recording bad checksums or unrecoverable gaps without
/// aborting the file.
pub(crate) fn resync_gzip_members_prepared(
    ctx: Option<&DecodeContext<'_>>,
    stream_name: &str,
    bytes: &[u8],
    stored_len: usize,
    start_offset: usize,
    report: &mut RecoveryReport,
    mut on_member: impl FnMut(usize, &[u8], bool) -> Result<(), CodecError>,
) -> Result<ResyncScanResult, CodecError> {
    if has_truncated_page_gap(stored_len) {
        report.push(
            DamageKind::MissingOrShortPage,
            stream_name,
            format!("stored length {stored_len} ends inside a page interstitial"),
        );
    }
    let mut result = ResyncScanResult::default();
    let cap = MAX_MEMBER_INFLATED_BYTES.min(MAX_PARTITION_GROUP_BYTES);

    let mut pos = start_offset.min(bytes.len());
    let mut seen = 0_usize;
    while pos + GZIP_MAGIC.len() <= bytes.len() && seen < MAX_RESYNC_MEMBERS {
        let Some(rel) = memchr::memmem::find(&bytes[pos..], &GZIP_MAGIC) else {
            break;
        };
        let hit = pos + rel;
        if gzip_header_len(bytes, hit).is_err() {
            pos = hit + 1;
            continue;
        }
        seen += 1;
        match inflate_member(ctx, bytes, hit, cap, false)? {
            Ok(member) => {
                let trailer_ok = member.trailer_ok();
                if !member.crc_ok {
                    result.bad_checksum_members += 1;
                    report.push(
                        DamageKind::WrongChecksum,
                        stream_name,
                        format!("CRC32 mismatch for member at {hit}"),
                    );
                } else if !member.isize_ok {
                    result.bad_checksum_members += 1;
                    report.push(
                        DamageKind::WrongInflatedLength,
                        stream_name,
                        format!("ISIZE mismatch for member at {hit}"),
                    );
                }
                result.recovered_members += 1;
                on_member(hit, &member.data, trailer_ok)?;
                pos = hit
                    .checked_add(member.consumed.max(GZIP_MAGIC.len()))
                    .unwrap_or(bytes.len());
            }
            Err(err) => {
                result.failed_members += 1;
                let kind = match err {
                    crate::pages::MemberError::MissingTrailer
                    | crate::pages::MemberError::TruncatedHeader => {
                        result.truncated_tail = true;
                        DamageKind::TruncatedStream
                    }
                    _ => DamageKind::CorruptMember,
                };
                report.push(
                    kind,
                    stream_name,
                    format!("member at {hit} skipped: {err:?}"),
                );
                pos = hit + 1;
            }
        }
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::basic_file_info;
    use crate::elem_table;
    use crate::pages::strip_pages_ctx;
    use crate::release::archive;
    use crate::release::streams;
    use crate::schema;
    use crate::test_support::{build_revit_preview_stream, minimal_png, SchemaBuilder};
    use cadmpeg_core::decode::View;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    struct Rng(u64);
    impl Rng {
        fn next_u64(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }
        fn range(&mut self, max: usize) -> usize {
            if max == 0 {
                0
            } else {
                usize::try_from(self.next_u64() % u64::try_from(max).unwrap_or(1)).unwrap_or(0)
            }
        }
    }

    fn gz(data: &[u8]) -> Vec<u8> {
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(data).unwrap();
        enc.finish().unwrap()
    }

    #[cfg(test)]
    fn resync_gzip_members(
        ctx: Option<&DecodeContext<'_>>,
        stream_name: &str,
        stored: &[u8],
        start_offset: usize,
        report: &mut RecoveryReport,
        on_member: impl FnMut(usize, &[u8], bool) -> Result<(), CodecError>,
    ) -> Result<ResyncScanResult, CodecError> {
        let prepared = strip_pages_ctx(ctx, stored)?;
        resync_gzip_members_prepared(
            ctx,
            stream_name,
            prepared.as_ref(),
            stored.len(),
            start_offset,
            report,
            on_member,
        )
    }

    #[test]
    fn resyncs_past_corrupt_member_and_bad_checksum() {
        let m1 = gz(b"first-intact-member-payload");
        let mut m2 = gz(b"second-bad-crc-payload");
        let crc_at = m2.len() - 8;
        m2[crc_at] ^= 0x5a;
        let corrupt = [
            0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 0xfe, 0xaa,
        ];
        let m3 = gz(b"third-surviving-member-payload");

        let mut stream = Vec::new();
        stream.extend_from_slice(&[9, 0, 0, 0, 0, 0, 0, 0]);
        stream.extend_from_slice(&m1);
        stream.extend_from_slice(&corrupt);
        stream.extend_from_slice(&m2);
        stream.extend_from_slice(&m3);

        let mut report = RecoveryReport::default();
        let mut payloads = Vec::new();
        let scan = resync_gzip_members(
            None,
            "Partitions/0",
            &stream,
            8,
            &mut report,
            |_, data, ok| {
                payloads.push((data.to_vec(), ok));
                Ok(())
            },
        )
        .unwrap();

        assert_eq!(scan.recovered_members, 3);
        assert_eq!(scan.bad_checksum_members, 1);
        assert!(scan.failed_members >= 1);
        assert_eq!(payloads[0].0, b"first-intact-member-payload");
        assert!(payloads[0].1);
        assert_eq!(payloads[1].0, b"second-bad-crc-payload");
        assert!(!payloads[1].1);
        assert_eq!(payloads[2].0, b"third-surviving-member-payload");
        assert!(payloads[2].1);

        let mut notes = Vec::new();
        report.into_loss_notes(&mut notes);
        assert!(notes
            .iter()
            .any(|n| RvtLossCode::MemberChecksumMismatch.matches(n)));
        assert!(notes
            .iter()
            .any(|n| RvtLossCode::MemberInflateFailed.matches(n)));
    }

    #[test]
    fn reports_truncated_page_gap_and_missing_trailer() {
        let mut stored = vec![0_u8; PAGE_DATA_LEN + 100];
        let m = gz(b"short-member");
        stored[..m.len()].copy_from_slice(&m);
        assert!(has_truncated_page_gap(stored.len()));
        let mut report = RecoveryReport::default();
        let res = resync_gzip_members(None, "Partitions/1", &stored, 0, &mut report, |_, _, _| {
            Ok(())
        })
        .unwrap();
        assert_eq!(res.recovered_members, 1);
        assert!(report
            .records
            .iter()
            .any(|r| r.kind == DamageKind::MissingOrShortPage));
    }

    #[test]
    fn handles_wrong_counts_and_truncations_without_panicking() {
        // Inflated counts in History and PartitionTable must return Err, never panic.
        let mut bad_hist = vec![0_u8; 128];
        bad_hist[0x0e..0x12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(streams::parse_history_header(&bad_hist).is_err());

        let mut bad_pt = vec![0_u8; 32];
        bad_pt[6..10].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(streams::parse_partition_table(&bad_pt).is_err());

        // Truncated ElemTable with bogus count must return Err.
        let mut sb = SchemaBuilder::new(true);
        let er = sb.add_class("ElemRec", 0, &[]);
        sb.add_class("ElemTable", 0, &[("m_elemArr", 0x0000_500e, Some(er))]);
        let raw_sch = sb.finish();
        let sch = schema::parse(None, &raw_sch).unwrap().unwrap();
        let mut bad_et = vec![0_u8; 64];
        bad_et[0..2].copy_from_slice(&sch.named("ElemTable").unwrap().tag.to_le_bytes());
        bad_et[2..6].copy_from_slice(&100_000_u32.to_le_bytes());
        assert!(elem_table::parse_elem_table(None, &bad_et, &sch, &[])
            .unwrap()
            .is_err());
    }

    #[test]
    fn fuzz_like_bitflips_and_prefixes_never_panic() {
        let mut rng = Rng(0x5eed_cafe_1234_5678);
        let mut sb = SchemaBuilder::new(true);
        sb.add_class("ContentMarker", 0, &[]);
        sb.add_class("ContentKey", 0, &[]);
        sb.add_class("SegmentMarker", 0, &[]);
        sb.add_class("SegmentCheckback", 0, &[]);
        let er = sb.add_class("ElemRec", 0, &[]);
        sb.add_class("ElemTable", 0, &[("m_elemArr", 0x0000_500e, Some(er))]);
        let raw_sch = sb.finish();
        let sch = schema::parse(None, &raw_sch).unwrap().unwrap();
        let png = minimal_png(4, 4);
        let preview = build_revit_preview_stream(&png);

        let seeds: Vec<Vec<u8>> = vec![
            raw_sch.clone(),
            preview,
            gz(b"fuzz-payload-alpha-beta-gamma"),
            vec![
                0x0d, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0d, 0x0a, b'F', 0, b':', 0,
            ],
        ];

        for seed in &seeds {
            // Check systematic prefix truncations.
            for cut in (0..=seed.len()).step_by((seed.len() / 16).max(1)) {
                let s = &seed[..cut];
                drop(basic_file_info::parse(View::over_retained(s)));
                drop(schema::parse(None, s));
                drop(archive::parse_archive_header(s));
                drop(streams::parse_history_header(s));
                drop(streams::parse_partition_table(s));
                drop(streams::parse_content_documents(s, &sch));
                let mut rep = RecoveryReport::default();
                drop(resync_gzip_members(
                    None,
                    "fuzz",
                    s,
                    0,
                    &mut rep,
                    |_, _, _| Ok(()),
                ));
            }
            // Check deterministic bit flips.
            for _ in 0..64 {
                let mut mut_buf = seed.clone();
                if !mut_buf.is_empty() {
                    let flips = 1 + rng.range(4);
                    for _ in 0..flips {
                        let idx = rng.range(mut_buf.len());
                        mut_buf[idx] ^= 1_u8 << rng.range(8);
                    }
                }
                drop(basic_file_info::parse(View::over_retained(&mut_buf)));
                drop(schema::parse(None, &mut_buf));
                drop(archive::parse_archive_header(&mut_buf));
                drop(streams::parse_history_header(&mut_buf));
                drop(streams::parse_partition_table(&mut_buf));
                drop(streams::parse_content_documents(&mut_buf, &sch));
                let mut rep = RecoveryReport::default();
                drop(resync_gzip_members(
                    None,
                    "fuzz",
                    &mut_buf,
                    0,
                    &mut rep,
                    |_, _, _| Ok(()),
                ));
            }
        }
    }
}
