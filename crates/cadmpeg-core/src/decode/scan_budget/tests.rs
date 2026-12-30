// SPDX-License-Identifier: Apache-2.0
use std::cell::Cell;
use std::time::Duration;

use super::*;
use crate::scan::{DesignScan, InflateFraming, Readability};

#[test]
fn scan_charges_before_a_source_read_and_seek_checks_cancellation() {
    let clock = ManualClock::default();
    let budget = ScanBudget::new(
        ScanLimits {
            source_bytes: 3,
            ..ScanLimits::default()
        },
        &clock,
    );
    let mut reader = ScanReader::source(View::over_retained(&[1, 2, 3, 4]), &budget);
    assert!(matches!(reader.u32(), Err(StopReason::SourceBytes)));
    assert_eq!(reader.position(), 0);
    assert_eq!(budget.bytes_read(), 0);
    clock.cancel();
    assert_eq!(reader.seek(1), Err(StopReason::Cancelled));
    assert_eq!(reader.position(), 0);
}

#[test]
fn scan_distinguishes_unstarted_empty_and_bounded_prefix() {
    let clock = ManualClock::default();
    let budget = ScanBudget::new(
        ScanLimits {
            feature_count: 1,
            ..ScanLimits::default()
        },
        &clock,
    );
    let mut scan = DesignScan::new(Some("test"));
    assert!(scan.census.is_none());
    scan.feature(&budget, "Extrude").expect("scan test input");
    let result = scan.feature(&budget, "Revolve");
    scan.finish(&budget, result);
    let census = scan.census.expect("scan test input");
    assert_eq!(census.rows.len(), 1);
    assert_eq!(census.rows[0].kind, "Extrude");
    assert_eq!(census.total, None);
    assert!(!census.complete);
    assert_eq!(scan.stop_reason, Some(StopReason::FeatureCount));
    let mut empty = DesignScan::new(Some("test"));
    empty.complete();
    assert_eq!(empty.census.expect("scan test input").total, Some(0));
    assert_eq!(empty.readability, Readability::KnownYes);
}

#[test]
fn scan_retained_depth_and_time_limits_refuse_before_work() {
    let clock = ManualClock::default();
    let budget = ScanBudget::new(
        ScanLimits {
            retained_bytes: 0,
            nesting_depth: 1,
            ..ScanLimits::default()
        },
        &clock,
    );
    assert_eq!(budget.retain(1), Err(StopReason::RetainedBytes));
    assert_eq!(budget.depth(2), Err(StopReason::NestingDepth));
    clock.set_elapsed(Duration::from_secs(5));
    assert_eq!(budget.check(), Err(StopReason::ElapsedTime));
}

struct StepClock(Cell<u64>);
impl ScanClock for StepClock {
    fn elapsed(&self) -> Duration {
        Duration::ZERO
    }
    fn is_cancelled(&self) -> bool {
        let visits = self.0.get();
        self.0.set(visits + 1);
        visits >= 8
    }
}

fn compressed() -> Vec<u8> {
    use std::io::Write;
    let mut writer = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    writer.write_all(&[0; 16384]).expect("scan test input");
    writer.finish().expect("scan test input")
}

#[test]
fn scan_expansion_bomb_stops_at_the_expansion_ceiling() {
    let clock = ManualClock::default();
    let budget = ScanBudget::new(
        ScanLimits {
            expanded_bytes: 100,
            ..ScanLimits::default()
        },
        &clock,
    );
    assert_eq!(
        budget.inflate(View::over_retained(&compressed()), InflateFraming::Zlib),
        Err(StopReason::ExpandedBytes)
    );
}

#[test]
fn scan_inflate_checks_cancellation_between_bounded_steps() {
    let clock = StepClock(Cell::new(0));
    let budget = ScanBudget::new(ScanLimits::default(), &clock);
    assert_eq!(
        budget.inflate(View::over_retained(&compressed()), InflateFraming::Zlib),
        Err(StopReason::Cancelled)
    );
}

#[test]
fn scan_exact_expansion_budget_accepts_a_complete_stream() {
    let clock = ManualClock::default();
    let budget = ScanBudget::new(
        ScanLimits {
            expanded_bytes: 16384,
            ..ScanLimits::default()
        },
        &clock,
    );
    let (bytes, consumed) = budget
        .inflate(View::over_retained(&compressed()), InflateFraming::Zlib)
        .expect("scan test input");
    assert_eq!(bytes.len(), 16384);
    assert_eq!(consumed, compressed().len());
}

