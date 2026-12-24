// SPDX-License-Identifier: Apache-2.0
//! Working sheets from the drawing sheet group.
use crate::extents::DIMENSION_CLASS;
use crate::layout::{
    sheet_dimension_pair as dim, sheet_long_dimension_prefix as long_dim,
    sheet_long_name_prefix as long_name, sheet_name_header as name, sheet_name_locator as locator,
    sheet_reference_end as end, sheet_short_dimension_prefix as short_dim,
    sheet_short_name_prefix as short_name, working_sheet_group_prefix as group,
    working_sheet_reference_prefix as refs,
};
use crate::loss::SolidEdgeLossCode as Loss;
use crate::psm::{open_document_maps, Cluster, TypeTable, TYPE_TABLE_STREAM};
use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_core::decode::{bounded_len, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::drawings::{
    Drawing, DrawingDefinition, DrawingId, DrawingSet, Placed, ProjectionAngle, SetSheet, Sheet,
    SheetSize, View as DrawingView, ViewDerivation,
};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, PositiveLength, PositiveReal};
use cadmpeg_ir::units::{FiniteVector, NonzeroVector};
use cadmpeg_ir::CadIr;
use std::collections::{BTreeMap, BTreeSet};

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
    Ok(TypeTable::parse(bytes.window()).is_some_and(|types| types.has_class("JSheets Object")))
}

pub(crate) fn project<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let doc = match open_document_maps(
        |path| snapshot.stream(path),
        |entry| snapshot.open(ctx, entry),
    )? {
        Ok(doc) => doc,
        Err(error) => {
            losses.push(Loss::DrawingSheetPrefixUnread.note(error.message().to_owned()));
            return Ok(());
        }
    };
    let Some(cluster_entry) = snapshot.stream(crate::settings::CLUSTER_STREAM) else {
        losses.push(
            Loss::DrawingSheetPrefixUnread
                .note(format!("missing {}", crate::settings::CLUSTER_STREAM)),
        );
        return Ok(());
    };
    let cluster_stream = match snapshot.open(ctx, cluster_entry) {
        Ok(stream) => stream,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(Loss::DrawingSheetPrefixUnread.note(format!(
                "the {} stream could not be read: {error}",
                crate::settings::CLUSTER_STREAM
            )));
            return Ok(());
        }
    };
    let Some(cluster) = Cluster::parse_many(cluster_stream.window(), &doc.maps) else {
        losses.push(Loss::DrawingSheetPrefixUnread.note("PSM cluster is unread"));
        return Ok(());
    };
    if let Some(reason) = doc.cluster_table_assumed {
        losses.push(Loss::ContainerClusterTableAssumed.note(reason));
    }
    let models = model_references(ctx, snapshot, &cluster, &doc.types, ir, losses)?;
    transfer(&cluster, &doc.types, &models, ir, losses);
    Ok(())
}

use crate::layout::{
    drawing_model_occurrence as model_occurrence, drawing_preference_value as preference,
    drawing_typed_relation as typed_relation,
};

fn projection_key() -> Vec<u8> {
    "JDV_ThirdAngleProjectionOnOff\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn projection_preference(body: &[u8]) -> Option<ProjectionAngle> {
    let key = projection_key();
    let mut result = None;
    for (start, _) in body
        .windows(key.len())
        .enumerate()
        .filter(|(_, bytes)| *bytes == key.as_slice())
    {
        let count_at = start.checked_sub(4)?;
        let count = View::u32_le_at(body, count_at)?;
        if count % 2 != 0 {
            return None;
        }
        let length = bounded_len(u64::from(count), 1, body.get(start..)?.len())?;
        let name = body.get(start..start.checked_add(length)?)?;
        if name.get(key.len()..)?.iter().any(|byte| *byte != 0) {
            return None;
        }
        let suffix = body
            .get(start.checked_add(length)?..)?
            .get(..preference::LEN)?;
        if View::u32_le_at(suffix, preference::KIND)? != 6 {
            return None;
        }
        let projection = match View::u32_le_at(suffix, preference::VALUE)? {
            0 => ProjectionAngle::First,
            1 => ProjectionAngle::Third,
            _ => return None,
        };
        if result.is_some_and(|old| old != projection) {
            return None;
        }
        result = Some(projection);
    }
    result
}

fn document_projection(cluster: &Cluster<'_>, types: &TypeTable) -> Option<ProjectionAngle> {
    let key = projection_key();
    let mut result = None;
    for object in cluster
        .objects()
        .filter(|object| types.class_name(object.form, object.flags) == Some("JPrefPersist"))
    {
        let body = object.bytes.get(crate::layout::object_frame::LEN..)?;
        if !body.windows(key.len()).any(|bytes| bytes == key.as_slice()) {
            continue;
        }
        let projection = projection_preference(body)?;
        if result.is_some_and(|old| old != projection) {
            return None;
        }
        result = Some(projection);
    }
    result
}

/// The objects of `class` that a typed relation connects to each view.
fn view_sources(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    class: &str,
) -> BTreeMap<u32, BTreeSet<u32>> {
    let mut sources = BTreeMap::<u32, BTreeSet<u32>>::new();
    for relation in cluster.objects().filter(|object| {
        types.class_name(object.form, object.flags) == Some("CLSID_JDraftTypedRelation")
    }) {
        let Some(body) = relation
            .bytes
            .get(crate::layout::object_frame::LEN..)
            .filter(|body| body.len() >= typed_relation::LEN)
        else {
            continue;
        };
        let Some(source) = View::u32_le_at(body, typed_relation::SOURCE)
            .and_then(|object| cluster.object(object))
            .filter(|object| types.class_name(object.form, object.flags) == Some(class))
        else {
            continue;
        };
        let Some(target) = View::u32_le_at(body, typed_relation::TARGET)
            .and_then(|object| cluster.object(object))
            .filter(|object| {
                types.class_name(object.form, object.flags) == Some("CLSID_JDrawingView3d")
            })
        else {
            continue;
        };
        sources.entry(target.id).or_default().insert(source.id);
    }
    sources
}

