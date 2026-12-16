// SPDX-License-Identifier: Apache-2.0
//! The exterior and cavity roles of the shells of a solid REGION.
//!
//! The first REGION of a BODY is the infinite void. A manifold boundary FACE
//! names its solid shell in its back-side links and its void shell in its
//! front-side links, so reciprocal face chains pair the shells on the two
//! sides of each boundary. A boundary paired to the infinite void is the
//! exterior of its solid REGION. In a tree of regions rooted at the infinite
//! void, the shell toward the root bounds the exterior and the shells toward
//! finite void regions bound cavities.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{RegionId, ShellId};
use cadmpeg_ir::topology::{BodyKind, Region, RegionUnstated};

use super::{read_sequence_at, Graph, Node, NodeKind};
use crate::pointer;
use crate::xt::identity::XtIdScope;

/// The role a stored shell plays in its solid REGION.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellRole {
    /// The boundary toward the infinite void.
    Exterior,
    /// A boundary toward a finite void region.
    Cavity,
}

/// The stored shells of one REGION and the roles their face chains prove.
#[derive(Debug)]
pub(crate) struct ShellEvidence {
    /// The shells of the REGION's chain in stored order, by XMT.
    pub(crate) shells: Vec<(u32, Option<ShellRole>)>,
    /// Whether the chain ends at the null reference and names every SHELL
    /// that names the REGION.
    pub(crate) complete: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RegionKind {
    Solid,
    Void,
}

/// `[attributes, body, next, previous, shell_head]` and the stored kind.
#[derive(Clone, Copy)]
struct RegionNode {
    xmt: u32,
    refs: [u32; 5],
    kind: RegionKind,
}

/// `[attributes, body, next, back_face, edge, vertex, region, front_face]`.
#[derive(Clone, Copy)]
struct ShellNode {
    xmt: u32,
    refs: [u32; 8],
}

/// `[next, previous, loop, shell, surface]` and the front-side
/// `[next_front, previous_front, front_shell]`.
#[derive(Clone, Copy)]
struct FaceNode {
    refs: [u32; 5],
    front: Option<[u32; 3]>,
}

fn region_node(node: &Node) -> Option<RegionNode> {
    (node.kind == NodeKind::Region).then_some(())?;
    let mut at = 8 + node.shift;
    let refs = read_sequence_at::<5>(&node.bytes, &mut at)?;
    let kind_at = |at| match node.bytes.get(at) {
        Some(b'S') => Some(RegionKind::Solid),
        Some(b'V') => Some(RegionKind::Void),
        _ => None,
    };
    let kind = if let Some(kind) = kind_at(at) {
        kind
    } else {
        pointer::read_at(&node.bytes, &mut at)?;
        kind_at(at)?
    };
    Some(RegionNode {
        xmt: node.xmt(),
        refs,
        kind,
    })
}

fn shell_node(node: &Node) -> Option<ShellNode> {
    let fields = node.shell_fields()?;
    let wire = |target: Option<crate::xmt::XmtTarget>| target.map_or(1, u32::from);
    Some(ShellNode {
        xmt: node.xmt(),
        refs: [
            wire(fields.attributes),
            wire(fields.body),
            wire(fields.next_shell),
            wire(fields.first_face),
            wire(fields.sentinel_0),
            wire(fields.sentinel_1),
            wire(fields.region),
            wire(fields.last_face),
        ],
    })
}

fn face_node(node: &Node) -> Option<FaceNode> {
    (node.kind == NodeKind::Face).then_some(())?;
    let mut at = 8 + node.shift;
    pointer::read_at(&node.bytes, &mut at)?;
    at += 8;
    let refs = read_sequence_at::<5>(&node.bytes, &mut at)?;
    node.bytes.get(at)?;
    at += 1;
    let front = read_sequence_at::<5>(&node.bytes, &mut at)
        .map(|[_, _, next, previous, shell]| [next, previous, shell]);
    Some(FaceNode { refs, front })
}

/// The regions of `body` from the one whose previous reference is null,
/// along the reciprocal next links.
fn region_chain(body: u32, regions: &HashMap<u32, RegionNode>) -> Option<Vec<RegionNode>> {
    let mut heads = regions
        .values()
        .filter(|region| region.refs[1] == body && region.refs[3] <= 1);
    let head = heads.next()?;
    heads.next().is_none().then_some(())?;
    let mut chain = Vec::new();
    let mut seen = HashSet::new();
    let mut current = *head;
    loop {
        seen.insert(current.xmt).then_some(())?;
        chain.push(current);
        let next = current.refs[2];
        if next <= 1 {
            break;
        }
        let following = regions.get(&next)?;
        (following.refs[1] == body && following.refs[3] == current.xmt).then_some(())?;
        current = *following;
    }
    Some(chain)
}

/// The face set of one shell's back-side chain, or of its front-side chain,
/// when the chain is complete and every face names the shell on that side.
fn face_chain(
    shell: &ShellNode,
    faces: &HashMap<u32, FaceNode>,
    back: bool,
) -> Option<HashSet<u32>> {
    let (head, other_head) = if back {
        (shell.refs[3], shell.refs[7])
    } else {
        (shell.refs[7], shell.refs[3])
    };
    if head <= 1 || other_head > 1 || shell.refs[4] > 1 || shell.refs[5] > 1 {
        return None;
    }
    let mut visited = HashSet::new();
    let mut next = head;
    let mut previous = None;
    while next > 1 {
        let face = faces.get(&next)?;
        let [following, preceding, owner] = if back {
            [face.refs[0], face.refs[1], face.refs[3]]
        } else {
            face.front?
        };
        // A complete front chain can supply the owner of a null front-shell cell.
        if (owner != shell.xmt && (back || owner > 1))
            || (preceding > 1).then_some(preceding) != previous
            || !visited.insert(next)
        {
            return None;
        }
        previous = Some(next);
        next = following;
    }
    Some(visited)
}

/// The shell evidence of every REGION of the bodies in `body_kinds`, by
/// REGION XMT.
#[must_use]
pub(crate) fn shell_evidence(
    graph: &Graph,
    body_kinds: &BTreeMap<u32, BodyKind>,
) -> HashMap<u32, ShellEvidence> {
    let regions: HashMap<u32, RegionNode> = graph
        .of_kind(NodeKind::Region)
        .filter_map(region_node)
        .filter(|region| body_kinds.contains_key(&region.refs[1]))
        .map(|region| (region.xmt, region))
        .collect();
    let candidates: Vec<ShellNode> = graph
        .of_kind(NodeKind::Shell)
        .filter_map(shell_node)
        .filter(|shell| {
            regions
                .get(&shell.refs[6])
                .is_some_and(|region| shell.refs[1] <= 1 || shell.refs[1] == region.refs[1])
        })
        .collect();
    let mut shell_counts = HashMap::<u32, usize>::new();
    for shell in &candidates {
        *shell_counts.entry(shell.refs[6]).or_default() += 1;
    }
    let shells: HashMap<u32, ShellNode> =
        candidates.iter().map(|shell| (shell.xmt, *shell)).collect();
    let faces: HashMap<u32, FaceNode> = graph
        .of_kind(NodeKind::Face)
        .filter_map(|node| Some((node.xmt(), face_node(node)?)))
        .filter(|(_, face)| shells.contains_key(&face.refs[3]))
        .collect();

    let mut evidence = HashMap::new();
    for region in regions.values() {
        let mut members = Vec::new();
        let mut visited = HashSet::new();
        let mut next = region.refs[4];
        while next > 1 && visited.insert(next) {
            let Some(shell) = shells
                .get(&next)
                .filter(|shell| shell.refs[6] == region.xmt)
            else {
                break;
            };
            members.push((next, None));
            next = shell.refs[2];
        }
        evidence.insert(
            region.xmt,
            ShellEvidence {
                complete: next <= 1
                    && members.len() == shell_counts.get(&region.xmt).copied().unwrap_or_default(),
                shells: members,
            },
        );
    }

    let mut fronts = HashMap::new();
    let mut front_claims = HashMap::<u32, Option<u32>>::new();
    let mut back_counts = HashMap::<u32, usize>::new();
    for face in faces.values() {
        *back_counts.entry(face.refs[3]).or_default() += 1;
    }
    for shell in shells
        .values()
        .filter(|shell| regions[&shell.refs[6]].kind == RegionKind::Void)
    {
        if let Some(members) = face_chain(shell, &faces, false) {
            for &face in &members {
                front_claims
                    .entry(face)
                    .and_modify(|claim| *claim = None)
                    .or_insert(Some(shell.xmt));
            }
            fronts.insert(shell.xmt, members);
        }
    }

    let mut partners = HashMap::new();
    for shell in shells
        .values()
        .filter(|shell| regions[&shell.refs[6]].kind == RegionKind::Solid)
    {
        let Some(back) = face_chain(shell, &faces, true) else {
            continue;
        };
        if back_counts.get(&shell.xmt) != Some(&back.len()) {
            continue;
        }
        let Some(opposite) = back
            .iter()
            .next()
            .and_then(|face| front_claims.get(face))
            .copied()
            .flatten()
        else {
            continue;
        };
        if fronts.get(&opposite) == Some(&back)
            && back
                .iter()
                .all(|face| front_claims.get(face) == Some(&Some(opposite)))
            && regions[&shell.refs[6]].refs[1] == regions[&shells[&opposite].refs[6]].refs[1]
        {
            partners.insert(shell.xmt, opposite);
            partners.insert(opposite, shell.xmt);
        }
    }

    let mut region_counts = HashMap::<u32, usize>::new();
    for region in regions.values() {
        *region_counts.entry(region.refs[1]).or_default() += 1;
    }
    let mut roles = HashMap::new();
    for (&body, &kind) in body_kinds
        .iter()
        .filter(|(_, kind)| matches!(kind, BodyKind::Solid | BodyKind::General))
    {
        let Some(chain) = region_chain(body, &regions) else {
            continue;
        };
        let Some(root) = chain
            .first()
            .filter(|region| region.kind == RegionKind::Void)
        else {
            continue;
        };
        let members: HashSet<_> = chain.iter().map(|region| region.xmt).collect();
        let mut direct = HashMap::<u32, Option<u32>>::new();
        for (shell, _) in &evidence[&root.xmt].shells {
            if let Some(&opposite) = partners.get(shell) {
                let region = shells[&opposite].refs[6];
                if members.contains(&region) {
                    direct
                        .entry(region)
                        .and_modify(|slot| *slot = None)
                        .or_insert(Some(opposite));
                }
            }
        }
        if kind == BodyKind::Solid {
            roles.extend(
                direct
                    .into_values()
                    .flatten()
                    .map(|shell| (shell, ShellRole::Exterior)),
            );
        }

        let mut visited = HashSet::from([root.xmt]);
        let mut pending = vec![(root.xmt, None)];
        let mut indirect = HashMap::new();
        let mut tree = true;
        while let Some((region, incoming)) = pending.pop() {
            for &(shell, _) in &evidence[&region].shells {
                if incoming == Some(shell) {
                    continue;
                }
                let Some(&opposite) = partners.get(&shell) else {
                    continue;
                };
                let target = shells[&opposite].refs[6];
                if !members.contains(&target) || !visited.insert(target) {
                    tree = false;
                    continue;
                }
                match regions[&region].kind {
                    RegionKind::Solid => {
                        indirect.insert(shell, ShellRole::Cavity);
                    }
                    RegionKind::Void => {
                        indirect.insert(opposite, ShellRole::Exterior);
                    }
                }
                pending.push((target, Some(opposite)));
            }
        }
        let complete = region_counts.get(&body) == Some(&visited.len())
            && chain.iter().all(|region| {
                let source = &evidence[&region.xmt];
                source.complete
                    && source
                        .shells
                        .iter()
                        .all(|(shell, _)| partners.contains_key(shell))
            });
        if tree && (kind == BodyKind::Solid || complete) {
            roles.extend(indirect);
        }
    }
    for source in evidence.values_mut() {
        for (xmt, role) in &mut source.shells {
            *role = roles.get(xmt).copied();
        }
    }
    evidence
}

/// A REGION whose shells stay unclassified, and the roles its stored face
/// chains prove for some of them.
pub(crate) type UnresolvedRoles = (RegionId, Vec<(ShellId, ShellRole)>);

/// Order the shells of each emitted REGION by the roles its stored face
/// chains prove, and state the roles they leave unresolved.
///
/// A REGION whose every shell has a proved role lists its exterior first and
/// its cavities after it in stored order; one whose every shell is a cavity
/// states no exterior. Any other REGION with more than one shell, or with a
/// stored shell it does not emit, keeps its shells unclassified in stored
/// order. Returns each unresolved REGION identity and its proved
/// `(shell, role)` pairs.
///
/// # Errors
///
/// Returns [`CodecError::Malformed`] when a REGION or SHELL identity does not
/// admit.
pub(crate) fn classify_native_shells<S: std::hash::BuildHasher>(
    regions: &mut [Region],
    evidence: &HashMap<u32, ShellEvidence, S>,
    scope: &XtIdScope,
    region_kind: &str,
    shell_kind: &str,
) -> Result<Vec<UnresolvedRoles>, CodecError> {
    let mut by_region = HashMap::new();
    for (&xmt, source) in evidence {
        by_region.insert(
            scope.id_from_display_kind::<RegionId>(region_kind, xmt)?,
            source,
        );
    }
    let mut unresolved = Vec::new();
    for region in regions.iter_mut() {
        let Some(source) = by_region.get(&region.id) else {
            continue;
        };
        let mut native = Vec::new();
        for (xmt, role) in &source.shells {
            native.push((
                scope.id_from_display_kind::<ShellId>(shell_kind, xmt)?,
                *role,
            ));
        }
        let order: HashMap<_, _> = native
            .iter()
            .enumerate()
            .map(|(index, (id, role))| (id.clone(), (index, *role)))
            .collect();
        let mut shells: Vec<_> = region.stated_shells().cloned().collect();
        shells.sort_by_key(|id| order.get(id).map_or((true, 0), |(rank, _)| (false, *rank)));
        let roles: Vec<_> = shells
            .iter()
            .map(|shell| order.get(shell).and_then(|(_, role)| *role))
            .collect();
        let missing = !source.complete || order.keys().any(|id| !shells.contains(id));
        let exterior = roles
            .iter()
            .position(|role| *role == Some(ShellRole::Exterior));
        if let Some(exterior) = exterior.filter(|_| {
            roles.iter().all(Option::is_some)
                && roles
                    .iter()
                    .filter(|role| **role == Some(ShellRole::Exterior))
                    .count()
                    == 1
        }) {
            shells[..=exterior].rotate_right(1);
            region.set_shells(shells);
            region.unstated = missing.then_some(RegionUnstated::Voids);
        } else if !shells.is_empty() && roles.iter().all(|role| *role == Some(ShellRole::Cavity)) {
            region.set_shells(Vec::new());
            region.unstated = Some(RegionUnstated::Exterior { voids: shells });
        } else if shells.len() > 1 || (missing && !shells.is_empty()) {
            let proven: Vec<_> = shells
                .iter()
                .zip(&roles)
                .filter_map(|(shell, role)| Some((shell.clone(), (*role)?)))
                .collect();
            unresolved.push((region.id.clone(), proven));
            region.set_shells(Vec::new());
            region.unstated = Some(RegionUnstated::Unclassified { shells });
        }
    }
    Ok(unresolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(kind: NodeKind, xmt: u16, fields: Vec<u8>) -> Result<Node, CodecError> {
        let mut bytes = vec![0, kind.code()];
        bytes.extend_from_slice(&xmt.to_be_bytes());
        bytes.extend_from_slice(&u32::from(xmt).to_be_bytes());
        bytes.extend(fields);
        Ok(Node {
            kind,
            xmt: crate::xmt::NonNullXmt::try_from(u32::from(xmt))
                .map_err(CodecError::malformed)?,
            pos: 0,
            end: bytes.len(),
            shift: 0,
            bytes,
        })
    }

    fn references(refs: &[u16]) -> Vec<u8> {
        refs.iter()
            .flat_map(|reference| reference.to_be_bytes())
            .collect()
    }

    fn region_graph(framed: bool, missing_front: bool) -> Result<Graph, CodecError> {
        let mut nodes = Vec::new();
        for (xmt, next, previous, shell, kind) in [
            (20, 3, 1, 13, b'V'),
            (3, 21, 20, 11, b'S'),
            (21, 22, 3, 14, b'V'),
            (22, 1, 21, 15, b'V'),
        ] {
            let mut fields = references(&[1, 2, next, previous, shell]);
            if framed {
                fields.extend(references(&[1]));
            }
            fields.push(kind);
            fields.extend(references(&[1]));
            nodes.push(node(NodeKind::Region, xmt, fields)?);
        }
        for (xmt, body, next, back, region, front) in [
            (11, 2, 12, 31, 3, 1),
            (12, 2, 10, 32, 3, 1),
            (10, 2, 1, 30, 3, 1),
            (13, 1, 1, 1, 20, 30),
            (14, 1, 1, 1, 21, if missing_front { 1 } else { 31 }),
            (15, 1, 1, 1, 22, 32),
        ] {
            nodes.push(node(
                NodeKind::Shell,
                xmt,
                references(&[1, body, next, back, 1, 1, region, front]),
            )?);
        }
        for (xmt, back, front) in [(30, 10, 13), (31, 11, 14), (32, 12, 15)] {
            let mut fields = references(&[1]);
            fields.extend(crate::xt::driver::MISSING_TOLERANCE.to_be_bytes());
            fields.extend(references(&[1, 1, 1, back, 1]));
            fields.push(b'+');
            fields.extend(references(&[1, 1, 1, 1, front]));
            nodes.push(node(NodeKind::Face, xmt, fields)?);
        }
        let mut graph = Graph::default();
        for node in nodes {
            let key = (node.kind, node.xmt());
            graph.by_kind.entry(node.kind).or_default().push(key);
            graph.nodes.insert(key, node);
        }
        Ok(graph)
    }

    #[test]
    fn optional_region_frames_preserve_exterior_and_two_cavity_roles() -> Result<(), CodecError> {
        for (framed, kind) in [
            (false, BodyKind::Solid),
            (true, BodyKind::Solid),
            (false, BodyKind::General),
            (true, BodyKind::General),
        ] {
            let graph = region_graph(framed, false)?;
            let evidence = shell_evidence(&graph, &BTreeMap::from([(2, kind)]));
            let source = &evidence[&3];
            assert!(source.complete);
            assert_eq!(
                source.shells,
                vec![
                    (11, Some(ShellRole::Cavity)),
                    (12, Some(ShellRole::Cavity)),
                    (10, Some(ShellRole::Exterior)),
                ]
            );
        }
        Ok(())
    }

    #[test]
    fn missing_front_chains_stay_unproved_with_region_frames() -> Result<(), CodecError> {
        for framed in [false, true] {
            let graph = region_graph(framed, true)?;
            let evidence = shell_evidence(&graph, &BTreeMap::from([(2, BodyKind::Solid)]));
            assert_eq!(
                evidence[&3].shells,
                vec![
                    (11, None),
                    (12, Some(ShellRole::Cavity)),
                    (10, Some(ShellRole::Exterior)),
                ]
            );
        }
        Ok(())
    }

    #[test]
    fn an_unstated_region_kind_stays_unread() -> Result<(), CodecError> {
        let mut fields = references(&[1, 2, 1, 1, 4, 1]);
        fields.push(b'?');
        fields.extend(references(&[1]));
        assert!(region_node(&node(NodeKind::Region, 3, fields)?).is_none());
        Ok(())
    }

    #[test]
    fn multiple_exteriors_remain_unclassified() -> Result<(), CodecError> {
        let scope = XtIdScope::new("sldprt", "s0")?;
        let region = scope.id_from_display_kind::<RegionId>("region", 1)?;
        let body = scope.id_from_display_kind("body", 2)?;
        let shells = [3, 4]
            .map(|key| scope.id_from_display_kind::<ShellId>("shell", key))
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?;
        let mut regions = vec![Region::new(region.clone(), body, shells.clone())];
        let evidence = HashMap::from([(
            1,
            ShellEvidence {
                shells: vec![
                    (3, Some(ShellRole::Exterior)),
                    (4, Some(ShellRole::Exterior)),
                ],
                complete: true,
            },
        )]);
        let unresolved =
            classify_native_shells(&mut regions, &evidence, &scope, "region", "shell")?;
        assert_eq!(
            unresolved,
            vec![(
                region,
                vec![
                    (shells[0].clone(), ShellRole::Exterior),
                    (shells[1].clone(), ShellRole::Exterior),
                ]
            )]
        );
        assert_eq!(
            regions[0].unstated,
            Some(RegionUnstated::Unclassified { shells })
        );
        Ok(())
    }

    #[test]
    fn unknown_roles_are_reported() -> Result<(), CodecError> {
        let scope = XtIdScope::new("sldprt", "s0")?;
        let region = scope.id_from_display_kind::<RegionId>("region", 1)?;
        let body = scope.id_from_display_kind("body", 2)?;
        let shells = [3, 4]
            .map(|key| scope.id_from_display_kind::<ShellId>("shell", key))
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?;
        let mut regions = vec![Region::new(region.clone(), body, shells.clone())];
        let evidence = HashMap::from([(
            1,
            ShellEvidence {
                shells: vec![(3, None), (4, None)],
                complete: true,
            },
        )]);
        let unresolved =
            classify_native_shells(&mut regions, &evidence, &scope, "region", "shell")?;
        assert_eq!(unresolved, vec![(region, Vec::new())]);
        assert_eq!(
            regions[0].unstated,
            Some(RegionUnstated::Unclassified { shells })
        );
        Ok(())
    }
}