#[test]
fn scan_retained_members_have_distinct_error_address_spaces() {
    let clock = ManualClock::default();
    let budget = ScanBudget::new(ScanLimits::default(), &clock);
    let first = budget
        .view(&[1])
        .expect("scan test input")
        .req_u32_le()
        .expect_err("short field");
    let second = budget
        .view(&[2])
        .expect("scan test input")
        .req_u32_le()
        .expect_err("short field");
    assert_ne!(first.location.space, second.location.space);
    assert_eq!(first.location.offset, 0);
    assert_eq!(second.location.offset, 0);
}

#[test]
fn scan_keeps_the_resource_reason_through_dependency_error_wrapping() {
    let clock = ManualClock::default();
    let budget = ScanBudget::new(
        ScanLimits {
            source_bytes: 0,
            ..ScanLimits::default()
        },
        &clock,
    );
    assert_eq!(budget.source(1), Err(StopReason::SourceBytes));
    let mut scan = DesignScan::new(Some("test"));
    scan.finish(
        &budget,
        Err(StopReason::Malformed("wrapped reader error".into())),
    );
    assert_eq!(scan.stop_reason, Some(StopReason::SourceBytes));
}

fn raw_zstd(plain: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0x28, 0xb5, 0x2f, 0xfd, 0xe0];
    bytes.extend_from_slice(
        &u64::try_from(plain.len())
            .expect("frame length")
            .to_le_bytes(),
    );
    let header = (u32::try_from(plain.len()).expect("raw block length") << 3) | 1;
    bytes.extend_from_slice(&header.to_le_bytes()[..3]);
    bytes.extend_from_slice(plain);
    bytes
}

#[test]
fn scan_zstd_raw_frame_is_complete_at_the_exact_expansion_limit() {
    let clock = ManualClock::default();
    let budget = ScanBudget::new(
        ScanLimits {
            expanded_bytes: 16384,
            ..ScanLimits::default()
        },
        &clock,
    );
    let plain = [7; 16384];
    let compressed = raw_zstd(&plain);
    let (output, consumed) = budget
        .inflate(View::over_retained(&compressed), InflateFraming::Zstd)
        .expect("bounded frame");
    assert_eq!(output, plain);
    assert_eq!(consumed, compressed.len());
}

#[test]
fn scan_zstd_declared_expansion_is_refused_before_decoder_allocation() {
    let clock = ManualClock::default();
    let budget = ScanBudget::new(
        ScanLimits {
            expanded_bytes: 100,
            ..ScanLimits::default()
        },
        &clock,
    );
    let compressed = raw_zstd(&[7; 16384]);
    assert_eq!(
        budget.inflate(View::over_retained(&compressed), InflateFraming::Zstd),
        Err(StopReason::ExpandedBytes)
    );
}

#[test]
fn scan_zstd_checks_cancellation_between_output_steps() {
    let clock = StepClock(Cell::new(0));
    let budget = ScanBudget::new(ScanLimits::default(), &clock);
    let compressed = raw_zstd(&[7; 16384]);
    assert_eq!(
        budget.inflate(View::over_retained(&compressed), InflateFraming::Zstd),
        Err(StopReason::Cancelled)
    );
}

#[test]
fn scan_zstd_frame_of_many_compressed_blocks_is_complete_at_default_limits() {
    let clock = ManualClock::default();
    let budget = ScanBudget::new(ScanLimits::default(), &clock);
    let plain = (0..32 * 128 * 1024)
        .map(|index: usize| u8::try_from((index % 251) ^ (index / 4096 % 7)).expect("byte"))
        .collect::<Vec<_>>();
    let compressed = ruzstd::encoding::compress_to_vec(
        plain.as_slice(),
        ruzstd::encoding::CompressionLevel::Fastest,
    );
    assert!(
        compressed.len() < plain.len() / 2,
        "the blocks are compressed"
    );
    let (output, consumed) = budget
        .inflate(View::over_retained(&compressed), InflateFraming::Zstd)
        .expect("bounded frame");
    assert_eq!(output, plain);
    assert_eq!(consumed, compressed.len());
}

#[test]
fn scan_space_id_overflow_reports_unsupported_and_latches_stop_reason() {
    let clock = ManualClock::default();
    let budget = ScanBudget::new(ScanLimits::default(), &clock);
    budget.next_space.set(usize::MAX);
    let view_err = budget
        .view(b"")
        .expect_err("next_space overflow must be refused");
    assert!(
        matches!(view_err, StopReason::Unsupported(_)),
        "expected Unsupported for exhausted space IDs, got {view_err:?}"
    );
    assert_eq!(budget.stop_reason(), Some(view_err));

    let other = ScanBudget::new(ScanLimits::default(), &clock);
    let mut reader = ScanReader::source(
        View::over_space(b"a", SpaceId::from_index(usize::MAX)),
        &other,
    );
    let observe_err = reader
        .take(1)
        .expect_err("observing SpaceId::MAX must be refused");
    assert!(
        matches!(observe_err, StopReason::Unsupported(_)),
        "expected Unsupported when observing SpaceId::MAX, got {observe_err:?}"
    );
    assert_eq!(other.stop_reason(), Some(observe_err));
}

