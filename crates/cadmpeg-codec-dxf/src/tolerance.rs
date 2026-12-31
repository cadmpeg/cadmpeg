// SPDX-License-Identifier: Apache-2.0
//! Parser and neutral PMI lowering for DXF `TOLERANCE` (GD&T feature control
//! frame) entities using the standard `AutoCAD` `{\Fgdt;...}` + `%%v` syntax.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::ids::{PmiId, ProductDefinitionId};
use cadmpeg_ir::pmi::control_frame::read_frame;
use cadmpeg_ir::pmi::zones::ToleranceZone;
use cadmpeg_ir::pmi::{
    DatumReference, GeometricToleranceKind, Placement, PmiAnnotation, PmiDefinition, PmiMagnitude,
    PmiQuantity, PmiTarget, PmiValue, Presentation, PresentationForm,
};
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::dialect;
use crate::space;

/// Builds a rigid placement transform from `ins_pt`, `extrusion`, and optional
/// `x_axis_dir` (`11/21/31`), all scaled to canonical millimetres.
pub(crate) fn tolerance_placement_transform(
    ins_pt: [f64; 3],
    extrusion: [f64; 3],
    x_axis_dir: Option<[f64; 3]>,
    mm_per_unit: f64,
) -> Option<Transform> {
    let origin = space::wcs_to_mm(ins_pt, mm_per_unit)?;
    let (def_ax, _def_ay, az) = space::arbitrary_axis_frame(extrusion)?;
    let ax = if let Some(xdir) = x_axis_dir {
        if let Some(xn) = space::normalize(xdir) {
            let dot = xn[0] * az[0] + xn[1] * az[1] + xn[2] * az[2];
            space::normalize([
                xn[0] - dot * az[0],
                xn[1] - dot * az[1],
                xn[2] - dot * az[2],
            ])
            .unwrap_or(def_ax)
        } else {
            def_ax
        }
    } else {
        def_ax
    };
    let ay = space::normalize(space::cross(az, ax))?;
    Transform::affine([
        [ax[0], ay[0], az[0], origin[0]],
        [ax[1], ay[1], az[1], origin[1]],
        [ax[2], ay[2], az[2], origin[2]],
    ])
}

/// Inputs required to lower one `TOLERANCE` entity into neutral `cadmpeg-ir` PMI.
pub(crate) struct ToleranceLowerInput<'a> {
    pub(crate) def_id: &'a ProductDefinitionId,
    pub(crate) dim_style: Option<&'a str>,
    pub(crate) ins_pt: [f64; 3],
    pub(crate) text: &'a str,
    pub(crate) x_axis_dir: Option<[f64; 3]>,
    pub(crate) extrusion: [f64; 3],
    pub(crate) mm_per_unit: f64,
}

/// Counters updated while lowering `TOLERANCE` entities.
pub(crate) struct ToleranceLowerSink<'a> {
    pub(crate) ctx: &'a DecodeContext<'a>,
    pub(crate) ir: &'a mut CadIr,
    pub(crate) next_pmi: &'a mut usize,
    pub(crate) datum_ids: &'a mut BTreeMap<(String, String), PmiId>,
    pub(crate) unrecognized_count: &'a mut usize,
    pub(crate) malformed_count: &'a mut usize,
    pub(crate) layer_items: &'a mut Vec<PresentationItem>,
}

fn alloc_pmi_id(next_pmi: &mut usize) -> Result<PmiId, CodecError> {
    let idx = *next_pmi;
    *next_pmi = next_pmi
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed("DXF PMI id overflow".to_owned()))?;
    PmiId::mint(format!("dxf:model:pmi#{idx}"))
        .map_err(|e| CodecError::Malformed(format!("invalid pmi id: {e}")))
}

fn bump(counter: &mut usize) {
    if let Some(next) = counter.checked_add(1) {
        *counter = next;
    }
}

