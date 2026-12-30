#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{seek_source_list, Cursor, MeshOperationFraming, MeshOperationRecords, SourceRecord};
use crate::layout::mesh_operation_scope_prefix as prefix;
use crate::layout::mesh_separate_common_envelope as envelope;
use crate::layout::mesh_separate_scope_tail as tail;
use cadmpeg_core::decode::{bounded_len, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::zeros_in;
use cadmpeg_f3d_native::bytes::{take_reference, Reference};
use cadmpeg_f3d_native::records::feature::mesh_operation::{
    DesignMeshOperation, DesignMeshSettings,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SlotValue<'a> {
    Null,
    Present {
        target: u32,
        inline_type: Option<&'a str>,
        registration: Result<usize, MeshOperationFraming>,
    },
    Invalid(MeshOperationFraming),
    Unread(MeshOperationFraming),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Slot<'a> {
    pub(crate) offset: usize,
    pub(crate) raw: &'a [u8],
    pub(crate) value: SlotValue<'a>,
}

impl Slot<'_> {
    pub(crate) fn target(self) -> Option<u32> {
        match self.value {
            SlotValue::Present { target, .. } => Some(target),
            _ => None,
        }
    }

    pub(crate) fn admitted(self) -> Option<u32> {
        match self.value {
            SlotValue::Present {
                target,
                registration: Ok(_),
                ..
            } => Some(target),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Run<'a> {
    pub(crate) declared: Option<u32>,
    pub(crate) slots: Vec<Slot<'a>>,
    pub(crate) unread: Option<(usize, usize, u32)>,
    pub(crate) framing: Option<MeshOperationFraming>,
}

#[derive(Debug)]
pub(crate) struct SeparateScope<'a> {
    pub(crate) frame: View<'a>,
    pub(crate) flag: Option<u8>,
    pub(crate) prefix_word: Option<u32>,
    pub(crate) outputs: Run<'a>,
    pub(crate) settings: &'a [u8],
    pub(crate) source: Option<Slot<'a>>,
    pub(crate) separator: Option<u8>,
    pub(crate) envelope: &'a [u8],
    pub(crate) common: Run<'a>,
    pub(crate) framing: Option<MeshOperationFraming>,
}

impl SeparateScope<'_> {
    pub(crate) fn operation(&self) -> Option<(u32, DesignMeshOperation)> {
        let source = self.source?.admitted()?;
        let null = |at: usize| self.settings.get(at) == Some(&0);
        if self.framing.is_some()
            || self.separator != Some(0)
            || !null(tail::OUTPUT_GEOMETRY)
            || !null(tail::INPUT_GEOMETRY)
            || View::u32_le_at(self.settings, tail::ZERO) != Some(0)
        {
            return None;
        }
        let operation = DesignMeshOperation {
            prefix_word: self.prefix_word,
            input_geometry: None,
            output_geometry: None,
            settings: DesignMeshSettings::Separate {
                multiple_bodies: *self.settings.get(tail::MULTIPLE_BODIES)?,
                keep_body: *self.settings.get(tail::KEEP_BODY)?,
                separation: View::u32_le_at(self.settings, tail::SEPARATION)?,
            },
            deviations: Vec::new(),
        };
        Some((source, operation))
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SourceDetails<'a> {
    pub(crate) frame: View<'a>,
    pub(crate) run: Run<'a>,
    pub(crate) references: Vec<Slot<'a>>,
    pub(crate) words: Vec<u32>,
    pub(crate) identifiers: Vec<&'a [u8]>,
    pub(crate) role: Option<u64>,
    pub(crate) framing: Option<MeshOperationFraming>,
}

pub(crate) struct SeparateSource<'a> {
    pub(crate) group: SourceDetails<'a>,
    pub(crate) members: Vec<Option<Result<SourceDetails<'a>, MeshOperationFraming>>>,
}

