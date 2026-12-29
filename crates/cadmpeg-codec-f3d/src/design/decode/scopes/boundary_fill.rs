// SPDX-License-Identifier: Apache-2.0

use super::shared_frames::{registered_reference, LocalReference};
use crate::design::decode::meta::StreamTypes;
use crate::layout::boundary_fill_scope_prefix_plain as plain;
use cadmpeg_core::decode::{BoundedCount, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::skip_empty_prologue;
use cadmpeg_f3d_native::records::feature::boundary_fill::{
    DesignBoundaryFill, DesignBoundaryFillOperands, DesignBoundaryFillRemoval,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use std::num::NonZeroU32;

const CELL_TYPE_GUID: &str = "233D4E1B-1C2F-4622-96A0-0027622078CB";
const SETTINGS_TYPE_GUID: &str = "5AC5B5CD-44C7-45B7-9CDC-F79B215A825D";

pub(super) fn decode(
    ctx: &DecodeContext<'_>,
    stream: View<'_>,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
) -> Result<Option<DesignBoundaryFill>, CodecError> {
    let bounds = usize::try_from(scope.byte_offset())
        .ok()
        .zip(usize::try_from(scope.reference_count_offset()).ok());
    let Some(prefix) = bounds.and_then(|(start, end)| stream.child(start, end)) else {
        return Ok(None);
    };
    decode_prefix(ctx, prefix, types)
}

fn decode_prefix(
    ctx: &DecodeContext<'_>,
    prefix: View<'_>,
    types: &StreamTypes<'_>,
) -> Result<Option<DesignBoundaryFill>, CodecError> {
    let Some((operation_word, lists)) = operation_prefix(prefix) else {
        return Ok(None);
    };
    let standard = read_operands(lists, false, types);
    let removal = read_operands(lists, true, types);
    let operands = match (standard, removal) {
        (Some(operands), None) | (None, Some(operands)) => Some(operands.retain(ctx, types)?),
        _ => None,
    };
    Ok(Some(DesignBoundaryFill {
        operation_word,
        operands,
    }))
}

fn operation_prefix(mut prefix: View<'_>) -> Option<(u32, View<'_>)> {
    prefix.take(plain::ZERO_RUN_9)?;
    skip_empty_prologue(&mut prefix)?;
    Some((prefix.u32_le()?, prefix))
}

struct ReferenceList<'a> {
    count: BoundedCount,
    references: View<'a>,
}

impl<'a> ReferenceList<'a> {
    fn read(
        view: &mut View<'a>,
        types: &StreamTypes<'_>,
        admits: impl Fn(LocalReference) -> bool,
    ) -> Option<Self> {
        let count = u64::from(view.u32_le()?);
        let count = view.counted(count, 1)?;
        let start = view.position();
        for _ in 0..count.get() {
            if !admits(registered_reference(view, types)?) {
                return None;
            }
        }
        Some(Self {
            count,
            references: view.child(start, view.position())?,
        })
    }

    fn retain(
        self,
        ctx: &DecodeContext<'_>,
        types: &StreamTypes<'_>,
    ) -> Result<Vec<LocalReference>, CodecError> {
        let mut references = self.references;
        let mut out = ctx.alloc_filled_bounded(self.count, None, "BoundaryFill references")?;
        for entry in &mut out {
            *entry = registered_reference(&mut references, types).ok_or_else(|| {
                CodecError::Malformed("invalid validated BoundaryFill reference".into())
            })?;
        }
        Ok(out)
    }
}

struct Operands<'a> {
    body_groups: ReferenceList<'a>,
    plane_tools: ReferenceList<'a>,
    settings: NonZeroU32,
    cells: ReferenceList<'a>,
    removal: Option<([ReferenceList<'a>; 2], bool)>,
    suffix: View<'a>,
}

impl Operands<'_> {
    fn retain(
        self,
        ctx: &DecodeContext<'_>,
        types: &StreamTypes<'_>,
    ) -> Result<DesignBoundaryFillOperands, CodecError> {
        let removal = match self.removal {
            Some(([first, second], remove_tools)) => Some(DesignBoundaryFillRemoval {
                references: [first.retain(ctx, types)?, second.retain(ctx, types)?],
                remove_tools,
            }),
            None => None,
        };
        let mut suffix = ctx.alloc_filled(self.suffix.remaining(), 0, "BoundaryFill suffix")?;
        suffix.copy_from_slice(self.suffix.unread());
        Ok(DesignBoundaryFillOperands {
            body_groups: self.body_groups.retain(ctx, types)?,
            plane_tools: self.plane_tools.retain(ctx, types)?,
            settings: self.settings,
            cells: self.cells.retain(ctx, types)?,
            removal,
            suffix: cadmpeg_ir::native::bytes::NativeBytes::new(suffix),
        })
    }
}

fn read_operands<'a>(
    mut view: View<'a>,
    has_removal: bool,
    types: &StreamTypes<'_>,
) -> Option<Operands<'a>> {
    let has_type = |index: NonZeroU32, guid: &str| {
        types
            .get(u64::from(index.get()))
            .is_some_and(|(registered, version)| {
                version == 0 && registered.eq_ignore_ascii_case(guid)
            })
    };
    let removal = if has_removal {
        let first = ReferenceList::read(&mut view, types, |_| true)?;
        let second = ReferenceList::read(&mut view, types, |_| true)?;
        let remove_tools = match view.u8()? {
            0 => false,
            1 => true,
            _ => return None,
        };
        Some(([first, second], remove_tools))
    } else {
        None
    };
    let body_groups = ReferenceList::read(&mut view, types, |_| true)?;
    let plane_tools = ReferenceList::read(&mut view, types, |_| true)?;
    let settings = registered_reference(&mut view, types)??;
    if !has_type(settings, SETTINGS_TYPE_GUID) {
        return None;
    }
    let cells = ReferenceList::read(&mut view, types, |index| {
        index.is_none_or(|index| has_type(index, CELL_TYPE_GUID))
    })?;
    Some(Operands {
        body_groups,
        plane_tools,
        settings,
        cells,
        removal,
        suffix: view,
    })
}

