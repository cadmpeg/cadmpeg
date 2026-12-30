// SPDX-License-Identifier: Apache-2.0
//! Operations stated only by an otherwise native row's root class.

use crate::container::ContainerScan;
use crate::decode::operation::{Faces, Operation, Profile, TreeNode};
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::feature::operations::lists::{self, Entry, SketchLoops};
use crate::loss::CreoLossCode;
use crate::surface::unique_surface_row;
use cadmpeg_core::decode::exactly_one;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq)]
pub(in crate::decode) enum ClassStep {
    Import {
        bodies: Vec<BodyId>,
        made: Vec<u32>,
    },
    DivideSurface {
        face: Faces,
        made: Vec<u32>,
        sketch: Option<SketchId>,
        both_kept: bool,
    },
    SeparateRegion {
        face: Faces,
        made: Vec<u32>,
    },
    ProfileRib {
        profile: Profile,
    },
    CosmeticThread {
        faces: Option<(Faces, Faces)>,
        major: Option<cadmpeg_ir::scalar::PositiveLength>,
        minor: Option<cadmpeg_ir::scalar::PositiveLength>,
        pitch: Option<cadmpeg_ir::scalar::PositiveLength>,
    },
    DesignatedArea {
        face: Faces,
        made: Vec<u32>,
        loops: Option<SketchLoops>,
    },
}

pub(super) fn operation(
    scan: &ContainerScan,
    ir: &CadIr,
    carriers: &SourceUnitCarriers,
    feature: u32,
    class: u32,
) -> Option<Operation> {
    let step = match class {
        1242 => {
            bounds_own_surfaces_only(scan, feature).then_some(())?;
            let part = face_part(scan, feature);
            ClassStep::DesignatedArea {
                face: part.map_or(Faces::Unread, |(source, _)| surface_operand(source)),
                made: part.map(|(_, made)| made).into_iter().collect(),
                loops: lists::sketch_loops(&references(scan, feature)),
            }
        }
        932 => {
            let made = scan
                .surfaces
                .rows
                .iter()
                .filter(|row| row.feature_id == feature)
                .map(|row| row.id)
                .collect::<Vec<_>>();
            (!made.is_empty()).then_some(())?;
            ClassStep::Import {
                bodies: owned_bodies(scan, ir, feature),
                made,
            }
        }
        962 => {
            let (source, made) = face_part(scan, feature)?;
            unique_surface_row(&scan.surfaces.rows, made)
                .filter(|row| row.feature_id == feature)?;
            let references = references(scan, feature);
            let surfaces = references
                .iter()
                .filter(|entry| entry.kind == 5 && entry.attribute == 0)
                .collect::<Vec<_>>();
            (surfaces.is_empty()
                || matches!(surfaces.as_slice(), [entry] if entry.entity == source))
            .then_some(())?;
            let both_kept = scan
                .curves
                .topology_rows
                .iter()
                .filter(|row| row.feature_id == feature)
                .any(|row| {
                    let faces = row.faces.map(|id| id.map(std::num::NonZeroU32::get));
                    faces == [Some(source), Some(made)] || faces == [Some(made), Some(source)]
                });
            ClassStep::DivideSurface {
                face: surface_operand(source),
                made: vec![made],
                sketch: dividing_sketch(scan, carriers, &references),
                both_kept,
            }
        }
        1266 => {
            let (source, made) = face_part(scan, feature)?;
            unique_surface_row(&scan.surfaces.rows, made)
                .filter(|row| row.feature_id == feature)?;
            ClassStep::SeparateRegion {
                face: surface_operand(source),
                made: vec![made],
            }
        }
        920 => {
            scan.surfaces
                .rows
                .iter()
                .find(|row| row.feature_id == feature)?;
            ClassStep::ProfileRib {
                profile: crate::decode::uniqueness::unique_feature_profile_ref(
                    scan, carriers, feature,
                ),
            }
        }
        1070 => {
            let quilt = exactly_one(
                scan.surfaces
                    .rows
                    .iter()
                    .filter(|row| row.feature_id == feature),
            )?;
            (quilt.kind == crate::surface::SurfaceKind::Cylinder
                && quilt.boundary_type == crate::surface::BoundaryType::Code01)
                .then_some(())?;
            let sizes = thread_sizes(scan, feature);
            let [major, minor, pitch] = sizes;
            ClassStep::CosmeticThread {
                faces: thread_faces(scan, feature),
                major,
                minor,
                pitch,
            }
        }
        1234 => {
            makes_no_geometry(scan, feature).then_some(())?;
            return Some(Operation::TreeNode(TreeNode::Annotations));
        }
        _ => return None,
    };
    Some(Operation::ClassStep(step))
}

