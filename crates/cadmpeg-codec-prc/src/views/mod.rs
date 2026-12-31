// SPDX-License-Identifier: Apache-2.0
//! Lowering of PRC `PRC_TYPE_MKP_View` (`501`) and 3D PDF `/Type /3DView`
//! records into neutral CADIR [`SavedView`] entries.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, InteriorAngle, PositiveLength, UnitVector3};
use cadmpeg_ir::views::{SavedView, SectionPlane, ViewCamera, ViewProjection, ViewSection};

use crate::ids;
use crate::loss::PrcLossCode;
use crate::model::common::SurfacePlane;
use crate::model::globals::{Camera, SceneDisplayParameters};
use crate::model::tree::View;
use crate::model::PrcStreamModel;
use crate::space::{dot, vec_len};
use crate::space::{scale_point_mm, transform_3d_to_ir};

/// Minimum length for camera sight line and orthogonalized up direction.
const MIN_VEC_LEN: f64 = 1.0e-9;

/// Maximum cosine between camera sight line and up direction before
/// orthogonalization is reported (matches `validate::views::NORMAL_COSINE`).
const NORMAL_COSINE: f64 = 1.0e-6;

/// Tolerance for matching a PRC view camera and a PDF `/Type /3DView` camera.
/// PDF `/C2W` serializes floats to ~6 significant digits, so large assemblies
/// differ by several thousandths of a millimetre.
const VIEW_MATCH_POS_TOL: f64 = 1.0e-2;
const VIEW_MATCH_COS_TOL: f64 = 1.0e-3;

/// Container-neutral snapshot of one PDF `/Type /3DView` dictionary so `views`
/// remains decoupled from PDF container parser internals. Its lengths are in
/// the unit of the model it shows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ExternalPdfView {
    pub(crate) object_id: (u32, u32),
    pub(crate) name: Option<String>,
    pub(crate) is_default: bool,
    pub(crate) camera: Option<ViewCamera>,
    pub(crate) section: Option<ViewSection>,
    pub(crate) node_override_count: usize,
}

/// The views of one stream, and the PDF views that show it.
pub(crate) struct ViewSource<'a> {
    pub(crate) stream: usize,
    pub(crate) model: &'a PrcStreamModel,
    pub(crate) mm_per_unit: f64,
    pub(crate) occurrence_definitions: &'a BTreeMap<(usize, usize), ProductDefinitionId>,
    pub(crate) pdf_views: &'a [ExternalPdfView],
}

/// Where one PRC view stands in the file.
struct ViewSlot<'a> {
    stream: usize,
    file_structure: usize,
    owner_kind: &'a str,
    owner: usize,
    view: usize,
    mm_per_unit: f64,
}

/// What the views lowered so far claim.
#[derive(Default)]
struct Claimed {
    home_definitions: BTreeSet<Option<String>>,
    prc_cameras: Vec<(Option<String>, ViewCamera)>,
}

