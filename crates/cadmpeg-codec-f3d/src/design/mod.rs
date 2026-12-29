// SPDX-License-Identifier: Apache-2.0
//! Decode Fusion Design object, sketch, identity, and construction records.
//!
//! These functions read Design `MetaStream.dat` and `BulkStream.dat` entries
//! selected by [`crate::container`]. Returned records retain source offsets and
//! stable identifiers for native regeneration.

pub(crate) mod assembly;
pub(crate) mod body;
pub(crate) mod components;
pub(crate) mod configurations;
pub(crate) mod constraints;
mod curve_offset;
pub(crate) mod datum;
pub(crate) mod decode;
pub(crate) mod dimensions;
pub(crate) mod edge_resolve;
pub(crate) mod extrude_travel;
pub(crate) mod extrusions;
pub(crate) mod face_resolve;
pub(crate) mod feature_project;
pub(crate) mod features;
pub(crate) mod geometry;
pub(crate) mod parameter_roles;
pub(crate) mod parameters;
pub(crate) mod patch;
pub(crate) mod position;
pub(crate) mod primitive;
pub(crate) mod profile_select;
pub(crate) mod profiles;
pub(crate) mod registrations;
mod relation_kinds;
pub(crate) mod revolutions;
pub(crate) mod scope_members;
pub(crate) mod sketch_curves;
pub(crate) mod sketch_names;
pub(crate) mod sketch_project;
pub(crate) mod sketch_text_extrude;
pub(crate) mod sketches;
pub(crate) mod solved_relation;
pub(crate) mod stored_results;
#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod tests;
mod text;
pub(crate) mod treatment_sets;
pub(crate) mod trimmed_regions;

use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind;

pub(crate) fn sole_in_stream<'a, T>(
    owner_id: &str,
    items: &'a [T],
    item_id: impl Fn(&T) -> &str,
    matches: impl Fn(&T) -> bool,
) -> Option<&'a T> {
    let stream = cadmpeg_f3d_native::ids::native_stream(owner_id)?;
    let mut matching = items.iter().filter(|item| {
        cadmpeg_f3d_native::ids::native_stream(item_id(item)) == Some(stream) && matches(item)
    });
    let item = matching.next()?;
    matching.next().is_none().then_some(item)
}

