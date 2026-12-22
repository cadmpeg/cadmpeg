// SPDX-License-Identifier: Apache-2.0
//! The v11 operation of one feature-tree node: the operation family its
//! native class establishes, or the native operation where none does.

use std::collections::HashMap;

use crate::classification::PrincipalPlane;
use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, ConstructionKind, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily, TimelineMarker};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::ops::sheet_metal::{SheetMetal, SheetMetalKind};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{
    Anchor, Members, PickTarget, Picked, Picks, PrincipalEntity, Selection,
};

use crate::classification::{classify, principal_plane_with_siblings, FeatureClass};
use crate::history::classify::principal_plane_in_history;
use crate::records::{Feature, FeatureSource};

use super::ops::source::SourceForm;

/// The class of the native base body, whose stored geometry is the feature's
/// definition.
pub(super) const BASE_BODY_CLASS: &str = "moBaseBody_c";

/// The class of a planar surface, which makes the plane through its boundary.
pub(super) const PLANAR_SURFACE_CLASS: &str = "moPlanarSurface_c";

/// The class of a body split, which cuts bodies into pieces.
pub(super) const BODY_SPLIT_CLASS: &str = "moSplit_c";

/// The operation of `feature`, a node of `history` that is a feature.
///
/// A family whose operands this unit does not read is `Unresolved`. Base
/// bodies enter the stored-geometry projection as `Native`. A planar surface
/// is a patch and a body split is a split. A node of no established class is
/// `Native`.
pub(super) fn operation(
    feature: &Feature,
    history: &[Feature],
    by_source: &HashMap<FeatureSource, &Feature>,
) -> FeatureOperation {
    if feature.input_class.as_deref() == Some("moFlatPattern_c") {
        return FeatureOperation::SheetMetal(Box::new(SheetMetal {
            kind: SheetMetalKind::FlatPattern { fixed: None },
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        }));
    }
    match feature.input_class.as_deref() {
        Some(BASE_BODY_CLASS) => return native(feature),
        Some(PLANAR_SURFACE_CLASS) => return unresolved(OperationFamily::Patch),
        Some(BODY_SPLIT_CLASS) => return unresolved(OperationFamily::Split),
        _ => {}
    }
    if let Some(family) = source_family(feature) {
        return unresolved(family);
    }
    if let Some(plane) = principal_plane_with_siblings(feature, history)
        .or_else(|| principal_plane_in_history(feature, by_source, history))
    {
        return principal_plane(plane);
    }
    match classify(feature) {
        Some(class) => family(feature, class).map_or_else(|| native(feature), unresolved),
        None => native(feature),
    }
}

