// SPDX-License-Identifier: Apache-2.0
//! Separate attached-plate and bend history operations.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::{
    decode::{unique_index, DecodeContext},
    CodecError,
};
use cadmpeg_ir::design::ids::FeatureId;

use super::{
    flange::Flange,
    operands::{self, JOINED_EDGE_SLOT, SELECTION_LIST_SLOT},
    refusal::{require, PlateError, PlateRefusal, Refuse},
    style::Style,
};
use crate::feature::maps::ProfileRead;
use crate::feature::node::Node;
use crate::feature::operation::{
    operands::{Bend, EdgeRead, GeneratedEdge, InputEdge, UnattachedPlate},
    Operation, Operations,
};
use crate::feature::result::FeatureResult;
use crate::feature::{
    body_result, edge_selection::historical, feature_result, length_reference, resolve_property,
    FeatureInventory, HistoryItem, PmDcFeature, PmDcFeatureLabel, PmDcFeatureProperty,
    PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily, ProjectionIndex,
};
use crate::sketch::read::SketchAxes;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Members {
    pub(crate) sketch: u32,
    pub(crate) plate: u32,
    pub(crate) bend: u32,
    pub(crate) corner: u32,
}

pub(crate) fn members(
    flange: &Flange,
    features: &[PmDcFeature],
    labels: &[PmDcFeatureLabel],
    is_sketch: impl Fn(u32) -> bool,
) -> Option<Members> {
    let token = flange.identity.segment_token.as_str();
    let label_of = |record| {
        let mut found = labels.iter().filter(|label| {
            label.identity.segment_token.as_str() == token
                && label.header.owner.record_ordinal() == Some(record)
        });
        let first = found.next()?;
        found.next().is_none().then_some(first)
    };
    let [sketch, plate, bend, corner] = label_of(flange.identity.record_ordinal)?
        .participants
        .references()
    else {
        return None;
    };
    let children = flange.children.references();
    if children.len() != 3
        || !children
            .iter()
            .zip([plate, bend, corner])
            .all(|(a, b)| operands::same(*a, *b))
    {
        return None;
    }
    let (sketch, plate, bend, corner) = (
        sketch.record_ordinal()?,
        plate.record_ordinal()?,
        bend.record_ordinal()?,
        corner.record_ordinal()?,
    );
    if !is_sketch(sketch)
        || ![
            (plate, crate::feature::PLATE_CLASS_ID),
            (bend, super::BEND_CLASS),
            (corner, super::CORNER_CLASS),
        ]
        .into_iter()
        .all(|(record, class)| {
            features
                .iter()
                .filter(|feature| {
                    feature.identity.segment_token.as_str() == token
                        && feature.identity.record_ordinal == record
                })
                .count()
                == 1
                && label_of(record).is_some_and(|label| label.class_id() == class)
        })
    {
        return None;
    }
    Some(Members {
        sketch,
        plate,
        bend,
        corner,
    })
}

pub(in crate::feature) fn profiles<'a>(
    inventory: &'a FeatureInventory,
    sketches: &HashSet<(&str, u32)>,
) -> HashMap<(&'a str, u32), u32> {
    unique_index(inventory.sheet_metal_flanges.iter().filter_map(|flange| {
        let token = flange.identity.segment_token.as_str();
        let member = members(flange, &inventory.features, &inventory.labels, |ordinal| {
            sketches.contains(&(token, ordinal))
        })?;
        Some(((token, member.plate), member.sketch))
    }))
    .into_iter()
    .filter_map(|(key, value)| value.map(|value| (key, value)))
    .collect()
}

pub(crate) fn style<'a>(styles: &'a [Style], token: &str) -> Option<&'a Style> {
    let mut candidates = styles
        .iter()
        .filter(|style| style.identity.segment_token.as_str() == token);
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first)
}

/// Whether a plate slot holds the null reference.
fn slot_is_null(source: &PmDcFeature, slot: usize) -> bool {
    source
        .properties
        .references()
        .get(slot)
        .is_some_and(|reference| reference.index() == 0)
}

