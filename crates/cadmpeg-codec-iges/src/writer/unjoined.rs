// SPDX-License-Identifier: Apache-2.0
//! Open shells, and solids where the version defines no solid, restated as
//! unjoined trimmed surfaces for an IGES version that defines no open shell.

use super::{has_brep_topology, is_decoder_free_geometry_body};
use crate::loss::IgesLossCode;
use cadmpeg_ir::ids::{BodyId, EdgeId, RegionId, ShellId};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::owners::loops_from_faces;
use cadmpeg_ir::topology::{Body, BodyKind, Region, Shell};
use cadmpeg_ir::CadIr;
use std::collections::{BTreeMap, BTreeSet};

const RESTATED: &str = ":unjoined.";

/// Whether `version` holds the faces of `body` as trimmed surfaces only.
fn is_restated(body: &Body, version: crate::IgesVersion) -> bool {
    !is_decoder_free_geometry_body(body)
        && (body.kind == BodyKind::Sheet
            || (body.kind == BodyKind::Solid && !version.defines_solids()))
}

/// Whether `version` holds the B-rep faces of `ir` as trimmed surfaces only,
/// and the document states each region and shell in full.
pub(super) fn restates_bodies(ir: &CadIr, version: crate::IgesVersion) -> bool {
    let geometry = &ir.geometry;
    let wire_bodies = geometry
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Wire)
        .map(|body| &body.id)
        .collect::<BTreeSet<_>>();
    let owners = geometry.body_owners();
    let is_wire = |shell: &Shell| {
        let body = owners.of_shell(&shell.id);
        body.is_some_and(|body| wire_bodies.contains(body))
    };
    !version.defines_open_shells()
        && has_brep_topology(ir)
        && !geometry
            .bodies
            .iter()
            .any(|body| body.kind == BodyKind::Solid && !is_restated(body, version))
        && !geometry
            .regions
            .iter()
            .any(|region| region.unstated.is_some())
        && !geometry
            .shells
            .iter()
            .any(|shell| shell.unstated.is_some() || (!shell.members.is_empty() && !is_wire(shell)))
}

