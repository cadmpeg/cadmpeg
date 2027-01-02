// SPDX-License-Identifier: Apache-2.0
//! The faces of inserted designs at which an `Extrude` ends
//! ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_f3d_native::ids::{member_definition_key, member_key};
use cadmpeg_f3d_native::records::feature::extrude::limit_face::{
    DesignExtrudeOutsideTarget, DesignFaceName,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::sketch_links::PersistentSubentityTag;
use cadmpeg_ir::attributes::AttributeTarget;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::{FaceId, Identity, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::parallel;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::Tolerances;

use super::combine_tools::Inserted;
use crate::xref::operation_pose::agree;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct OutsideFace<'a> {
    pub(super) occurrence: &'a OccurrenceId,
    pub(super) face: &'a FaceId,
}

fn carries(tag: &PersistentSubentityTag, name: &DesignFaceName) -> bool {
    tag.token.as_str() == name.token
        && tag.token_integer == name.token_integer
        && tag.discriminator == name.discriminator
        && tag.design_references.contains(&name.design_reference)
}

impl<'a> Inserted<'a> {
    /// The face of an inserted design that `target` of the Extrude `scope`
    /// names. An insert that the root component `root` of the document holds
    /// has the stored key and still stands at the stored place. One face of the
    /// final bodies of its design carries the names, and its plane is the one in
    /// which the stored step ends.
    pub(super) fn outside_face(
        &self,
        scope: &DesignParameterScope,
        target: &DesignExtrudeOutsideTarget,
        root: &ProductDefinitionId,
        tolerances: &Tolerances,
    ) -> Option<OutsideFace<'a>> {
        let [key] = target.target.keys.as_slice() else {
            return None;
        };
        let member = member_key(&scope.id);
        let reference = sole(self.references.iter().filter(|reference| {
            let source = reference.placement_source.as_ref();
            let stored = source.and_then(|source| source.occurrence_guid.as_ref());
            member_key(&reference.id) == member
                && stored.is_some_and(|guid| guid.as_str().eq_ignore_ascii_case(key.as_str()))
        }))?;
        let occurrence = sole(self.occurrences.iter().filter(|occurrence| {
            occurrence.native_ref.as_ref().map(Identity::as_str) == Some(reference.id.as_str())
        }))?;
        let present = occurrence.transform.unwrap_or_else(Transform::identity);
        let stands = agree(present, target.target.placement_in(&target.own)?);
        if !stands || self.places.owner(&occurrence.id) != Some(root) {
            return None;
        }
        let definition = sole(
            self.definitions
                .iter()
                .filter(|definition| definition.id == occurrence.prototype),
        )?;
        let face = self.named_face(definition, &target.names)?;
        let (origin, normal) = self.plane(definition, face)?;
        let placed = (
            present.apply_point(origin)?.get(),
            present.apply_unit_normal(normal)?,
        );
        let end = (target.end_origin.get(), target.end_normal);
        let sine = tolerances.angular.get().portable_sin();
        let (_, distance) = parallel::planes(end, placed, sine)?;
        (distance.abs() <= tolerances.linear.get()).then_some(OutsideFace {
            occurrence: &occurrence.id,
            face,
        })
    }

    /// The one face of the design `definition` that carries one of `names`.
    fn named_face(
        &self,
        definition: &ProductDefinition,
        names: &[DesignFaceName],
    ) -> Option<&'a FaceId> {
        let member = member_definition_key(definition.id.as_str())?;
        let faces = self
            .face_tags
            .iter()
            .filter(|tag| member_key(&tag.id) == Some(member))
            .filter(|tag| names.iter().any(|name| carries(tag, name)))
            .filter_map(|tag| match &tag.target {
                AttributeTarget::Face(face) => Some(face),
                _ => None,
            })
            .collect::<BTreeSet<_>>();
        sole(faces.into_iter())
    }

    /// The plane of `face` in the frame of `definition`, whose current bodies
    /// hold the face.
    fn plane(
        &self,
        definition: &ProductDefinition,
        face: &FaceId,
    ) -> Option<(Point3, UnitVector3)> {
        let records = TopologyRecords::new(self.geometry);
        let face = records.faces(face.as_str())?;
        let shell = records.shells(face.shell.as_str())?;
        let region = records.regions(shell.region.as_str())?;
        let body = records.bodies(region.body.as_str())?;
        let current = self.current.get(&definition.id)?;
        if !definition.bodies.contains(&body.id) || !current.contains(&body.id) {
            return None;
        }
        let surface = records.surfaces(face.surface.as_str())?;
        let Some(SolvedSurfaceGeometry::Plane(plane)) = surface.geometry.solved() else {
            return None;
        };
        let placed = body.transform.unwrap_or_else(Transform::identity);
        Some((
            placed.apply_point(plane.origin().get())?.get(),
            placed.apply_unit_normal(*plane.frame().axis())?,
        ))
    }
}
