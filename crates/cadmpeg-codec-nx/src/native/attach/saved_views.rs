// SPDX-License-Identifier: Apache-2.0
//! Projection of the named views of a part onto neutral saved views.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::SavedViewId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, PositiveLength, UnitVector3};
use cadmpeg_ir::views::{SavedView, ViewCamera, ViewProjection};
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use super::assembly_occurrences::PartLengthUnit;
use crate::ids::IdScope;
use crate::loss::NxLossCode;
use crate::om::model_views::{ModelView, ModelViews, ViewKind};

pub(super) fn attach(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    sections: &[ModelViews],
    unit: PartLengthUnit,
    length_scale: f64,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if sections.iter().any(|section| !section.complete) {
        losses.push(NxLossCode::ViewNotTransferred.note(
            "The list of the NX view records does not read to its end; the views behind that place are not transferred.",
        ));
    }
    let (other, views): (Vec<_>, Vec<_>) = sections
        .iter()
        .flat_map(|section| &section.views)
        .partition(|view| view.kind == ViewKind::Other);
    if !other.is_empty() {
        losses.push(NxLossCode::ViewNotTransferred.note(format!(
            "{} NX view(s) of another kind, such as those of drawing sheets, are not transferred.",
            other.len()
        )));
    }
    let placed = views
        .iter()
        .map(|view| Some((*view, camera(view, length_scale)?)))
        .collect::<Vec<_>>();
    let unread = sections
        .iter()
        .map(|section| section.unread)
        .chain([placed.iter().filter(|view| view.is_none()).count()])
        .sum::<usize>();
    if unread != 0 {
        losses.push(NxLossCode::ViewNotTransferred.note(format!(
            "{unread} NX view record(s) do not read; their views are not transferred."
        )));
    }

    let stream = StreamHandle::new(cadmpeg_ir::stream_name!("nx:container"));
    let mut saved = Vec::new();
    let mut cut = Vec::new();
    let mut uncut = Vec::new();
    for (view, camera) in placed.into_iter().flatten() {
        if view.kind == ViewKind::Section {
            cut.push(view.name.as_str());
        } else {
            uncut.push(view.name.as_str());
        }
        ctx.charge_entities(1, "NX saved view")?;
        ctx.retain_bytes(u64_from_index(view.name.len()), "NX saved view name")?;
        let id: SavedViewId = IdScope::container().id(
            &cadmpeg_ir::identity_component!("saved-view"),
            view.source_offset,
        );
        annotations.note(&id, &stream, view.source_offset, Some("VIEW_BASE"));
        annotations.exactness(&id, Exactness::Derived);
        let home = view.shown && !saved.iter().any(|view: &SavedView| view.home);
        let mut neutral = SavedView::new(id, home);
        neutral.name = (!view.name.trim().is_empty()).then(|| view.name.clone());
        neutral.camera = Some(camera);
        saved.push(neutral);
    }
    if !cut.is_empty() {
        losses.push(NxLossCode::ViewSectionNotTransferred.note(format!(
            "The cutting planes of {} NX section view(s) are not transferred; their cameras are: {}.",
            cut.len(),
            cut.join(", ")
        )));
    }
    if !uncut.is_empty() {
        losses.push(NxLossCode::ViewSectionAbsentAssumed.note(format!(
            "{} NX view(s) have no cutting plane by assumption; the field that states one is not known: {}.",
            uncut.len(),
            uncut.join(", ")
        )));
    }
    if !saved.is_empty() {
        losses.push(NxLossCode::ViewProjectionAssumed.note(format!(
            "The {} NX saved view(s) have a parallel projection by assumption; the field that states a perspective projection is not known.",
            saved.len()
        )));
    }
    if !saved.is_empty() && matches!(unit, PartLengthUnit::Undeclared | PartLengthUnit::Mixed) {
        losses.push(NxLossCode::ViewLengthUnitAssumed.note(format!(
            "The {} NX saved view(s) use millimeters by assumption; the length expressions of the part do not state one unit.",
            saved.len()
        )));
    }
    saved.sort_by(|left, right| left.id.cmp(&right.id));
    ir.model.saved_views.extend(saved);
    Ok(())
}

