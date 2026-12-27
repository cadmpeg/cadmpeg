// SPDX-License-Identifier: Apache-2.0
//! Contain errors at a bounded Design record.

use crate::container::ContainerScan;
use crate::loss::{named_records::NamedRecords, F3dLossCode};
use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::at_offset::PartsAtOffset;
use cadmpeg_ir::unknown::part::{Cause, GivenUpPart, GivenUpRecord, Part};
use cadmpeg_ir::{SourceProvenance, StreamName};

pub(crate) fn is_fatal(error: &CodecError) -> bool {
    matches!(error, CodecError::Io(_) | CodecError::ResourceLimit(_))
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct DesignRecord<'a> {
    stream: &'a str,
    entity: u64,
    offset: Option<usize>,
}

impl<'a> DesignRecord<'a> {
    pub(crate) fn entity(stream: &'a str, entity: impl Into<u64>) -> Self {
        Self {
            stream,
            entity: entity.into(),
            offset: None,
        }
    }

    pub(crate) const fn at(mut self, offset: usize) -> Self {
        self.offset = Some(offset);
        self
    }

    pub(crate) fn id(&self) -> String {
        cadmpeg_f3d_native::ids::native_scoped_id(self.stream, "design-entity", self.entity)
    }

    pub(crate) fn given_up(
        &self,
        cause: Cause,
        error: impl std::fmt::Display,
    ) -> Result<LossNote, CodecError> {
        let position = StreamName::try_from(self.stream.to_owned())
            .ok()
            .zip(self.offset)
            .map(|(stream, offset)| {
                SourceProvenance::in_stream("f3d", stream, u64_from_index(offset))
            });
        Ok(
            GivenUpRecord::new(cadmpeg_ir::ids::Identity::new(self.id())?, cause, error)
                .at(position)
                .loss(),
        )
    }
}

pub(crate) const DESIGN_RECORD_PART: &str = "design-record";

#[derive(Debug, Clone, Copy)]
pub(crate) struct RecordFrame<'a> {
    stream: &'a str,
    start: usize,
    end: usize,
}

impl<'a> RecordFrame<'a> {
    pub(crate) const fn new(stream: &'a str, start: usize, end: usize) -> Self {
        Self { stream, start, end }
    }