#[cfg(test)]
mod tests {
    use super::{decode_prefix, CELL_TYPE_GUID, SETTINGS_TYPE_GUID};
    use crate::design::decode::meta::StreamTypes;
    use cadmpeg_core::decode::test_support::with_decode_context;
    use cadmpeg_core::decode::{DecodePolicy, View};

    const GROUP: &str = "00000000-0000-0000-0000-000000000001";

    /// A prefix with property flag zero whose references have the inline-typed
    /// form where `typed`. Entry 0 of a list is a null reference.
    fn prefix(typed: bool, removal: bool) -> Vec<u8> {
        let reference = |out: &mut Vec<u8>, target: u64, guid: &str| {
            if target == 0 {
                out.push(0);
                return;
            }
            out.push(1);
            out.extend(target.to_le_bytes());
            if typed {
                out.extend(36_u32.to_le_bytes());
                out.extend(guid.as_bytes());
            }
            out.extend([0; 2]);
        };
        let list = |out: &mut Vec<u8>, targets: &[u64], guid: &str| {
            out.extend(u32::try_from(targets.len()).unwrap().to_le_bytes());
            for target in targets {
                reference(out, *target, guid);
            }
        };
        let mut out = vec![0; 21];
        out.extend(4_u32.to_le_bytes());
        if removal {
            list(&mut out, &[5, 0], GROUP);
            list(&mut out, &[6], GROUP);
            out.push(1);
        }
        list(&mut out, &[7, 0], GROUP);
        list(&mut out, &[8], GROUP);
        reference(&mut out, 9, SETTINGS_TYPE_GUID);
        list(&mut out, &[0, 10], CELL_TYPE_GUID);
        out
    }

    #[test]
    fn typed_references_read_as_plain_ones_in_every_operand_list() {
        let types = [(9, (SETTINGS_TYPE_GUID, 0)), (10, (CELL_TYPE_GUID, 0))];
        let types = types.into_iter().collect::<StreamTypes<'_>>();
        for removal in [false, true] {
            let [plain, typed] = [false, true].map(|typed| {
                let bytes = prefix(typed, removal);
                with_decode_context(&bytes, &DecodePolicy::default(), |ctx| {
                    decode_prefix(ctx, View::over_retained(&bytes), &types)
                })
                .unwrap()
                .expect("a prefix")
            });
            let operands = plain.operands.as_ref().expect("operand lists");
            assert_eq!(operands.removal.is_some(), removal);
            let targets = |list: &[Option<std::num::NonZeroU32>]| {
                list.iter()
                    .map(|target| target.map_or(0, std::num::NonZeroU32::get))
                    .collect::<Vec<_>>()
            };
            assert_eq!(targets(&operands.body_groups), [7, 0]);
            assert_eq!(targets(&operands.plane_tools), [8]);
            assert_eq!(targets(&operands.cells), [0, 10]);
            assert_eq!(typed, plain);
        }
    }
}