#[derive(Clone, Copy)]
enum Role {
    Source(SourceRecord),
    Any,
}

impl MeshOperationRecords<'_> {
    fn separate_registration(
        &self,
        target: u32,
        inline: Option<&str>,
        role: Role,
    ) -> Result<usize, MeshOperationFraming> {
        let error = MeshOperationFraming("Separate reference registration");
        let ordinal = self
            .registrations
            .get(&u64::from(target))
            .copied()
            .flatten()
            .ok_or(error)?;
        let row = &self.meta.types[ordinal];
        let base = row.base_type_guid.value().ok_or(error)?;
        if inline.is_some_and(|guid| !guid.eq_ignore_ascii_case(row.type_guid.as_str())) {
            return Err(MeshOperationFraming("Separate inline reference type"));
        }
        let field = "Separate reference target";
        match role {
            Role::Source(source) => self.source_record(target, field, source)?,
            Role::Any => self.record(
                target,
                field,
                row.type_guid.as_str(),
                base.as_str(),
                row.module.as_str(),
                Some(row.version),
            )?,
        };
        Ok(ordinal)
    }
}

impl<'a> Cursor<'a> {
    fn slot(&mut self, records: &MeshOperationRecords<'_>, role: Role) -> (Slot<'a>, bool) {
        const AFTER_TARGET: usize = 1 + std::mem::size_of::<u64>();
        const TYPED_ENVELOPE: usize = cadmpeg_f3d_native::bytes::TYPED_LOCAL_REFERENCE_LEN - 2;
        const TYPE_END: usize = AFTER_TARGET + std::mem::size_of::<u32>();
        let offset = self.view.position();
        let Some(start) = offset.checked_sub(self.view.start()) else {
            return (
                Slot {
                    offset,
                    raw: &[],
                    value: SlotValue::Invalid(MeshOperationFraming("Separate reference extent")),
                },
                false,
            );
        };
        let mut end = start;
        let Some(reference) = take_reference(self.view.window(), &mut end) else {
            let raw = self.view.window().get(start..).unwrap_or(&[]);
            let typed = View::u32_le_at(raw, AFTER_TARGET) == Some(36);
            let envelope = if typed { TYPED_ENVELOPE } else { AFTER_TARGET };
            let type_prefix = raw.get(AFTER_TARGET..).unwrap_or(&[]);
            let partial_type = !type_prefix.is_empty()
                && type_prefix.len() < std::mem::size_of::<u32>()
                && 36u32.to_le_bytes().starts_with(type_prefix);
            let invalid_type = typed
                && raw.get(TYPE_END..envelope).is_some_and(|guid| {
                    !std::str::from_utf8(guid).is_ok_and(cadmpeg_core::text::is_guid_hyphenated)
                });
            let invalid = raw.first().is_some_and(|byte| *byte > 1)
                || invalid_type
                || (!partial_type
                    && (raw.get(envelope).is_some_and(|byte| *byte != 0)
                        || (raw.get(envelope) == Some(&0)
                            && envelope
                                .checked_add(1)
                                .and_then(|at| raw.get(at))
                                .is_some_and(|byte| *byte != 0))));
            let value = if invalid {
                SlotValue::Invalid(MeshOperationFraming("Separate rejected reference envelope"))
            } else {
                SlotValue::Unread(MeshOperationFraming(
                    "Separate truncated reference envelope",
                ))
            };
            return (Slot { offset, raw, value }, false);
        };
        let raw = self.view.window().get(start..end).unwrap_or(&[]);
        if self
            .view
            .start()
            .checked_add(end)
            .and_then(|next| self.view.seek(next))
            .is_none()
        {
            return (
                Slot {
                    offset,
                    raw,
                    value: SlotValue::Invalid(MeshOperationFraming("Separate reference extent")),
                },
                false,
            );
        }
        let value = match reference {
            Reference::Null => SlotValue::Null,
            Reference::Local {
                target,
                inline_type_guid,
            } => match u32::try_from(target).ok().filter(|target| *target != 0) {
                Some(target) => SlotValue::Present {
                    target,
                    inline_type: inline_type_guid,
                    registration: records.separate_registration(target, inline_type_guid, role),
                },
                None => SlotValue::Invalid(MeshOperationFraming("Separate local target range")),
            },
            _ => SlotValue::Invalid(MeshOperationFraming("Separate nonlocal reference")),
        };
        (Slot { offset, raw, value }, true)
    }