    pub(crate) fn give_up(
        self,
        cause: Cause,
        error: impl std::fmt::Display,
        frames: &mut Vec<GivenUpFrame>,
    ) {
        frames.push(GivenUpFrame {
            stream: self.stream.to_owned(),
            start: self.start,
            end: self.end,
            cause,
            error: error.to_string(),
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GivenUpFrame {
    stream: String,
    start: usize,
    end: usize,
    cause: Cause,
    error: String,
}

impl GivenUpFrame {
    #[cfg(test)]
    pub(crate) fn span(&self) -> (&str, std::ops::Range<usize>) {
        (&self.stream, self.start..self.end)
    }

    #[cfg(test)]
    pub(crate) fn reason(&self) -> (Cause, &str) {
        (self.cause, &self.error)
    }

    fn part<'s>(
        self,
        scan: &'s ContainerScan<'_>,
    ) -> Result<(Part<'s>, Cause, String), CodecError> {
        let bytes = scan
            .entry_bytes(&self.stream)?
            .get(self.start..self.end)
            .ok_or_else(|| CodecError::malformed("F3D Design record frame escapes its stream"))?;
        let stream = StreamName::try_from(self.stream).map_err(CodecError::malformed)?;
        let part = Part::at(
            "f3d",
            DESIGN_RECORD_PART,
            u64_from_index(self.start),
            bytes,
            [ArenaClass::Design],
        )
        .in_stream(stream);
        Ok((part, self.cause, self.error))
    }
}

pub(crate) fn give_up_frames(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    frames: impl IntoIterator<Item = GivenUpFrame>,
) -> Result<Vec<GivenUpPart>, CodecError> {
    let mut parts = PartsAtOffset::default();
    for frame in frames {
        let (part, cause, why) = frame.part(scan)?;
        parts.push(part, cause, why)?;
    }
    parts.give_up(ctx)
}

pub(crate) fn recover<T>(
    result: Result<T, CodecError>,
    losses: &mut Vec<LossNote>,
    cause: Cause,
    record: DesignRecord<'_>,
    what: impl std::fmt::Display,
) -> Result<Option<T>, CodecError> {
    contain(result, |error| {
        losses.push(record.given_up(cause.of(error), failure_text(what, error))?);
        Ok(())
    })
}

pub(crate) fn recover_frame<T>(
    result: Result<T, CodecError>,
    frames: &mut Vec<GivenUpFrame>,
    cause: Cause,
    frame: RecordFrame<'_>,
    what: impl std::fmt::Display,
) -> Result<Option<T>, CodecError> {
    contain(result, |error| {
        frame.give_up(cause.of(error), failure_text(what, error), frames);
        Ok(())
    })
}

pub(crate) fn recover_partial<T>(
    result: Result<T, CodecError>,
    losses: &mut Vec<LossNote>,
    code: F3dLossCode,
    what: impl std::fmt::Display,
) -> Result<Option<T>, CodecError> {
    contain(result, |error| {
        losses.push(code.note(failure_text(what, error)));
        Ok(())
    })
}

/// Read each named record. One loss names the records that do not read, with
/// the first cause, and the others stay.
pub(crate) fn recover_each<K: std::fmt::Display, R, T>(
    records: impl IntoIterator<Item = (K, R)>,
    losses: &mut Vec<LossNote>,
    code: F3dLossCode,
    kind: &str,
    mut read: impl FnMut(R) -> Result<Option<T>, CodecError>,
) -> Result<Vec<T>, CodecError> {
    let mut out = Vec::new();
    let mut unread = NamedRecords::default();
    let mut cause = None;
    for (name, record) in records {
        let record = contain(read(record), |error| {
            unread.push(&name.to_string());
            cause.get_or_insert_with(|| error.to_string());
            Ok(())
        })?;
        out.extend(record.flatten());
    }
    if let Some(cause) = cause {
        losses.push(code.note_records(
            &unread,
            &format!("{kind} record(s) do not read and stay in the source archive: {cause}."),
        ));
    }
    Ok(out)
}

pub(crate) fn contain<T>(
    result: Result<T, CodecError>,
    give_up: impl FnOnce(&CodecError) -> Result<(), CodecError>,
) -> Result<Option<T>, CodecError> {
    match result {
        Ok(record) => Ok(Some(record)),
        Err(error) if is_fatal(&error) => Err(error),
        Err(error) => {
            give_up(&error)?;
            Ok(None)
        }
    }
}

fn failure_text(what: impl std::fmt::Display, error: &CodecError) -> String {
    format!("{what} remains in the source archive because its decoding failed: {error}")
}

#[cfg(test)]
mod tests {
    use super::{recover, recover_frame, recover_partial, DesignRecord, RecordFrame};
    use crate::loss::F3dLossCode;
    use cadmpeg_core::decode::{ResourceDimension, ResourceLimit};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::report::Severity;
    use cadmpeg_ir::unknown::part::{record_undecoded_kind, record_unreadable_kind, Cause};

    const STREAM: &str = "Design/BulkStream.dat";

    #[test]
    fn record_recovery_preserves_resource_refusals() {
        let limit = ResourceLimit::budget_exceeded(
            ResourceDimension::RecursionDepth,
            1,
            1,
            1,
            "synthetic record recursion",
        );
        let mut losses = Vec::new();
        let result = recover::<()>(
            Err(CodecError::ResourceLimit(limit)),
            &mut losses,
            Cause::Undecoded,
            DesignRecord::entity(STREAM, 42_u64),
            "Sketch point record 42",
        );
        assert!(matches!(result, Err(CodecError::ResourceLimit(_))));
        assert!(losses.is_empty());
    }

    /// CADIR §3.3: a given-up record has one loss, and its text carries the
    /// cause.
    #[test]
    fn a_given_up_record_charges_one_loss_that_carries_its_cause() {
        let mut losses = Vec::new();
        let result = recover::<()>(
            Err(CodecError::malformed("synthetic point failure")),
            &mut losses,
            Cause::Unreadable,
            DesignRecord::entity(STREAM, 42_u64).at(100),
            "Sketch point record 42 version 11 in Design/BulkStream.dat",
        );
        assert!(matches!(result, Ok(None)));
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:?}");
        };
        assert_eq!(loss.code, record_unreadable_kind());
        assert_eq!(loss.severity, Severity::Error);
        assert!(loss.message.starts_with(&format!(
            "record f3d:{STREAM}:design-entity#42 stream=\"{STREAM}\" offset=100 given up: Sketch point record 42 version 11 in Design/BulkStream.dat remains in the source archive because its decoding failed: "
        )), "{}", loss.message);
        assert!(loss.message.contains("synthetic point failure"));
        assert!(loss.message.ends_with("; dropped=[]"));
        assert_eq!(loss.provenance.as_ref().map(|at| at.offset), Some(100));
    }

    #[test]
    fn an_unimplemented_form_gives_up_as_undecoded() {
        let mut losses = Vec::new();
        let result = recover::<()>(
            Err(CodecError::NotImplemented(
                "synthetic record version".into(),
            )),
            &mut losses,
            Cause::Unreadable,
            DesignRecord::entity(STREAM, 42_u64),
            "Feature timeline record 42",
        );
        assert!(matches!(result, Ok(None)));
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:?}");
        };
        assert_eq!(loss.code, record_undecoded_kind());
        assert_eq!(loss.severity, Severity::Warning);
    }

    /// §3.3: a record whose frame the decoder holds is a part. The site
    /// charges nothing and hands the frame, its cause, and its text to the
    /// part helper.
    #[test]
    fn a_framed_record_hands_over_its_frame_alone() {
        let mut frames = Vec::new();
        let result = recover_frame::<()>(
            Err(CodecError::malformed("synthetic point failure")),
            &mut frames,
            Cause::Undecoded,
            RecordFrame::new(STREAM, 100, 160),
            "Sketch point record 42 version 11 in Design/BulkStream.dat",
        );
        assert!(matches!(result, Ok(None)));
        let [frame] = frames.as_slice() else {
            panic!("one given-up frame: {frames:?}");
        };
        assert_eq!(frame.span(), (STREAM, 100..160));
        let (cause, text) = frame.reason();
        assert_eq!(cause, Cause::Undecoded);
        assert!(text.contains("synthetic point failure"), "{text}");
    }

    #[test]
    fn two_frames_at_one_start_give_up_one_part_naming_both_causes() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        const DESIGN: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
        let archive =
            crate::test_support::body_map_fixture::f3d_with_breps_and_design(&[], &[0x5a; 64], &[]);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&archive, &arena, &policy).unwrap();
        let scan = crate::container::scan(&ctx, root).unwrap();
        let mut frames = Vec::new();
        RecordFrame::new(DESIGN, 8, 24).give_up(Cause::Undecoded, "first cause", &mut frames);
        RecordFrame::new(DESIGN, 8, 40).give_up(Cause::Unreadable, "second cause", &mut frames);
        let parts = super::give_up_frames(&ctx, &scan, frames).unwrap();
        let [part] = parts.as_slice() else {
            panic!("one part for one frame start: {}", parts.len());
        };
        let loss = part.loss();
        assert_eq!(loss.code, record_unreadable_kind());
        assert!(
            loss.message.starts_with(&format!(
                "part design-record stream=\"{DESIGN}\" offset=8 length=32 "
            )),
            "{}",
            loss.message
        );
        assert!(
            loss.message.contains("first cause") && loss.message.contains("second cause"),
            "{}",
            loss.message
        );
    }

    #[test]
    fn a_partial_record_charges_its_code_alone() {
        let mut losses = Vec::new();
        let result = recover_partial::<()>(
            Err(CodecError::malformed("synthetic geometry failure")),
            &mut losses,
            F3dLossCode::SketchCurveUndecoded,
            "Sketch curve record 41 in Design/BulkStream.dat",
        );
        assert!(matches!(result, Ok(None)));
        assert_eq!(
            crate::test_support::loss_codes(&losses),
            [F3dLossCode::SketchCurveUndecoded.kind()]
        );
    }

    #[test]
    fn record_recovery_keeps_io_errors_fatal() {
        let mut losses = Vec::new();
        let result = recover::<()>(
            Err(CodecError::Io(std::io::Error::other("read failed"))),
            &mut losses,
            Cause::Undecoded,
            DesignRecord::entity(STREAM, 42_u64),
            "Sketch point record 42",
        );
        assert!(matches!(result, Err(CodecError::Io(_))));
        assert!(losses.is_empty());
    }
}
