// SPDX-License-Identifier: Apache-2.0
//! Input selections for feature operands.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::selection::{
    Anchor, BoundaryUse, MemberOrder, Members, NativeOwner, OrderedSelection, PickTarget, Picked,
    Picks, Selection, SetSelection, SketchRegion, Witness,
};

use super::Projected;

use cadmpeg_ir::design::regions;

use crate::feature::edge_selection::geometry::EdgeGeometry;
use crate::feature::loft_sweep::ResolvedSelection;
use crate::feature::maps::{BodyDecision, BodyOperand, ProfileRead, RegionRead};
use crate::feature::operation::operands::{EdgeRead, FaceRead};
use crate::feature::PmDcFeatureProperty;
use crate::sketch::read::{ReadEntity, ReadSketch};

#[derive(Clone, Copy, Default)]
pub(in crate::design_v11) struct SketchData<'a> {
    pub(in crate::design_v11) sketches: &'a [ReadSketch],
    pub(in crate::design_v11) entities: &'a [ReadEntity],
    pub(in crate::design_v11) arrangements: Option<&'a regions::Arrangements>,
}

impl SketchData<'_> {
    fn arrangement(
        self,
        sketch: &cadmpeg_ir::design::ids::SketchId,
    ) -> Projected<std::sync::Arc<regions::Arrangement>> {
        match self.arrangements {
            Some(cache) => cache.get(self.entities, sketch),
            None => regions::Arrangement::new(self.entities, sketch).map(std::sync::Arc::new),
        }
    }
}

pub(in crate::design_v11) fn datum_feature(
    id: &cadmpeg_ir::design::ids::FeatureId,
) -> Projected<cadmpeg_ir::design::construction::ConstructionInput> {
    Ok(cadmpeg_ir::design::construction::ConstructionInput {
        reference: Some(cadmpeg_ir::design::construction::InputReference::Picks(
            selection(vec![Picked::new(PickTarget::Datum {
                feature: id.clone(),
                part: None,
            })])?,
        )),
        ..cadmpeg_ir::design::construction::ConstructionInput::new()
    })
}

pub(in crate::design_v11) fn named(text: &str, within: Option<NativeOwner>) -> Projected<Picked> {
    let mut pick = Picked::new(PickTarget::Native { within });
    pick.native = Some(NativeName {
        codec: cadmpeg_ir::codec_id!("inventor"),
        value: NativeNameValue::Text(
            NonBlankString::new(text).ok_or("a native selection is blank")?,
        ),
    });
    Ok(pick)
}

pub(in crate::design_v11) fn selection<O: MemberOrder>(
    items: Vec<Picked>,
) -> Projected<Selection<O>> {
    Selection::named(Anchor::Input, items)
}

pub(in crate::design_v11) fn unread_feature(
    record: &PmDcFeatureProperty,
) -> Option<OrderedSelection> {
    Some(Selection {
        native: Some(vec![record.id()].try_into().ok()?),
        ..Selection::new(Anchor::Input, Picks::Unread)
    })
}

pub(in crate::design_v11) fn native<O: MemberOrder>(text: &str) -> Projected<Selection<O>> {
    Ok(Selection {
        native: Some(
            vec![text.to_owned()]
                .try_into()
                .map_err(|_| "a native selection is blank")?,
        ),
        ..Selection::new(Anchor::Input, Picks::Unread)
    })
}

pub(super) fn set(selection: OrderedSelection) -> Projected<SetSelection> {
    Ok(Selection {
        native: selection.native,
        ..Selection::new(
            selection.at,
            match selection.picks {
                Picks::Named(members) => Picks::Named(Members::new(members.into_vec())?),
                Picks::Unread => Picks::Unread,
                Picks::Rule { .. } => return Err("the selection has a rule"),
            },
        )
    })
}

pub(super) fn source_pick(selector: u32) -> Picked {
    let mut pick = Picked::new(PickTarget::Native { within: None });
    pick.native = Some(NativeName {
        codec: cadmpeg_ir::codec_id!("inventor"),
        value: NativeNameValue::Integers(vec![i64::from(selector)]),
    });
    pick
}

pub(in crate::design_v11) fn projected_source(edge: u32) -> Projected<OrderedSelection> {
    Ok(Selection::new(
        Anchor::Input,
        Picks::Named(Members::new(vec![source_pick(edge)])?),
    ))
}

pub(in crate::design_v11) fn edge_witness(sample: &EdgeGeometry) -> Witness {
    Witness {
        point: Some(sample.interior),
        direction: Some(sample.tangent),
        endpoints: Some([sample.start, sample.end]),
        ..Witness::default()
    }
}

pub(super) fn grouped<O: MemberOrder>(picks: Vec<Picked>, group: &str) -> Projected<Selection<O>> {
    let mut value = selection(picks)?;
    value.native = Some(
        vec![group.to_owned()]
            .try_into()
            .map_err(|_| "a native group is blank")?,
    );
    Ok(value)
}

pub(super) fn faces(value: &FaceRead) -> Projected<SetSelection> {
    match value {
        FaceRead::Empty => selection(Vec::new()),
        FaceRead::Native(text) => native(text),
        FaceRead::Historical {
            faces,
            unresolved,
            native: group,
            ..
        } => {
            let mut picks = faces
                .iter()
                .map(|face| {
                    let mut pick = source_pick(face.selector);
                    pick.witness = face.sample.clone().map(|surface| Witness {
                        surface: Some(surface),
                        ..Witness::default()
                    });
                    pick
                })
                .collect::<Vec<_>>();
            for name in unresolved {
                picks.push(named(name, None)?);
            }
            grouped(picks, group)
        }
    }
}