/// The edge collections that hold the attachment edges of a plate.
///
/// A plate with a slot-12 selection list selects its edges through that list.
/// A 17-property plate with a null slot 12 and a slot-5 edge collection of one
/// edge item selects the joined edge through that collection. A plate with
/// null slots 5 and 12 stores no attachment selection.
fn attachment_collections<'a>(
    source: &PmDcFeature,
    index: &'a ProjectionIndex<'a>,
) -> Result<(&'a PmDcFeatureProperty, Vec<&'a PmDcFeatureProperty>), PlateRefusal> {
    let token = source.identity.segment_token.as_str();
    if slot_is_null(source, SELECTION_LIST_SLOT) {
        return match (
            operands::PlateForm::of(source),
            slot_is_null(source, JOINED_EDGE_SLOT),
        ) {
            (Some(_), true) => Err(PlateRefusal::AttachmentNotStored),
            (Some(operands::PlateForm::Collection), false) => {
                let collection = crate::feature::slot_property(source, JOINED_EDGE_SLOT, index)
                    .refuse(PlateRefusal::SelectionList)?;
                match &collection.kind {
                    PmDcFeaturePropertyKind::References {
                        family: PmDcFeatureReferenceFamily::EdgeCollection,
                        items,
                    } if items.references().len() == 1 => Ok((collection, vec![collection])),
                    _ => Err(PlateRefusal::SelectionList),
                }
            }
            _ => Err(PlateRefusal::SelectionList),
        };
    }
    let selection = crate::feature::slot_property(source, SELECTION_LIST_SLOT, index)
        .refuse(PlateRefusal::SelectionList)?;
    let PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::SheetMetalAttachmentSelections,
        items,
    } = &selection.kind
    else {
        return Err(PlateRefusal::SelectionList);
    };
    let mut collections = Vec::new();
    for reference in items.references() {
        let wrapper = resolve_property(token, reference.index(), index)
            .refuse(PlateRefusal::SelectionList)?;
        let Some(super::SheetMetalProperty::EdgeSelection { edges: collection }) =
            operands::sheet(wrapper)
        else {
            return Err(PlateRefusal::SelectionList);
        };
        let collection = resolve_property(token, collection.index(), index)
            .refuse(PlateRefusal::SelectionList)?;
        if !matches!(
            collection.kind,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::EdgeCollection,
                ..
            }
        ) {
            return Err(PlateRefusal::SelectionList);
        }
        collections.push(collection);
    }
    Ok((selection, collections))
}

/// The selected edges as generated edge names, when every edge item names
/// one distinct generated edge.
fn generated_attachment(
    collections: &[&PmDcFeatureProperty],
    index: &ProjectionIndex<'_>,
) -> Option<Vec<GeneratedEdge>> {
    let mut edges = Vec::new();
    for collection in collections {
        let EdgeRead::Generated {
            edges: resolved, ..
        } = crate::feature::edge_selection::resolve(collection, index)
        else {
            return None;
        };
        for edge in resolved {
            if edges.contains(&edge) {
                return None;
            }
            edges.push(edge);
        }
    }
    Some(edges)
}

/// The selected edges as stored input revisions: each edge item names a
/// direct selector whose matching attribute selects one edge geometry, and
/// no two selectors select the same owner.
fn historical_attachment(
    source: &PmDcFeature,
    collections: &[&PmDcFeatureProperty],
    index: &ProjectionIndex<'_>,
    inventory: &FeatureInventory,
) -> Result<Option<Vec<InputEdge>>, CodecError> {
    let token = source.identity.segment_token.as_str();
    let mut owners = HashSet::new();
    let mut selectors = HashSet::new();
    let mut body = None::<&historical::StoredSelector>;
    let mut edges = Vec::new();
    for collection in collections {
        let Some(selected) = historical::selection_sources(collection, |reference| {
            resolve_property(token, reference.index(), index)
        }) else {
            return Ok(None);
        };
        for (item, selected) in selected {
            let key = (token.to_owned(), selected);
            if !selectors.insert(selected) {
                return Ok(None);
            }
            let stored: Vec<_> = inventory
                .edge_inputs
                .selectors
                .iter()
                .filter(|selector| selector.source == selected)
                .collect();
            if let [selector] = stored.as_slice() {
                if !selector.selects_item(item)
                    || body.is_some_and(|body| !body.same_body(selector))
                {
                    return Ok(None);
                }
                body = Some(selector);
            }
            let Some(edge) = inventory.edge_inputs.historical.get(&key) else {
                if stored.len() != 1 {
                    return Ok(None);
                }
                let Some(sample) = inventory.edge_inputs.geometry.get(&key) else {
                    return Ok(None);
                };
                edges.push(InputEdge {
                    id: historical::edge_id(token, selected)?,
                    selector: selected,
                    sample: sample.clone(),
                });
                continue;
            };
            if edge.item != item
                || !owners.insert(edge.owner)
                || !inventory
                    .edge_inputs
                    .historical_generators
                    .contains_key(&key)
            {
                return Ok(None);
            }
            edges.push(InputEdge {
                id: historical::edge_id(token, selected)?,
                selector: selected,
                sample: edge.geometry.clone(),
            });
        }
    }
    Ok(Some(edges))
}