/// The datum of the Origin feature (§6.2): one point coincident with the
/// definition's principal origin.
pub(super) fn origin() -> FeatureOperation {
    FeatureOperation::Datum(Box::new(Datum {
        element: DatumElement::Points(vec![principal(PrincipalEntity::Origin)]),
        link: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// The principal entity a built-in reference plane lists (§6.2): Front is
/// the XY plane, Top the XZ plane, and Right the YZ plane
/// (`docs/formats/sldprt.md`).
pub(super) fn principal_entity(plane: PrincipalPlane) -> PrincipalEntity {
    match plane {
        PrincipalPlane::Front => PrincipalEntity::XyPlane,
        PrincipalPlane::Top => PrincipalEntity::XzPlane,
        PrincipalPlane::Right => PrincipalEntity::YzPlane,
    }
}

/// The datum of a built-in reference plane (§6.2): one plane coincident
/// with the definition's principal plane.
fn principal_plane(plane: PrincipalPlane) -> FeatureOperation {
    FeatureOperation::Datum(Box::new(Datum {
        element: DatumElement::Plane(principal(principal_entity(plane))),
        link: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// A construction with one `Whole` `Coincident` input on a principal entity
/// of the definition, and no steps.
pub(super) fn principal<K: ConstructionKind>(entity: PrincipalEntity) -> Construction<K> {
    let pick = Picked {
        target: PickTarget::Principal {
            entity,
            container: None,
        },
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    };
    let input = ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Coincident,
        }),
        reference: Some(InputReference::Picks(Selection {
            at: Anchor::Input,
            picks: Members::new(vec![pick]).map_or(Picks::Unread, Picks::Named),
            native: None,
        })),
        value: None,
        reversed: None,
    };
    Construction {
        inputs: vec![input],
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: None,
        resolved_in: std::collections::BTreeMap::new(),
    }
}

fn unresolved(family: OperationFamily) -> FeatureOperation {
    FeatureOperation::unresolved(family)
}

/// The native operation of `feature`, written `sldprt:<type>`.
fn native(feature: &Feature) -> FeatureOperation {
    let native_kind = if feature.input_class.as_deref() == Some("moSplitBody_c") {
        "moSplitBody_c"
    } else {
        &feature.kind
    };
    let kind = CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), native_kind)
        .unwrap_or_else(|| cadmpeg_ir::codec_name!("sldprt:feature"));
    let marker = match feature.input_class.as_deref() {
        Some("moSketchBitmap_c") => Some(TimelineMarker::ReferenceImage),
        Some("moWeldmentFeature_c") => Some(TimelineMarker::Weldment),
        Some("moCreateAssemFeat_c") => Some(TimelineMarker::BodyExport),
        _ => None,
    };
    FeatureOperation::Native {
        kind,
        marker,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }
}

/// The family of a class whose record states a construction of the source's own (`ops::source`).
fn source_family(feature: &Feature) -> Option<OperationFamily> {
    SourceForm::of(feature).map(SourceForm::family)
}

/// The §6 operation family of a native feature class, or `None` for a class
/// part 6 gives no family of its own.
fn family(feature: &Feature, class: FeatureClass) -> Option<OperationFamily> {
    Some(match class {
        FeatureClass::Sketch => {
            if feature.kind.eq_ignore_ascii_case("3DSketch")
                || feature.input_class.as_deref() == Some("mo3DProfileFeature_c")
            {
                OperationFamily::SpatialSketch
            } else {
                OperationFamily::Sketch
            }
        }
        FeatureClass::SketchBlockDefinition | FeatureClass::SketchBlockInstance => return None,
        FeatureClass::ReferencePlane
        | FeatureClass::ReferenceAxis
        | FeatureClass::ReferencePoint
        | FeatureClass::CoordinateSystem => OperationFamily::Datum,
        FeatureClass::EquationCurve
        | FeatureClass::ProjectedCurve
        | FeatureClass::CompositeCurve
        | FeatureClass::Helix => OperationFamily::Curve,
        FeatureClass::Wrap => OperationFamily::Emboss,
        FeatureClass::Extrude => OperationFamily::Extrude,
        FeatureClass::Revolve => OperationFamily::Revolve,
        FeatureClass::Sweep => OperationFamily::Sweep,
        FeatureClass::Loft => OperationFamily::Loft,
        FeatureClass::Rib => OperationFamily::Rib,
        FeatureClass::Fillet => OperationFamily::Fillet,
        FeatureClass::Chamfer => OperationFamily::Chamfer,
        FeatureClass::Shell => OperationFamily::Shell,
        FeatureClass::Thicken => OperationFamily::Thicken,
        FeatureClass::Draft => OperationFamily::Draft,
        FeatureClass::Dome => OperationFamily::Dome,
        FeatureClass::Hole => OperationFamily::Hole,
        FeatureClass::CosmeticThread | FeatureClass::Thread => OperationFamily::Thread,
        FeatureClass::OffsetSurface => OperationFamily::Offset,
        FeatureClass::KnitSurface => OperationFamily::Knit,
        FeatureClass::FilledSurface => OperationFamily::Patch,
        FeatureClass::ExtendSurface => OperationFamily::Extend,
        FeatureClass::RuledSurface => OperationFamily::ImplicitSweep,
        FeatureClass::TrimSurface | FeatureClass::SplitFace | FeatureClass::CutWithSurface => {
            OperationFamily::Split
        }
        FeatureClass::Intersect => OperationFamily::BoundaryFill,
        FeatureClass::Combine => OperationFamily::Combine,
        FeatureClass::DeleteBody => OperationFamily::DeleteBodies,
        FeatureClass::DeleteFace => OperationFamily::DeleteFaces,
        FeatureClass::ReplaceFace => OperationFamily::ReplaceFaces,
        FeatureClass::MoveFace => OperationFamily::MoveFaces,
        FeatureClass::MoveBody | FeatureClass::Scale => OperationFamily::TransformBodies,
        FeatureClass::Flex => OperationFamily::Flex,
        FeatureClass::Pattern => OperationFamily::Pattern,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::native;
    use crate::records::Feature;
    use cadmpeg_ir::design::feature::{FeatureOperation, TimelineMarker};

    fn record(class: &str) -> Feature {
        Feature {
            id: "sldprt:history:feature#7".into(),
            parent: "history".into(),
            xml_tag: "Feature".into(),
            tree_parent: None,
            source_id: None,
            ordinal: 7,
            name: "Node".into(),
            kind: "Localized".into(),
            input_class: Some(class.into()),
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        }
    }

    #[test]
    fn weldment_and_save_bodies_records_state_their_timeline_markers() {
        for (class, expected) in [
            ("moWeldmentFeature_c", Some(TimelineMarker::Weldment)),
            ("moCreateAssemFeat_c", Some(TimelineMarker::BodyExport)),
            ("moSketchBitmap_c", Some(TimelineMarker::ReferenceImage)),
            ("moMacroFeature_c", None),
        ] {
            let FeatureOperation::Native { marker, .. } = native(&record(class)) else {
                panic!("{class}: native")
            };
            assert_eq!(marker, expected, "{class}");
        }
    }
}