/// Lowers PRC `MKP_View` (`501`) records and optional PDF `/Type /3DView`
/// records into `ir.model.saved_views`.
pub(crate) fn lower_views(
    ctx: &DecodeContext<'_>,
    source: &ViewSource<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let &ViewSource {
        stream: stream_idx,
        model,
        mm_per_unit,
        occurrence_definitions,
        pdf_views,
    } = source;
    if !mm_per_unit.is_finite() || mm_per_unit <= 0.0 {
        return Err(CodecError::malformed(
            "PRC views mm_per_unit must be positive",
        ));
    }

    let known_defs: BTreeSet<String> = ir
        .model
        .product_definitions
        .iter()
        .map(|d| d.id.as_str().to_owned())
        .collect();
    let mut claimed = Claimed::default();
    for existing in &ir.model.saved_views {
        if existing.home {
            claimed
                .home_definitions
                .insert(existing.definition.as_ref().map(|d| d.as_str().to_owned()));
        }
    }

    for (fs_idx, fs) in model.file_structures.iter().enumerate() {
        let Some(tree) = fs.tree.as_ref() else {
            continue;
        };
        for (p_idx, part) in tree.parts.iter().enumerate() {
            let def_id = ids::product_def_part_id(stream_idx, fs_idx, p_idx)
                .ok()
                .filter(|id| known_defs.contains(id.as_str()));
            for (v_idx, view) in part.views.iter().enumerate() {
                lower_one_prc_view(
                    ctx,
                    &ViewSlot {
                        stream: stream_idx,
                        file_structure: fs_idx,
                        owner_kind: "part",
                        owner: p_idx,
                        view: v_idx,
                        mm_per_unit,
                    },
                    def_id.clone(),
                    view,
                    &mut claimed,
                    ir,
                    losses,
                )?;
            }
        }
        for (o_idx, occ) in tree.products.iter().enumerate() {
            let def_id = occurrence_definitions.get(&(fs_idx, o_idx)).cloned();
            for (v_idx, view) in occ.views.iter().enumerate() {
                lower_one_prc_view(
                    ctx,
                    &ViewSlot {
                        stream: stream_idx,
                        file_structure: fs_idx,
                        owner_kind: "occ",
                        owner: o_idx,
                        view: v_idx,
                        mm_per_unit,
                    },
                    def_id.clone(),
                    view,
                    &mut claimed,
                    ir,
                    losses,
                )?;
            }
        }
    }

    for pv in pdf_views {
        let camera = pv
            .camera
            .as_ref()
            .and_then(|camera| camera_to_mm(camera, mm_per_unit));
        let section = pv
            .section
            .as_ref()
            .and_then(|section| section_to_mm(section, mm_per_unit));
        if camera.is_none() && section.is_none() {
            losses.push(PrcLossCode::PdfViewIncomplete.note(format!(
                "PDF /Type /3DView obj {} {} lacks complete camera or cross-section data for neutral SavedView",
                pv.object_id.0, pv.object_id.1
            )));
            continue;
        }
        let matches_prc = match camera.as_ref() {
            Some(cam) => {
                let norm_pdf_name = pv.name.as_deref().map(strip_pdf_view_suffix);
                claimed.prc_cameras.iter().any(|(pname, pc)| {
                    if let (Some(pn), Some(cn)) = (norm_pdf_name, pname.as_deref()) {
                        pn == cn && camera_axes_match(pc, cam)
                    } else {
                        cameras_match(pc, cam)
                    }
                })
            }
            None => false,
        };
        if matches_prc {
            if pv.node_override_count > 0 {
                losses.push(PrcLossCode::ViewMetadataOmitted.note(format!(
                    "PDF /Type /3DView obj {} {} linked to matching PRC view; {} node override(s) not expressible in neutral SavedView",
                    pv.object_id.0, pv.object_id.1, pv.node_override_count
                )));
            }
            continue;
        }
        let view_id = ids::pdf_saved_view_id(pv.object_id.0, pv.object_id.1)?;
        let home = admit_home(
            pv.is_default,
            None,
            &mut claimed.home_definitions,
            losses,
            "PDF view",
        );
        let mut saved = SavedView::new(view_id, home);
        saved.name.clone_from(&pv.name);
        saved.camera = camera.as_ref().and_then(|cam| {
            orthogonalize_camera(cam, losses, pv.name.as_deref().unwrap_or("PDF view"))
        });
        saved.section = section;
        if pv.node_override_count > 0 {
            losses.push(PrcLossCode::ViewMetadataOmitted.note(format!(
                "PDF /Type /3DView obj {} {} carries {} node override(s) not expressible in neutral SavedView",
                pv.object_id.0, pv.object_id.1, pv.node_override_count
            )));
        }
        ctx.charge_entities(1, "PRC PDF saved view")?;
        ir.model.saved_views.push(saved);
    }

    Ok(())
}

fn point_to_mm(point: FinitePoint3, mm_per_unit: f64) -> Option<FinitePoint3> {
    let p = point.get();
    FinitePoint3::new(scale_point_mm([p.x, p.y, p.z], mm_per_unit).ok()?)
}

fn camera_to_mm(camera: &ViewCamera, mm_per_unit: f64) -> Option<ViewCamera> {
    let projection = match camera.projection {
        ViewProjection::Orthographic { height } => ViewProjection::Orthographic {
            height: PositiveLength::new(height.get() * mm_per_unit)?,
        },
        ViewProjection::Perspective { field_of_view } => {
            ViewProjection::Perspective { field_of_view }
        }
    };
    Some(ViewCamera {
        eye: point_to_mm(camera.eye, mm_per_unit)?,
        target: point_to_mm(camera.target, mm_per_unit)?,
        up: camera.up,
        projection,
    })
}