/// A parallel camera whose image has the height of the view. The eye stands at
/// the front of the view volume, and at least one height from the center.
fn camera(view: &ModelView, length_scale: f64) -> Option<ViewCamera> {
    let [_, up, viewer] = view.axes;
    let distance = view.depth.max(view.height);
    let point = |along: f64| {
        let at = |center: f64, axis: f64| (center + axis * along) * length_scale;
        let Vector3 { x, y, z } = view.center;
        FinitePoint3::new(Point3::new(
            at(x, viewer.x),
            at(y, viewer.y),
            at(z, viewer.z),
        ))
    };
    Some(ViewCamera {
        eye: point(distance)?,
        target: point(0.0)?,
        up: UnitVector3::normalized(up)?,
        projection: ViewProjection::Orthographic {
            height: PositiveLength::new(view.height * length_scale)?,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::with_decode_context;
    use cadmpeg_test_support::losses::charged_kind;

    const INCH: f64 = 25.4;

    fn view(source_offset: u64, name: &str, kind: ViewKind) -> ModelView {
        ModelView {
            source_offset,
            name: name.to_owned(),
            kind,
            axes: [
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(0.0, -1.0, 0.0),
            ],
            center: Vector3::new(3.0, 7.0, -5.0),
            height: 12.0,
            depth: 20.0,
            shown: name == "Front",
        }
    }

    fn attached(section: ModelViews, unit: PartLengthUnit) -> (CadIr, Vec<LossNote>) {
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        let scale = match unit {
            PartLengthUnit::Inch => INCH,
            _ => 1.0,
        };
        with_decode_context(|ctx| {
            attach(
                ctx,
                &mut ir,
                &[section],
                unit,
                scale,
                &mut AnnotationBuilder::new(),
                &mut losses,
            )
        })
        .unwrap();
        (ir, losses)
    }

    fn charges(losses: &[LossNote], code: NxLossCode) -> usize {
        charged_kind(losses, &code.kind()).len()
    }

    #[test]
    fn a_camera_looks_at_the_center_in_millimeters() {
        let mut flat = view(2, "Flat", ViewKind::Model);
        flat.depth = 0.0;
        let section = ModelViews {
            views: vec![view(1, "Front", ViewKind::Model), flat],
            unread: 0,
            complete: true,
        };
        let (ir, losses) = attached(section, PartLengthUnit::Inch);
        assert_eq!(charges(&losses, NxLossCode::ViewProjectionAssumed), 1);
        assert_eq!(charges(&losses, NxLossCode::ViewSectionAbsentAssumed), 1);
        assert_eq!(losses.len(), 2);
        let [front, flat] = ir.model.saved_views.as_slice() else {
            panic!("two views");
        };
        assert_eq!((front.name.as_deref(), front.home), (Some("Front"), true));
        assert_eq!((flat.name.as_deref(), flat.home), (Some("Flat"), false));
        let target = Point3::new(3.0 * INCH, 7.0 * INCH, -5.0 * INCH);
        for (view, distance) in [(front, 20.0), (flat, 12.0)] {
            let camera = view.camera.as_ref().unwrap();
            assert!(camera.target.get().distance(target) < 1e-9);
            let eye = Point3::new(target.x, target.y - distance * INCH, target.z);
            assert!(camera.eye.get().distance(eye) < 1e-9);
            assert_eq!(Vector3::from(camera.up), Vector3::new(0.0, 0.0, 1.0));
            let ViewProjection::Orthographic { height } = camera.projection else {
                panic!("a parallel projection");
            };
            assert!((height.get() - 12.0 * INCH).abs() < 1e-9);
        }
    }

    #[test]
    fn what_a_view_does_not_transfer_is_charged() {
        let section = ModelViews {
            views: vec![
                view(1, "Front", ViewKind::Model),
                view(2, "Cut", ViewKind::Section),
                view(3, "Sheet 1", ViewKind::Other),
            ],
            unread: 4,
            complete: false,
        };
        let (ir, losses) = attached(section, PartLengthUnit::Undeclared);
        assert_eq!(ir.model.saved_views.len(), 2);
        // The rest of the list, the unread records, and the sheet.
        assert_eq!(charges(&losses, NxLossCode::ViewNotTransferred), 3);
        assert_eq!(charges(&losses, NxLossCode::ViewSectionNotTransferred), 1);
        assert_eq!(charges(&losses, NxLossCode::ViewSectionAbsentAssumed), 1);
        assert_eq!(charges(&losses, NxLossCode::ViewProjectionAssumed), 1);
        assert_eq!(charges(&losses, NxLossCode::ViewLengthUnitAssumed), 1);
    }

    #[test]
    fn a_section_view_is_not_assumed_to_be_uncut() {
        let section = ModelViews {
            views: vec![view(1, "Cut", ViewKind::Section)],
            unread: 0,
            complete: true,
        };
        let (ir, losses) = attached(section, PartLengthUnit::Inch);
        assert_eq!(ir.model.saved_views.len(), 1);
        assert_eq!(charges(&losses, NxLossCode::ViewSectionNotTransferred), 1);
        assert_eq!(charges(&losses, NxLossCode::ViewProjectionAssumed), 1);
        assert_eq!(losses.len(), 2);
    }
}
