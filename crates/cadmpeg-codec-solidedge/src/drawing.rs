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
use cadmpeg_core::decode::{bounded_len, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::drawings::{
    Drawing, DrawingDefinition, DrawingId, DrawingSet, Placed, SetSheet, Sheet, SheetSize,
    View as DrawingView, ViewDerivation,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, PositiveLength, PositiveReal};
use cadmpeg_ir::units::{FiniteVector, NonzeroVector};
use cadmpeg_ir::CadIr;

pub(crate) fn is_drawing<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
) -> Result<bool, CodecError> {
    let Some(entry) = snapshot.stream(TYPE_TABLE_STREAM) else {
        return Ok(false);
    };
    let bytes = match snapshot.open(ctx, entry) {
        Ok(bytes) => bytes,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => return Ok(false),
    };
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
        match snapshot.open(ctx, entry) {
            Ok(stream) => streams.push(stream),
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => {
                losses.push(
                    Loss::DrawingSheetPrefixUnread
                        .note(format!("the {path} stream could not be read: {error}")),
                );
                return Ok(());
            }
        }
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
        "remaining drawing content is unread; counts by class: {counts:?}"
    )));
    let mut set = DrawingSet::default();
    let mut seen = std::collections::BTreeSet::new();
    let mut found = false;
    let mut owners = std::collections::BTreeMap::<u32, Vec<DrawingId>>::new();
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
            for reference in sheet_references(target.bytes) {
                owners.entry(reference).or_default().push(id(target.id));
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
    let curves = views(cluster, types, &owners, ir, losses);
    dimensions(cluster, types, &owners, &curves, ir, losses);
    ir.model
        .drawings
        .push(Drawing::new(id(0), DrawingDefinition::Set(set)));
}

use crate::layout::{
    drawing_view_header as header, drawing_view_numeric as numeric,
    drawing_view_orientation as orientation,
};

fn view_prefix(body: &[u8]) -> Option<[usize; 6]> {
    let label_count = View::u32_le_at(body, header::LABEL_BYTES)?;
    if label_count % 2 != 0 {
        return None;
    }
    let label_bytes = bounded_len(u64::from(label_count), 1, body.get(header::LEN..)?.len())?;
    let scale_count_at = header::LEN.checked_add(label_bytes)?;
    let scale_count = View::u32_le_at(body, scale_count_at)?;
    if scale_count % 2 != 0 {
        return None;
    }
    let scale_start = scale_count_at.checked_add(4)?;
    let scale_bytes = bounded_len(u64::from(scale_count), 1, body.get(scale_start..)?.len())?;
    let base = scale_start.checked_add(scale_bytes)?.checked_add(4)?;
    let prefix = body.get(base..base.checked_add(numeric::LEN)?)?;
    if ![
        numeric::DIAGONAL_X,
        numeric::DIAGONAL_Y,
        numeric::DIAGONAL_Z,
    ]
    .into_iter()
    .all(|at| View::f64_le_at(prefix, at) == Some(1.0))
    {
        return None;
    }
    Some([
        base.checked_add(numeric::DIAGONAL_X)?,
        base.checked_add(numeric::DIAGONAL_Y)?,
        base.checked_add(numeric::DIAGONAL_Z)?,
        base.checked_add(numeric::X)?,
        base.checked_add(numeric::Y)?,
        base.checked_add(numeric::SCALE)?,
    ])
}

fn view_rotation(body: &[u8], x_offset: usize) -> Option<Angle> {
    let base = x_offset.checked_sub(numeric::X)?;
    if base != orientation::NUMERIC_BASE {
        return None;
    }
    View::f64_le_at(body, orientation::ROTATION).and_then(Angle::new)
}

fn view_derivation(body: &[u8]) -> Option<ViewDerivation> {
    match (
        body.get(header::KIND).copied()?,
        View::u32_le_at(body, header::RELATED_KIND)?,
    ) {
        (5, 7) => Some(ViewDerivation::Detail {
            of: None,
            mark: None,
            center: None,
            radius: None,
        }),
        (4, 6) => Some(ViewDerivation::Section {
            of: None,
            mark: None,
            origin: None,
            normal: None,
        }),
        _ => None,
    }
}