fn model_references<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeMap<u32, (ProductDefinitionId, bool)>, CodecError> {
    let mut models = BTreeMap::new();
    let mut definitions = BTreeMap::<u32, (ProductDefinitionId, bool)>::new();
    for (view, occurrences) in view_sources(cluster, types, "CLSID_JModelOccurrence") {
        let mut occurrences = occurrences.into_iter();
        let (Some(occurrence), None) = (occurrences.next(), occurrences.next()) else {
            continue;
        };
        let Some(site) = cluster
            .object(occurrence)
            .and_then(|object| object.bytes.get(crate::layout::object_frame::LEN..))
            .and_then(|body| View::u32_le_at(body, model_occurrence::SITE))
            .and_then(|object| cluster.object(object))
            .filter(|object| {
                matches!(
                    types.class_name(object.form, object.flags),
                    Some("JSite" | "CLSID_JSite")
                )
            })
        else {
            continue;
        };
        if let Some(definition) = definitions.get(&site.id) {
            models.insert(view, definition.clone());
            continue;
        }
        let path = if let Some(entry) = snapshot.stream(&crate::assembly::site_stream(site.id)) {
            match snapshot.open(ctx, entry) {
                Ok(bytes) => crate::assembly::link_path(bytes.window()).map(|found| {
                    if found.short_assumed {
                        losses.push(crate::assembly::short_path_loss(site.id));
                    }
                    found.path
                }),
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(_) => None,
            }
        } else {
            None
        };
        ctx.charge_entities(1, "project Solid Edge drawing model document")?;
        let product = ProductDefinitionId::compose(
            &cadmpeg_ir::identity_namespace!("solidedge", "model", "external-document"),
            site.id,
        );
        let path_read = path.is_some();
        ir.model.product_definitions.push(ProductDefinition::new(
            product.clone(),
            Storage::External(ExternalDocument {
                path,
                ..ExternalDocument::default()
            }),
        ));
        definitions.insert(site.id, (product.clone(), path_read));
        models.insert(view, (product, path_read));
    }
    Ok(models)
}

fn id(object: u32) -> DrawingId {
    DrawingId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "drawing", "record"),
        object,
    )
}