fn section_to_mm(section: &ViewSection, mm_per_unit: f64) -> Option<ViewSection> {
    let mut scaled = section.clone();
    for plane in &mut scaled.planes {
        plane.origin = point_to_mm(plane.origin, mm_per_unit)?;
    }
    Some(scaled)
}

fn lower_one_prc_view(
    ctx: &DecodeContext<'_>,
    slot: &ViewSlot<'_>,
    definition: Option<ProductDefinitionId>,
    view: &View,
    claimed: &mut Claimed,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let &ViewSlot {
        stream: stream_idx,
        file_structure: fs_idx,
        owner_kind,
        owner: owner_idx,
        view: view_idx,
        mm_per_unit,
    } = slot;
    let view_name = non_empty_name(&view.base.ref_base.base.name);

    let (camera, section, light_count) = match view.scene_display_parameters.as_ref() {
        Some(sdp) => extract_scene_params(sdp, mm_per_unit, losses, view_name.as_deref()),
        None => (None, None, 0),
    };

    if camera.is_none() && section.is_none() {
        losses.push(PrcLossCode::ViewMetadataOmitted.note(format!(
            "PRC view {:?} (fs {fs_idx} {owner_kind} {owner_idx} v{view_idx}) has no camera or clipping plane for neutral SavedView",
            view_name.as_deref().unwrap_or("")
        )));
        return Ok(());
    }

    let view_id = ids::saved_view_id(stream_idx, fs_idx, owner_kind, owner_idx, view_idx)?;
    let def_key = definition.as_ref().map(|d| d.as_str().to_owned());
    let home = admit_home(
        view.is_default == Some(true),
        def_key,
        &mut claimed.home_definitions,
        losses,
        view_name.as_deref().unwrap_or("PRC view"),
    );

    if let Some(ref cam) = camera {
        claimed.prc_cameras.push((view_name.clone(), cam.clone()));
    }
    let mut saved = SavedView::new(view_id, home);
    saved.definition = definition;
    saved.name.clone_from(&view_name);
    saved.camera = camera;
    saved.section = section;
    ctx.charge_entities(1, "PRC saved view")?;
    ir.model.saved_views.push(saved);

    if light_count > 0 || !view.filters.is_empty() {
        losses.push(PrcLossCode::ViewMetadataOmitted.note(format!(
            "PRC view omits {light_count} light(s) and {} filter(s)",
            view.filters.len()
        )));
    }
    Ok(())
}

fn extract_scene_params(
    sdp: &SceneDisplayParameters,
    mm_per_unit: f64,
    losses: &mut Vec<LossNote>,
    view_name: Option<&str>,
) -> (Option<ViewCamera>, Option<ViewSection>, usize) {
    let camera = sdp
        .camera
        .as_ref()
        .and_then(|cam| convert_camera(cam, mm_per_unit, losses, view_name));
    if sdp.camera.is_some() && camera.is_none() {
        losses.push(PrcLossCode::ViewMetadataOmitted.note(format!(
            "PRC view {:?} camera has no finite sight line, up vector, or projection",
            view_name.unwrap_or("")
        )));
    }
    let planes: Vec<_> = sdp
        .clipping_planes
        .iter()
        .filter_map(|plane| convert_section_plane(plane, mm_per_unit))
        .collect();
    if let Some(dropped @ 1..) = sdp.clipping_planes.len().checked_sub(planes.len()) {
        losses.push(PrcLossCode::ViewMetadataOmitted.note(format!(
            "PRC view {:?} omits {dropped} clipping plane(s) that place no finite plane",
            view_name.unwrap_or("")
        )));
    }
    let section = (!planes.is_empty()).then(|| {
        let mut s = ViewSection::new(false);
        s.planes = planes;
        s
    });
    (camera, section, sdp.lights.len())
}