fn surface_operand(id: u32) -> Faces {
    Faces::Native(format!("creo:visibgeom:surface#{id}"))
}

fn bounds_own_surfaces_only(scan: &ContainerScan, feature: u32) -> bool {
    scan.curves
        .topology_rows
        .iter()
        .filter(|row| row.feature_id == feature)
        .flat_map(|row| row.faces.into_iter().flatten())
        .all(|id| {
            unique_surface_row(&scan.surfaces.rows, id.get())
                .is_some_and(|row| row.feature_id == feature)
        })
}

fn face_part(scan: &ContainerScan, feature: u32) -> Option<(u32, u32)> {
    let entry = exactly_one(
        scan.features
            .entity_tables
            .iter()
            .filter(|table| table.feature_id == feature)
            .flat_map(|table| &table.entries)
            .filter(|entry| entry.class_id() == 214 && entry.related_entity_state() == Some(0)),
    )?;
    let source = unique_surface_row(&scan.surfaces.rows, entry.related_entity_id()?)?;
    (source.feature_id != feature).then_some((source.id, entry.entity_id))
}

fn references(scan: &ContainerScan, feature: u32) -> Vec<Entry> {
    scan.framing
        .sections
        .iter()
        .filter(|section| section.name() == "MdlRefInfo")
        .filter_map(|section| crate::container::section_region(&scan.framing.data, section))
        .flat_map(|region| lists::entries(region, feature))
        .collect()
}

impl ClassStep {
    pub(in crate::decode) fn losses(&self) -> Vec<CreoLossCode> {
        let unread = match self {
            Self::DesignatedArea { face, loops, .. } => *face == Faces::Unread || loops.is_none(),
            Self::Import { bodies, .. } => bodies.is_empty(),
            Self::DivideSurface {
                sketch, both_kept, ..
            } => sketch.is_none() || !both_kept,
            Self::SeparateRegion { .. } | Self::ProfileRib { .. } | Self::CosmeticThread { .. } => {
                true
            }
        };
        let mut losses = if unread {
            vec![CreoLossCode::FeatureClassOperandsUnresolved]
        } else {
            Vec::new()
        };
        if matches!(
            self,
            Self::DivideSurface {
                sketch: Some(_),
                ..
            }
        ) {
            losses.push(CreoLossCode::FeatureDivideToolInferred);
        }
        if matches!(self, Self::CosmeticThread { faces: Some(_), .. }) {
            losses.push(CreoLossCode::FeatureThreadFacesInferred);
        }
        losses
    }
}

fn makes_no_geometry(scan: &ContainerScan, feature: u32) -> bool {
    !scan
        .surfaces
        .rows
        .iter()
        .chain(&scan.surfaces.nonvisible_rows)
        .any(|row| row.feature_id == feature)
        && !scan
            .curves
            .topology_rows
            .iter()
            .any(|row| row.feature_id == feature)
        && !scan
            .features
            .entity_tables
            .iter()
            .any(|table| table.feature_id == feature && !table.unique_surface_ids().is_empty())
}

