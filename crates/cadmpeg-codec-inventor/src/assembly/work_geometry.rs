// SPDX-License-Identifier: Apache-2.0
//! The assembly's own work geometry, read from the browser tree of its `AmDc`
//! segment.
//!
//! An assembly stores its own design records in its `AmDc` segment under the
//! type identifiers and payload forms of the part segment. One browser root
//! node owns the feature label whose participants are the top level of the
//! assembly's browser tree, in browser order. The work-plane, work-axis, and
//! work-point records among the participants are the assembly's own work
//! geometry; the records a constraint side copies are not participants and
//! stay native. The first seven work-geometry participants, when they are the
//! YZ, XZ, and XY planes, the X, Y, and Z axes, and the origin point at their
//! identity values, are the origin items; the rest are user items. Participants
//! after the end marker are below it.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use crate::design::DesignInventory;
use crate::feature::history::WorkGeometryHolder;
use crate::feature::node::{Node, NodeKind};
use crate::feature::{
    history_feature_id, PmDcFeatureLabel, PmDcFeatureProperty, PmDcFeaturePropertyKind,
    PmDcWorkPlane,
};
use crate::loss::InventorLossCode;
use crate::record_identity::RecordIdentity;

/// The bound of the identity values of the origin items, in internal
/// centimetres.
const ORIGIN_EPSILON: f64 = 1e-9;