    fn run(
        &mut self,
        ctx: &DecodeContext<'_>,
        records: &MeshOperationRecords<'_>,
        role: Role,
    ) -> Result<Run<'a>, CodecError> {
        let mut run = Run::default();
        let declared = match self.u32("Separate reference count") {
            Ok(count) => count,
            Err(error) => {
                run.framing = Some(error);
                return Ok(run);
            }
        };
        run.declared = Some(declared);
        let complete = bounded_len(u64::from(declared), 1, self.view.remaining());
        let count = complete.unwrap_or(self.view.remaining());
        let Some(mut end) = self.view.position().checked_sub(self.view.start()) else {
            run.framing = Some(MeshOperationFraming("Separate reference run"));
            return Ok(run);
        };
        let mut attempts = 0_usize;
        while attempts < count {
            attempts = attempts
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("F3D Separate reference count overflow"))?;
            if take_reference(self.view.window(), &mut end).is_none() {
                break;
            }
        }
        ctx.charge_entities(
            cadmpeg_core::decode::u64_from_index(attempts),
            "F3D Separate reference slots",
        )?;
        let empty = Slot {
            offset: self.view.position(),
            raw: &[],
            value: SlotValue::Unread(MeshOperationFraming("Separate unread slot")),
        };
        run.slots = ctx.alloc_filled(attempts, empty, "F3D Separate reference slots")?;
        for ordinal in 0..attempts {
            let (slot, framed) = self.slot(records, role);
            run.slots[ordinal] = slot;
            if !framed {
                let kept = ordinal
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("F3D Separate slot count overflow"))?;
                run.slots.truncate(kept);
                let consumed = u32::try_from(ordinal).map_err(CodecError::malformed)?;
                let remaining = declared.checked_sub(consumed).ok_or_else(|| {
                    CodecError::malformed("F3D Separate unread reference count underflow")
                })?;
                run.unread = Some((ordinal, slot.offset, remaining));
                run.framing = Some(MeshOperationFraming("Separate reference run"));
                return Ok(run);
            }
        }
        if complete.is_none() {
            let ordinal = u32::try_from(count).map_err(CodecError::malformed)?;
            let remaining = declared.checked_sub(ordinal).ok_or_else(|| {
                CodecError::malformed("F3D Separate unread reference count underflow")
            })?;
            run.unread = Some((count, self.view.position(), remaining));
            run.framing = Some(MeshOperationFraming("Separate impossible reference count"));
        }
        Ok(run)
    }

    fn identifier(&mut self) -> Result<&'a [u8], MeshOperationFraming> {
        let count = self.u32("Separate identifier length")?;
        let count = bounded_len(u64::from(count), 2, self.view.remaining())
            .ok_or(MeshOperationFraming("Separate identifier extent"))?;
        let byte_len = count
            .checked_mul(2)
            .ok_or(MeshOperationFraming("Separate identifier extent"))?;
        let at = self
            .view
            .position()
            .checked_sub(self.view.start())
            .ok_or(MeshOperationFraming("Separate identifier extent"))?;
        let end = at
            .checked_add(byte_len)
            .ok_or(MeshOperationFraming("Separate identifier extent"))?;
        self.view
            .skip(byte_len)
            .ok_or(MeshOperationFraming("Separate identifier extent"))?;
        self.view
            .window()
            .get(at..end)
            .ok_or(MeshOperationFraming("Separate identifier extent"))
    }
}

