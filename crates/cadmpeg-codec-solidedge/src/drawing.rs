// SPDX-License-Identifier: Apache-2.0
//! Working sheets from the drawing sheet group.
use crate::layout::{
    sheet_dimension_pair as dim, sheet_long_dimension_prefix as long_dim,
    sheet_long_name_prefix as long_name, sheet_name_header as name, sheet_name_locator as locator,
    sheet_reference_end as end, sheet_short_dimension_prefix as short_dim,
    sheet_short_name_prefix as short_name, working_sheet_group_prefix as group,
    working_sheet_reference_prefix as refs,
};
use crate::loss::SolidEdgeLossCode as Loss;
use crate::psm::{Cluster, SpaceMap, TypeTable, SPACE_MAP_STREAM, TYPE_TABLE_STREAM};
use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::drawings::{
    Drawing, DrawingDefinition, DrawingId, DrawingSet, Placed, SetSheet, Sheet, SheetSize,
    View as DrawingView,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{PositiveLength, PositiveReal};
use cadmpeg_ir::units::FiniteVector;
use cadmpeg_ir::CadIr;

pub(crate) fn is_drawing<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
) -> Result<bool, CodecError> {
    let Some(entry) = snapshot.stream(TYPE_TABLE_STREAM) else {
        return Ok(false);
    };
    let bytes = snapshot.open(ctx, entry)?;
    Ok(TypeTable::parse(bytes.window()).is_some_and(|types| {
        (0..=u16::MAX).any(|form| types.class_name(form, 0) == Some("JSheets Object"))
    }))
}

pub(crate) fn project<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut streams = Vec::new();
    for path in [
        SPACE_MAP_STREAM,
        TYPE_TABLE_STREAM,
        crate::settings::CLUSTER_STREAM,
    ] {
        let Some(entry) = snapshot.stream(path) else {
            losses.push(Loss::DrawingSheetPrefixUnread.note(format!("missing {path}")));
            return Ok(());
        };
        streams.push(snapshot.open(ctx, entry)?);
    }
    let (Some(map), Some(types)) = (
        SpaceMap::parse(streams[0].window()),
        TypeTable::parse(streams[1].window()),
    ) else {
        losses.push(Loss::DrawingSheetPrefixUnread.note("PSM map or type table is unread"));
        return Ok(());
    };
    let Some(cluster) = Cluster::parse(streams[2].window(), &map) else {
        losses.push(Loss::DrawingSheetPrefixUnread.note("PSM cluster is unread"));
        return Ok(());
    };
    transfer(&cluster, &types, ir, losses);
    Ok(())
}

fn id(object: u32) -> DrawingId {
    DrawingId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "drawing", "record"),
        object,
    )
}

fn transfer(cluster: &Cluster<'_>, types: &TypeTable, ir: &mut CadIr, losses: &mut Vec<LossNote>) {
    let mut counts = std::collections::BTreeMap::new();
    for object in cluster.objects() {
        *counts
            .entry(
                types
                    .class_name(object.form, object.flags)
                    .unwrap_or("unknown"),
            )
            .or_insert(0usize) += 1;
    }
    losses.push(Loss::DrawingContentUnread.note(format!(
        "drawing content is unread; counts by class: {counts:?}"
    )));
    let mut set = DrawingSet::default();
    let mut seen = std::collections::BTreeSet::new();
    let mut found = false;
    for object in cluster
        .objects()
        .filter(|o| types.class_name(o.form, o.flags) == Some("CLSID_JSheetGroup"))
    {
        found = true;
        let Some(count) =
            View::u32_le_at(object.bytes, group::COUNT).and_then(|n| usize::try_from(n).ok())
        else {
            losses.push(Loss::DrawingSheetPrefixUnread.note("sheet group count is unread"));
            continue;
        };
        let Some(room) = object.bytes.len().checked_sub(group::LEN).map(|n| n / 4) else {
            losses
                .push(Loss::DrawingSheetReferenceUnresolved.note("sheet group list is truncated"));
            continue;
        };
        if count > room {
            losses
                .push(Loss::DrawingSheetReferenceUnresolved.note("sheet group list is truncated"));
        }
        for index in 0..count.min(room) {
            let Some(target) = View::u32_le_at(object.bytes, group::LEN + index * 4)
                .and_then(|n| cluster.object(n))
                .filter(|o| types.class_name(o.form, o.flags) == Some("JSheet Object"))
            else {
                losses.push(
                    Loss::DrawingSheetReferenceUnresolved
                        .note("sheet group target is absent or has another class"),
                );
                continue;
            };
            if !seen.insert(target.id) {
                continue;
            }
            let (name, size) = sheet(target.bytes, losses);
            let mut drawing = Drawing::new(
                id(target.id),
                DrawingDefinition::Sheet(Sheet {
                    size,
                    ..Sheet::default()
                }),
            );
            drawing.name = name;
            set.sheets.push(SetSheet {
                sheet: drawing.id.clone(),
                number: cadmpeg_core::text::NonBlankString::new((index + 1).to_string()),
            });
            ir.model.drawings.push(drawing);
        }
    }
    if !found {
        losses.push(Loss::DrawingSheetReferenceUnresolved.note("working sheet group is absent"));
    }
    views(cluster, types, &set, ir, losses);
    ir.model
        .drawings
        .push(Drawing::new(id(0), DrawingDefinition::Set(set)));
}