fn dividing_sketch(
    scan: &ContainerScan,
    carriers: &SourceUnitCarriers,
    references: &[Entry],
) -> Option<SketchId> {
    let chain = exactly_one(
        references
            .iter()
            .filter(|entry| entry.kind == 3 && entry.attribute == 0),
    )?;
    let Profile::Sketch(sketch) =
        crate::decode::uniqueness::unique_feature_profile_ref(scan, carriers, chain.feature)
    else {
        return None;
    };
    carriers.section(&sketch)?;
    Some(sketch)
}

fn owned_bodies(scan: &ContainerScan, ir: &CadIr, feature: u32) -> Vec<BodyId> {
    let mut owners = BTreeMap::<u32, Option<u32>>::new();
    for row in &scan.surfaces.rows {
        owners
            .entry(row.id)
            .and_modify(|owner| *owner = None)
            .or_insert(Some(row.feature_id));
    }
    let shells = ir
        .geometry
        .shells
        .iter()
        .map(|shell| (shell.id.as_str(), shell.region.as_str()))
        .collect::<BTreeMap<_, _>>();
    let regions = ir
        .geometry
        .regions
        .iter()
        .map(|region| (region.id.as_str(), &region.body))
        .collect::<BTreeMap<_, _>>();
    let (mut own, mut foreign) = (BTreeSet::new(), BTreeSet::new());
    for face in &ir.geometry.faces {
        let Some(body) = shells
            .get(face.shell.as_str())
            .and_then(|region| regions.get(region))
        else {
            continue;
        };
        let owner =
            crate::identity::numbered_identity(face.surface.as_str(), "creo:visibgeom:surface#")
                .and_then(|id| owners.get(&id).copied().flatten());
        if owner == Some(feature) {
            own.insert((*body).clone());
        } else {
            foreign.insert((*body).clone());
        }
    }
    own.into_iter()
        .filter(|body| !foreign.contains(body))
        .collect()
}

fn thread_faces(scan: &ContainerScan, feature: u32) -> Option<(Faces, Faces)> {
    use crate::surface::SurfaceKind::{Cylinder, Plane};
    let refs = references(scan, feature);
    let surfaces = refs
        .iter()
        .filter(|entry| entry.kind == 5 && entry.attribute == 0)
        .collect::<Vec<_>>();
    let [first, second] = surfaces.as_slice() else {
        return None;
    };
    let first = unique_surface_row(&scan.surfaces.rows, first.entity)?;
    let second = unique_surface_row(&scan.surfaces.rows, second.entity)?;
    (first.feature_id != feature && second.feature_id != feature).then_some(())?;
    let (cylinder, plane) = match (first.kind, second.kind) {
        (Cylinder, Plane) => (first.id, second.id),
        (Plane, Cylinder) => (second.id, first.id),
        _ => return None,
    };
    Some((surface_operand(cylinder), surface_operand(plane)))
}

fn thread_sizes(
    scan: &ContainerScan,
    feature: u32,
) -> [Option<cadmpeg_ir::scalar::PositiveLength>; 3] {
    use crate::feature::operations::symbols::{parameters, Value};
    let read = || {
        (scan
            .framing
            .principal_unit
            .and_then(crate::legacy::PrincipalUnitSystem::length_unit)
            == Some(cadmpeg_ir::design::units::UnitSymbol::Mm))
        .then_some(())?;
        let parameters = exactly_one(
            scan.framing
                .sections
                .iter()
                .filter(|section| section.name() == "LargeText")
                .filter_map(|section| crate::container::section_region(&scan.framing.data, section))
                .filter_map(|region| parameters(region, feature)),
        )?;
        parameters
            .iter()
            .any(|(name, value)| name == "METRIC" && *value == Value::Logical(true))
            .then_some(())?;
        Some(["MAJOR_DIAMETER", "MINOR_DIAMETER", "PITCH"].map(|key| {
            parameters.iter().find_map(|(name, value)| match value {
                Value::Real(number) if name == key => {
                    cadmpeg_ir::scalar::PositiveLength::new(*number)
                }
                _ => None,
            })
        }))
    };
    read().unwrap_or([None; 3])
}

#[cfg(test)]
mod tests;