#[test]
fn scan_inflate_releases_state_and_unused_step_bytes_from_retained() {
    use std::io::Write;
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(b"hi").expect("compress small payload");
    let small = encoder.finish().expect("finish zlib");

    let clock = ManualClock::default();
    let budget = ScanBudget::new(
        ScanLimits {
            retained_bytes: 200 * 1024,
            ..ScanLimits::default()
        },
        &clock,
    );
    for round in 0..3 {
        let (output, consumed) = budget
            .inflate(View::over_retained(&small), InflateFraming::Zlib)
            .unwrap_or_else(|err| panic!("inflate round {round} failed: {err:?}"));
        assert_eq!(output, b"hi");
        assert_eq!(consumed, small.len());
    }
    assert_eq!(budget.retained.get(), 6);
}

#[test]
fn scan_zstd_releases_retained_storage_on_frame_error_and_short_read() {
    let clock = ManualClock::default();

    // 1. Valid framing, bad content checksum: fails in ActiveFrame::close after storage + chunk charge.
    let mut bad_checksum = vec![0x28, 0xb5, 0x2f, 0xfd, 0x24, 4];
    let raw_header = (4_u32 << 3) | 1;
    bad_checksum.extend_from_slice(&raw_header.to_le_bytes()[..3]);
    bad_checksum.extend_from_slice(b"abcd");
    bad_checksum.extend_from_slice(&0_u32.to_le_bytes());

    let budget = ScanBudget::new(ScanLimits::default(), &clock);
    assert!(matches!(
        budget.inflate(View::over_retained(&bad_checksum), InflateFraming::Zstd),
        Err(StopReason::Malformed(_))
    ));
    assert_eq!(
        budget.retained.get(),
        0,
        "bad zstd checksum must release storage and output charges"
    );

    // 2. Declared content_size 256 with a 300-byte raw block: fails in read_output after chunk retain.
    let mut overrun = vec![0x28, 0xb5, 0x2f, 0xfd, 0x40, 0x00, 0x00, 0x00];
    let overrun_header = (300_u32 << 3) | 1;
    overrun.extend_from_slice(&overrun_header.to_le_bytes()[..3]);
    overrun.extend_from_slice(&[7; 300]);

    let budget = ScanBudget::new(ScanLimits::default(), &clock);
    assert!(matches!(
        budget.inflate(View::over_retained(&overrun), InflateFraming::Zstd),
        Err(StopReason::Malformed(_))
    ));
    assert_eq!(
        budget.retained.get(),
        0,
        "mid-chunk zstd error must release storage and chunk capacity charges"
    );

    // 3. Multi-block stream exceeding a 1 KiB window: retained must match delivered output bytes.
    let mut multi = vec![0x28, 0xb5, 0x2f, 0xfd, 0x00, 0x00];
    for i in 0..10_u8 {
        let last = u32::from(i == 9);
        let hdr = (1000_u32 << 3) | last;
        multi.extend_from_slice(&hdr.to_le_bytes()[..3]);
        multi.extend(std::iter::repeat_n(i, 1000));
    }
    let budget = ScanBudget::new(ScanLimits::default(), &clock);
    let (output, consumed) = budget
        .inflate(View::over_retained(&multi), InflateFraming::Zstd)
        .expect("multi-block frame");
    assert_eq!(output.len(), 10_000);
    assert_eq!(consumed, multi.len());
    assert_eq!(
        budget.retained.get(),
        u64_from_index(output.len()),
        "completed zstd frame must leave only output bytes retained"
    );

    // 4. Direct partial-keep check for RetainedLease (short chunk read case).
    let budget = ScanBudget::new(ScanLimits::default(), &clock);
    let mut lease = budget.retain_lease(100).expect("lease");
    lease.keep(37);
    drop(lease);
    assert_eq!(budget.retained.get(), 37);
}

#[test]
fn scan_lease_and_expansion_bounds_refuse_overflow_and_underflow() {
    let clock = ManualClock::default();
    let budget = ScanBudget::new(
        ScanLimits {
            expanded_bytes: 10,
            ..ScanLimits::default()
        },
        &clock,
    );
    let mut lease = RetainedLease::empty(&budget);
    lease.adopt(u64::MAX).expect("first adopt fits u64");
    assert_eq!(lease.adopt(1), Err(StopReason::RetainedBytes));
    lease.keep_all();

    budget.expand(4).expect("expand within limit");
    assert_eq!(budget.expansion_available(), 6);
    budget.release_expansion(4);
    assert_eq!(budget.expanded.get(), 0);
    assert_eq!(budget.expansion_available(), 10);
}