fn transfer(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    models: &BTreeMap<u32, (ProductDefinitionId, bool)>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let projection = document_projection(cluster, types);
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
                    projection,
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
    if projection.is_some() && !set.sheets.is_empty() {
        losses.push(
            Loss::DrawingViewProjectionAssumed
                .note("document projection-angle preference applies to the working sheet"),
        );
    }
    let curves = views(cluster, types, &owners, models, projection, ir, losses);
    dimensions(cluster, types, &owners, &curves, ir, losses);
    let background = background_owners(cluster, types, &owners);
    annotations(cluster, types, [&owners, &background], ir, losses);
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
    models: &BTreeMap<u32, (ProductDefinitionId, bool)>,
    projection: Option<ProjectionAngle>,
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
    let related = view_sources(cluster, types, "CLSID_ViewTable");
    ordered_views.sort_by_key(|o| o.id);
    tables.sort_by_key(|o| o.id);
    let paired = ordered_views.len() == tables.len();
    let sheet_indices = ir
        .model
        .drawings
        .iter()
        .enumerate()
        .filter(|(_, row)| matches!(row.definition, DrawingDefinition::Sheet(_)))
        .map(|(i, row)| (row.id.clone(), i))
        .collect::<BTreeMap<_, _>>();
    for (ordinal, object) in ordered_views.into_iter().enumerate() {
        if projection.is_none() {
            losses
                .push(Loss::DrawingViewProjectionUnread.note(
                    "document projection-angle preference is absent, invalid or conflicting",
                ));
        }
        let body = &object.bytes[crate::layout::object_frame::LEN..];
        let mut view = DrawingView::default();
        if let Some((product, _)) = models.get(&object.id) {
            view.shows.push(InstanceTarget::new(PmiTarget::Product {
                product: product.clone(),
            }));
        }
        if !models
            .get(&object.id)
            .is_some_and(|(_, path_read)| *path_read)
        {
            losses.push(
                Loss::DrawingViewModelUnread
                    .note("unique class-qualified model relation or document moniker is unread"),
            );
        }
        let direct = View::u32_le_at(body, link::TABLE)
            .and_then(|target| cluster.object(target))
            .filter(|target| {
                types.class_name(target.form, target.flags) == Some("CLSID_ViewTable")
            });
        let related = related.get(&object.id).and_then(|tables| {
            let mut tables = tables.iter();
            match (tables.next(), tables.next()) {
                (Some(&table), None) => cluster.object(table),
                _ => None,
            }
        });
        let stated = related.or(direct);
        let table = stated.or_else(|| paired.then(|| tables[ordinal]));
        if let Some(table) = table {
            if let Some(body) = table.bytes.get(crate::layout::object_frame::LEN..) {
                if let Some((direction, x_direction)) = table_orientation(body) {
                    view.direction = Some(direction);
                    view.x_direction = Some(x_direction);
                }
                if table_orientation_matches(body, &view) {
                    let table = curve_table(body, losses);
                    view.curves = table.curves;
                    if stated.is_some() {
                        for (edge, indices) in table.edges {
                            curve_indices.insert((object.id, edge), indices);
                        }
                    }
                    if stated.is_none() {
                        losses.push(Loss::DrawingCurveOwnerAssumed.note("equal document counts pair the i-th ViewTable with the i-th drawing view in object-index order"));
                    } else if related.is_none() {
                        losses
                            .push(Loss::DrawingCurveAssumed.note(
                                "class-qualified direct reference selects curve table owner",
                            ));
                    }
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
                    "curve table relation and direct reference are absent and document object counts differ",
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
            if let Some(sheet) = sheet_indices
                .get(owner)
                .and_then(|&i| ir.model.drawings.get_mut(i))
                .and_then(|record| {
                    if record.id == *owner {
                        if let DrawingDefinition::Sheet(sheet) = &mut record.definition {
                            return Some(sheet);
                        }
                    }
                    None
                })
            {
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

use crate::layout::{
    drawing_dimension_legacy_end as legacy_end, drawing_dimension_legacy_header as legacy_dim,
};

fn dimension_shift(body: &[u8]) -> Option<usize> {
    let kind = View::u16_le_at(body, dh::KIND)?;
    let shift = if kind == 258 { 4 } else { 0 };
    if View::u32_le_at(body, dh::REFERENCE_COUNT - shift).is_some_and(|count| {
        body.get(dh::LEN - shift..)
            .is_some_and(|rest| bounded_len(u64::from(count), dr::LEN, rest.len()).is_some())
    }) {
        return Some(shift);
    }
    if kind != 257 {
        return None;
    }
    let count = View::u32_le_at(body, legacy_dim::COUNT)?;
    if count == 0 {
        return None;
    }
    let count = bounded_len(
        u64::from(count),
        dr::LEN,
        body.get(legacy_dim::LEN..)?.len(),
    )?;
    let at = legacy_dim::LEN.checked_add(count.checked_mul(dr::LEN)?)?;
    let value = View::f64_le_at(body, at)?;
    (value.is_finite() && value > 0.0).then_some(dh::LEN - legacy_dim::LEN)
}

/// Member association references: the header member, then each nonzero
/// entry member.
fn dimension_members(body: &[u8]) -> Option<Vec<u32>> {
    let shift = dimension_shift(body)?;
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
    if View::u16_le_at(body, dh::KIND)? == 258
        || dimension_shift(body) == Some(dh::LEN - legacy_dim::LEN)
    {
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
    let (kind, _, quantity, factor) = match selector {
        257 => (PmiDimensionKind::Linear, 0, PmiQuantity::Length, 1000.0),
        258 => (PmiDimensionKind::Radius, 4, PmiQuantity::Length, 1000.0),
        259 => (PmiDimensionKind::Angular, 0, PmiQuantity::Angle, 1.0),
        261 => (PmiDimensionKind::Diameter, 0, PmiQuantity::Length, 1000.0),
        _ => return None,
    };
    let shift = dimension_shift(body)?;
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
    if crate::features::holds_assumed_class(cluster, types, |class| class == DIMENSION_CLASS) {
        crate::features::charge_legacy_operands(losses);
    }
    let links = Attachments::new(cluster, types, losses);
    let is_member = |object: u32| {
        cluster
            .object(object)
            .and_then(|record| types.class_name(record.form, record.flags))
            == Some("CLSID_JMembassy")
    };
    for object in cluster
        .objects()
        .filter(|o| types.class_name(o.form, o.flags) == Some(DIMENSION_CLASS))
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
        if dimension_shift(body) == Some(dh::LEN - legacy_dim::LEN) {
            losses.push(
                Loss::DrawingDimensionAssumed
                    .note("bounded shortened linear prefix supplies references and numeric base"),
            );
            for (name, offset) in [
                ("dimension-end-x", legacy_end::X),
                ("dimension-end-y", legacy_end::Y),
            ] {
                if let Some(value) = View::f64_le_at(body, at + offset).and_then(FiniteReal::new) {
                    if let Some(key) = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name) {
                        annotation
                            .native_options
                            .insert(key, NativeOption::Real(Dimension::Literal(value)));
                    }
                } else {
                    losses.push(
                        Loss::DrawingDimensionUnread
                            .note("shortened linear definition point is unread"),
                    );
                }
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
    drawing_curve_circle as cc, drawing_curve_group as cg, drawing_curve_group_list as cgl,
    drawing_curve_group_tail as cgt, drawing_curve_line as cl, drawing_curve_link as link,
    drawing_curve_table as ct, drawing_curve_table_entry as cte,
};
use cadmpeg_ir::drawings::{CurveVisibility, DrawingCurve, DrawingCurveGeometry};

/// The length of the selectors that follow a secondary curve record.
const SECONDARY_SELECTORS: usize = 2;
/// The number of bytes searched for the record after a record of unknown length.
// resource-cap: MAX_UNKNOWN_RECORD_BYTES = 4
const MAX_UNKNOWN_RECORD_BYTES: usize = 4096;

/// The curves of one view table.
#[derive(Default)]
struct CurveTable {
    curves: Vec<DrawingCurve>,
    /// Curve positions by the model identifier of their primary record. Empty
    /// when a primary record or a later group is unread.
    edges: BTreeMap<u32, Vec<u32>>,
}

/// The offset of the first curve group and the number of groups.
fn curve_groups(body: &[u8]) -> Option<(usize, u32)> {
    let entries = bounded_len(
        u64::from(View::u32_le_at(body, ct::ENTRY_COUNT)?),
        cte::LEN,
        body.get(ct::LEN..)?.len(),
    )?;
    let list = ct::LEN.checked_add(entries.checked_mul(cte::LEN)?)?;
    let count = View::u32_le_at(body, list.checked_add(cgl::GROUP_COUNT)?)?;
    let first = list.checked_add(cgl::LEN)?;
    bounded_len(u64::from(count), cg::LEN, body.get(first..)?.len())?;
    Some((first, count))
}

/// The primary record count of the curve group at `at`.
fn curve_group_count(body: &[u8], at: usize) -> Option<u32> {
    (View::u32_le_at(body, at.checked_add(cg::MARKER)?)? == cg::MARKER_VALUE)
        .then(|| View::u32_le_at(body, at.checked_add(cg::COUNT)?))?
}

/// The offset after the lists that follow the secondary curves of a group.
fn curve_group_end(body: &[u8], at: usize) -> Option<usize> {
    let tail = body.get(at..)?;
    if View::u32_le_at(tail, cgt::FIRST)? != 0 || View::u32_le_at(tail, cgt::SECOND)? != 0 {
        return None;
    }
    let pairs = bounded_len(
        u64::from(View::u32_le_at(tail, cgt::PAIR_COUNT)?),
        8,
        tail.get(cgt::LEN..)?.len(),
    )?;
    let last = cgt::LEN.checked_add(pairs.checked_mul(8)?)?;
    (View::u32_le_at(tail, last)? == 0).then(|| at.checked_add(last)?.checked_add(4))?
}

/// The offset after `count` records that all read in full, each followed by
/// `trailer` bytes.
fn curve_records_end(body: &[u8], mut at: usize, count: u32, trailer: usize) -> Option<usize> {
    for _ in 0..count {
        let raw = body.get(at..)?;
        if raw.first() == Some(&0x67) {
            let direction = View::f64_le_at(raw, cl::DX)?.hypot(View::f64_le_at(raw, cl::DY)?);
            if (direction - 1.0).abs() > UNIT_LENGTH_TOLERANCE {
                return None;
            }
        }
        let (size, _) = curve_record(raw)?;
        at = at.checked_add(size)?.checked_add(trailer)?;
        body.get(..at)?;
    }
    Some(at)
}

/// The offset of the record after the unread record at `at`: the first offset
/// from which the other records and the lists of the group all read, and a
/// record or a group header follows. Zero words alone read as empty lists.
fn next_curve_record(
    body: &[u8],
    at: usize,
    remaining: u32,
    secondary: bool,
    last_group: bool,
) -> Option<usize> {
    let trailer = if secondary { SECONDARY_SELECTORS } else { 0 };
    let limit = body.len().min(at.checked_add(MAX_UNKNOWN_RECORD_BYTES)?);
    let shortest = cl::LEN.min(cc::LEN).min(ca::LEN).min(sp::LEN + 8 + st::LEN);
    (at.checked_add(1)?..limit).find(|&next| {
        let read = || {
            let mut proven = remaining > 0;
            let mut end = curve_records_end(body, next, remaining, trailer)?;
            if !secondary {
                let count = View::u32_le_at(body, end)?;
                proven |= count > 0;
                end = curve_records_end(body, end.checked_add(4)?, count, SECONDARY_SELECTORS)?;
            }
            let end = curve_group_end(body, end)?;
            if !last_group {
                let count = curve_group_count(body, end)?;
                let left = body.len().checked_sub(end.checked_add(cg::LEN)?)?;
                bounded_len(u64::from(count), shortest, left)?;
                proven = true;
            }
            proven.then_some(())
        };
        read().is_some()
    })
}

fn curve_table(body: &[u8], losses: &mut Vec<LossNote>) -> CurveTable {
    let mut table = CurveTable::default();
    let Some((mut at, groups)) = curve_groups(body) else {
        losses.push(Loss::DrawingCurveUnread.note("view table group list is unread"));
        return table;
    };
    let mut primary = 0_u64;
    let mut secondary = 0_u64;
    let mut skipped = 0_u64;
    let mut edges_read = true;
    let mut stop = None;
    'groups: for group in 0..groups {
        let after = groups - group - 1;
        let Some(count) = curve_group_count(body, at) else {
            edges_read = false;
            stop = Some(format!("{} curve groups are unread", groups - group));
            break;
        };
        at += cg::LEN;
        for (is_secondary, trailer) in [(false, 0), (true, SECONDARY_SELECTORS)] {
            let count = if is_secondary {
                let Some(count) = View::u32_le_at(body, at) else {
                    edges_read &= after == 0;
                    stop = Some(format!(
                        "secondary curve count is truncated; {after} later curve groups are unread"
                    ));
                    break 'groups;
                };
                at += 4;
                count
            } else {
                count
            };
            for index in 0..count {
                let raw = body.get(at..).unwrap_or_default();
                let record = curve_record(raw)
                    .or_else(|| {
                        edges_read &= is_secondary;
                        let record = curve_record_base(raw)?;
                        losses.push(Loss::DrawingCurveSegmentsUnread.note(
                            "display segments unread; readable geometry retained and base record boundary assumed",
                        ));
                        Some(record)
                    })
                    .filter(|(size, _)| raw.len() - size >= trailer);
                let Some((size, entries)) = record else {
                    let remaining = count - index - 1;
                    if let Some(next) =
                        next_curve_record(body, at, remaining, is_secondary, after == 0)
                    {
                        skipped += 1;
                        at = next;
                        continue;
                    }
                    edges_read &= after == 0;
                    stop = Some(format!(
                        "{} records skipped at unknown, invalid or truncated record; {after} later curve groups are unread",
                        count - index
                    ));
                    break 'groups;
                };
                if is_secondary {
                    secondary += 1;
                } else {
                    primary += 1;
                    if let Some(edge) = View::u32_le_at(raw, size - 4) {
                        let first = table.curves.len();
                        table.edges.entry(edge).or_default().extend(
                            (first..first + entries.len()).filter_map(|i| u32::try_from(i).ok()),
                        );
                    }
                }
                table.curves.extend(entries);
                at += size + trailer;
            }
        }
        let Some(end) = curve_group_end(body, at) else {
            if after > 0 {
                edges_read = false;
                stop = Some(format!(
                    "lists after a curve group are unread; {after} later curve groups are unread"
                ));
            }
            break;
        };
        at = end;
    }
    if !edges_read {
        table.edges.clear();
    }
    if skipped > 0 {
        losses.push(
            Loss::DrawingCurveUnread
                .note("unread records skipped; the next offset from which the group reads in full is assumed to end each record")
                .with_count(skipped),
        );
    }
    if let Some(reason) = stop {
        losses.push(Loss::DrawingCurveUnread.note(reason));
    }
    if primary > 0 {
        losses.push(
            Loss::DrawingCurveEdgeUnread
                .note("model identifier has no drawing curve identity field")
                .with_count(primary),
        );
        losses.push(
            Loss::DrawingCurveAssumed
                .note("display selector 1 selects visible, 2 and 3 hidden, and 4, 10 and 11 undrawn geometry; an interval with selector 0 is undrawn; a nonzero spline weight word selects one weight for each pole; auxiliary fields remain unresolved")
                .with_count(primary),
        );
    }
    if secondary > 0 {
        losses.push(Loss::DrawingCurveAssumed.note("secondary curve list selects silhouettes; the final selector states display as in the primary list; trailing selector semantics are unresolved").with_count(secondary));
    }
    table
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

fn curve_record_base(raw: &[u8]) -> Option<(usize, Vec<DrawingCurve>)> {
    let read = |at| View::f64_le_at(raw, at);
    let point = |x, y| FiniteVector::new([x, y]);
    let mut geometries = Vec::new();
    let size;
    match *raw.first()? {
        0x67 => {
            size = cl::LEN;
            let x = read(cl::X)? * 1000.0;
            let y = read(cl::Y)? * 1000.0;
            let first = read(cl::PARAMETER_START)? * 1000.0;
            let last = read(cl::PARAMETER_END)? * 1000.0;
            geometries.push((
                DrawingCurveGeometry::Line {
                    start: point(x + read(cl::DX)? * first, y + read(cl::DY)? * first)?,
                    end: point(x + read(cl::DX)? * last, y + read(cl::DY)? * last)?,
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
                geometries.push((make(Some(arc_parameters(raw)?))?, None));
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
                    geometries.push((
                        make(Some([start, end]))?,
                        interval_display(*raw.get(cs::LEN + i)?).0,
                    ));
                    start = end;
                }
            } else {
                size = cc::LEN;
                geometries.push((make(None)?, None));
            }
        }
        0x7f => {
            use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
            let count = bounded_len(
                u64::from(View::u32_le_at(raw, sp::COUNT)?),
                16,
                raw.get(sp::LEN..)?.len(),
            )?;
            let (weights, knot_count_at) = spline_weights(raw, count)?;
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
                points.push([
                    read(sp::LEN + i * 16)? * 1000.0,
                    read(sp::LEN + i * 16 + 8)? * 1000.0,
                ]);
            }
            let mut knots = Vec::new();
            for i in 0..knot_count {
                knots.push(read(knots_at + i * 8)?);
            }
            let nurbs = PcurveNurbs::new(
                order.checked_sub(1)?,
                knots,
                spline_poles(&points, weights.as_deref())?,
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

/// The pole weights of a spline record and the offset of its knot count. A
/// polynomial spline has a zero weight word and no weights.
fn spline_weights(raw: &[u8], poles: usize) -> Option<(Option<Vec<f64>>, usize)> {
    let word = sp::LEN.checked_add(poles.checked_mul(16)?)?;
    let first = word.checked_add(4)?;
    if View::u32_le_at(raw, word)? == 0 {
        return Some((None, first));
    }
    let bytes = poles.checked_mul(8)?;
    let end = first.checked_add(bytes)?;
    raw.get(first..end)?;
    let weights = (0..poles)
        .map(|i| View::f64_le_at(raw, first + i * 8).filter(|w| w.is_finite() && *w > 0.0))
        .collect::<Option<Vec<_>>>()?;
    Some((Some(weights), end))
}

fn spline_poles(
    points: &[[f64; 2]],
    weights: Option<&[f64]>,
) -> Option<cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles> {
    use cadmpeg_ir::geometry::pcurve::{PcurveNurbsPoles, WeightedPole2};
    use cadmpeg_ir::math::Point2;
    let point = |p: &[f64; 2]| Point2::new(p[0], p[1]);
    let Some(weights) = weights else {
        return Some(PcurveNurbsPoles::Polynomial {
            points: points.iter().map(point).collect(),
        });
    };
    let points = points
        .iter()
        .zip(weights)
        .map(|(p, &weight)| {
            Some(WeightedPole2 {
                point: point(p),
                weight: cadmpeg_ir::scalar::NonZeroReal::new(weight)?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(PcurveNurbsPoles::Rational { points })
}

fn arc_parameters(raw: &[u8]) -> Option<[f64; 2]> {
    let start = View::f64_le_at(raw, ca::START)?;
    let mut end = View::f64_le_at(raw, ca::END)?;
    let counterclockwise = *raw.get(cp::FLAG)? != 0;
    if counterclockwise && end < start {
        end += std::f64::consts::TAU;
    }
    if !counterclockwise && end > start {
        end -= std::f64::consts::TAU;
    }
    Some([start, end])
}

/// Whether a final curve selector draws its geometry, and the hidden-line class
/// that it states.
fn curve_display(selector: u8) -> (Option<bool>, Option<CurveVisibility>) {
    match selector {
        1 => (Some(true), Some(CurveVisibility::Visible)),
        2 | 3 => (Some(true), Some(CurveVisibility::Hidden)),
        4 | 10 | 11 => (Some(false), None),
        _ => (None, None),
    }
}

/// The display of a curve interval. An interval also has the undrawn value 0.
fn interval_display(selector: u8) -> (Option<bool>, Option<CurveVisibility>) {
    if selector == 0 {
        return (Some(false), None);
    }
    curve_display(selector)
}

fn curve_record(raw: &[u8]) -> Option<(usize, Vec<DrawingCurve>)> {
    let kind = *raw.first()?;
    let edge = match kind {
        0x67 => cl::LEN.checked_sub(4)?,
        0x73 => cc::LEN.checked_sub(4)?,
        0x74 => ca::LEN.checked_sub(4)?,
        0x7f => {
            let poles = bounded_len(
                u64::from(View::u32_le_at(raw, sp::COUNT)?),
                16,
                raw.get(sp::LEN..)?.len(),
            )?;
            let (_, knot_count_at) = spline_weights(raw, poles)?;
            let knots_at = knot_count_at.checked_add(4)?;
            let knots = bounded_len(
                u64::from(View::u32_le_at(raw, knot_count_at)?),
                8,
                raw.get(knots_at..)?.len(),
            )?;
            knots_at
                .checked_add(knots.checked_mul(8)?)?
                .checked_add(st::LEN.checked_sub(4)?)?
        }
        _ => return None,
    };
    let selector = *raw.get(edge.checked_sub(1)?)?;
    if selector != 6 {
        let (size, mut curves) = curve_record_base(raw)?;
        let (displayed, visibility) = curve_display(selector);
        for curve in &mut curves {
            curve.displayed = displayed;
            curve.visibility = visibility;
        }
        return Some((size, curves));
    }
    let count = bounded_len(
        u64::from(View::u32_le_at(raw, edge)?),
        1,
        raw.get(edge.checked_add(4)?..)?.len(),
    )?;
    if count < 2 {
        return None;
    }
    let display = edge.checked_add(4)?;
    let parameters = display.checked_add(count)?;
    let identifier = parameters.checked_add(count.checked_sub(1)?.checked_mul(8)?)?;
    let size = identifier.checked_add(4)?;
    raw.get(..size)?;
    let mut base = raw.get(..edge)?.to_vec();
    *base.last_mut()? = 1;
    base.extend_from_slice(raw.get(identifier..size)?);
    let (_, mut entries) = curve_record_base(&base)?;
    let geometry = entries.pop()?.geometry;
    let (first, last) = match &geometry {
        DrawingCurveGeometry::Line { .. } => (
            View::f64_le_at(raw, cl::PARAMETER_START)?,
            View::f64_le_at(raw, cl::PARAMETER_END)?,
        ),
        DrawingCurveGeometry::Ellipse { .. } if kind == 0x74 => {
            let [first, last] = arc_parameters(raw)?;
            (first, last)
        }
        DrawingCurveGeometry::Circle { .. } | DrawingCurveGeometry::Ellipse { .. } => {
            (0.0, std::f64::consts::TAU)
        }
        DrawingCurveGeometry::Arc { .. } => {
            let [first, last] = arc_parameters(raw)?;
            (first, last)
        }
        DrawingCurveGeometry::Nurbs { nurbs } => {
            let knots: Vec<_> = nurbs.knots().as_slice().to_vec();
            let degree = usize::try_from(nurbs.degree()).ok()?;
            (
                *knots.get(degree)?,
                *knots.get(knots.len().checked_sub(degree.checked_add(1)?)?)?,
            )
        }
        DrawingCurveGeometry::Polyline { .. } => return None,
    };
    let mut start = first;
    let mut curves = Vec::new();
    for index in 0..count {
        let mut end = if index + 1 == count {
            last
        } else {
            View::f64_le_at(raw, parameters.checked_add(index.checked_mul(8)?)?)?
        };
        if kind == 0x74 {
            if last > first && end < start {
                end += std::f64::consts::TAU;
            }
            if last < first && end > start {
                end -= std::f64::consts::TAU;
            }
        }
        if !start.is_finite()
            || !end.is_finite()
            || (last >= first && end < start)
            || (last < first && end > start)
            || start < first.min(last)
            || start > first.max(last)
            || end < first.min(last)
            || end > first.max(last)
        {
            return None;
        }
        let geometry = trim_curve(&geometry, raw, start, end)?;
        let (displayed, visibility) = interval_display(*raw.get(display + index)?);
        curves.push(DrawingCurve {
            geometry,
            displayed,
            visibility,
            source: None,
        });
        start = end;
    }
    Some((size, curves))
}

fn trim_curve(
    geometry: &DrawingCurveGeometry,
    raw: &[u8],
    start: f64,
    end: f64,
) -> Option<DrawingCurveGeometry> {
    let point = |x, y| FiniteVector::new([x, y]);
    match geometry {
        DrawingCurveGeometry::Line { .. } => {
            let x = View::f64_le_at(raw, cl::X)? * 1000.0;
            let y = View::f64_le_at(raw, cl::Y)? * 1000.0;
            let dx = View::f64_le_at(raw, cl::DX)? * 1000.0;
            let dy = View::f64_le_at(raw, cl::DY)? * 1000.0;
            Some(DrawingCurveGeometry::Line {
                start: point(x + dx * start, y + dy * start)?,
                end: point(x + dx * end, y + dy * end)?,
            })
        }
        DrawingCurveGeometry::Circle { center, radius }
        | DrawingCurveGeometry::Arc { center, radius, .. } => {
            let rotation = View::f64_le_at(raw, cp::ROTATION)?;
            let [x, y] = center.get();
            let at = |t: f64| {
                point(
                    x + radius.get() * (t + rotation).cos(),
                    y + radius.get() * (t + rotation).sin(),
                )
            };
            Some(DrawingCurveGeometry::Arc {
                center: *center,
                radius: *radius,
                start: at(start)?,
                middle: at(f64::midpoint(start, end))?,
                end: at(end)?,
            })
        }
        DrawingCurveGeometry::Ellipse {
            center,
            major,
            radii,
            ..
        } => Some(DrawingCurveGeometry::Ellipse {
            center: *center,
            major: *major,
            radii: *radii,
            range: Some([Angle::new(start)?, Angle::new(end)?]),
        }),
        DrawingCurveGeometry::Nurbs { .. } => {
            trim_spline(raw, start, end).map(|nurbs| DrawingCurveGeometry::Nurbs { nurbs })
        }
        DrawingCurveGeometry::Polyline { .. } => None,
    }
}

fn trim_spline(
    raw: &[u8],
    start: f64,
    end: f64,
) -> Option<cadmpeg_ir::geometry::pcurve::PcurveNurbs> {
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
    let count = bounded_len(
        u64::from(View::u32_le_at(raw, sp::COUNT)?),
        16,
        raw.get(sp::LEN..)?.len(),
    )?;
    let (weights, count_at) = spline_weights(raw, count)?;
    let mut points = (0..count)
        .map(|i| {
            let weight = weights.as_ref().map_or(Some(1.0), |w| w.get(i).copied())?;
            Some([
                View::f64_le_at(raw, sp::LEN + i * 16)? * 1000.0 * weight,
                View::f64_le_at(raw, sp::LEN + i * 16 + 8)? * 1000.0 * weight,
                weight,
            ])
        })
        .collect::<Option<Vec<_>>>()?;
    let knots_at = count_at.checked_add(4)?;
    let count = bounded_len(
        u64::from(View::u32_le_at(raw, count_at)?),
        8,
        raw.get(knots_at..)?.len(),
    )?;
    let mut knots = (0..count)
        .map(|i| View::f64_le_at(raw, knots_at + i * 8))
        .collect::<Option<Vec<_>>>()?;
    let tail = knots_at.checked_add(count.checked_mul(8)?)?;
    let degree = usize::from(*raw.get(tail + st::ORDER)?).checked_sub(1)?;
    for parameter in [start, end] {
        while knots.iter().filter(|k| **k == parameter).count() <= degree {
            let span = knots
                .iter()
                .rposition(|k| *k <= parameter)?
                .min(points.len().checked_sub(1)?);
            let multiplicity = knots.iter().filter(|k| **k == parameter).count();
            let mut inserted = Vec::new();
            for i in 0..=points.len() {
                let point = if i <= span.checked_sub(degree)? {
                    *points.get(i)?
                } else if i > span.checked_sub(multiplicity)? {
                    *points.get(i.checked_sub(1)?)?
                } else {
                    let alpha =
                        (parameter - *knots.get(i)?) / (*knots.get(i + degree)? - *knots.get(i)?);
                    let a = points.get(i.checked_sub(1)?)?;
                    let b = points.get(i)?;
                    [
                        (1.0 - alpha) * a[0] + alpha * b[0],
                        (1.0 - alpha) * a[1] + alpha * b[1],
                        (1.0 - alpha) * a[2] + alpha * b[2],
                    ]
                };
                inserted.push(point);
            }
            knots.insert(span + 1, parameter);
            points = inserted;
        }
    }
    let first = knots.iter().position(|k| *k == start)?;
    let last = knots.iter().position(|k| *k == end)?;
    let points = points.get(first..last)?;
    let poles: Vec<_> = points.iter().map(|p| [p[0] / p[2], p[1] / p[2]]).collect();
    let trimmed_weights: Option<Vec<_>> = weights.map(|_| points.iter().map(|p| p[2]).collect());
    let knots = knots
        .get(first..last.checked_add(degree.checked_add(1)?)?)?
        .to_vec();
    PcurveNurbs::new(
        u32::try_from(degree).ok()?,
        knots,
        spline_poles(&poles, trimmed_weights.as_deref())?,
        false,
    )
    .ok()
}

const TEXT_BOX_CLASS: &str = "CLSID_JTextBox";
const BALLOON_CLASS: &str = "CLSID_JBalloon";

/// The counted UTF-16 text of a text box or a balloon (§14.7).
fn annotation_text(class: &str, bytes: &[u8]) -> Option<String> {
    use crate::layout::{drawing_balloon_text as balloon, drawing_note_text as note};
    let (start, count) = match class {
        TEXT_BOX_CLASS => (note::LEN, View::u32_le_at(bytes, note::COUNT)?),
        BALLOON_CLASS => (
            balloon::LEN,
            u32::from(View::u16_le_at(bytes, balloon::COUNT)?),
        ),
        _ => return None,
    };
    let count = bounded_len(u64::from(count), 2, bytes.get(start..)?.len())?;
    let mut units = (0..count)
        .map(|index| View::u16_le_at(bytes, start + 2 * index))
        .collect::<Option<Vec<_>>>()?;
    if class == BALLOON_CLASS && (units.pop() != Some(0) || units.contains(&0)) {
        return None;
    }
    let text = String::from_utf16(&units)
        .ok()?
        .trim_end_matches('\0')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    (!text.trim().is_empty()).then_some(text)
}

/// The position of a text box in the frame of its sheet, in millimetres.
fn text_box_position(bytes: &[u8]) -> Option<FiniteVector<2>> {
    use crate::layout::drawing_note_text as note;
    FiniteVector::new([
        View::f64_le_at(bytes, note::X)? * 1000.0,
        View::f64_le_at(bytes, note::Y)? * 1000.0,
    ])
}

/// The working sheets that show each object of a background sheet (§14.7): a
/// working sheet names a wrapper, and the wrapper names the background sheet.
fn background_owners(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    direct: &BTreeMap<u32, Vec<DrawingId>>,
) -> BTreeMap<u32, Vec<DrawingId>> {
    let mut owners: BTreeMap<u32, Vec<DrawingId>> = BTreeMap::new();
    for wrapper in cluster.objects().filter(|object| {
        types.class_name(object.form, object.flags) == Some("CLSID_JBackgroundSheetWrapper")
    }) {
        let Some(sheets) = direct.get(&wrapper.id) else {
            continue;
        };
        let Some(background) = View::u32_le_at(
            wrapper.bytes,
            crate::layout::drawing_background_wrapper::SHEET,
        )
        .and_then(|id| cluster.object(id))
        .filter(|object| types.class_name(object.form, object.flags) == Some("JSheet Object")) else {
            continue;
        };
        for reference in sheet_references(background.bytes) {
            owners
                .entry(reference)
                .or_default()
                .extend(sheets.iter().cloned());
        }
    }
    for sheets in owners.values_mut() {
        sheets.sort();
        sheets.dedup();
    }
    owners
}

/// State the text boxes and balloons that one working sheet lists, and those
/// of a background sheet once on each working sheet that shows it. The others
/// are counted in one loss for each class.
fn annotations(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    [direct, background]: [&BTreeMap<u32, Vec<DrawingId>>; 2],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    use cadmpeg_ir::pmi::PresentationForm;
    let mut unplaced = [0_usize; 2];
    for object in cluster.objects() {
        let (class, loss, form, at) = match types.class_name(object.form, object.flags) {
            Some(TEXT_BOX_CLASS) => (
                TEXT_BOX_CLASS,
                Loss::DrawingNoteUnread,
                PresentationForm::Note,
                text_box_position(object.bytes),
            ),
            Some(BALLOON_CLASS) => (
                BALLOON_CLASS,
                Loss::DrawingBalloonUnread,
                PresentationForm::Balloon { tip: None },
                None,
            ),
            _ => continue,
        };
        let inherited = background.get(&object.id);
        let (mut sheets, through_background) = match direct.get(&object.id).map(Vec::as_slice) {
            Some([_, _, ..]) => (Vec::new(), false),
            working => (
                working
                    .into_iter()
                    .flatten()
                    .chain(inherited.into_iter().flatten())
                    .cloned()
                    .collect::<Vec<_>>(),
                inherited.is_some(),
            ),
        };
        sheets.sort();
        sheets.dedup();
        if sheets.is_empty() {
            unplaced[usize::from(class == BALLOON_CLASS)] += 1;
            continue;
        }
        let Some(text) = annotation_text(class, object.bytes) else {
            losses.push(loss.note(format!(
                "the text of object {:#x} is empty, truncated or invalid",
                object.id
            )));
            continue;
        };
        losses.push(Loss::DrawingAnnotationAssumed.note(format!(
            "object {:#x}: the counted text is read as the displayed text{}{}{}; the rotation, \
             text height and leader are unread",
            object.id,
            if class == BALLOON_CLASS {
                " of the balloon form whose count at offset 65 ends at a terminal NUL"
            } else {
                ""
            },
            if at.is_some() {
                " and the stored point as its sheet position"
            } else {
                ", and its position is unread"
            },
            if through_background {
                "; the working sheet is assumed to show its background sheet in its own frame"
            } else {
                ""
            }
        )));
        for (copy, sheet) in (0_u64..).zip(&sheets) {
            let mut presentation = Presentation::new(
                Some(text.clone()),
                Some(Placement::Drawing {
                    on: sheet.clone(),
                    at,
                    rotation: None,
                }),
                Vec::new(),
            );
            presentation.form = Some(form.clone());
            ir.model.pmi.push(PmiAnnotation::new(
                PmiId::compose(
                    &cadmpeg_ir::identity_namespace!("solidedge", "drawing", "annotation"),
                    (copy << 32) | u64::from(object.id),
                ),
                Vec::new(),
                PmiDefinition::Presentation(presentation),
            ));
        }
    }
    let [boxes, balloons] = unplaced;
    if boxes > 0 {
        losses.push(Loss::DrawingNoteUnread.note(format!(
            "{boxes} text box(es) that not exactly one working sheet lists are not stated"
        )));
    }
    if balloons > 0 {
        losses.push(Loss::DrawingBalloonUnread.note(format!(
            "{balloons} balloon(s) that not exactly one working sheet lists are not stated"
        )));
    }
}