use crate::layout::{
    drawing_view_623_prefix as fixed_view, drawing_view_detail_prefix as detail_view,
    drawing_view_section_prefix as section_view,
};

fn shifted_view(body: &[u8]) -> Option<[usize; 6]> {
    for (kind, related, count, label, text_count, diagonal, x, y, scale) in [
        (
            detail_view::KIND_VALUE,
            detail_view::RELATED_KIND_VALUE,
            detail_view::LABEL_BYTES_VALUE,
            detail_view::LABEL_VALUE.as_slice(),
            detail_view::SCALE_TEXT_BYTES,
            [
                detail_view::DIAGONAL_X,
                detail_view::DIAGONAL_Y,
                detail_view::DIAGONAL_Z,
            ],
            detail_view::X,
            detail_view::Y,
            detail_view::SCALE,
        ),
        (
            section_view::KIND_VALUE,
            section_view::RELATED_KIND_VALUE,
            section_view::LABEL_BYTES_VALUE,
            section_view::LABEL_VALUE.as_slice(),
            section_view::SCALE_TEXT_BYTES,
            [
                section_view::DIAGONAL_X,
                section_view::DIAGONAL_Y,
                section_view::DIAGONAL_Z,
            ],
            section_view::X,
            section_view::Y,
            section_view::SCALE,
        ),
    ] {
        if body.get(detail_view::KIND).copied() == Some(kind)
            && View::u32_le_at(body, detail_view::RELATED_KIND) == Some(related)
            && View::u32_le_at(body, detail_view::LABEL_BYTES) == Some(count)
            && body.get(detail_view::LABEL..text_count) == Some(label)
            && View::u32_le_at(body, text_count) == Some(detail_view::SCALE_TEXT_BYTES_VALUE)
            && diagonal
                .into_iter()
                .all(|at| View::f64_le_at(body, at) == Some(1.0))
        {
            return Some([diagonal[0], diagonal[1], diagonal[2], x, y, scale]);
        }
    }
    None
}