fn table_orientation(body: &[u8]) -> Option<(NonzeroVector<3>, NonzeroVector<3>)> {
    let read = |offsets: [usize; 3]| {
        Some([
            View::f64_le_at(body, offsets[0])?,
            View::f64_le_at(body, offsets[1])?,
            View::f64_le_at(body, offsets[2])?,
        ])
    };
    let direction = read([ct::DIRECTION_X, ct::DIRECTION_Y, ct::DIRECTION_Z])?;
    let x = read([ct::X_DIRECTION_X, ct::X_DIRECTION_Y, ct::X_DIRECTION_Z])?;
    let unit = |v: [f64; 3]| {
        v.iter().all(|n| n.is_finite())
            && (v.iter().map(|n| n * n).sum::<f64>().sqrt() - 1.0).abs() <= UNIT_LENGTH_TOLERANCE
    };
    if !unit(direction)
        || !unit(x)
        || direction
            .iter()
            .zip(x)
            .map(|(a, b)| a * b)
            .sum::<f64>()
            .abs()
            > ORTHOGONALITY_TOLERANCE
    {
        return None;
    }
    Some((NonzeroVector::new(direction)?, NonzeroVector::new(x)?))
}

fn table_orientation_matches(body: &[u8], view: &DrawingView) -> bool {
    use crate::layout::drawing_curve_table as ct;
    [
        (
            &view.direction,
            [ct::DIRECTION_X, ct::DIRECTION_Y, ct::DIRECTION_Z],
        ),
        (
            &view.x_direction,
            [ct::X_DIRECTION_X, ct::X_DIRECTION_Y, ct::X_DIRECTION_Z],
        ),
    ]
    .into_iter()
    .all(|(vector, offsets)| {
        vector.as_ref().is_none_or(|vector| {
            offsets
                .into_iter()
                .zip(vector.as_raw())
                .all(|(at, expected)| View::f64_le_at(body, at) == Some(*expected))
        })
    })
}