impl<'a> MeshOperationRecords<'a> {
    pub(crate) fn separate_scope(
        &self,
        ctx: &DecodeContext<'_>,
        index: u32,
    ) -> Result<Result<SeparateScope<'a>, MeshOperationFraming>, CodecError> {
        self.decode_record(
            index,
            &super::RecordSpec {
                label: "Separate scope record",
                type_guid: "6B6FDE2E-D9B9-4866-9D07-3123C919B0D2",
                base_type_guid: "90B8D2C6-05BB-4D0F-89EF-83AAC46CA1FF",
                module: "Fusion",
                version: Some(2),
            },
            |frame| read_scope(ctx, self, frame).map(Ok),
        )
    }

    pub(crate) fn separate_source(
        &self,
        ctx: &DecodeContext<'_>,
        index: u32,
    ) -> Result<Result<SeparateSource<'a>, MeshOperationFraming>, CodecError> {
        let frame = match self.source_record(index, "Separate source group", SourceRecord::Group) {
            Ok(frame) => frame,
            Err(error) => return Ok(Err(error)),
        };
        let group = self.separate_details(ctx, frame, false)?;
        let mut members =
            ctx.alloc_filled(group.run.slots.len(), None, "F3D Separate member details")?;
        for (position, slot) in group.run.slots.iter().enumerate() {
            let Some(member) = slot.target() else {
                continue;
            };
            members[position] = Some(
                match self.source_record(member, "Separate source member", SourceRecord::Member) {
                    Ok(frame) => Ok(self.separate_details(ctx, frame, true)?),
                    Err(error) => Err(error),
                },
            );
        }
        Ok(Ok(SeparateSource { group, members }))
    }

    fn separate_details(
        &self,
        ctx: &DecodeContext<'_>,
        frame: View<'a>,
        member: bool,
    ) -> Result<SourceDetails<'a>, CodecError> {
        const SOURCE_LIST_START: usize = prefix::FLAG + 1;
        let mut details = SourceDetails {
            frame,
            run: Run::default(),
            references: Vec::new(),
            words: Vec::new(),
            identifiers: Vec::new(),
            role: None,
            framing: None,
        };
        let read = (|| -> Result<Result<(), MeshOperationFraming>, CodecError> {
            let mut cursor =
                match seek_source_list(frame, SOURCE_LIST_START, "Separate source prefix") {
                    Ok(cursor) => cursor,
                    Err(error) => return Ok(Err(error)),
                };
            if !member {
                details.run = cursor.run(ctx, self, Role::Source(SourceRecord::Member))?;
                if let Some(error) = details.run.framing {
                    return Ok(Err(error));
                }
            }
            Ok((|| {
                for role in if member {
                    &[Role::Source(SourceRecord::Body), Role::Any][..]
                } else {
                    &[Role::Any, Role::Any][..]
                } {
                    let (slot, framed) = cursor.slot(self, *role);
                    details.references.push(slot);
                    if !framed {
                        return Err(MeshOperationFraming("Separate source reference"));
                    }
                }
                details.words.push(cursor.u32("Separate source word")?);
                if member {
                    for _ in 0..2 {
                        details.identifiers.push(cursor.identifier()?);
                    }
                    for _ in 0..2 {
                        details.words.push(cursor.u32("Separate member word")?);
                    }
                } else {
                    let (slot, framed) = cursor.slot(self, Role::Any);
                    details.references.push(slot);
                    if !framed {
                        return Err(MeshOperationFraming("Separate auxiliary reference"));
                    }
                    details.role = Some(
                        cursor
                            .view
                            .u64_le()
                            .ok_or(MeshOperationFraming("Separate group role"))?,
                    );
                }
                Ok(())
            })())
        })()?;
        details.framing = read.err();
        Ok(details)
    }
}