/// Lowers one parsed DXF `TOLERANCE` entity into semantic GD&T PMI records plus
/// a linked presentation annotation carrying placement.
pub(crate) fn lower_tolerance(
    input: &ToleranceLowerInput<'_>,
    sink: &mut ToleranceLowerSink<'_>,
) -> Result<(), CodecError> {
    let frame = read_frame(
        input.text,
        &cadmpeg_ir::codec_id!(dialect::registry_ids::FORMAT),
        &str::to_owned,
    );
    let stated = frame.rows.iter().flatten().count();
    let rows = (frame.rows.iter().flatten())
        .filter_map(|row| Some((row.characteristic.clone()?, row)))
        .collect::<Vec<_>>();
    if frame
        .rows
        .iter()
        .flatten()
        .any(|row| !row.unread.is_empty())
    {
        bump(sink.unrecognized_count);
    }
    if frame.truncated || rows.is_empty() || rows.len() < stated {
        bump(sink.malformed_count);
    }
    let placement = tolerance_placement_transform(
        input.ins_pt,
        input.extrusion,
        input.x_axis_dir,
        input.mm_per_unit,
    )
    .map(Placement::plane);

    let mut semantic_ids: Vec<PmiId> = Vec::with_capacity(rows.len());
    let mut first_row: Option<(PmiId, GeometricToleranceKind)> = None;

    for (kind, row) in rows {
        let mut cells = Vec::with_capacity(row.datums.len());
        for cell in &row.datums {
            let mut datums = Vec::with_capacity(cell.len());
            for d in cell {
                let key = (input.def_id.as_str().to_owned(), d.identifier.clone());
                let datum_id = if let Some(existing) = sink.datum_ids.get(&key) {
                    existing.clone()
                } else {
                    let id = alloc_pmi_id(sink.next_pmi)?;
                    let mut ann = PmiAnnotation::new(
                        id.clone(),
                        vec![PmiTarget::Product {
                            product: input.def_id.clone(),
                        }
                        .into()],
                        PmiDefinition::Datum {
                            identification: NonBlankString::new(d.identifier.clone()),
                        },
                    );
                    ann.name = Some(format!("DATUM_{}", d.identifier));
                    sink.ctx.charge_entities(1, "DXF tolerance datum")?;
                    sink.ir.model.pmi.push(ann);
                    sink.layer_items.push(PresentationItem::Pmi {
                        annotation: id.clone(),
                    });
                    sink.datum_ids.insert(key, id.clone());
                    id
                };
                datums.push((datum_id, d.modifiers.clone()));
            }
            cells.push(datums);
        }
        let datum_refs =
            DatumReference::compartments(cells.into_iter().map(Some)).unwrap_or_default();

        let datum_system = if datum_refs.is_empty() {
            None
        } else {
            let ds_id = alloc_pmi_id(sink.next_pmi)?;
            let mut ds_ann = PmiAnnotation::new(
                ds_id.clone(),
                vec![PmiTarget::Product {
                    product: input.def_id.clone(),
                }
                .into()],
                PmiDefinition::DatumSystem {
                    references: datum_refs,
                },
            );
            ds_ann.name = Some("DATUM_SYSTEM".to_owned());
            sink.ctx.charge_entities(1, "DXF datum system")?;
            sink.ir.model.pmi.push(ds_ann);
            sink.layer_items.push(PresentationItem::Pmi {
                annotation: ds_id.clone(),
            });
            Some(ds_id)
        };

        let magnitude = row
            .magnitude
            .and_then(|v| PmiValue::new(v * input.mm_per_unit, PmiQuantity::Length))
            .and_then(PmiMagnitude::new);
        let zones = row
            .zone_form
            .clone()
            .map(|form| vec![ToleranceZone::new(form)])
            .unwrap_or_default();
        let composite_of = first_row
            .as_ref()
            .filter(|(_, parent_kind)| parent_kind == &kind)
            .map(|(parent_id, _)| parent_id.clone());

        let gt_id = alloc_pmi_id(sink.next_pmi)?;
        let mut gt_ann = PmiAnnotation::new(
            gt_id.clone(),
            vec![PmiTarget::Product {
                product: input.def_id.clone(),
            }
            .into()],
            PmiDefinition::geometric_tolerance(
                kind.clone(),
                magnitude,
                datum_system,
                composite_of,
                row.modifiers.clone(),
                zones,
            ),
        );
        gt_ann.name = Some("TOLERANCE".to_owned());
        if let Some(style) = input.dim_style {
            if let Ok(name) = CodecName::try_from("dxf:dimstyle".to_owned()) {
                gt_ann
                    .source_settings
                    .insert(name, NativeOption::text(style.to_owned()));
            }
        }
        sink.ctx.charge_entities(1, "DXF geometric tolerance")?;
        sink.ir.model.pmi.push(gt_ann);
        sink.layer_items.push(PresentationItem::Pmi {
            annotation: gt_id.clone(),
        });
        if first_row.is_none() {
            first_row = Some((gt_id.clone(), kind));
        }
        semantic_ids.push(gt_id);
    }

    if placement.is_some() || !input.text.is_empty() {
        let pres_id = alloc_pmi_id(sink.next_pmi)?;
        let mut pres = Presentation::new(
            (!input.text.is_empty()).then(|| input.text.to_owned()),
            placement,
            semantic_ids,
        );
        pres.form = Some(PresentationForm::Symbol);
        let mut pres_ann = PmiAnnotation::new(
            pres_id.clone(),
            vec![PmiTarget::Product {
                product: input.def_id.clone(),
            }
            .into()],
            PmiDefinition::Presentation(pres),
        );
        pres_ann.name = Some("TOLERANCE_FRAME".to_owned());
        sink.ctx.charge_entities(1, "DXF tolerance frame")?;
        sink.ir.model.pmi.push(pres_ann);
        sink.layer_items.push(PresentationItem::Pmi {
            annotation: pres_id,
        });
    }
    Ok(())
}