fn convert_camera(
    cam: &Camera,
    mm_per_unit: f64,
    losses: &mut Vec<LossNote>,
    view_name: Option<&str>,
) -> Option<ViewCamera> {
    let eye_raw = scale_point_mm(cam.position, mm_per_unit).ok()?;
    let target_raw = scale_point_mm(cam.look, mm_per_unit).ok()?;
    let eye = FinitePoint3::new(eye_raw)?;
    let target = FinitePoint3::new(target_raw)?;
    let sight = [
        target_raw.x - eye_raw.x,
        target_raw.y - eye_raw.y,
        target_raw.z - eye_raw.z,
    ];
    let dist = vec_len(sight);
    if !dist.is_finite() || dist <= MIN_VEC_LEN {
        return None;
    }
    let dir = [sight[0] / dist, sight[1] / dist, sight[2] / dist];
    let up_in_len = vec_len(cam.up);
    if !up_in_len.is_finite() || up_in_len <= MIN_VEC_LEN {
        return None;
    }
    let up_in = [
        cam.up[0] / up_in_len,
        cam.up[1] / up_in_len,
        cam.up[2] / up_in_len,
    ];
    let proj_dot = dot(dir, up_in);
    let up_ortho = [
        up_in[0] - proj_dot * dir[0],
        up_in[1] - proj_dot * dir[1],
        up_in[2] - proj_dot * dir[2],
    ];
    let up = UnitVector3::normalized(Vector3::new(up_ortho[0], up_ortho[1], up_ortho[2]))?;
    if proj_dot.abs() > NORMAL_COSINE {
        losses.push(PrcLossCode::ViewMetadataOmitted.note(format!(
            "PRC view {:?} camera up vector orthogonalized against sight line (|dot|={:.4})",
            view_name.unwrap_or(""),
            proj_dot.abs()
        )));
    }
    let zoom = if cam.zoom.is_finite() && cam.zoom > 0.0 {
        cam.zoom
    } else {
        1.0
    };
    let projection = if cam.is_orthographic {
        // `y` is the half height of the view volume.
        let height_val = 2.0 * (cam.y * mm_per_unit) / zoom;
        ViewProjection::Orthographic {
            height: PositiveLength::new(height_val)?,
        }
    } else {
        let half_h = (cam.y * mm_per_unit) / zoom;
        if !half_h.is_finite() || half_h <= 0.0 {
            return None;
        }
        let fov = 2.0 * (half_h / dist).atan();
        losses.push(PrcLossCode::ViewMetadataOmitted.note(format!(
            "PRC view {:?} perspective FOV derived from camera extent and orbit distance",
            view_name.unwrap_or("")
        )));
        ViewProjection::Perspective {
            field_of_view: InteriorAngle::new(fov)?,
        }
    };
    Some(ViewCamera {
        eye,
        target,
        up,
        projection,
    })
}

fn convert_section_plane(plane: &SurfacePlane, mm_per_unit: f64) -> Option<SectionPlane> {
    let xf = transform_3d_to_ir(&plane.transform, mm_per_unit).ok()?;
    let rows = xf.affine_rows();
    let origin = FinitePoint3::new(Point3 {
        x: rows[0][3],
        y: rows[1][3],
        z: rows[2][3],
    })?;
    let normal = UnitVector3::normalized(Vector3::new(rows[0][2], rows[1][2], rows[2][2]))?;
    Some(SectionPlane::new(origin, normal, true))
}

fn admit_home(
    requested: bool,
    def_key: Option<String>,
    home_definitions: &mut BTreeSet<Option<String>>,
    losses: &mut Vec<LossNote>,
    label: &str,
) -> bool {
    if !requested {
        return false;
    }
    if home_definitions.insert(def_key) {
        true
    } else {
        losses.push(PrcLossCode::ViewMetadataOmitted.note(format!(
            "{label} repeats default home view flag for the same definition; kept first home view"
        )));
        false
    }
}

fn strip_pdf_view_suffix(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((prefix, suffix))
            if !prefix.is_empty()
                && suffix.len() >= 16
                && suffix.bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            prefix
        }
        _ => name,
    }
}

