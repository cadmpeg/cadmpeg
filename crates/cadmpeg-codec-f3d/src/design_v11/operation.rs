// SPDX-License-Identifier: Apache-2.0
//! The v11 operation family of a timeline item, from the kind of its scope
//! record or the type of its item record (part 6).

use cadmpeg_ir::design::feature::{OperationFamily, TimelineMarker};

use crate::design::decode::external_derive::{EXTERNAL_DERIVE_KIND, EXTERNAL_DERIVE_TYPE};
use crate::records::feature::scope::DesignFeatureKind as Kind;

/// The family that a source kind establishes, or the native kind of one whose
/// family part 6 does not establish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Family {
    /// The §6 family of the operation.
    Typed(OperationFamily),
    /// The source kind of an operation with no established family.
    Native(String, Option<TimelineMarker>),
}

/// Timeline item types that hold no parameter scope, with the name of the
/// operation each stores: a new component's group scope, whose members are
/// the component's creation and its occurrence step; the grounding of an
/// occurrence; a paste or body-to-component object; the removal of an
/// occurrence; and the derive of an external document.
const ITEM_TYPES: &[(&str, &str, Option<TimelineMarker>)] = &[
    (
        "54F9ACE8-B5B8-4A6E-B582-64F629511DE4",
        "NewComponent",
        Some(TimelineMarker::ComponentCreation),
    ),
    (
        crate::records::entity_header::PIN_TYPE_GUID,
        "Ground",
        Some(TimelineMarker::Grounding),
    ),
    (
        "56225BC7-69B7-446A-9AEA-6AA25BC7806E",
        "BodyToComponent",
        None,
    ),
    ("BA3059E4-4B23-4D02-9D18-E7BB95C991F3", "Paste", None),
    (
        "D3DC9613-9714-4DBE-99C4-0A76DB3327F1",
        "RemoveInstance",
        None,
    ),
    (EXTERNAL_DERIVE_TYPE, EXTERNAL_DERIVE_KIND, None),
];

/// The family of a timeline item with no scope record, from its record's type
/// GUID: the family of the feature kind the type stores, or the native kind
/// the type names.
pub(super) fn type_family(guid: &str) -> Family {
    let Some(kind) = crate::design::decode::scopes::parameter_scope::family::from_type_guid(guid)
    else {
        let (name, marker) = ITEM_TYPES
            .iter()
            .find(|(registered, ..)| registered.eq_ignore_ascii_case(guid))
            .map_or((guid, None), |&(_, name, marker)| (name, marker));
        return Family::Native(name.to_owned(), marker);
    };
    family(&kind)
}

