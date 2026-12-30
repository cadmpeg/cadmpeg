// SPDX-License-Identifier: Apache-2.0
//! The instance definitions that no instance reference names, as product
//! definitions that stand at no place.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashSet;

use cadmpeg_check::checkpoint::ModelCheckpoint;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::wire_body::WireBodyIds;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{
    BodyId, CurveId, EdgeId, IdentityKey, PointId, ProductDefinitionId, VertexId,
};
use cadmpeg_ir::ids::{RegionId, ShellId};
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::ParameterInterval;
use cadmpeg_ir::tessellation::{Meshed, Tessellation};
use cadmpeg_ir::topology::{Body, Edge, EdgeCarrier, EdgeEnds, Point, Vertex};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, SourceObjectAssociation};

use super::{
    annotate_derived, instance_members_are_unique, CandidateError, CurveForm, DecodeContext,
    ExactnessTarget, InstanceSelection, ObjectDisplay, ObjectReference, ReferenceFailure,
};
use crate::decoded_curve::DecodedCurve;
use crate::instances::{DefinitionKind, InstanceDefinition};
use crate::wire::Uuid;

impl DecodeContext<'_> {
    /// Decodes the members of each definition that no reference names, in the
    /// coordinates of the definition. A reference that does not read may name
    /// any definition, so then none is known to be unplaced.
    pub(super) fn decode_unplaced_definitions(&mut self) -> Result<(), CodecError> {
        if self.neutral_scale().is_none() {
            return Ok(());
        }
        let scan = self.scan;
        let mut named = HashSet::new();
        for object in &scan.objects {
            let Some(class) = object.class_uuid() else {
                return Ok(());
            };
            if !crate::instances::is_reference_class(class) {
                continue;
            }
            let reference = object.framed().and_then(|object| {
                crate::instances::parse_reference(scan.data, object.class_data_range.clone()).ok()
            });
            let Some(reference) = reference else {
                return Ok(());
            };
            named.insert(reference.definition_id());
        }
        let mut claimed = HashSet::new();
        for definition in scan.definitions.definitions() {
            if definition.members.is_empty() || named.contains(&definition.id()) {
                continue;
            }
            let outcome = self.expand_atomically(|context| {
                context.decode_unplaced_definition(definition, &claimed)
            })?;
            match outcome {
                Ok(()) => claimed.extend(definition.members.iter().copied()),
                Err(refusal) => {
                    if let Some(refusal) = refusal {
                        self.report.phase_warnings.push(format_args!(
                            "unplaced instance definition {}: {refusal}",
                            definition.id()
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    fn decode_unplaced_definition(
        &mut self,
        definition: &InstanceDefinition,
        claimed: &HashSet<Uuid>,
    ) -> Result<(), ReferenceFailure> {
        if self.scan.definitions.is_ambiguous(definition.id()) {
            return Err("its UUID is duplicated".to_owned().into());
        }
        if matches!(definition.kind, DefinitionKind::Unset) {
            return Err("its type is unset".to_owned().into());
        }
        if !instance_members_are_unique(&definition.members) {
            return Err("it lists a member twice".to_owned().into());
        }
        let first = ModelCheckpoint::capture(self.session.document());
        for &member in &definition.members {
            if claimed.contains(&member) {
                return Err(
                    format!("another unplaced definition holds its member {member}").into(),
                );
            }
            let order = match self.resolve_object(member) {
                ObjectReference::Resolved(order) => order,
                ObjectReference::Missing => {
                    return Err(format!("its member {member} is missing").into());
                }
                ObjectReference::Ambiguous => {
                    return Err(format!("its member {member} is ambiguous").into());
                }
            };
            self.decode_unplaced_member(order, member)?;
        }
        if first.same_state(&ModelCheckpoint::capture(self.session.document())) {
            return Err("none of its members is a body or a mesh".to_owned().into());
        }
        self.state_unplaced_definition(definition, &first)
    }

    fn decode_unplaced_member(
        &mut self,
        order: usize,
        member: Uuid,
    ) -> Result<(), ReferenceFailure> {
        self.expansion_budget.member()?;
        let object = &self.scan.objects[order];
        if object.class_uuid().is_some_and(super::is_annotation) {
            return Ok(());
        }
        if object
            .class_uuid()
            .is_some_and(crate::instances::is_reference_class)
        {
            return Err(format!("its member {member} is an instance reference").into());
        }
        let identity = object
            .identity()
            .ok_or_else(|| format!("its member {member} has no identity"))?;
        let key = IdentityKey::try_new(identity.key.clone()).map_err(CodecError::malformed)?;
        let before = ModelCheckpoint::capture(self.session.document());
        let natives = self.pending_natives.len();
        self.instance_selection = Some(InstanceSelection {
            source_order: order,
            key,
            path: Vec::new(),
            placement: Transform::identity(),
            curves: CurveForm::WireBody,
        });
        let decoded = self.decode_geometry();
        self.instance_selection = None;
        decoded?;
        let document = self.session.document();
        let holds_body = document.geometry.bodies.len() > before.arena_len::<Body>();
        let holds_mesh = document.model.tessellations[before.arena_len::<Tessellation>()..]
            .iter()
            .any(|mesh| self.mesh_bodies.contains_key(mesh.id.as_str()));
        if !(holds_body || holds_mesh) || self.pending_natives.len() > natives {
            return Err(format!("its member {member} has no reading as a body or a mesh").into());
        }
        Ok(())
    }

    /// States the definition that owns the bodies and meshes since `first`.
    fn state_unplaced_definition(
        &mut self,
        definition: &InstanceDefinition,
        first: &ModelCheckpoint,
    ) -> Result<(), ReferenceFailure> {
        self.expand
            .ctx()
            .charge_entities(1, "Rhino product definition")?;
        let uuid = definition.id();
        let mut stated = ProductDefinition::new(
            ProductDefinitionId::compose(
                &cadmpeg_ir::identity_namespace!("rhino", "model", "product-definition"),
                IdentityKey::encode_key_text(&uuid.to_string()),
            ),
            Storage::Embedded,
        );
        stated.source_name = crate::presentation::named(&definition.name);
        stated.description = crate::presentation::named(&definition.description);
        stated.native_ref =
            cadmpeg_ir::native::native_record_id(crate::product::definition_id(uuid));
        let document = self.session.edit_appended_model(first)?;
        stated.bodies = document.geometry.bodies[first.arena_len::<Body>()..]
            .iter()
            .map(|body| body.id.clone())
            .collect();
        for mesh in &mut document.model.tessellations[first.arena_len::<Tessellation>()..] {
            if let Some(body) = self.mesh_bodies.remove(mesh.id.as_str()) {
                mesh.of = body.of(stated.id.clone());
            } else if matches!(mesh.of, Meshed::Unresolved) {
                mesh.of = Meshed::Display {
                    definition: stated.id.clone(),
                };
            }
        }
        document.model.product_definitions.push(stated);
        Ok(())
    }
}

/// The two ends of a curve object.
pub(super) fn ends(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    curve: &DecodedCurve,
) -> Result<[FinitePoint3; 2], CandidateError> {
    crate::curves::piece_ends(ctx, curve)
        .map_err(CandidateError::from)?
        .and_then(|[start, end]| Some([FinitePoint3::new(start)?, FinitePoint3::new(end)?]))
        .ok_or_else(|| CandidateError::Admission("the curve has no finite ends".to_owned()))
}

pub(crate) struct Wire<'a> {
    pub(crate) curve: CurveId,
    pub(crate) ends: [FinitePoint3; 2],
    pub(crate) key: &'a IdentityKey,
    pub(crate) ids: WireBodyIds,
    pub(crate) association: Option<&'a SourceObjectAssociation>,
    pub(crate) display: ObjectDisplay,
}

/// The identities of the body of the object `key`, with one region and one shell.
pub(crate) fn object_body_ids(key: &IdentityKey) -> WireBodyIds {
    WireBodyIds {
        body: BodyId::compose(
            &cadmpeg_ir::identity_namespace!("rhino", "object", "body"),
            key.clone(),
        ),
        region: RegionId::compose(
            &cadmpeg_ir::identity_namespace!("rhino", "object", "region"),
            key.clone(),
        ),
        shell: ShellId::compose(
            &cadmpeg_ir::identity_namespace!("rhino", "object", "shell"),
            key.clone(),
        ),
    }
}

/// The wire body of one curve object: one edge over the whole curve, with a
/// vertex at each end where the curve is open.
pub(crate) fn push_wire_body(
    ir: &mut CadIr,
    annotations: &mut impl ExactnessTarget,
    wire: Wire<'_>,
) -> Result<BodyId, CandidateError> {
    let Wire {
        curve,
        ends,
        key,
        ids,
        association,
        display,
    } = wire;
    let closed = cadmpeg_ir::eval::curve_endpoints_coincident(
        ends.map(FinitePoint3::get),
        ir.tolerances.linear.get(),
    );
    let (carrier, ends) = if closed {
        (EdgeCarrier::Curve(curve), None)
    } else {
        let range = ir
            .geometry
            .curves
            .iter()
            .rev()
            .find(|record| record.id == curve)
            .and_then(|record| match (&record.parameter_range, &record.geometry) {
                (Some(range), _) => Some(range.endpoints()),
                (None, CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs))) => Some(
                    cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs)?.endpoints(),
                ),
                _ => None,
            })
            .and_then(|range| ParameterInterval::new(range).ok())
            .ok_or_else(|| {
                CandidateError::Admission("the curve has no finite domain".to_owned())
            })?;
        let [start, end] = [
            (ends[0], cadmpeg_ir::identity_key!(".start")),
            (ends[1], cadmpeg_ir::identity_key!(".end")),
        ]
        .map(|(position, end)| {
            let key = key.clone().then(end);
            let point = PointId::compose(
                &cadmpeg_ir::identity_namespace!("rhino", "object", "point"),
                key.clone(),
            );
            let vertex = VertexId::compose(
                &cadmpeg_ir::identity_namespace!("rhino", "object", "vertex"),
                key,
            );
            annotate_derived(annotations, &point);
            annotate_derived(annotations, &vertex);
            ir.geometry
                .points
                .push(Point::new(point.clone(), position, association.cloned()));
            ir.geometry
                .vertices
                .push(Vertex::new(vertex.clone(), point));
            vertex
        });
        (
            EdgeCarrier::Bounded(curve, range),
            Some(EdgeEnds::new(start, end)),
        )
    };
    let edge = EdgeId::compose(
        &cadmpeg_ir::identity_namespace!("rhino", "object", "edge"),
        key.clone(),
    );
    annotate_derived(annotations, &edge);
    annotate_derived(annotations, &ids.shell);
    annotate_derived(annotations, &ids.region);
    annotate_derived(annotations, &ids.body);
    ir.geometry.edges.push(Edge {
        ends,
        ..Edge::new(edge.clone(), carrier)
    });
    let id = ids.body.clone();
    if let Some(body) = ir.geometry.push_wire_body(ids, vec![edge], Vec::new()) {
        body.name = display.name;
        body.color = display.color;
        body.visible = display.visible;
    }
    Ok(id)
}