fn views(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    set: &DrawingSet,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    for object in cluster
        .objects()
        .filter(|o| types.class_name(o.form, o.flags) == Some("CLSID_JDrawingView3d"))
    {
        for code in [
            Loss::DrawingViewDirectionUnread,
            Loss::DrawingViewXDirectionUnread,
            Loss::DrawingViewDerivationUnread,
            Loss::DrawingViewProjectionUnread,
            Loss::DrawingViewModelUnread,
        ] {
            losses.push(code.note(format!("view {} field is unread", object.id)));
        }
        let body = &object.bytes[crate::layout::object_frame::LEN..];
        let mut view = DrawingView::default();
        let mut position = None;
        let unshifted = [
            fixed_view::DIAGONAL_X,
            fixed_view::DIAGONAL_Y,
            fixed_view::DIAGONAL_Z,
        ]
        .into_iter()
        .all(|at| View::f64_le_at(body, at) == Some(1.0));
        let offsets = if unshifted {
            Some([
                fixed_view::DIAGONAL_X,
                fixed_view::DIAGONAL_Y,
                fixed_view::DIAGONAL_Z,
                fixed_view::X,
                fixed_view::Y,
                fixed_view::SCALE,
            ])
        } else {
            shifted_view(body)
        };
        if let Some([_, _, _, x, y, scale]) = offsets {
            losses.push(
                Loss::DrawingViewPrefixAssumed
                    .note("identity diagonal selects the view numeric prefix"),
            );
            view.scale = View::f64_le_at(body, scale).and_then(PositiveReal::new);
            position = View::f64_le_at(body, x)
                .zip(View::f64_le_at(body, y))
                .and_then(|(x, y)| FiniteVector::new([x * 1000.0, y * 1000.0]));
            if view.scale.is_none() {
                losses.push(Loss::DrawingViewScaleUnread.note("view scale is invalid"));
            }
            if position.is_none() {
                losses.push(Loss::DrawingViewPositionUnread.note("view position is invalid"));
            }
        } else {
            losses.push(Loss::DrawingViewFormUnread.note("view prefix selector is unread"));
        }
        let drawing = id(object.id);
        if let [owner] = set.sheets.as_slice() {
            if let Some(sheet) = ir.model.drawings.iter_mut().find_map(|record| {
                if record.id == owner.sheet {
                    if let DrawingDefinition::Sheet(sheet) = &mut record.definition {
                        return Some(sheet);
                    }
                }
                None
            }) {
                sheet.items.push(Placed {
                    drawing: drawing.clone(),
                    position,
                    rotation: None,
                });
            }
        } else {
            losses.push(Loss::DrawingViewOwnerUnread.note("view sheet reference is unread"));
        }
        ir.model.drawings.push(Drawing::new(
            drawing,
            DrawingDefinition::View(Box::new(view)),
        ));
    }
}

fn sheet(bytes: &[u8], losses: &mut Vec<LossNote>) -> (Option<String>, Option<SheetSize>) {
    let prefix = || {
        let mut e = refs::FIRST_REFERENCE;
        while View::u32_le_at(bytes, e)? != 0 {
            e = e.checked_add(4)?;
        }
        let skip = match View::u32_le_at(bytes, e.checked_add(end::FORM)?)? {
            0 => short_dim::HEIGHT,
            1 => long_dim::HEIGHT,
            _ => return None,
        };
        e.checked_add(skip)
    };
    let Some(d) = prefix() else {
        losses.push(
            Loss::DrawingSheetPrefixUnread.note("sheet references or dimension selector is unread"),
        );
        return (None, None);
    };
    losses
        .push(Loss::DrawingSheetFramingAssumed.note("selectors delimit the opaque sheet prefixes"));
    let size = (|| {
        Some(SheetSize {
            width: PositiveLength::new(
                View::f64_le_at(bytes, d.checked_add(dim::WIDTH)?)? * 1000.0,
            )?,
            height: PositiveLength::new(
                View::f64_le_at(bytes, d.checked_add(dim::HEIGHT)?)? * 1000.0,
            )?,
        })
    })();
    if size.is_none() {
        losses.push(
            Loss::DrawingSheetDimensionsUnread.note("sheet dimensions are unread or invalid"),
        );
    }
    let text = (|| {
        let skip = match *bytes.get(d.checked_add(locator::EXTENSION)?)? {
            0 => short_name::NAME_COUNT,
            1 => long_name::NAME_COUNT,
            _ => return None,
        };
        let n = d.checked_add(skip)?;
        let count =
            usize::try_from(View::u32_le_at(bytes, n.checked_add(name::CODE_UNITS)?)?).ok()?;
        let start = n.checked_add(name::LEN)?;
        let raw = bytes.get(start..start.checked_add(count.checked_mul(2)?)?)?;
        let units: Vec<_> = (0..count)
            .map(|i| View::u16_le_at(raw, i * 2))
            .collect::<Option<Vec<_>>>()?;
        String::from_utf16(&units)
            .ok()
            .map(|s| s.trim_end_matches('\0').to_owned())
    })();
    if text.is_none() {
        losses.push(Loss::DrawingSheetNameUnread.note("sheet name is unread"));
    }
    (text, size)
}

#[cfg(test)]
mod tests;