/// The family of a timeline item whose scope record is of `kind`.
pub(super) fn family(kind: &Kind) -> Family {
    let family = match kind {
        Kind::Sketch => OperationFamily::Sketch,
        Kind::Assemble | Kind::AsBuilt | Kind::GeometricRelationship => OperationFamily::Joint,
        Kind::ComponentInsert | Kind::DerivedInstance => OperationFamily::Place,
        Kind::Extrude => OperationFamily::Extrude,
        Kind::Revolve => OperationFamily::Revolve,
        Kind::Sweep | Kind::Pipe => OperationFamily::Sweep,
        Kind::Loft => OperationFamily::Loft,
        Kind::SpirePrimitive | Kind::CoilPrimitive => OperationFamily::HelicalSweep,
        Kind::SpherePrimitive
        | Kind::TorusPrimitive
        | Kind::BoxPrimitive
        | Kind::CylinderPrimitive => OperationFamily::Primitive,
        Kind::Fillet => OperationFamily::Fillet,
        Kind::Chamfer => OperationFamily::Chamfer,
        Kind::Shell => OperationFamily::Shell,
        Kind::Thicken => OperationFamily::Thicken,
        Kind::Rib | Kind::Web => OperationFamily::Rib,
        Kind::Draft => OperationFamily::Draft,
        Kind::Hole => OperationFamily::Hole,
        Kind::Thread => OperationFamily::Thread,
        Kind::Emboss => OperationFamily::Emboss,
        Kind::Decal => OperationFamily::Decal,
        Kind::CPattern
        | Kind::CircularPattern
        | Kind::RPattern
        | Kind::RectangularPattern
        | Kind::PathPattern
        | Kind::Mirror => OperationFamily::Pattern,
        Kind::Combine => OperationFamily::Combine,
        Kind::Split | Kind::SplitFace | Kind::SilhouetteSplit | Kind::SurfaceTrim => {
            OperationFamily::Split
        }
        Kind::RemoveBody => OperationFamily::DeleteBodies,
        Kind::ReverseNormal => OperationFamily::ReverseBodies,
        Kind::Move | Kind::Scale => OperationFamily::TransformBodies,
        Kind::MoveFace => OperationFamily::MoveFaces,
        Kind::DeleteFace | Kind::SurfaceDeleteFace => OperationFamily::DeleteFaces,
        Kind::ReplaceFace => OperationFamily::ReplaceFaces,
        Kind::SurfacePatch => OperationFamily::Patch,
        Kind::SurfaceStitch => OperationFamily::Knit,
        Kind::UnStitch => OperationFamily::UnsewFaces,
        Kind::SurfaceExtend | Kind::SurfaceUntrim => OperationFamily::Extend,
        Kind::SurfaceOffset => OperationFamily::Offset,
        Kind::SurfaceRuled => OperationFamily::ImplicitSweep,
        Kind::BoundaryFill => OperationFamily::BoundaryFill,
        Kind::Form => OperationFamily::Form,
        Kind::BaseFlange
        | Kind::Face
        | Kind::EdgeFlange
        | Kind::ContourFlange
        | Kind::Hem
        | Kind::Bend
        | Kind::ConvertToSheetMetal
        | Kind::Unfold
        | Kind::Refold => OperationFamily::SheetMetal,
        Kind::GenerateFaceGroups | Kind::CombineFaceGroups => OperationFamily::Mesh,
        Kind::WorkPlane
        | Kind::WorkAxis
        | Kind::WorkPoint
        | Kind::JointOrigin
        | Kind::CoordinateSystem => OperationFamily::Datum,
        Kind::Canvas => {
            return Family::Native(
                kind.as_str().to_owned(),
                Some(TimelineMarker::ReferenceImage),
            )
        }
        Kind::Native(_) if kind.as_str() == "Position" => {
            return Family::Native(
                kind.as_str().to_owned(),
                Some(TimelineMarker::PositionCapture),
            )
        }
        Kind::Align
        | Kind::Modify
        | Kind::OffsetFaces
        | Kind::MotionLink
        | Kind::CopyPaste
        | Kind::CopyPasteBodies
        | Kind::BaseFeature
        | Kind::BaseMeshFeature
        | Kind::CustomFeature
        | Kind::Native(_) => return Family::Native(kind.as_str().to_owned(), None),
    };
    Family::Typed(family)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derived_instance_registration_establishes_placement() {
        assert_eq!(
            type_family("66E375EA-40F1-4115-8D83-0F23DD30593E"),
            Family::Typed(OperationFamily::Place)
        );
        assert_eq!(
            type_family("54F9ACE8-B5B8-4A6E-B582-64F629511DE4"),
            Family::Native(
                "NewComponent".to_owned(),
                Some(TimelineMarker::ComponentCreation)
            )
        );
        for (guid, name) in [
            ("D3DC9613-9714-4DBE-99C4-0A76DB3327F1", "RemoveInstance"),
            ("8ACBA2E5-5A4C-4438-8351-276DE96E6982", "ExternalDerived"),
        ] {
            assert_eq!(type_family(guid), Family::Native(name.to_owned(), None));
        }
    }

    #[test]
    fn a_reverse_normal_registration_establishes_a_reversal() {
        assert_eq!(
            type_family("693D6578-4BCE-44F8-B15A-2CE5162A23EE"),
            Family::Typed(OperationFamily::ReverseBodies)
        );
    }

    #[test]
    fn only_registered_items_establish_marker_semantics() {
        assert_eq!(
            family(&Kind::native("Position")),
            Family::Native("Position".to_owned(), Some(TimelineMarker::PositionCapture))
        );
        assert_eq!(
            family(&Kind::Canvas),
            Family::Native("Canvas".to_owned(), Some(TimelineMarker::ReferenceImage))
        );
        assert_eq!(type_family("Ground"), Family::Native("Ground".into(), None));
    }
}