pub(super) fn edges(value: &EdgeRead) -> Projected<OrderedSelection> {
    match value {
        EdgeRead::Native(text) => native(text),
        EdgeRead::Generated {
            edges,
            native: group,
        } => grouped(
            edges
                .iter()
                .map(|edge| {
                    named(
                        edge.local_id.as_str(),
                        Some(NativeOwner::Feature(edge.feature.clone())),
                    )
                })
                .collect::<Projected<_>>()?,
            group,
        ),
        EdgeRead::Historical {
            edges,
            native: group,
            ..
        } => grouped(
            edges
                .iter()
                .map(|edge| {
                    let mut pick = source_pick(edge.selector.source);
                    pick.witness = Some(edge_witness(&edge.sample));
                    pick
                })
                .collect(),
            group,
        ),
    }
}

pub(super) fn absent() -> OrderedSelection {
    Selection::new(Anchor::Input, Picks::Unread)
}

pub(super) fn state_body(operand: Option<&BodyOperand>) -> Projected<OrderedSelection> {
    let Some(operand) = operand else {
        return Ok(absent());
    };
    match &operand.decision {
        BodyDecision::Unread { native: text } => native(text),
        BodyDecision::Named { native, .. } => match &operand.form {
            crate::feature::maps::BodyForm::One(name) => selection(vec![named(name, None)?]),
            crate::feature::maps::BodyForm::Set { names }
            | crate::feature::maps::BodyForm::Local { names, .. } => grouped(
                names
                    .iter()
                    .map(|name| named(name, None))
                    .collect::<Projected<_>>()?,
                native,
            ),
        },
        BodyDecision::Set { names } => selection(
            names
                .iter()
                .map(|name| named(name, None))
                .collect::<Projected<_>>()?,
        ),
        BodyDecision::Local { native, names } => grouped(
            names
                .iter()
                .map(|name| named(name, None))
                .collect::<Projected<_>>()?,
            native,
        ),
    }
}

pub(in crate::design_v11) fn path_read(
    path: &crate::feature::operation::PathRead,
) -> Projected<OrderedSelection> {
    match path {
        crate::feature::operation::PathRead::Native(text) => native(text),
        crate::feature::operation::PathRead::Curves { curves, .. } => selection(
            curves
                .iter()
                .map(|id| Picked::new(PickTarget::SketchEntity(id.clone())))
                .collect(),
        ),
        crate::feature::operation::PathRead::Wire { native, edges } => grouped(
            edges
                .iter()
                .map(|edge| {
                    let mut pick = Picked::new(PickTarget::Native { within: None });
                    pick.native = Some(NativeName {
                        codec: cadmpeg_ir::codec_id!("inventor"),
                        value: NativeNameValue::Integers(vec![edge.name]),
                    });
                    pick.witness = Some(edge_witness(&edge.geometry));
                    pick
                })
                .collect(),
            native,
        ),
    }
}

pub(in crate::design_v11) fn profile_selection(
    record: &PmDcFeatureProperty,
    selection_reads: &BTreeMap<String, ResolvedSelection>,
    sketches: SketchData<'_>,
) -> Option<(OrderedSelection, bool)> {
    if let Some(ResolvedSelection::Profile(read)) = selection_reads.get(record.id().as_str()) {
        if let Ok(selection) = state_profile(Some(read), sketches) {
            return Some((selection, true));
        }
    }
    unread_feature(record).map(|selection| (selection, false))
}

pub(in crate::design_v11) fn path_selection(
    record: &PmDcFeatureProperty,
    selection_reads: &BTreeMap<String, ResolvedSelection>,
) -> Option<(OrderedSelection, bool)> {
    if let Some(ResolvedSelection::Path(read)) = selection_reads.get(record.id().as_str()) {
        if let Ok(selection) = path_read(read) {
            return Some((selection, true));
        }
    }
    unread_feature(record).map(|selection| (selection, false))
}

fn boundary_of(ids: &[SketchEntityId]) -> Vec<BoundaryUse> {
    ids.iter()
        .map(|entity| BoundaryUse::whole(entity.clone()))
        .collect()
}

pub(in crate::design_v11) fn state_profile(
    read: Option<&ProfileRead>,
    data: SketchData<'_>,
) -> Projected<OrderedSelection> {
    let Some(read) = read else {
        return Ok(absent());
    };
    match read {
        ProfileRead::Native(text) => native(text),
        ProfileRead::Selection { sketch, names } => selection(
            names
                .iter()
                .map(|text| named(text, Some(NativeOwner::Sketch(sketch.clone()))))
                .collect::<Projected<_>>()?,
        ),
        ProfileRead::Entities { entities, .. } => selection(
            entities
                .iter()
                .map(|id| Picked::new(PickTarget::SketchEntity(id.clone())))
                .collect(),
        ),
        ProfileRead::Regions { sketch, regions } => {
            let mut arrangement = None;
            let mut picks = Vec::new();
            for region in regions {
                picks.push(match region {
                    RegionRead::Loops { outer, holes, .. } => {
                        Picked::new(PickTarget::SketchRegion {
                            sketch: sketch.clone(),
                            region: SketchRegion {
                                outer: boundary_of(outer),
                                holes: holes.iter().map(|ring| boundary_of(ring)).collect(),
                                ..SketchRegion::new()
                            },
                        })
                    }
                    RegionRead::Trimmed { outer, holes } => {
                        let built = match &arrangement {
                            Some(built) => built,
                            None => arrangement.insert(data.arrangement(sketch)?),
                        };
                        Picked::new(PickTarget::SketchRegion {
                            sketch: sketch.clone(),
                            region: built.region(outer, holes)?,
                        })
                    }
                });
            }
            selection(picks)
        }
    }
}

#[cfg(test)]
mod tests;