fn read_scope<'a>(
    ctx: &DecodeContext<'_>,
    records: &MeshOperationRecords<'_>,
    frame: View<'a>,
) -> Result<SeparateScope<'a>, CodecError> {
    let mut parsed = SeparateScope {
        frame,
        flag: None,
        prefix_word: None,
        outputs: Run::default(),
        settings: &[],
        source: None,
        separator: None,
        envelope: &[],
        common: Run::default(),
        framing: None,
    };
    let mut cursor = Cursor::new(frame);
    let read = (|| -> Result<Result<(), MeshOperationFraming>, CodecError> {
        const COMMON_GUID_LEN: usize = envelope::ZEROS - envelope::GUID_UTF16;
        const COMMON_TAIL_LEN: usize = envelope::LEN - envelope::ZEROS;
        if !zeros_in(frame.window(), prefix::ZERO_RUN_9..prefix::FLAG) {
            return Ok(Err(MeshOperationFraming("Separate scope prefix")));
        }
        if frame
            .start()
            .checked_add(prefix::FLAG)
            .and_then(|at| cursor.view.seek(at))
            .is_none()
        {
            return Ok(Err(MeshOperationFraming("Separate scope prefix")));
        }
        let head = (|| {
            let flag = cursor.u8("Separate flag")?;
            parsed.flag = Some(flag);
            match flag {
                0 => (),
                1 => parsed.prefix_word = Some(cursor.u32("Separate prefix word")?),
                _ => return Err(MeshOperationFraming("Separate flag")),
            }
            Ok(())
        })();
        if let Err(error) = head {
            return Ok(Err(error));
        }
        parsed.outputs = cursor.run(ctx, records, Role::Source(SourceRecord::Body))?;
        if let Some(error) = parsed.outputs.framing {
            return Ok(Err(error));
        }
        let tail = (|| {
            let at = cursor
                .view
                .position()
                .checked_sub(frame.start())
                .ok_or(MeshOperationFraming("Separate settings"))?;
            let count = cursor.view.remaining().min(tail::SOURCE_GROUP);
            let settings_end = at
                .checked_add(count)
                .ok_or(MeshOperationFraming("Separate settings"))?;
            parsed.settings = frame
                .window()
                .get(at..settings_end)
                .ok_or(MeshOperationFraming("Separate settings"))?;
            cursor
                .view
                .skip(tail::SOURCE_GROUP)
                .ok_or(MeshOperationFraming("Separate settings"))?;
            let (slot, framed) = cursor.slot(records, Role::Source(SourceRecord::Group));
            parsed.source = Some(slot);
            if !framed {
                return Err(MeshOperationFraming("Separate source group reference"));
            }
            parsed.separator = Some(cursor.u8("Separate source separator")?);
            let start = cursor
                .view
                .position()
                .checked_sub(frame.start())
                .ok_or(MeshOperationFraming("Separate common envelope"))?;
            parsed.envelope = frame.window().get(start..).unwrap_or(&[]);
            let guid = cursor.identifier()?;
            if guid.len() != COMMON_GUID_LEN {
                return Err(MeshOperationFraming("Separate common GUID extent"));
            }
            cursor
                .view
                .skip(COMMON_TAIL_LEN)
                .ok_or(MeshOperationFraming("Separate common envelope"))?;
            let end = cursor
                .view
                .position()
                .checked_sub(frame.start())
                .ok_or(MeshOperationFraming("Separate common envelope"))?;
            parsed.envelope = frame
                .window()
                .get(start..end)
                .ok_or(MeshOperationFraming("Separate common envelope"))?;
            Ok(())
        })();
        if let Err(error) = tail {
            return Ok(Err(error));
        }
        parsed.common = cursor.run(ctx, records, Role::Any)?;
        Ok(match parsed.common.framing {
            Some(error) => Err(error),
            None => Ok(()),
        })
    })()?;
    parsed.framing = read.err();
    Ok(parsed)
}

#[cfg(test)]
mod tests;