fn orthogonalize_camera(
    cam: &ViewCamera,
    losses: &mut Vec<LossNote>,
    label: &str,
) -> Option<ViewCamera> {
    let eye = cam.eye.get();
    let target = cam.target.get();
    let sight = [target.x - eye.x, target.y - eye.y, target.z - eye.z];
    let dist = vec_len(sight);
    if !dist.is_finite() || dist <= MIN_VEC_LEN {
        return None;
    }
    let dir = [sight[0] / dist, sight[1] / dist, sight[2] / dist];
    let up_raw = Vector3::from(cam.up);
    let up_in = [up_raw.x, up_raw.y, up_raw.z];
    let proj_dot = dot(dir, up_in);
    let up_ortho = [
        up_in[0] - proj_dot * dir[0],
        up_in[1] - proj_dot * dir[1],
        up_in[2] - proj_dot * dir[2],
    ];
    let up = UnitVector3::normalized(Vector3::new(up_ortho[0], up_ortho[1], up_ortho[2]))?;
    if proj_dot.abs() > NORMAL_COSINE {
        losses.push(PrcLossCode::ViewMetadataOmitted.note(format!(
            "{label} camera up vector orthogonalized against sight line (|dot|={:.4})",
            proj_dot.abs()
        )));
    }
    Some(ViewCamera {
        eye: cam.eye,
        target: cam.target,
        up,
        projection: cam.projection.clone(),
    })
}

fn camera_axes_match(a: &ViewCamera, b: &ViewCamera) -> bool {
    let (ae, be) = (a.eye.get(), b.eye.get());
    let (at, bt) = (a.target.get(), b.target.get());
    let asight = [at.x - ae.x, at.y - ae.y, at.z - ae.z];
    let bsight = [bt.x - be.x, bt.y - be.y, bt.z - be.z];
    let (al, bl) = (vec_len(asight), vec_len(bsight));
    if al <= MIN_VEC_LEN || bl <= MIN_VEC_LEN {
        return false;
    }
    let ad = [asight[0] / al, asight[1] / al, asight[2] / al];
    let bd = [bsight[0] / bl, bsight[1] / bl, bsight[2] / bl];
    let eye_ok = vec_len([ae.x - be.x, ae.y - be.y, ae.z - be.z]) <= VIEW_MATCH_POS_TOL;
    let dir_ok = dot(ad, bd) >= 1.0 - VIEW_MATCH_COS_TOL;
    eye_ok && dir_ok
}

fn cameras_match(a: &ViewCamera, b: &ViewCamera) -> bool {
    let (ae, be) = (a.eye.get(), b.eye.get());
    let (at, bt) = (a.target.get(), b.target.get());
    let (au, bu) = (Vector3::from(a.up), Vector3::from(b.up));
    let eye_ok = vec_len([ae.x - be.x, ae.y - be.y, ae.z - be.z]) <= VIEW_MATCH_POS_TOL;
    let target_ok = vec_len([at.x - bt.x, at.y - bt.y, at.z - bt.z]) <= VIEW_MATCH_POS_TOL;
    let up_ok = dot([au.x, au.y, au.z], [bu.x, bu.y, bu.z]) >= 1.0 - VIEW_MATCH_COS_TOL;
    let proj_ok = match (&a.projection, &b.projection) {
        (
            ViewProjection::Orthographic { height: ah },
            ViewProjection::Orthographic { height: bh },
        ) => (ah.get() - bh.get()).abs() <= VIEW_MATCH_POS_TOL,
        (
            ViewProjection::Perspective { field_of_view: af },
            ViewProjection::Perspective { field_of_view: bf },
        ) => (af.get() - bf.get()).abs() <= VIEW_MATCH_COS_TOL,
        _ => false,
    };
    eye_ok && target_ok && up_ok && proj_ok
}