/// The attachment edges of a plate. A generated edge name proves the edge
/// and its producer; otherwise every edge needs a stored input revision.
fn attachment(
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
    inventory: &FeatureInventory,
) -> Result<EdgeRead, PlateError> {
    let (selection, collections) = attachment_collections(source, index)?;
    if let Some(edges) = generated_attachment(&collections, index) {
        require(!edges.is_empty(), PlateRefusal::EdgeName)?;
        return Ok(EdgeRead::Generated {
            edges,
            native: selection.id(),
        });
    }
    let edges = historical_attachment(source, &collections, index, inventory)?
        .refuse(PlateRefusal::EdgeName)?;
    require(!edges.is_empty(), PlateRefusal::EdgeName)?;
    Ok(EdgeRead::Historical {
        edges,
        native: selection.id(),
    })
}

fn attachment_geometry(
    attachment: &EdgeRead,
    token: &str,
    inputs: &[u32],
    inventory: &FeatureInventory,
) -> bool {
    inputs.iter().all(|source| {
        let key = (token.to_owned(), *source);
        match attachment {
            EdgeRead::Generated { .. } => true,
            EdgeRead::Historical { .. } => {
                inventory.edge_inputs.historical.contains_key(&key)
                    || inventory.edge_inputs.geometry.contains_key(&key)
            }
            EdgeRead::Native(_) => false,
        }
    })
}

pub(in crate::feature) fn project_plate(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
    inventory: &FeatureInventory,
) -> Result<FeatureResult, PlateError> {
    let token = source.identity.segment_token.as_str();
    let attachment = attachment(source, index, inventory)?;
    let inputs = operands::selection_sources(source, |reference| {
        resolve_property(token, reference.index(), index)
    })
    .refuse(PlateRefusal::SelectionList)?;
    require(
        attachment_geometry(&attachment, token, &inputs, inventory),
        PlateRefusal::InputGeometry,
    )?;
    let sketch_ordinal = *index
        .plate_sketches
        .get(&(token, source.identity.record_ordinal))
        .refuse(PlateRefusal::ProfileSketch)?;
    let sketch = index
        .sketches
        .get(&(token, sketch_ordinal))
        .and_then(Option::as_ref)
        .refuse(PlateRefusal::ProfileSketch)?;
    let sketch = index
        .sketch_ids
        .get(sketch.id().as_str())
        .and_then(|id| index.sketches_by_id.get(id.as_str()))
        .refuse(PlateRefusal::ProfileSketch)?;
    let profile = index
        .profiles
        .whole_sketch(token, sketch_ordinal, sketch)
        .refuse(PlateRefusal::Profile)?;
    let values = plate_values(source, &sketch.axes, index, inventory)?;
    let result = plate_result(ctx, source, index)
        .refuse(PlateRefusal::Result)?
        .map_err(PlateError::Codec)?;
    ctx.charge_entities(1, "project Inventor attached plate")?;
    let operation = Operation::AttachedPlate {
        profile,
        thickness: values.thickness,
        side: values.side,
        attachment,
    };
    index.note_operation(&source.id(), operation);
    Ok(result)
}

/// The result of a plate or its paired bend, from the slot its form assigns.
fn form_result(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    form: operands::PlateForm,
    bend: bool,
    index: &ProjectionIndex<'_>,
) -> Option<Result<FeatureResult, CodecError>> {
    let slot = if bend {
        form.bend_result_slot()
    } else {
        form.result_slot()
    };
    match form {
        operands::PlateForm::Body => body_result(ctx, source, slot, index),
        operands::PlateForm::Collection => feature_result(ctx, source, slot, index),
    }
}