pub(crate) fn index_by_stream_record<'a, T>(
    items: &'a [T],
    key: impl Fn(&'a T) -> (&'a str, u32),
) -> FastMap<(&'a str, u32), &'a T> {
    let mut index = FastMap::default();
    for item in items {
        let (id, record_index) = key(item);
        if let Some(stream) = cadmpeg_f3d_native::ids::native_stream(id) {
            index.insert((stream, record_index), item);
        }
    }
    index
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DesignFeatureFamily {
    Sketch,
    Assemble,
    Extrude,
    Fillet,
    Chamfer,
    Combine,
    Draft,
    ReplaceFace,
    CircularPattern,
    RectangularPattern,
    Mirror,
    Move,
    OffsetFaces,
    Revolve,
    Shell,
    Thicken,
    Coil,
    Loft,
    Sweep,
    Pipe,
    SurfacePatch,
    SurfaceExtend,
    SurfaceOffset,
    SurfaceRuled,
    SurfaceTrim,
    BoundaryFill,
    Hole,
    Emboss,
    Split,
    SilhouetteSplit,
    Scale,
    Thread,
    SheetMetalBaseFace,
    SheetMetalEdgeFlange,
    SheetMetalHem,
    SheetMetalBend,
    SheetMetalConvert,
    SheetMetalRip,
    SheetMetalCornerClosure,
    SheetMetalContourFlange,
    SheetMetalUnfold,
    SheetMetalRefold,
}

pub(crate) fn design_feature_family(
    kind: &cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind,
) -> Option<DesignFeatureFamily> {
    use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind as Kind;
    match kind {
        Kind::Sketch => Some(DesignFeatureFamily::Sketch),
        Kind::Assemble | Kind::AsBuilt => Some(DesignFeatureFamily::Assemble),
        Kind::Extrude => Some(DesignFeatureFamily::Extrude),
        Kind::Fillet => Some(DesignFeatureFamily::Fillet),
        Kind::Chamfer => Some(DesignFeatureFamily::Chamfer),
        Kind::Combine => Some(DesignFeatureFamily::Combine),
        Kind::Draft => Some(DesignFeatureFamily::Draft),
        Kind::ReplaceFace => Some(DesignFeatureFamily::ReplaceFace),
        Kind::CPattern | Kind::CircularPattern => Some(DesignFeatureFamily::CircularPattern),
        Kind::RPattern | Kind::RectangularPattern => Some(DesignFeatureFamily::RectangularPattern),
        Kind::Mirror => Some(DesignFeatureFamily::Mirror),
        Kind::Move => Some(DesignFeatureFamily::Move),
        Kind::OffsetFaces => Some(DesignFeatureFamily::OffsetFaces),
        Kind::Revolve => Some(DesignFeatureFamily::Revolve),
        Kind::Shell => Some(DesignFeatureFamily::Shell),
        Kind::Thicken => Some(DesignFeatureFamily::Thicken),
        Kind::SpirePrimitive | Kind::CoilPrimitive => Some(DesignFeatureFamily::Coil),
        Kind::Loft => Some(DesignFeatureFamily::Loft),
        Kind::Sweep => Some(DesignFeatureFamily::Sweep),
        Kind::Pipe => Some(DesignFeatureFamily::Pipe),
        Kind::SurfacePatch => Some(DesignFeatureFamily::SurfacePatch),
        Kind::SurfaceExtend => Some(DesignFeatureFamily::SurfaceExtend),
        Kind::SurfaceOffset => Some(DesignFeatureFamily::SurfaceOffset),
        Kind::SurfaceRuled => Some(DesignFeatureFamily::SurfaceRuled),
        Kind::SurfaceTrim => Some(DesignFeatureFamily::SurfaceTrim),
        Kind::BoundaryFill => Some(DesignFeatureFamily::BoundaryFill),
        Kind::Hole => Some(DesignFeatureFamily::Hole),
        Kind::Emboss => Some(DesignFeatureFamily::Emboss),
        Kind::Split => Some(DesignFeatureFamily::Split),
        Kind::SilhouetteSplit => Some(DesignFeatureFamily::SilhouetteSplit),
        Kind::Scale => Some(DesignFeatureFamily::Scale),
        Kind::Thread => Some(DesignFeatureFamily::Thread),
        Kind::Face => Some(DesignFeatureFamily::SheetMetalBaseFace),
        Kind::EdgeFlange => Some(DesignFeatureFamily::SheetMetalEdgeFlange),
        Kind::Hem => Some(DesignFeatureFamily::SheetMetalHem),
        Kind::Bend => Some(DesignFeatureFamily::SheetMetalBend),
        Kind::ConvertToSheetMetal => Some(DesignFeatureFamily::SheetMetalConvert),
        Kind::Rip => Some(DesignFeatureFamily::SheetMetalRip),
        Kind::CornerClosure => Some(DesignFeatureFamily::SheetMetalCornerClosure),
        Kind::ContourFlange => Some(DesignFeatureFamily::SheetMetalContourFlange),
        Kind::Unfold => Some(DesignFeatureFamily::SheetMetalUnfold),
        Kind::Refold => Some(DesignFeatureFamily::SheetMetalRefold),
        Kind::SpherePrimitive
        | Kind::TorusPrimitive
        | Kind::BoxPrimitive
        | Kind::CylinderPrimitive
        | Kind::Align
        | Kind::Native(_)
        | Kind::Canvas
        | Kind::Decal
        | Kind::BaseMeshFeature
        | Kind::GenerateFaceGroups
        | Kind::CombineFaceGroups
        | Kind::WorkPlane
        | Kind::WorkAxis
        | Kind::WorkPoint
        | Kind::DerivedInstance
        | Kind::CustomFeature
        | Kind::Form
        | Kind::SurfaceStitch
        | Kind::BaseFeature
        | Kind::CopyPasteBodies
        | Kind::ComponentInsert
        | Kind::CopyPaste
        | Kind::JointOrigin
        | Kind::CoordinateSystem
        | Kind::MotionLink
        | Kind::GeometricRelationship
        | Kind::BaseFlange
        | Kind::SplitFace
        | Kind::PathPattern
        | Kind::MoveFace
        | Kind::Modify
        | Kind::DeleteFace
        | Kind::SurfaceDeleteFace
        | Kind::SurfaceUntrim
        | Kind::UnStitch
        | Kind::RemoveBody
        | Kind::ReverseNormal
        | Kind::Rib
        | Kind::Web => None,
    }
}

pub(crate) const fn is_solid_primitive(
    kind: &cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind,
) -> bool {
    use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind as Kind;
    matches!(
        kind,
        Kind::BoxPrimitive | Kind::CylinderPrimitive | Kind::SpherePrimitive | Kind::TorusPrimitive
    )
}

/// Return whether `group` is the face seed group of a rectangular, circular,
/// or Mirror pattern scope. It has role `0x0000001000000000`. A Mirror scope
/// stores it at scope-reference ordinal one. A rectangular or circular pattern
/// scope stores it before or after its parameter owners, and ordinal zero names
/// another record.
pub(crate) fn is_pattern_face_seed_group(
    kind: &cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind,
    group: &cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup,
) -> bool {
    let placed = match design_feature_family(kind) {
        Some(DesignFeatureFamily::RectangularPattern | DesignFeatureFamily::CircularPattern) => {
            group.scope_reference_ordinal != 0
        }
        Some(DesignFeatureFamily::Mirror) => group.scope_reference_ordinal == 1,
        _ => false,
    };
    placed
        && group.role() == cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole::ROLE_0X10
}

fn is_localized_edge_treatment(
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
) -> bool {
    matches!(
        design_feature_family(&scope.kind()),
        Some(DesignFeatureFamily::Fillet | DesignFeatureFamily::Chamfer)
    ) && scope.source_kind_name() != scope.kind_name()
}

const RECIPES: &[(&[u8], ConstructionRecipeKind)] = &[
    (b"body_recipe_data", ConstructionRecipeKind::Body),
    (b"face_recipe_data", ConstructionRecipeKind::Face),
    (
        b"bounded_face_recipe_data",
        ConstructionRecipeKind::BoundedFace,
    ),
    (b"edge_recipe_data", ConstructionRecipeKind::Edge),
    (b"vertex_recipe_data", ConstructionRecipeKind::Vertex),
];

pub(crate) const fn construction_recipe_family_name_len(kind: ConstructionRecipeKind) -> usize {
    match kind {
        ConstructionRecipeKind::Body => b"body_recipe_data".len(),
        ConstructionRecipeKind::Face => b"face_recipe_data".len(),
        ConstructionRecipeKind::BoundedFace => b"bounded_face_recipe_data".len(),
        ConstructionRecipeKind::Edge => b"edge_recipe_data".len(),
        ConstructionRecipeKind::Vertex => b"vertex_recipe_data".len(),
    }
}