fn non_empty_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::common::{
        ContentPrcBase, ContentPrcRefBase, PrcBaseWithGraphics, Transform3d, TRANS_ROTATE,
        TRANS_TRANSLATE,
    };
    use crate::model::tree::FileStructureTree;
    use crate::model::PrcFileStructure;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    use cadmpeg_ir::products::{ProductDefinition, Storage};

    #[test]
    fn lowers_ortho_view_with_non_orthogonal_up_and_section_plane() {
        let mut model = PrcStreamModel::default();
        let cam = Camera {
            base: ContentPrcRefBase::default(),
            is_orthographic: true,
            position: [100.0, 0.0, 100.0],
            look: [0.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
            x: 50.0,
            y: 40.0,
            ratio: 1.0,
            clip_near: 0.0,
            clip_far: 1000.0,
            zoom: 0.0,
        };
        let cp = SurfacePlane {
            transform: Transform3d {
                behavior: TRANS_TRANSLATE | TRANS_ROTATE,
                translation: Some([5.0, 0.0, 0.0]),
                rotation: Some([[0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]),
                ..Transform3d::default()
            },
            ..SurfacePlane::default()
        };
        let sdp = SceneDisplayParameters {
            base: ContentPrcRefBase::default(),
            is_active: true,
            lights: Vec::new(),
            camera: Some(cam),
            rotation_center: None,
            clipping_planes: vec![cp],
            biased_background_style_index: 0,
            biased_default_style_index: 0,
            default_styles_per_type: Vec::new(),
            is_absolute: Some(true),
        };
        let view = View {
            base: PrcBaseWithGraphics {
                ref_base: ContentPrcRefBase {
                    base: ContentPrcBase {
                        name: "MAIN SECTION".to_owned(),
                        ..ContentPrcBase::default()
                    },
                    ..ContentPrcRefBase::default()
                },
                ..PrcBaseWithGraphics::default()
            },
            annotations: Vec::new(),
            annotation_plane: SurfacePlane::default(),
            scene_display_parameters: Some(sdp),
            for_annotations: Some(false),
            is_default: Some(true),
            is_direction: Some(true),
            linked_items: Vec::new(),
            filters: Vec::new(),
            user_data_bits: 0,
        };
        let mut tree = FileStructureTree::default();
        tree.parts.push(crate::model::tree::PartDefinition {
            views: vec![view.clone(), view],
            ..crate::model::tree::PartDefinition::default()
        });
        model.file_structures.push(PrcFileStructure {
            tree: Some(tree),
            ..PrcFileStructure::default()
        });

        let mut ir = CadIr::empty();
        let part_id = ids::product_def_part_id(0, 0, 0).expect("part id");
        ir.model
            .product_definitions
            .push(ProductDefinition::new(part_id, Storage::Embedded));

        let arena = DecodeArena::new();
        let ctx =
            DecodeContext::for_loaded_input(&arena, &DecodePolicy::default(), 0).expect("context");
        let mut losses = Vec::new();
        lower_views(
            &ctx,
            &ViewSource {
                stream: 0,
                model: &model,
                mm_per_unit: 1.0,
                occurrence_definitions: &BTreeMap::new(),
                pdf_views: &[],
            },
            &mut ir,
            &mut losses,
        )
        .expect("lower");
        assert_eq!(ir.model.saved_views.len(), 2);
        assert!(ir.model.saved_views[0].home);
        assert!(!ir.model.saved_views[1].home);
        let cam_out = ir.model.saved_views[0].camera.as_ref().expect("cam");
        let sight = Vector3::new(
            cam_out.target.get().x - cam_out.eye.get().x,
            cam_out.target.get().y - cam_out.eye.get().y,
            cam_out.target.get().z - cam_out.eye.get().z,
        );
        let up = Vector3::from(cam_out.up);
        assert!(matches!(
            cam_out.projection,
            ViewProjection::Orthographic { height } if (height.get() - 80.0).abs() < 1e-9
        ));
        let dot_val = (sight.x * up.x + sight.y * up.y + sight.z * up.z)
            / (sight.x * sight.x + sight.y * sight.y + sight.z * sight.z).sqrt();
        assert!(dot_val.abs() <= NORMAL_COSINE);
        let sec = ir.model.saved_views[0].section.as_ref().expect("sec");
        assert!((sec.planes[0].origin.get().x - 5.0).abs() < 1e-12);
        assert!((Vector3::from(sec.planes[0].normal).x - 1.0).abs() < 1e-12);
    }

    #[test]
    fn a_camera_without_a_sight_line_is_reported() {
        let cam = Camera {
            base: ContentPrcRefBase::default(),
            is_orthographic: true,
            position: [1.0, 1.0, 1.0],
            look: [1.0, 1.0, 1.0],
            up: [0.0, 0.0, 1.0],
            x: 1.0,
            y: 1.0,
            ratio: 1.0,
            clip_near: 0.0,
            clip_far: 1.0,
            zoom: 0.0,
        };
        let sdp = SceneDisplayParameters {
            base: ContentPrcRefBase::default(),
            is_active: true,
            lights: Vec::new(),
            camera: Some(cam),
            rotation_center: None,
            clipping_planes: Vec::new(),
            biased_background_style_index: 0,
            biased_default_style_index: 0,
            default_styles_per_type: Vec::new(),
            is_absolute: Some(true),
        };
        let mut losses = Vec::new();
        let (camera, section, _) = extract_scene_params(&sdp, 1.0, &mut losses, None);
        assert!(camera.is_none() && section.is_none());
        assert!(losses
            .iter()
            .any(|note| PrcLossCode::ViewMetadataOmitted.matches(note)));
    }

    #[test]
    fn links_pdf_view_with_hex_suffix_and_orthogonalizes_unmatched_pdf_view() {
        let mut model = PrcStreamModel::default();
        let cam = Camera {
            base: ContentPrcRefBase::default(),
            is_orthographic: true,
            position: [200.0, 0.0, 0.0],
            look: [0.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
            x: 100.0,
            y: 100.0,
            ratio: 1.0,
            clip_near: 0.0,
            clip_far: 1000.0,
            zoom: 0.0,
        };
        let sdp = SceneDisplayParameters {
            base: ContentPrcRefBase::default(),
            is_active: true,
            lights: Vec::new(),
            camera: Some(cam),
            rotation_center: None,
            clipping_planes: Vec::new(),
            biased_background_style_index: 0,
            biased_default_style_index: 0,
            default_styles_per_type: Vec::new(),
            is_absolute: Some(true),
        };
        let view = View {
            base: PrcBaseWithGraphics {
                ref_base: ContentPrcRefBase {
                    base: ContentPrcBase {
                        name: "Std_HOME".to_owned(),
                        ..ContentPrcBase::default()
                    },
                    ..ContentPrcRefBase::default()
                },
                ..PrcBaseWithGraphics::default()
            },
            annotations: Vec::new(),
            annotation_plane: SurfacePlane::default(),
            scene_display_parameters: Some(sdp),
            for_annotations: Some(false),
            is_default: Some(false),
            is_direction: Some(false),
            linked_items: Vec::new(),
            filters: Vec::new(),
            user_data_bits: 0,
        };
        let mut tree = FileStructureTree::default();
        tree.parts.push(crate::model::tree::PartDefinition {
            views: vec![view],
            ..crate::model::tree::PartDefinition::default()
        });
        model.file_structures.push(PrcFileStructure {
            tree: Some(tree),
            ..PrcFileStructure::default()
        });
        let matched_pdf = ExternalPdfView {
            object_id: (10, 0),
            name: Some("Std_HOME.0123456789abcdef".to_owned()),
            is_default: false,
            camera: Some(ViewCamera {
                eye: FinitePoint3::new(Point3::new(200.001, 0.0, 0.0)).expect("eye"),
                target: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("target"),
                up: UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0)).expect("up"),
                projection: ViewProjection::Orthographic {
                    height: PositiveLength::new(100.0).expect("h"),
                },
            }),
            section: None,
            node_override_count: 0,
        };
        let unmatched_pdf = ExternalPdfView {
            object_id: (11, 0),
            name: Some("_HP_AutomaticView_".to_owned()),
            is_default: true,
            camera: Some(ViewCamera {
                eye: FinitePoint3::new(Point3::new(100.0, 0.0, 100.0)).expect("eye"),
                target: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("target"),
                up: UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0)).expect("up"),
                projection: ViewProjection::Orthographic {
                    height: PositiveLength::new(50.0).expect("h"),
                },
            }),
            section: None,
            node_override_count: 0,
        };
        let arena = DecodeArena::new();
        let ctx =
            DecodeContext::for_loaded_input(&arena, &DecodePolicy::default(), 0).expect("context");
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        lower_views(
            &ctx,
            &ViewSource {
                stream: 0,
                model: &model,
                mm_per_unit: 1.0,
                occurrence_definitions: &BTreeMap::new(),
                pdf_views: &[matched_pdf, unmatched_pdf],
            },
            &mut ir,
            &mut losses,
        )
        .expect("lower");
        assert_eq!(ir.model.saved_views.len(), 2);
        let extra = &ir.model.saved_views[1];
        let cam_out = extra.camera.as_ref().expect("cam");
        let sight = Vector3::new(
            cam_out.target.get().x - cam_out.eye.get().x,
            cam_out.target.get().y - cam_out.eye.get().y,
            cam_out.target.get().z - cam_out.eye.get().z,
        );
        let up = Vector3::from(cam_out.up);
        let dot_val = (sight.x * up.x + sight.y * up.y + sight.z * up.z)
            / (sight.x * sight.x + sight.y * sight.y + sight.z * sight.z).sqrt();
        assert!(dot_val.abs() <= NORMAL_COSINE);
    }
}