fn plate_result(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
) -> Option<Result<FeatureResult, CodecError>> {
    form_result(ctx, source, operands::PlateForm::of(source)?, false, index)
}

pub(in crate::feature) fn project_partial_plate(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
    inventory: &FeatureInventory,
) -> Option<Result<FeatureResult, CodecError>> {
    let token = source.identity.segment_token.as_str();
    let control = plate_attachment(source, |reference| {
        resolve_property(token, reference.index(), index)
    })?;
    let selection = match attachment(source, index, inventory) {
        Ok(selection) => Some(selection),
        Err(PlateError::Refused(_)) => None,
        Err(PlateError::Codec(error)) => return Some(Err(error)),
    };
    let profile = partial_plate_profile(source, index)?;
    let thickness = cadmpeg_ir::scalar::PositiveLength::try_from(crate::feature::length_parameter(
        source, 3, index,
    )?)
    .ok()?;
    let side = crate::feature::plate_side(source, index);
    let result = match plate_result(ctx, source, index)? {
        Ok(result) => result,
        Err(error) => return Some(Err(error)),
    };
    if let Err(error) = ctx.charge_entities(1, "project Inventor face with unread attachment") {
        return Some(Err(error));
    }
    index.note_operation(
        &source.id(),
        Operation::WallWithUnreadAttachment {
            profile,
            thickness,
            side,
            attachment: control.id(),
            selection,
        },
    );
    Some(Ok(result))
}

fn partial_plate_profile(source: &PmDcFeature, index: &ProjectionIndex<'_>) -> Option<ProfileRead> {
    let token = source.identity.segment_token.as_str();
    let selection = crate::feature::slot_property(source, 0, index)?;
    let native = || ProfileRead::Native(selection.id());
    let Some(ordinal) = index
        .plate_sketches
        .get(&(token, source.identity.record_ordinal))
        .copied()
    else {
        return Some(native());
    };
    let Some(source_sketch) = index
        .sketches
        .get(&(token, ordinal))
        .and_then(Option::as_ref)
    else {
        return Some(native());
    };
    let link = match &selection.kind {
        crate::feature::PmDcFeaturePropertyKind::ProfileSelection { entity_link, .. } => {
            entity_link.index().checked_sub(1)
        }
        _ => None,
    };
    Some(
        index
            .sketch_ids
            .get(source_sketch.id().as_str())
            .and_then(|id| index.sketches_by_id.get(id.as_str()))
            .and_then(|sketch| {
                link.and_then(|link| index.profiles.material(token, ordinal, sketch, &[link]))
                    .or_else(|| index.profiles.whole_sketch(token, ordinal, sketch))
            })
            .unwrap_or_else(|| ProfileRead::Native(source_sketch.id())),
    )
}

fn plate_attachment<'a>(
    source: &PmDcFeature,
    property: impl Fn(crate::pmdc::PmDcReference) -> Option<&'a PmDcFeatureProperty>,
) -> Option<&'a PmDcFeatureProperty> {
    let slots = source.properties.references();
    let form = operands::PlateForm::of(source)?;
    if form == operands::PlateForm::Collection
        && !matches!(
            property(slots[16]).map(|property| &property.kind),
            Some(PmDcFeaturePropertyKind::Enumeration {
                family: crate::feature::PmDcFeatureEnumFamily::PartOperation,
                type_value: 5,
                value: 3,
            })
        )
    {
        return None;
    }
    let attachment = property(slots[4])?;
    matches!(
        operands::sheet(attachment),
        Some(super::SheetMetalProperty::Attachment { .. })
    )
    .then_some(attachment)
}

/// The one plate of `walls` that stores no attachment selection and whose wall
/// the bend `source` joins to the sheet. `walls` gives the design feature of
/// each plate record that precedes the bend.
fn unattached_plate(
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
    inventory: &FeatureInventory,
    walls: impl Fn(&PmDcFeature) -> Option<FeatureId>,
) -> Option<UnattachedPlate> {
    let token = source.identity.segment_token.as_str();
    let mut pairs = inventory.features.iter().filter_map(|plate| {
        let attachment = operands::unattached_bend(plate, source, |reference| {
            resolve_property(token, reference.index(), index)
        })?;
        Some((plate, attachment))
    });
    let (Some((plate, attachment)), None) = (pairs.next(), pairs.next()) else {
        return None;
    };
    Some(UnattachedPlate {
        plate: walls(plate)?,
        attachment: attachment.id(),
    })
}