/// The document with each sheet body of more than one face, and each solid
/// body where `version` defines no solid (Type 186), restated as one sheet
/// body per face, with a copy of each edge for each further use, and a
/// `writer.open-shell-unjoined` or `writer.solid-unjoined` note per restated
/// body, and the body each added sheet body is split from, by its id. `None`
/// when `version` defines the open shell (Type 514 Form 2), or when the
/// document needs no restatement or has no trimmed-surface form.
pub(super) fn unjoined_open_shells(
    ir: &CadIr,
    version: crate::IgesVersion,
) -> Option<(CadIr, Vec<LossNote>, BTreeMap<BodyId, BodyId>)> {
    let geometry = &ir.geometry;
    let restated_kind = |body: &Body| is_restated(body, version);
    if !restates_bodies(ir, version)
        || geometry
            .loops
            .iter()
            .any(|loop_| loop_.vertices().next().is_some())
    {
        return None;
    }
    let mut unjoined = ir.clone();
    let mut split_bodies = BTreeMap::new();
    let mut sources = BTreeMap::new();
    for body in unjoined
        .geometry
        .bodies
        .iter_mut()
        .filter(|body| restated_kind(body))
    {
        body.kind = BodyKind::Sheet;
    }
    let children = geometry.child_lists();
    let records = TopologyRecords::new(geometry);
    let mut unjoined_faces = (unjoined.geometry.faces.iter_mut())
        .map(|face| (face.id.clone(), face))
        .collect::<BTreeMap<_, _>>();
    let mut removed_regions = BTreeSet::new();
    let mut removed_shells = BTreeSet::new();
    let mut kept_regions = BTreeMap::new();
    for body in geometry.bodies.iter().filter(|body| restated_kind(body)) {
        let regions = children.stated_body_regions(&body.id);
        let shells = regions
            .iter()
            .flat_map(|region| region.stated_shells())
            .collect::<Vec<_>>();
        let faces = children.stated_body_faces(&body.id).collect::<Vec<_>>();
        let Some(first) = faces.first() else {
            continue;
        };
        if faces.len() == 1 && regions.len() == 1 && shells.len() == 1 {
            continue;
        }
        let kept_shell = first.shell.clone();
        let kept_region = records.shells(kept_shell.as_str())?.region.clone();
        removed_regions.extend(
            regions
                .iter()
                .filter(|region| region.id != kept_region)
                .map(|region| region.id.clone()),
        );
        removed_shells.extend(
            shells
                .iter()
                .filter(|shell| ***shell != kept_shell)
                .map(|shell| (*shell).clone()),
        );
        kept_regions.insert(kept_region.clone(), (body.id.clone(), kept_shell.clone()));
        let mut bodies = Vec::new();
        for (ordinal, face) in faces.iter().enumerate().skip(1) {
            let body_id = BodyId::try_from(format!("{}{RESTATED}{ordinal}", body.id)).ok()?;
            let region_id = RegionId::try_from(format!("{kept_region}{RESTATED}{ordinal}")).ok()?;
            let shell_id = ShellId::try_from(format!("{kept_shell}{RESTATED}{ordinal}")).ok()?;
            let mut split = body.clone();
            split.id = body_id.clone();
            split.kind = BodyKind::Sheet;
            unjoined.geometry.bodies.push(split);
            unjoined.geometry.regions.push(Region::new(
                region_id.clone(),
                body_id.clone(),
                vec![shell_id.clone()],
            ));
            unjoined
                .geometry
                .shells
                .push(Shell::new(shell_id.clone(), region_id));
            unjoined_faces.get_mut(&face.id)?.shell = shell_id;
            bodies.push(body_id.to_string());
            sources.insert(body_id, body.id.clone());
        }
        split_bodies.insert(body.id.as_str(), (faces.len(), bodies));
    }
    if !removed_regions.is_empty() {
        unjoined
            .geometry
            .regions
            .retain(|region| !removed_regions.contains(&region.id));
    }
    if !removed_shells.is_empty() {
        unjoined
            .geometry
            .shells
            .retain(|shell| !removed_shells.contains(&shell.id));
    }
    for region in &mut unjoined.geometry.regions {
        if let Some((body_id, kept_shell)) = kept_regions.get(&region.id) {
            *region = Region::new(region.id.clone(), body_id.clone(), vec![kept_shell.clone()]);
        }
    }
    let faces = geometry.body_owners().of_faces(&geometry.faces);
    let body_of_loop = loops_from_faces(&faces, &geometry.loops);
    let mut uses = BTreeMap::<EdgeId, usize>::new();
    let mut copies = Vec::new();
    let mut shared = BTreeSet::new();
    for coedge in &mut unjoined.geometry.coedges {
        coedge.radial_next = coedge.id.clone();
        let count = uses.entry(coedge.edge.clone()).or_default();
        *count += 1;
        if *count == 1 {
            continue;
        }
        let edge = records.edges(coedge.edge.as_str())?;
        let mut copy = edge.clone();
        copy.id = EdgeId::try_from(format!("{}{RESTATED}{count}", edge.id)).ok()?;
        coedge.edge = copy.id.clone();
        copies.push(copy);
        shared.extend(body_of_loop.get(&coedge.owner_loop).copied());
    }
    unjoined.geometry.edges.extend(copies);
    if has_brep_topology(&unjoined) {
        return None;
    }
    let mut losses = Vec::new();
    for body in &geometry.bodies {
        let split = split_bodies.get(body.id.as_str());
        if body.kind == BodyKind::Solid && restated_kind(body) {
            let faces = split.map_or_else(
                || "its face is written as a trimmed surface".to_owned(),
                |(faces, bodies)| {
                    format!(
                        "it is written as {faces} unjoined trimmed surfaces, in it and in bodies {}",
                        bodies.join(", ")
                    )
                },
            );
            losses.push(IgesLossCode::WriterSolidUnjoined.note(format!(
                "IGES {} defines no manifold solid B-rep (Type 186) for body {}: {faces}, the edges its faces share are not joined, and the bounded volume is not stated",
                version.name(),
                body.id
            )));
            continue;
        }
        if split.is_none() && !shared.contains(&body.id) {
            continue;
        }
        let surfaces = split.map_or_else(
            || "its faces are written as unjoined trimmed surfaces".to_owned(),
            |(faces, bodies)| {
                format!(
                    "it is written as {faces} unjoined trimmed surfaces, in it and in bodies {}",
                    bodies.join(", ")
                )
            },
        );
        losses.push(IgesLossCode::WriterOpenShellUnjoined.note(format!(
            "IGES {} defines no open shell (Type 514 Form 2) for body {}: {surfaces}, and the edges its faces share are not joined",
            version.name(),
            body.id
        )));
    }
    Some((unjoined, losses, sources))
}