fn views(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    owners: &std::collections::BTreeMap<u32, Vec<DrawingId>>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> BTreeMap<(u32, u32), Vec<u32>> {
    let mut curve_indices = BTreeMap::new();
    let mut ordered_views: Vec<_> = cluster
        .objects()
        .filter(|o| types.class_name(o.form, o.flags) == Some("CLSID_JDrawingView3d"))
        .collect();
    let mut tables: Vec<_> = cluster
        .objects()
        .filter(|o| types.class_name(o.form, o.flags) == Some("CLSID_ViewTable"))
        .collect();
    ordered_views.sort_by_key(|o| o.id);
    tables.sort_by_key(|o| o.id);
    let paired = ordered_views.len() == tables.len();
    for (ordinal, object) in ordered_views.into_iter().enumerate() {
        for code in [
            Loss::DrawingViewProjectionUnread,
            Loss::DrawingViewModelUnread,
        ] {
            losses.push(code.note(format!("view {} field is unread", object.id)));
        }
        let body = &object.bytes[crate::layout::object_frame::LEN..];
        let mut view = DrawingView::default();
        let direct = View::u32_le_at(body, link::TABLE)
            .and_then(|target| cluster.object(target))
            .filter(|target| {
                types.class_name(target.form, target.flags) == Some("CLSID_ViewTable")
            });
        let table = direct.or_else(|| paired.then(|| tables[ordinal]));
        if let Some(table) = table {
            if let Some(body) = table.bytes.get(crate::layout::object_frame::LEN..) {
                if let Some((direction, x_direction)) = table_orientation(body) {
                    view.direction = Some(direction);
                    view.x_direction = Some(x_direction);
                }
                if table_orientation_matches(body, &view) {
                    view.curves = table_curves(body, losses);
                    if direct.is_some() {
                        for (edge, indices) in table_curve_indices(body) {
                            curve_indices.insert((object.id, edge), indices);
                        }
                    }
                    losses.push(if direct.is_some() {
                        Loss::DrawingCurveAssumed.note("class-qualified direct reference selects curve table owner")
                    } else {
                        Loss::DrawingCurveOwnerAssumed.note("equal document counts pair the i-th ViewTable with the i-th drawing view in object-index order")
                    });
                } else {
                    losses.push(
                        Loss::DrawingCurveOwnerUnread
                            .note("curve table orientation differs from view orientation"),
                    );
                }
            }
        } else {
            losses.push(
                Loss::DrawingCurveOwnerUnread.note(
                    "direct curve table reference is absent and document object counts differ",
                ),
            );
        }
        if view.direction.is_none() {
            losses.push(
                Loss::DrawingViewDirectionUnread.note(
                    "view table orientation is absent, truncated, non-unit or non-orthogonal",
                ),
            );
        }
        if view.x_direction.is_none() {
            losses.push(
                Loss::DrawingViewXDirectionUnread.note(
                    "view table orientation is absent, truncated, non-unit or non-orthogonal",
                ),
            );
        }
        let mut position = None;
        let mut rotation = None;
        view.derivation = view_derivation(body);
        if view.derivation.is_none() {
            losses.push(Loss::DrawingViewDerivationUnread.note("view derivation is unread"));
        }
        let offsets = view_prefix(body);
        if let Some([_, _, _, x, y, scale]) = offsets {
            losses.push(
                Loss::DrawingViewPrefixAssumed
                    .note("identity diagonal selects the view numeric prefix"),
            );
            rotation = view_rotation(body, x);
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
        if rotation.is_none() {
            losses.push(Loss::DrawingViewRotationUnread.note("view rotation is unread or invalid"));
        }
        let drawing = id(object.id);
        if let Some([owner]) = owners.get(&object.id).map(Vec::as_slice) {
            if let Some(sheet) = ir.model.drawings.iter_mut().find_map(|record| {
                if record.id == *owner {
                    if let DrawingDefinition::Sheet(sheet) = &mut record.definition {
                        return Some(sheet);
                    }
                }
                None
            }) {
                sheet.items.push(Placed {
                    drawing: drawing.clone(),
                    position,
                    rotation,
                });
            }
        } else {
            let reason = if owners.contains_key(&object.id) {
                "more than one sheet reference list names the view"
            } else {
                "no sheet reference list names the view"
            };
            losses.push(Loss::DrawingViewOwnerUnread.note(format!("view {}: {reason}", object.id)));
        }
        ir.model.drawings.push(Drawing::new(
            drawing,
            DrawingDefinition::View(Box::new(view)),
        ));
    }
    curve_indices
}

use crate::layout::{
    drawing_dimension_header as dh, drawing_dimension_reference as dr,
    drawing_dimension_value as dv,
};
use crate::layout::{
    drawing_edge_broker as broker, drawing_member_association as association,
    drawing_member_entry as member_entry, drawing_view_members as view_members,
};
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::{dimension::Dimension, options::NativeOption};
use cadmpeg_ir::ids::PmiId;
use cadmpeg_ir::pmi::{
    MeasuredIn, Placement, PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind,
    PmiQuantity, PmiTarget, PmiValue, Presentation, ViewElementRef,
};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::scalar::FiniteReal;
use std::collections::{BTreeMap, BTreeSet};

/// The `(member, target)` pairs of a member list whose form byte is at
/// `form_at`.
fn member_entries(
    bytes: &[u8],
    form_at: usize,
    form: u8,
    count_at: usize,
    start: usize,
    losses: &mut Vec<LossNote>,
) -> Option<Vec<(u32, u32)>> {
    if *bytes.get(form_at)? != form {
        return None;
    }
    let count = usize::try_from(View::u32_le_at(bytes, count_at)?).ok()?;
    let mut entries = Vec::new();
    for index in 0..count {
        let entry = index
            .checked_mul(member_entry::LEN)
            .and_then(|offset| start.checked_add(offset))
            .and_then(|at| bytes.get(at..at.checked_add(member_entry::LEN)?));
        let Some(entry) = entry else {
            losses.push(Loss::DrawingMemberListUnread.note(format!(
                "a member list ends after {index} of {count} entries"
            )));
            break;
        };
        if entry[member_entry::TAG] != member_entry::TAG_VALUE {
            losses.push(
                Loss::DrawingMemberListUnread
                    .note(format!("entry {index} of a member list has an unread tag")),
            );
            continue;
        }
        entries.push((
            View::u32_le_at(entry, member_entry::MEMBER)?,
            View::u32_le_at(entry, member_entry::TARGET)?,
        ));
    }
    Some(entries)
}

fn association_entries(body: &[u8], losses: &mut Vec<LossNote>) -> Option<Vec<(u32, u32)>> {
    member_entries(
        body,
        association::FORM,
        association::FORM_VALUE,
        association::COUNT,
        association::LEN,
        losses,
    )
}

/// The member list form of a drawing view that stores no list.
const VIEW_WITHOUT_MEMBERS: u8 = 2;

fn view_member_entries(body: &[u8], losses: &mut Vec<LossNote>) -> Option<Vec<(u32, u32)>> {
    let base = view_prefix(body)?[0].checked_sub(numeric::DIAGONAL_X)?;
    if *body.get(base.checked_add(view_members::FORM)?)? == VIEW_WITHOUT_MEMBERS {
        return Some(Vec::new());
    }
    member_entries(
        body,
        base.checked_add(view_members::FORM)?,
        view_members::FORM_VALUE,
        base.checked_add(view_members::COUNT)?,
        base.checked_add(view_members::LEN)?,
        losses,
    )
}

fn broker_identifiers(body: &[u8]) -> Option<Vec<u32>> {
    let count = View::u32_le_at(body, broker::COUNT)?;
    let count = bounded_len(u64::from(count), 4, body.get(broker::LEN..)?.len())?;
    (0..count)
        .map(|index| View::u32_le_at(body, broker::LEN.checked_add(index.checked_mul(4)?)?))
        .collect()
}

/// Member association references: the header member, then each nonzero
/// entry member.
fn dimension_members(body: &[u8]) -> Option<Vec<u32>> {
    let shift = if View::u16_le_at(body, dh::KIND)? == 258 {
        4
    } else {
        0
    };
    let mut members = vec![View::u32_le_at(body, dh::MEMBER.checked_sub(shift)?)?];
    let count = View::u32_le_at(body, dh::REFERENCE_COUNT.checked_sub(shift)?)?;
    let start = dh::LEN.checked_sub(shift)?;
    let count = bounded_len(u64::from(count), dr::LEN, body.get(start..)?.len())?;
    for index in 0..count {
        let entry = start.checked_add(index.checked_mul(dr::LEN)?)?;
        let member = View::u32_le_at(body, entry.checked_add(dr::MEMBER)?)?;
        if member != 0 {
            members.push(member);
        }
    }
    Some(members)
}

fn text_offset(body: &[u8]) -> Option<[FiniteReal; 2]> {
    if View::u16_le_at(body, dh::KIND)? == 258 {
        return None;
    }
    Some([
        FiniteReal::new(f64::from(View::f32_le_at(body, dh::TEXT_OFFSET_X)?))?,
        FiniteReal::new(f64::from(View::f32_le_at(body, dh::TEXT_OFFSET_Y)?))?,
    ])
}

/// Member-association links of one cluster.
#[derive(Default)]
struct Attachments {
    /// For each member, the member associations that list it and their
    /// targets.
    associations: BTreeMap<u32, Vec<(u32, u32)>>,
    /// For each member association, the drawing views that list it.
    views: BTreeMap<u32, Vec<u32>>,
    /// Edge broker model identifiers.
    brokers: BTreeMap<u32, Vec<u32>>,
}

/// The owning view and the `(view, model identifier)` targets of a dimension,
/// with a reason for each unresolved link.
struct Resolved {
    view: Option<u32>,
    targets: Vec<(u32, u32)>,
    problems: Vec<(Loss, String)>,
}

impl Attachments {
    fn new(cluster: &Cluster<'_>, types: &TypeTable, losses: &mut Vec<LossNote>) -> Self {
        let mut unread = 0_usize;
        let class = |object: u32| {
            cluster
                .object(object)
                .and_then(|record| types.class_name(record.form, record.flags))
        };
        let mut links = Self::default();
        for object in cluster.objects() {
            let Some(body) = object.bytes.get(crate::layout::object_frame::LEN..) else {
                continue;
            };
            match types.class_name(object.form, object.flags) {
                Some("CLSID_JMembassy") => {
                    for (member, target) in association_entries(body, losses).unwrap_or_else(|| {
                        unread += 1;
                        Vec::new()
                    }) {
                        links
                            .associations
                            .entry(member)
                            .or_default()
                            .push((object.id, target));
                    }
                }
                Some("CLSID_JDrawingView3d") => {
                    for (member, table) in view_member_entries(body, losses).unwrap_or_else(|| {
                        unread += 1;
                        Vec::new()
                    }) {
                        if class(table) == Some("CLSID_ViewTable") {
                            links.views.entry(member).or_default().push(object.id);
                        }
                    }
                }
                Some("CLSID_EdgeBroker") => {
                    if let Some(identifiers) = broker_identifiers(body) {
                        links.brokers.insert(object.id, identifiers);
                    }
                }
                _ => {}
            }
        }
        if unread > 0 {
            losses.push(
                Loss::DrawingMemberListUnread
                    .note(format!("the header of {unread} member lists does not read")),
            );
        }
        links
    }

    /// The links of the dimension members.
    fn resolve(&self, members: &[u32], is_member: &impl Fn(u32) -> bool) -> Resolved {
        let mut views = BTreeSet::new();
        let mut targets = Vec::new();
        let mut problems = Vec::new();
        for &member in members.iter().filter(|&&member| is_member(member)) {
            let Some(&[(owner, target)]) = self.associations.get(&member).map(Vec::as_slice) else {
                problems.push((
                    Loss::DrawingDimensionTargetUnread,
                    format!("member {member}: no unique view member association lists it"),
                ));
                continue;
            };
            let Some(&[view]) = self.views.get(&owner).map(Vec::as_slice) else {
                problems.push((
                    Loss::DrawingDimensionViewUnread,
                    format!("member association {owner}: no unique drawing view lists it"),
                ));
                continue;
            };
            views.insert(view);
            match self.brokers.get(&target) {
                Some(identifiers) if !identifiers.is_empty() => {
                    targets.extend(identifiers.iter().map(|&identifier| (view, identifier)));
                }
                _ => problems.push((
                    Loss::DrawingDimensionTargetUnread,
                    format!("member association {owner}: target {target} is no edge broker with identifiers"),
                )),
            }
        }
        if !members.iter().any(|&member| is_member(member)) {
            problems.push((
                Loss::DrawingDimensionTargetUnread,
                "dimension names no member association".to_owned(),
            ));
        }
        let view = match views.into_iter().collect::<Vec<_>>().as_slice() {
            [view] => Some(*view),
            [] => None,
            _ => {
                problems.push((
                    Loss::DrawingDimensionViewUnread,
                    "dimension members lie in different views".to_owned(),
                ));
                None
            }
        };
        Resolved {
            view,
            targets,
            problems,
        }
    }
}

fn dimension(body: &[u8]) -> Option<(PmiDimensionKind, PmiValue, usize)> {
    let selector = View::u16_le_at(body, dh::KIND)?;
    let (kind, shift, quantity, factor) = match selector {
        257 => (PmiDimensionKind::Linear, 0, PmiQuantity::Length, 1000.0),
        258 => (PmiDimensionKind::Radius, 4, PmiQuantity::Length, 1000.0),
        259 => (PmiDimensionKind::Angular, 0, PmiQuantity::Angle, 1.0),
        261 => (PmiDimensionKind::Diameter, 0, PmiQuantity::Length, 1000.0),
        _ => return None,
    };
    let count = View::u32_le_at(body, dh::REFERENCE_COUNT.checked_sub(shift)?)?;
    let start = dh::LEN.checked_sub(shift)?;
    let count = bounded_len(u64::from(count), dr::LEN, body.get(start..)?.len())?;
    let at = start.checked_add(count.checked_mul(dr::LEN)?)?;
    let value = PmiValue::new(View::f64_le_at(body, at + dv::MEASURED)? * factor, quantity)?;
    Some((kind, value, at))
}

fn dimension_anchor(body: &[u8], at: usize) -> Option<[FiniteReal; 2]> {
    Some([
        FiniteReal::new(View::f64_le_at(body, at.checked_add(dv::ANCHOR_X)?)?)?,
        FiniteReal::new(View::f64_le_at(body, at.checked_add(dv::ANCHOR_Y)?)?)?,
    ])
}

fn dimensions(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    owners: &std::collections::BTreeMap<u32, Vec<DrawingId>>,
    curves: &BTreeMap<(u32, u32), Vec<u32>>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let links = Attachments::new(cluster, types, losses);
    let is_member = |object: u32| {
        cluster
            .object(object)
            .and_then(|record| types.class_name(record.form, record.flags))
            == Some("CLSID_JMembassy")
    };
    for object in cluster
        .objects()
        .filter(|o| types.class_name(o.form, o.flags) == Some("CLSID_JDim"))
    {
        let Some(body) = object.bytes.get(crate::layout::object_frame::LEN..) else {
            losses.push(Loss::DrawingDimensionUnread.note("dimension body is truncated"));
            continue;
        };
        let Some((kind, value, at)) = dimension(body) else {
            losses.push(
                Loss::DrawingDimensionUnread
                    .note("dimension selector, references or value is unread"),
            );
            continue;
        };
        let identity = PmiId::compose(
            &cadmpeg_ir::identity_namespace!("solidedge", "drawing", "dimension"),
            object.id,
        );
        let mut payload = PmiDimension::new(kind);
        payload.nominal = Some(Dimension::Literal(value));
        let Resolved {
            view,
            targets,
            problems,
        } = links.resolve(&dimension_members(body).unwrap_or_default(), &is_member);
        payload.measured = view.map(|view| MeasuredIn::View(id(view)));
        if view.is_none() {
            losses.push(Loss::DrawingDimensionViewUnread.note(format!(
                "dimension {}: owning view is unresolved",
                object.id
            )));
        }
        for (code, problem) in problems {
            losses.push(code.note(format!("dimension {}: {problem}", object.id)));
        }
        let mut target_assumed = false;
        let targets = targets
            .into_iter()
            .map(|(view, identifier)| {
                let element = match curves.get(&(view, identifier)).map(Vec::as_slice) {
                    Some([index]) => ViewElementRef::Curve(*index),
                    _ => {
                        target_assumed = true;
                        ViewElementRef::Native(NativeName {
                            codec: cadmpeg_ir::codec_id!("solidedge"),
                            value: NativeNameValue::Integers(vec![i64::from(identifier)]),
                        })
                    }
                };
                InstanceTarget::new(PmiTarget::ViewElement {
                    view: id(view),
                    element: Some(element),
                })
            })
            .collect();
        if target_assumed {
            losses.push(
                Loss::DrawingDimensionTargetAssumed
                    .note("edge broker model identifier has no unique primary view curve"),
            );
        }
        let mut annotation =
            PmiAnnotation::new(identity.clone(), targets, PmiDefinition::Dimension(payload));
        if let Some(offset) = text_offset(body) {
            for (name, value) in ["dimension-text-offset-x", "dimension-text-offset-y"]
                .into_iter()
                .zip(offset)
            {
                if let Some(key) = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name) {
                    annotation
                        .native_options
                        .insert(key, NativeOption::Real(Dimension::Literal(value)));
                }
            }
            losses.push(Loss::DrawingDimensionTextOffsetAssumed.note(
                "f32 fields at body offsets 63 and 67 store the sheet text translation; the y field is unconfirmed",
            ));
        } else {
            losses.push(Loss::DrawingDimensionUnread.note("dimension text offset is unread"));
        }
        if View::u16_le_at(body, dh::KIND)
            .is_some_and(|selector| matches!(selector, 257 | 258 | 259 | 261))
        {
            if let Some(anchor) = dimension_anchor(body, at) {
                for (name, value) in ["dimension-anchor-x", "dimension-anchor-y"]
                    .into_iter()
                    .zip(anchor)
                {
                    if let Some(key) = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name) {
                        annotation
                            .native_options
                            .insert(key, NativeOption::Real(Dimension::Literal(value)));
                    }
                }
            } else {
                losses.push(Loss::DrawingDimensionUnread.note("dimension anchor is unread"));
            }
        }
        let selector = View::u16_le_at(body, dh::KIND);
        let copy = if selector == Some(257) || selector == Some(259) {
            dv::LINEAR_COPY
        } else {
            dv::RADIAL_COPY
        };
        if let Some(raw) = View::f64_le_at(body, at + copy).and_then(FiniteReal::new) {
            if let Some(key) =
                CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), "dimension-secondary")
            {
                annotation
                    .native_options
                    .insert(key, NativeOption::Real(Dimension::Literal(raw)));
            }
        } else {
            losses.push(Loss::DrawingDimensionUnread.note("dimension secondary value is unread"));
        }
        ir.model.pmi.push(annotation);
        losses.push(Loss::DrawingDimensionAssumed.note("measured value supplies nominal; secondary value retains source units; absolute text position and display fields are unread"));
        if let Some([owner]) = owners.get(&object.id).map(Vec::as_slice) {
            let presentation_id = PmiId::compose(
                &cadmpeg_ir::identity_namespace!("solidedge", "drawing", "dimension-presentation"),
                object.id,
            );
            ir.model.pmi.push(PmiAnnotation::new(
                presentation_id,
                Vec::new(),
                PmiDefinition::Presentation(Presentation::new(
                    None,
                    Some(Placement::Drawing {
                        on: owner.clone(),
                        at: None,
                        rotation: None,
                    }),
                    vec![identity],
                )),
            ));
        } else {
            losses.push(
                Loss::DrawingDimensionOwnerUnread
                    .note("dimension has no unique sheet reference-list owner"),
            );
        }
    }
}