pub(in crate::feature) fn project_bend_with_unread_line(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
    inventory: &FeatureInventory,
    walls: impl Fn(&PmDcFeature) -> Option<FeatureId>,
) -> Option<Result<FeatureResult, CodecError>> {
    let form = match source.properties.references().len() {
        9 => operands::PlateForm::Body,
        11 => operands::PlateForm::Collection,
        _ => return None,
    };
    let token = source.identity.segment_token.as_str();
    let inside_radius = cadmpeg_ir::scalar::NonNegativeLength::new(
        crate::feature::length_parameter(source, 1, index)?.get(),
    )?;
    let result = match form_result(ctx, source, form, true, index)? {
        Ok(result) => result,
        Err(error) => return Some(Err(error)),
    };
    if let Err(error) = ctx.charge_entities(1, "project Inventor bend with unread line") {
        return Some(Err(error));
    }
    index.note_operation(
        &source.id(),
        Operation::BendWithUnreadLine {
            native: source.id(),
            inside_radius,
            plate: unattached_plate(source, index, inventory, walls),
            controls: operands::bend_controls(
                source,
                style(&inventory.sheet_metal_styles, token),
                |reference| resolve_property(token, reference.index(), index),
                |reference| length_reference(token, reference.index(), index),
            ),
        },
    );
    Some(Ok(result))
}

fn plate_values(
    source: &PmDcFeature,
    axes: &SketchAxes,
    index: &ProjectionIndex<'_>,
    inventory: &FeatureInventory,
) -> Result<operands::PlateOperands, PlateRefusal> {
    let token = source.identity.segment_token.as_str();
    operands::plate(
        source,
        style(&inventory.sheet_metal_styles, token),
        |reference| resolve_property(token, reference.index(), index),
        |reference| length_reference(token, reference.index(), index),
        |reference| {
            let record = index
                .directions
                .get(&(token, reference.record_ordinal()?))?
                .as_ref()?;
            cadmpeg_ir::units::UnitVector3::normalized(cadmpeg_ir::math::Vector3::new(
                record.direction[0].get(),
                record.direction[1].get(),
                record.direction[2].get(),
            ))
        },
        cadmpeg_ir::units::UnitVector3::normalized(*axes.normal.as_raw())
            .refuse(PlateRefusal::Profile)?,
        cadmpeg_ir::units::UnitVector3::normalized(*axes.u_axis.as_raw())
            .refuse(PlateRefusal::Profile)?,
    )
}

/// The bend between the plate of record `plate` and the sheet it attaches to,
/// when the plate record joins its attachment edges and the bend record
/// repeats the operands of the plate.
fn bend_record<'a>(
    id: &FeatureId,
    plate: &Operation,
    (plate_source, bend_source): (&PmDcFeature, &PmDcFeature),
    values: operands::PlateOperands,
    property: impl Fn(crate::pmdc::PmDcReference) -> Option<&'a PmDcFeatureProperty>,
) -> Option<Operation> {
    let Operation::AttachedPlate {
        attachment: attachment @ (EdgeRead::Generated { .. } | EdgeRead::Historical { .. }),
        ..
    } = plate
    else {
        return None;
    };
    operands::bend(plate_source, bend_source, property).then(|| {
        Operation::Bend(Box::new(Bend {
            plate: id.clone(),
            attachment: attachment.clone(),
            inside_radius: values.inside_radius,
            relief: values.relief,
            transition: values.transition,
        }))
    })
}

