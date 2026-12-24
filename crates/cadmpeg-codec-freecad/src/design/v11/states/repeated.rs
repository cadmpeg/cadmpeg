// SPDX-License-Identifier: Apache-2.0
//! The faces and edges of a `Tip`'s shape in the shape of its Body, which
//! stores it again. That copy can differ in records that are no geometry: it
//! can leave out pcurves, write a zero with the other sign, and hold one curve
//! record for each edge where the `Tip`'s shape shares one.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::Topology;
use serde::Serialize;

use super::key::Key;
use super::{shown, shown_curve, IdMap, Shown};

/// The geometry of one face or edge, as bytes.
type Signature = Vec<u8>;

/// Add to `map`, from ids of `tip` to ids of `own`, each face and edge that
/// `map` has no image for and whose geometry one face or edge of each shape
/// has.
pub(super) fn pair(tip: &Topology, own: &Topology, map: &mut IdMap) -> Result<(), CodecError> {
    let unpaired = tip
        .faces
        .iter()
        .map(|face| face.id.as_str())
        .chain(tip.edges.iter().map(|edge| edge.id.as_str()))
        .any(|id| !map.contains_key(id));
    if !unpaired {
        return Ok(());
    }
    let tip = signatures(tip)?;
    let own = signatures(own)?;
    let used = map.values().cloned().collect::<HashSet<_>>();
    let mut found = Vec::new();
    for (tip, own) in tip.iter().zip(&own) {
        let own = unique(own);
        for (signature, id) in unique(tip) {
            let Some(&image) = own.get(signature) else {
                continue;
            };
            if !map.contains_key(id) && !used.contains(image) {
                found.push((id.to_owned(), image.to_owned()));
            }
        }
    }
    map.extend(found);
    Ok(())
}

/// The id of each signature that one record has.
fn unique<'a>(records: &'a [(&'a str, Signature)]) -> HashMap<&'a [u8], &'a str> {
    let mut ids = HashMap::<&[u8], Option<&str>>::new();
    for (id, signature) in records {
        ids.entry(signature.as_slice())
            .and_modify(|one| *one = None)
            .or_insert(Some(id));
    }
    ids.into_iter()
        .filter_map(|(signature, id)| Some((signature, id?)))
        .collect()
}

/// The wire value of `value` without its fields `skip`, with a zero of either
/// sign as one value.
fn bytes(value: &impl Serialize, skip: &[&str]) -> Result<Signature, CodecError> {
    let unmapped = IdMap::default();
    let mut key = Key::new(&unmapped, None).equating_zeros();
    key.value(value, skip)?;
    Ok(key.finish().0)
}

/// `parts`, each with its length, in an order that does not depend on theirs.
fn joined(mut parts: Vec<&[u8]>) -> Signature {
    parts.sort_unstable();
    let mut out = Vec::new();
    for part in parts {
        out.extend_from_slice(&part.len().to_le_bytes());
        out.extend_from_slice(part);
    }
    out
}

/// The signatures of the faces and of the edges of `records`. An edge is its
/// curve, its range, and the points at its ends; a face is its surface, its
/// sense, and its edges.
fn signatures(records: &Topology) -> Result<[Vec<(&str, Signature)>; 2], CodecError> {
    let mut points = HashMap::new();
    for point in &records.points {
        points.insert(point.id.as_str(), bytes(point, &["id", "source_object"])?);
    }
    let vertices = records
        .vertices
        .iter()
        .filter_map(|vertex| Some((vertex.id.as_str(), points.get(vertex.point.as_str())?)))
        .collect::<HashMap<_, _>>();
    let mut curves = HashMap::new();
    for curve in &records.curves {
        let signature = bytes(&Shown(shown_curve(&curve.geometry)), &[])?;
        curves.insert(curve.id.as_str(), signature);
    }
    let mut edges = Vec::with_capacity(records.edges.len());
    for edge in &records.edges {
        let curve = edge
            .carrier
            .curve()
            .and_then(|curve| curves.get(curve.as_str()));
        let range = bytes(&edge.carrier.param_range(), &[])?;
        let ends = [edge.start(), edge.end()]
            .into_iter()
            .flatten()
            .filter_map(|vertex| vertices.get(vertex.as_str()).map(|point| point.as_slice()))
            .collect();
        let signature = joined(vec![
            curve.map_or(&[][..], Vec::as_slice),
            &range,
            &joined(ends),
        ]);
        edges.push((edge.id.as_str(), signature));
    }

    let by_id = edges
        .iter()
        .map(|(id, signature)| (*id, signature.as_slice()))
        .collect::<HashMap<_, _>>();
    let loops = records
        .loops
        .iter()
        .map(|face_loop| (face_loop.id.as_str(), face_loop.face.as_str()))
        .collect::<HashMap<_, _>>();
    let mut bounds = HashMap::<&str, Vec<&[u8]>>::new();
    for coedge in &records.coedges {
        let face = loops.get(coedge.owner_loop.as_str());
        let edge = by_id.get(coedge.edge.as_str());
        if let (Some(&face), Some(&edge)) = (face, edge) {
            bounds.entry(face).or_default().push(edge);
        }
    }
    let mut surfaces = HashMap::new();
    for surface in &records.surfaces {
        let signature = bytes(&Shown(shown(&surface.geometry)), &[])?;
        surfaces.insert(surface.id.as_str(), signature);
    }
    let mut faces = Vec::with_capacity(records.faces.len());
    for face in &records.faces {
        let Some(surface) = surfaces.get(face.surface.as_str()) else {
            continue;
        };
        let sense = bytes(&face.sense, &[])?;
        let edges = joined(bounds.remove(face.id.as_str()).unwrap_or_default());
        let mut signature = joined(vec![surface, &sense]);
        signature.extend(edges);
        faces.push((face.id.as_str(), signature));
    }
    Ok([faces, edges])
}