fn sheet_references(bytes: &[u8]) -> std::collections::BTreeSet<u32> {
    let mut references = std::collections::BTreeSet::new();
    let mut offset = refs::FIRST_REFERENCE;
    while let Some(reference) = View::u32_le_at(bytes, offset) {
        if reference == 0 {
            break;
        }
        if reference != u32::MAX {
            references.insert(reference);
        }
        let Some(next) = offset.checked_add(4) else {
            break;
        };
        offset = next;
    }
    references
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

use crate::layout::{
    drawing_curve_circle as cc, drawing_curve_line as cl, drawing_curve_link as link,
    drawing_curve_table as ct,
};
use cadmpeg_ir::drawings::{DrawingCurve, DrawingCurveGeometry};

fn table_curve_indices(body: &[u8]) -> BTreeMap<u32, Vec<u32>> {
    let mut indices: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    let Some(count) = View::u32_le_at(body, ct::COUNT) else {
        return indices;
    };
    let mut at = ct::LEN;
    let mut index = 0_u32;
    for _ in 0..count {
        let Some(raw) = body.get(at..) else {
            return BTreeMap::new();
        };
        let Some((size, entries)) = curve_record(raw) else {
            return BTreeMap::new();
        };
        let Some(edge) = size
            .checked_sub(4)
            .and_then(|offset| View::u32_le_at(raw, offset))
        else {
            return BTreeMap::new();
        };
        for _ in entries {
            indices.entry(edge).or_default().push(index);
            let Some(next) = index.checked_add(1) else {
                return BTreeMap::new();
            };
            index = next;
        }
        let Some(next) = at.checked_add(size) else {
            return BTreeMap::new();
        };
        at = next;
    }
    indices
}

fn table_curves(body: &[u8], losses: &mut Vec<LossNote>) -> Vec<DrawingCurve> {
    let mut curves = Vec::new();
    let Some(count) = View::u32_le_at(body, ct::COUNT) else {
        losses.push(Loss::DrawingCurveUnread.note("curve table count is truncated"));
        return curves;
    };
    let mut at = ct::LEN;
    for index in 0..count {
        let Some((size, entries)) = curve_record(body.get(at..).unwrap_or_default()) else {
            losses.push(Loss::DrawingCurveUnread.note(format!(
                "{} records skipped at unknown, invalid or truncated record",
                count - index
            )));
            return curves;
        };
        curves.extend(entries);
        losses.push(
            Loss::DrawingCurveEdgeUnread
                .note("model identifier has no drawing curve identity field"),
        );
        losses.push(Loss::DrawingCurveAssumed.note(
            "curve flags select geometry and segment display; auxiliary fields remain unresolved",
        ));
        at += size;
    }
    if let Some(n) = View::u32_le_at(body, at) {
        at += 4;
        for _ in 0..n {
            let Some((size, mut entries)) = curve_record(&body[at..]) else {
                losses.push(
                    Loss::DrawingCurveUnread
                        .note("secondary curve sequence stops at unread record"),
                );
                break;
            };
            let Some(_selectors) = body.get(at + size..at + size + 2) else {
                losses
                    .push(Loss::DrawingCurveUnread.note("secondary curve selectors are truncated"));
                break;
            };
            for entry in &mut entries {
                entry.source = None;
                entry.visibility = Some(if body.get(at + cl::FLAG) == Some(&2) {
                    cadmpeg_ir::drawings::CurveVisibility::Hidden
                } else {
                    cadmpeg_ir::drawings::CurveVisibility::Visible
                });
            }
            curves.extend(entries);
            losses.push(Loss::DrawingCurveAssumed.note("secondary curve list selects silhouettes; trailing selector semantics are unresolved"));
            at += size + 2;
        }
    }
    curves
}

use crate::layout::{
    drawing_arc as ca, drawing_conic_header as cp, drawing_segment_header as cs,
    drawing_spline_header as sp, drawing_spline_tail as st,
};
use cadmpeg_ir::units::UnitVector2;

/// The largest deviation from length 1 of a stored view direction.
const UNIT_LENGTH_TOLERANCE: f64 = 1e-9;
/// The largest dot product of the two stored view directions.
const ORTHOGONALITY_TOLERANCE: f64 = 1e-9;

fn curve_record(raw: &[u8]) -> Option<(usize, Vec<DrawingCurve>)> {
    let read = |at| View::f64_le_at(raw, at);
    let point = |x, y| FiniteVector::new([x, y]);
    let mut geometries = Vec::new();
    let size;
    match *raw.first()? {
        0x67 => {
            size = cl::LEN;
            let x = read(cl::X)? * 1000.0;
            let y = read(cl::Y)? * 1000.0;
            let length = read(cl::LENGTH)? * 1000.0;
            geometries.push((
                DrawingCurveGeometry::Line {
                    start: point(x, y)?,
                    end: point(x + read(cl::DX)? * length, y + read(cl::DY)? * length)?,
                },
                None,
            ));
        }
        kind @ (0x73 | 0x74) => {
            let x = read(cl::X)? * 1000.0;
            let y = read(cl::Y)? * 1000.0;
            let radius = PositiveLength::new(read(cc::RADIUS)? * 1000.0)?;
            let rotation = read(cp::ROTATION)?;
            let ratio = read(cp::RATIO)?;
            if !(0.0 < ratio && ratio <= 1.0) {
                return None;
            }
            let center = point(x, y)?;
            let make = |range: Option<[f64; 2]>| -> Option<DrawingCurveGeometry> {
                if ratio == 1.0 {
                    if let Some([first, last]) = range {
                        let at = |t: f64| {
                            point(
                                x + radius.get() * (t + rotation).cos(),
                                y + radius.get() * (t + rotation).sin(),
                            )
                        };
                        return Some(DrawingCurveGeometry::Arc {
                            center,
                            radius,
                            start: at(first)?,
                            middle: at(f64::midpoint(first, last))?,
                            end: at(last)?,
                        });
                    }
                    return Some(DrawingCurveGeometry::Circle { center, radius });
                }
                Some(DrawingCurveGeometry::Ellipse {
                    center,
                    major: UnitVector2::new([rotation.cos(), rotation.sin()])?,
                    radii: [radius, PositiveLength::new(radius.get() * ratio)?],
                    range: match range {
                        Some([first, last]) => Some([Angle::new(first)?, Angle::new(last)?]),
                        None => None,
                    },
                })
            };
            if kind == 0x74 {
                size = ca::LEN;
                geometries.push((make(Some([read(ca::START)?, read(ca::END)?]))?, None));
            } else if *raw.get(cp::FORM)? == 6 {
                let count = bounded_len(
                    u64::from(View::u32_le_at(raw, cs::COUNT)?),
                    1,
                    raw.get(cs::LEN..)?.len(),
                )?;
                if count < 2 {
                    return None;
                }
                let angles = cs::LEN.checked_add(count)?;
                let edge = angles.checked_add((count - 1).checked_mul(8)?)?;
                size = edge.checked_add(4)?;
                let mut start = 0.0;
                for i in 0..count {
                    let end = if i + 1 == count {
                        std::f64::consts::TAU
                    } else {
                        read(angles + i * 8)?
                    };
                    geometries.push((make(Some([start, end]))?, Some(*raw.get(cs::LEN + i)? == 0)));
                    start = end;
                }
            } else if *raw.get(cp::FORM)? <= 1 {
                size = cc::LEN;
                geometries.push((make(None)?, None));
            } else {
                return None;
            }
        }
        0x7f => {
            use cadmpeg_ir::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};
            use cadmpeg_ir::math::Point2;
            let count = bounded_len(
                u64::from(View::u32_le_at(raw, sp::COUNT)?),
                16,
                raw.get(sp::LEN..)?.len(),
            )?;
            let end = sp::LEN.checked_add(count.checked_mul(16)?)?;
            let knot_count_at = end.checked_add(4)?;
            let knots_at = knot_count_at.checked_add(4)?;
            let knot_count = bounded_len(
                u64::from(View::u32_le_at(raw, knot_count_at)?),
                8,
                raw.get(knots_at..)?.len(),
            )?;
            let tail = knots_at.checked_add(knot_count.checked_mul(8)?)?;
            size = tail.checked_add(st::LEN)?;
            raw.get(..size)?;
            let order = u32::from(*raw.get(tail + st::ORDER)?);
            if raw[tail + st::POLYNOMIAL] != 1 {
                return None;
            }
            let mut points = Vec::new();
            for i in 0..count {
                points.push(Point2::new(
                    read(sp::LEN + i * 16)? * 1000.0,
                    read(sp::LEN + i * 16 + 8)? * 1000.0,
                ));
            }
            let mut knots = Vec::new();
            for i in 0..knot_count {
                knots.push(read(knots_at + i * 8)?);
            }
            let nurbs = PcurveNurbs::new(
                order.checked_sub(1)?,
                knots,
                PcurveNurbsPoles::Polynomial { points },
                raw[tail + st::CLOSED] != 0,
            )
            .ok()?;
            geometries.push((DrawingCurveGeometry::Nurbs { nurbs }, None));
        }
        _ => return None,
    }
    raw.get(..size)?;
    let mut curves = Vec::new();
    for (geometry, displayed) in geometries {
        if !geometry.is_valid() {
            return None;
        }
        curves.push(DrawingCurve {
            geometry,
            displayed,
            visibility: None,
            source: None,
        });
    }
    Some((size, curves))
}