/// One work-geometry record listed in the browser tree, with its position
/// relative to the end marker.
enum Listed<'a> {
    Plane(&'a PmDcWorkPlane, bool),
    Axis(&'a PmDcFeatureProperty, bool),
    Point(&'a PmDcFeatureProperty, bool),
}

impl<'a> Listed<'a> {
    fn identity(&self) -> &'a RecordIdentity {
        match self {
            Self::Plane(record, _) => &record.identity,
            Self::Axis(record, _) | Self::Point(record, _) => &record.identity,
        }
    }

    fn below_end(&self) -> bool {
        match self {
            Self::Plane(_, below) | Self::Axis(_, below) | Self::Point(_, below) => *below,
        }
    }
}

/// The datum nodes of the assembly's own work geometry, in browser order.
///
/// A segment takes part only when it has exactly one browser root node and
/// the root owns exactly one feature label. A work-geometry record takes part
/// only when the root label lists it; the geometry copies a constraint side
/// stores are not listed and stay native. The first seven listed records are
/// the origin items when they are, in order, the YZ, XZ, and XY planes, the X,
/// Y, and Z axes, and the origin point, each at its identity value; otherwise
/// no record is an origin item. Feature items of the browser tree are counted
/// and reported once; their records stay native.
pub(crate) fn nodes(
    ctx: &DecodeContext<'_>,
    design: &DesignInventory,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<Node>, CodecError> {
    let records = &design.assembly;
    if records.feature_items != 0 {
        losses.push(InventorLossCode::AssemblyFeatureNative.note(format!(
            "Retained {} Inventor assembly feature item record(s) as native records: the occurrence each feature changes and the coordinates of its changed solid are not joined.",
            records.feature_items
        )));
    }
    let mut labels: HashMap<(&str, u32), &PmDcFeatureLabel> = HashMap::new();
    let mut duplicate_owners: HashSet<(&str, u32)> = HashSet::new();
    for label in &records.labels {
        let Some(owner) = label.header.owner.record_ordinal() else {
            continue;
        };
        let key = (label.identity.segment_token.as_str(), owner);
        if labels.insert(key, label).is_some() {
            duplicate_owners.insert(key);
        }
    }
    for key in duplicate_owners {
        labels.remove(&key);
    }
    let mut planes: HashMap<(&str, u32), &PmDcWorkPlane> = HashMap::new();
    for plane in &records.work_planes {
        planes.insert(
            (
                plane.identity.segment_token.as_str(),
                plane.identity.record_ordinal,
            ),
            plane,
        );
    }
    let mut axes: HashMap<(&str, u32), &PmDcFeatureProperty> = HashMap::new();
    for axis in &records.work_axes {
        axes.insert(
            (
                axis.identity.segment_token.as_str(),
                axis.identity.record_ordinal,
            ),
            axis,
        );
    }
    let mut points: HashMap<(&str, u32), &PmDcFeatureProperty> = HashMap::new();
    for point in &records.work_points {
        points.insert(
            (
                point.identity.segment_token.as_str(),
                point.identity.record_ordinal,
            ),
            point,
        );
    }
    let end_markers: HashSet<(&str, u32)> = records
        .end_markers
        .iter()
        .map(|marker| (marker.segment_token.as_str(), marker.record_ordinal))
        .collect();
    let mut root_ordinals: HashMap<&str, Vec<u32>> = HashMap::new();
    for root in &records.roots {
        root_ordinals
            .entry(root.segment_token.as_str())
            .or_default()
            .push(root.record_ordinal);
    }
    let mut nodes = Vec::new();
    let mut ordinal = 0_u64;
    let mut walked: HashSet<&str> = HashSet::new();
    for root in &records.roots {
        let token = root.segment_token.as_str();
        if !walked.insert(token) {
            continue;
        }
        let Some(ordinals) = root_ordinals.get(token) else {
            continue;
        };
        if ordinals.len() != 1 {
            continue;
        }
        let Some(root_label) = labels.get(&(token, ordinals[0])) else {
            continue;
        };
        let mut listed: Vec<Listed<'_>> = Vec::new();
        let mut below_end = false;
        for reference in root_label.participants.references() {
            let Some(record_ordinal) = reference.record_ordinal() else {
                continue;
            };
            let key = (token, record_ordinal);
            if end_markers.contains(&key) {
                below_end = true;
                continue;
            }
            if let Some(plane) = planes.get(&key) {
                listed.push(Listed::Plane(plane, below_end));
            } else if let Some(axis) = axes.get(&key) {
                listed.push(Listed::Axis(axis, below_end));
            } else if let Some(point) = points.get(&key) {
                listed.push(Listed::Point(point, below_end));
            }
        }
        let origin_items = if listed.len() >= 7
            && (0..7).all(|position| origin_item(&listed[position], position))
        {
            7
        } else {
            0
        };
        for (index, item) in listed.iter().enumerate() {
            let identity = item.identity();
            let holder = if index < origin_items {
                WorkGeometryHolder::OriginFolder
            } else {
                WorkGeometryHolder::User
            };
            let kind = match item {
                Listed::Plane(plane, _) => {
                    NodeKind::WorkPlane(crate::feature::work_plane::plane(plane))
                }
                Listed::Axis(axis, _) => match &axis.kind {
                    PmDcFeaturePropertyKind::WorkAxis { origin, span, .. } => {
                        NodeKind::WorkAxis(crate::feature::work_geometry::axis(origin, span))
                    }
                    _ => NodeKind::WorkAxis(None),
                },
                Listed::Point(point, _) => match &point.kind {
                    PmDcFeaturePropertyKind::WorkPoint { origin, .. } => {
                        NodeKind::WorkPoint(crate::feature::work_geometry::point(origin))
                    }
                    _ => NodeKind::WorkPoint(None),
                },
            };
            let name = labels
                .get(&(token, identity.record_ordinal))
                .and_then(|label| label.name())
                .map(str::to_owned);
            ordinal = ordinal.checked_add(1).ok_or_else(|| {
                CodecError::malformed("Inventor assembly history ordinal overflows")
            })?;
            ctx.charge_entities(1, "project Inventor assembly work geometry datum")?;
            nodes.push(Node {
                id: history_feature_id(identity)?,
                record: match item {
                    Listed::Plane(record, _) => record.id(),
                    Listed::Axis(record, _) | Listed::Point(record, _) => record.id(),
                },
                ordinal,
                name,
                suppressed: None,
                placed: true,
                below_end: item.below_end(),
                flat_pattern: false,
                holder,
                inputs: Vec::new(),
                shown: None,
                kind,
            });
        }
    }
    Ok(nodes)
}

/// Whether the listed record at `position` is the origin item of that
/// position: the YZ, XZ, and XY planes, the X, Y, and Z axes, and the origin
/// point, each at its identity value.
fn origin_item(item: &Listed<'_>, position: usize) -> bool {
    match (item, position) {
        (Listed::Plane(plane, _), 0..=2) => {
            let origin = plane.origin.map(FiniteReal::get);
            let u = plane.u_axis.map(FiniteReal::get);
            let v = plane.v_axis.map(FiniteReal::get);
            let normal = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            origin.iter().all(|value| value.abs() <= ORIGIN_EPSILON)
                && (0..3).all(|axis| {
                    (normal[axis] - if axis == position { 1.0 } else { 0.0 }).abs()
                        <= ORIGIN_EPSILON
                })
        }
        (Listed::Axis(record, _), 3..=5) => {
            let PmDcFeaturePropertyKind::WorkAxis { origin, span, .. } = &record.kind else {
                return false;
            };
            let direction = position - 3;
            (0..3).all(|axis| {
                (origin[axis].get() - if axis == direction { -1.0 } else { 0.0 }).abs()
                    <= ORIGIN_EPSILON
                    && (span[axis].get() - if axis == direction { 2.0 } else { 0.0 }).abs()
                        <= ORIGIN_EPSILON
            })
        }
        (Listed::Point(record, _), 6) => {
            let PmDcFeaturePropertyKind::WorkPoint { origin, .. } = &record.kind else {
                return false;
            };
            origin
                .iter()
                .all(|value| value.get().abs() <= ORIGIN_EPSILON)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};

    use crate::design::{AssemblyDesignRecords, ASSEMBLY_END_MARKER_TYPE, ASSEMBLY_ROOT_TYPE};
    use crate::feature::tests::{reference_list, test_header, test_label, test_property};
    use crate::feature::{ClassId, PmDcWorkPlanePayload, WORK_PLANE_TYPE};
    use crate::record_identity::{Located, RecordTypeId};

    fn finite(value: f64) -> FiniteReal {
        FiniteReal::new(value).expect("finite test value")
    }

    fn triple(x: f64, y: f64, z: f64) -> [FiniteReal; 3] {
        [finite(x), finite(y), finite(z)]
    }

    fn identity(ordinal: u32, type_id: [u8; 16]) -> RecordIdentity {
        RecordIdentity {
            segment_token: cadmpeg_ir::identity_key!("generated"),
            record_ordinal: ordinal,
            type_id: RecordTypeId::from_bytes(type_id),
        }
    }

    fn class_id() -> ClassId {
        ClassId::try_from("0".repeat(32)).expect("class id")
    }

    fn plane(ordinal: u32, origin: [f64; 3], u: [f64; 3], v: [f64; 3]) -> PmDcWorkPlane {
        Located::new(
            PmDcWorkPlanePayload {
                save_version_major: 18,
                header: test_header(),
                entity_flags: 0,
                values: Vec::new(),
                marker: false,
                origin: triple(origin[0], origin[1], origin[2]),
                u_axis: triple(u[0], u[1], u[2]),
                v_axis: triple(v[0], v[1], v[2]),
            },
            RecordTypeId::from_bytes(WORK_PLANE_TYPE),
            cadmpeg_ir::identity_key!("generated"),
            ordinal,
        )
    }

    fn axis(ordinal: u32, origin: [f64; 3], span: [f64; 3]) -> PmDcFeatureProperty {
        test_property(
            ordinal,
            PmDcFeaturePropertyKind::WorkAxis {
                entity_flags: 0,
                values: Vec::new(),
                references: reference_list(&[]),
                marker: false,
                origin: triple(origin[0], origin[1], origin[2]),
                span: triple(span[0], span[1], span[2]),
                state: 0,
            },
        )
    }

    fn point(ordinal: u32, origin: [f64; 3]) -> PmDcFeatureProperty {
        test_property(
            ordinal,
            PmDcFeaturePropertyKind::WorkPoint {
                entity_flags: 0,
                values: Vec::new(),
                origin: triple(origin[0], origin[1], origin[2]),
                references: [reference_list(&[]), reference_list(&[])],
            },
        )
    }

    /// The origin seven at ordinals 1 through 7, a user plane at 8, the end
    /// marker at 9, a plane below the end marker at 10, and a work plane at 11
    /// that no label lists.
    fn inventory() -> DesignInventory {
        let mut assembly = AssemblyDesignRecords::default();
        assembly.roots.push(identity(0, ASSEMBLY_ROOT_TYPE));
        assembly
            .end_markers
            .push(identity(9, ASSEMBLY_END_MARKER_TYPE));
        assembly.labels.push(test_label(
            0,
            2,
            class_id(),
            &[2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
        ));
        for ordinal in 1..=8 {
            assembly
                .labels
                .push(test_label(ordinal, 100 + ordinal, class_id(), &[]));
        }
        assembly.labels.push(test_label(10, 110, class_id(), &[]));
        assembly
            .work_planes
            .push(plane(1, [0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]));
        assembly
            .work_planes
            .push(plane(2, [0.0; 3], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]));
        assembly
            .work_planes
            .push(plane(3, [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
        assembly
            .work_axes
            .push(axis(4, [-1.0, 0.0, 0.0], [2.0, 0.0, 0.0]));
        assembly
            .work_axes
            .push(axis(5, [0.0, -1.0, 0.0], [0.0, 2.0, 0.0]));
        assembly
            .work_axes
            .push(axis(6, [0.0, 0.0, -1.0], [0.0, 0.0, 2.0]));
        assembly.work_points.push(point(7, [0.0; 3]));
        assembly
            .work_planes
            .push(plane(8, [1.0, 2.0, 3.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
        assembly
            .work_planes
            .push(plane(10, [4.0, 5.0, 6.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
        assembly
            .work_planes
            .push(plane(11, [7.0, 8.0, 9.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
        DesignInventory {
            parameters: Vec::new(),
            text_parameters: Vec::new(),
            expressions: Vec::new(),
            units: Vec::new(),
            parameter_tables: Vec::new(),
            model_roots: Vec::new(),
            brep_segments: Vec::new(),
            issues: Vec::new(),
            opaque_base_units: HashMap::new(),
            assembly,
            display_units: crate::design::DocumentDisplayUnits::default(),
        }
    }

    #[test]
    fn browser_tree_emits_origin_and_user_datums_in_order() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let design = inventory();
        let mut losses = Vec::new();
        let nodes = nodes(&ctx, &design, &mut losses).expect("datum nodes");
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(nodes.len(), 9);
        for (index, node) in nodes.iter().enumerate() {
            let ordinal = u64::try_from(index).expect("test index fits u64");
            assert_eq!(node.ordinal, ordinal + 1);
            assert!(node.placed);
            assert!(!node.flat_pattern);
            assert_eq!(node.suppressed, None);
        }
        for node in &nodes[..7] {
            assert_eq!(node.holder, WorkGeometryHolder::OriginFolder);
            assert!(!node.below_end);
        }
        assert_eq!(nodes[7].holder, WorkGeometryHolder::User);
        assert!(!nodes[7].below_end);
        assert_eq!(nodes[8].holder, WorkGeometryHolder::User);
        assert!(nodes[8].below_end);
        assert!(matches!(&nodes[0].kind, NodeKind::WorkPlane(Some(_))));
        assert!(matches!(&nodes[3].kind, NodeKind::WorkAxis(Some(_))));
        assert!(matches!(&nodes[6].kind, NodeKind::WorkPoint(Some(_))));
        assert_eq!(nodes[0].name.as_deref(), Some("Feature 101"));
        assert_eq!(nodes[7].name.as_deref(), Some("Feature 108"));
        // The work plane at ordinal 11 that no label lists stays native.
        assert!(nodes.iter().all(|node| !node.record.ends_with("-11")));
    }

    #[test]
    fn a_tree_without_the_origin_sequence_emits_user_items_only() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let mut design = inventory();
        design.assembly.work_planes[0] =
            plane(1, [5.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        let mut losses = Vec::new();
        let nodes = nodes(&ctx, &design, &mut losses).expect("datum nodes");
        assert_eq!(nodes.len(), 9);
        assert!(nodes
            .iter()
            .all(|node| node.holder == WorkGeometryHolder::User));
    }

    #[test]
    fn feature_items_are_reported_and_stay_native() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let mut design = inventory();
        design.assembly.feature_items = 2;
        let mut losses = Vec::new();
        let nodes = nodes(&ctx, &design, &mut losses).expect("datum nodes");
        assert_eq!(nodes.len(), 9);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            InventorLossCode::AssemblyFeatureNative.note("").code
        );
    }

    #[test]
    fn a_segment_without_a_single_root_and_root_label_emits_nothing() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let mut design = inventory();
        design.assembly.roots.clear();
        let mut losses = Vec::new();
        assert!(nodes(&ctx, &design, &mut losses)
            .expect("no nodes")
            .is_empty());
        let mut design = inventory();
        design.assembly.roots.push(identity(1, ASSEMBLY_ROOT_TYPE));
        let mut losses = Vec::new();
        assert!(nodes(&ctx, &design, &mut losses)
            .expect("no nodes")
            .is_empty());
        let mut design = inventory();
        design.assembly.labels.clear();
        let mut losses = Vec::new();
        assert!(nodes(&ctx, &design, &mut losses)
            .expect("no nodes")
            .is_empty());
    }
}