pub(in crate::feature) fn reject_unresolved_inputs(
    ctx: &DecodeContext<'_>,
    projected: &mut [HistoryItem<'_>],
    operations: &mut Operations,
    inventory: &FeatureInventory,
    refusals: &mut Refusals,
) -> Result<usize, CodecError> {
    let sources = source_index(inventory);
    let properties = property_index(inventory);
    let generators = generator_index(inventory);
    let producers: HashMap<_, _> = projected
        .iter()
        .filter(|item| item.neutral && item.result.is_some())
        .map(|item| (item.node.id.as_str().to_owned(), item.node.ordinal))
        .collect();
    let mut rejected = 0;
    for item in projected {
        let Some(Operation::AttachedPlate { attachment, .. }) = item.operation(operations) else {
            continue;
        };
        let earlier = |feature: &str| {
            producers
                .get(feature)
                .is_some_and(|ordinal| *ordinal < item.node.ordinal)
        };
        let complete = match attachment {
            EdgeRead::Generated { edges, .. } => {
                edges.iter().all(|edge| earlier(edge.feature.as_str()))
            }
            EdgeRead::Historical { edges, .. } => {
                let stored = !edges.is_empty()
                    && edges.iter().all(|edge| {
                        inventory
                            .edge_inputs
                            .selectors
                            .iter()
                            .filter(|selector| selector.source == edge.selector)
                            .count()
                            == 1
                    });
                stored
                    || historical_producers(
                        &item.node,
                        inventory,
                        &sources,
                        &properties,
                        &generators,
                    )?
                    .is_some_and(|features| {
                        features.iter().all(|feature| earlier(feature.as_str()))
                    })
            }
            EdgeRead::Native(_) => false,
        };
        if complete {
            continue;
        }
        refusals.record(
            item.operation(operations),
            &item.node,
            PlateRefusal::InputProducer,
        );
        retain_native(ctx, item, operations, &sources)?;
        rejected += 1;
    }
    Ok(rejected)
}

/// The features that generate the historical attachment edges of a plate:
/// the generator array of each edge's direct selector, as feature and pattern
/// feature records of the plate's segment.
fn historical_producers(
    plate: &Node,
    inventory: &FeatureInventory,
    sources: &HashMap<String, &PmDcFeature>,
    properties: &HashMap<(&str, u32), &PmDcFeatureProperty>,
    by_source: &HashMap<(&str, u32), Option<&crate::record_identity::RecordIdentity>>,
) -> Result<Option<Vec<FeatureId>>, CodecError> {
    let Some(&source) = sources.get(&plate.record) else {
        return Ok(None);
    };
    let token = source.identity.segment_token.as_str();
    let Some(selected) = operands::selection_sources(source, |reference| {
        properties
            .get(&(token, reference.record_ordinal()?))
            .copied()
    }) else {
        return Ok(None);
    };
    let mut features = Vec::new();
    for selected in selected {
        let key = (token.to_owned(), selected);
        if !inventory.edge_inputs.historical.contains_key(&key)
            && inventory.edge_inputs.geometry.contains_key(&key)
            && inventory
                .edge_inputs
                .selectors
                .iter()
                .filter(|s| s.source == selected)
                .count()
                == 1
        {
            continue;
        }
        let Some(generators) = inventory
            .edge_inputs
            .historical_generators
            .get(&(token.to_owned(), selected))
        else {
            return Ok(None);
        };
        for generator in generators {
            let Some(&Some(identity)) = by_source.get(&(token, *generator)) else {
                return Ok(None);
            };
            features.push(crate::feature::history_feature_id(identity)?);
        }
    }
    Ok(Some(features))
}

/// The first refused check of each attached plate that stays native, by
/// source record id.
#[derive(Debug, Default)]
pub(in crate::feature) struct Refusals(BTreeMap<String, PlateRefusal>);

impl Refusals {
    /// Whether the plate record `source` has a refusal.
    pub(in crate::feature) fn contains(&self, source: &str) -> bool {
        self.0.contains_key(source)
    }

    /// Keep the first refusal of a plate record.
    pub(in crate::feature) fn insert(&mut self, source: String, refusal: PlateRefusal) {
        self.0.entry(source).or_insert(refusal);
    }

    /// Record a refusal for a projected attached plate. Other operations have
    /// no plate refusal.
    fn record(&mut self, operation: Option<&Operation>, node: &Node, refusal: PlateRefusal) {
        if let Some(Operation::AttachedPlate { .. }) = operation {
            self.insert(node.record.clone(), refusal);
        }
    }

    /// One loss note for each plate that stays native, and for each wall
    /// whose attachment stays unread, in the final features.
    pub(in crate::feature) fn losses(
        &self,
        nodes: crate::feature::node::Nodes<'_>,
    ) -> Vec<cadmpeg_ir::report::loss::LossNote> {
        nodes
            .nodes
            .iter()
            .filter_map(|node| {
                let refusal = self.0.get(node.record.as_str())?;
                if matches!(
                    node.operation(nodes.operations),
                    Some(Operation::WallWithUnreadAttachment { .. })
                ) {
                    return Some(
                        crate::loss::InventorLossCode::FeatureSheetMetalWallAttachmentRefused.note(
                            format!(
                                "Projected {} as a wall with an unread attachment: the first refused attached-plate check is {}.",
                                node.id,
                                refusal.detail()
                            ),
                        ),
                    );
                }
                node.native(nodes.operations)?;
                if *refusal == PlateRefusal::AttachmentNotStored {
                    return Some(
                        crate::loss::InventorLossCode::FeatureSheetMetalPlateAttachmentNotStored
                            .note(format!(
                                "Retained {} as native: the plate stores no attachment selection.",
                                node.id
                            )),
                    );
                }
                Some(
                    crate::loss::InventorLossCode::FeatureSheetMetalPlateRefused.note(format!(
                        "Retained {} as native: the first refused attached-plate check is {}.",
                        node.id,
                        refusal.detail()
                    )),
                )
            })
            .collect()
    }
}

fn source_index(inventory: &FeatureInventory) -> HashMap<String, &PmDcFeature> {
    inventory
        .features
        .iter()
        .rev()
        .map(|f| (f.id().clone(), f))
        .collect()
}

fn property_index(inventory: &FeatureInventory) -> HashMap<(&str, u32), &PmDcFeatureProperty> {
    inventory
        .properties
        .iter()
        .rev()
        .map(|p| {
            (
                (p.identity.segment_token.as_str(), p.identity.record_ordinal),
                p,
            )
        })
        .collect()
}

fn generator_index(
    inventory: &FeatureInventory,
) -> HashMap<(&str, u32), Option<&crate::record_identity::RecordIdentity>> {
    unique_index(
        inventory
            .features
            .iter()
            .map(|f| (&f.identity, f.header.source_index))
            .chain(
                inventory
                    .pattern_features
                    .iter()
                    .map(|f| (&f.identity, f.header.source_index)),
            )
            .map(|(id, source)| ((id.segment_token.as_str(), source), id)),
    )
}

fn retain_native(
    ctx: &DecodeContext<'_>,
    item: &mut HistoryItem<'_>,
    operations: &mut Operations,
    sources: &HashMap<String, &PmDcFeature>,
) -> Result<(), CodecError> {
    if !sources.contains_key(&item.node.record) {
        return Err(CodecError::malformed(
            "Inventor sheet-metal feature has no source record",
        ));
    }
    crate::feature::charge_history_feature(ctx)?;
    operations.remove(&item.node.record);
    item.result = None;
    item.neutral = false;
    Ok(())
}

pub(in crate::feature) fn reject_incomplete_pairs(
    ctx: &DecodeContext<'_>,
    projected: &mut [HistoryItem<'_>],
    operations: &mut Operations,
    inventory: &FeatureInventory,
    refusals: &mut Refusals,
) -> Result<usize, CodecError> {
    let sources: HashMap<_, _> = inventory
        .features
        .iter()
        .map(|f| (f.id().clone(), f))
        .collect();
    let mut by_plate = HashMap::<_, Vec<_>>::new();
    for item in projected.iter().filter(|item| item.neutral) {
        if let Some(Operation::Bend(bend)) = item.operation(operations) {
            by_plate
                .entry(bend.plate.clone())
                .or_default()
                .push((item.node.ordinal, item.node.id.clone()));
        }
    }
    let mut plates = HashSet::new();
    let mut bends = HashSet::new();
    for plate in projected.iter().filter(|item| item.neutral) {
        if !matches!(
            plate.operation(operations),
            Some(Operation::AttachedPlate { .. })
        ) {
            continue;
        }
        let mut later = by_plate
            .get(&plate.node.id)
            .into_iter()
            .flatten()
            .filter(|(ordinal, _)| *ordinal > plate.node.ordinal);
        if let (Some((_, bend)), None) = (later.next(), later.next()) {
            plates.insert(plate.node.id.clone());
            bends.insert(bend.clone());
        }
    }
    let mut rejected = 0;
    for item in projected {
        let complete = match item.operation(operations) {
            Some(Operation::AttachedPlate { .. }) => plates.contains(&item.node.id),
            Some(Operation::Bend(_)) => bends.contains(&item.node.id),
            _ => continue,
        };
        if !complete {
            refusals.record(
                item.operation(operations),
                &item.node,
                PlateRefusal::BendPair,
            );
            retain_native(ctx, item, operations, &sources)?;
            rejected += 1;
        }
    }
    Ok(rejected)
}

fn bend_pairs(inventory: &FeatureInventory) -> HashMap<(&str, u32), Option<u32>> {
    let classes = unique_index(inventory.labels.iter().filter_map(|label| {
        Some((
            (
                label.identity.segment_token.as_str(),
                label.header.owner.record_ordinal()?,
            ),
            label.class_id(),
        ))
    }));
    unique_index(inventory.features.iter().filter_map(|bend| {
        let token = bend.identity.segment_token.as_str();
        if classes.get(&(token, bend.identity.record_ordinal)) != Some(&Some(super::BEND_CLASS)) {
            return None;
        }
        let mut plates = inventory.features.iter().filter(|plate| {
            plate.identity.segment_token.as_str() == token
                && classes.get(&(token, plate.identity.record_ordinal))
                    == Some(&Some(crate::feature::PLATE_CLASS_ID))
                && operands::bend(plate, bend, |reference| {
                    inventory.properties.iter().find(|property| {
                        property.identity.segment_token.as_str() == token
                            && Some(property.identity.record_ordinal) == reference.record_ordinal()
                    })
                })
        });
        let plate = plates.next()?;
        plates.next().is_none().then_some((
            (token, bend.identity.record_ordinal),
            plate.identity.record_ordinal,
        ))
    }))
}

pub(in crate::feature) fn project_bends(
    ctx: &DecodeContext<'_>,
    projected: &mut [HistoryItem<'_>],
    operations: &mut Operations,
    index: &ProjectionIndex<'_>,
    inventory: &FeatureInventory,
) -> Result<usize, CodecError> {
    let pairs = bend_pairs(inventory);
    let sources: HashMap<_, _> = inventory
        .features
        .iter()
        .rev()
        .map(|f| {
            (
                (f.identity.segment_token.as_str(), f.identity.record_ordinal),
                f,
            )
        })
        .collect();
    let mut positions = HashMap::<_, Vec<_>>::new();
    for (at, item) in projected.iter().enumerate() {
        positions
            .entry(item.node.record.clone())
            .or_default()
            .push(at);
    }
    let mut added = 0;
    for ((token, bend), plate) in pairs {
        let Some(plate) = plate else {
            continue;
        };
        let (Some(&plate_source), Some(&bend_source)) =
            (sources.get(&(token, plate)), sources.get(&(token, bend)))
        else {
            continue;
        };
        let position = |source: &PmDcFeature, neutral| {
            positions
                .get(&source.id().clone())?
                .iter()
                .copied()
                .find(|&at| projected[at].neutral == neutral)
        };
        let (Some(plate_position), Some(bend_position)) =
            (position(plate_source, true), position(bend_source, false))
        else {
            continue;
        };
        if projected[plate_position].node.ordinal >= projected[bend_position].node.ordinal {
            continue;
        }
        let Some(
            plate @ Operation::AttachedPlate {
                profile: ProfileRead::Regions { sketch, .. },
                ..
            },
        ) = projected[plate_position].operation(operations)
        else {
            continue;
        };
        let Some(sketch) = index.sketches_by_id.get(sketch.as_str()) else {
            continue;
        };
        let Ok(values) = plate_values(plate_source, &sketch.axes, index, inventory) else {
            continue;
        };
        let Some(operation) = bend_record(
            &projected[plate_position].node.id,
            plate,
            (plate_source, bend_source),
            values,
            |reference| resolve_property(token, reference.index(), index),
        ) else {
            continue;
        };
        let Some(form) = operands::PlateForm::of(plate_source) else {
            continue;
        };
        let Some(result) = form_result(ctx, bend_source, form, true, index) else {
            continue;
        };
        let result = result?;
        if result.output_of != projected[bend_position].node.id {
            return Err(CodecError::malformed(
                "Inventor bend history identity differs from its result",
            ));
        }
        let item = &mut projected[bend_position];
        operations.insert(bend_source.id(), operation);
        item.result = Some(result);
        item.neutral = true;
        added += 1;
    }
    Ok(added)
}

#[cfg(test)]
pub(super) mod tests;
