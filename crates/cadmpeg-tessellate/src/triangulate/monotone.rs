// SPDX-License-Identifier: Apache-2.0
//! Triangulation of simple polygons via y-monotone decomposition.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cmp::Ordering;

use cadmpeg_ir::math::portable::Portable;

use crate::plane::{cross2, signed_area, Uv};

#[inline]
fn below(points: &[Uv], ring: &[usize], a: usize, b: usize) -> bool {
    let pa = points[ring[a]];
    let pb = points[ring[b]];
    pa[1] < pb[1] || (pa[1] == pb[1] && pa[0] > pb[0])
}

#[inline]
fn edge_x(points: &[Uv], ring: &[usize], e: usize, next: &[usize], y: f64) -> f64 {
    let a = points[ring[e]];
    let b = points[ring[next[e]]];
    let dy = b[1] - a[1];
    if dy == 0.0 {
        a[0].min(b[0])
    } else {
        a[0] + (b[0] - a[0]) * (y - a[1]) / dy
    }
}

fn push_ccw(points: &[Uv], out: &mut Vec<[usize; 3]>, a: usize, b: usize, c: usize) {
    let turn = cross2(points[a], points[b], points[c]);
    if turn >= 0.0 {
        out.push([a, b, c]);
    } else {
        out.push([a, c, b]);
    }
}

/// Triangulates a simple counterclockwise polygon `ring` (no consecutive
/// duplicate points, `ring.len() >= 4`). Returns `None` if decomposition does
/// not yield `ring.len() - 2` triangles. Worst-case time is `O(n^2)` because
/// the active-edge list is scanned linearly on removal and shifted on insert.
pub(super) fn triangulate_simple(points: &[Uv], ring: &[usize]) -> Option<Vec<[usize; 3]>> {
    let m = ring.len();
    if m < 4 {
        return None;
    }
    let next: Vec<usize> = (0..m)
        .map(|i| i.checked_add(1).filter(|&n| n < m).unwrap_or(0))
        .collect();
    let last_vertex = m.checked_sub(1)?;
    let prev: Vec<usize> = (0..m)
        .map(|i| i.checked_sub(1).unwrap_or(last_vertex))
        .collect();

    let mut order: Vec<usize> = (0..m).collect();
    order.sort_unstable_by(|&a, &b| {
        if a == b {
            Ordering::Equal
        } else if below(points, ring, a, b) {
            Ordering::Greater
        } else {
            Ordering::Less
        }
    });

    let mut is_merge: Vec<bool> = std::iter::repeat_n(false, m).collect();
    for v in 0..m {
        let p = prev[v];
        let n = next[v];
        if !below(points, ring, p, v)
            && !below(points, ring, n, v)
            && cross2(points[ring[p]], points[ring[v]], points[ring[n]]) <= 0.0
        {
            is_merge[v] = true;
        }
    }

    let mut active: Vec<usize> = Vec::new();
    let mut helper: Vec<usize> = std::iter::repeat_n(0_usize, m).collect();
    let mut diagonals: Vec<(usize, usize)> = Vec::new();

    let insert_edge = |active: &mut Vec<usize>, e: usize, y: f64| {
        let x = edge_x(points, ring, e, &next, y);
        let pos = active.partition_point(|&other| {
            let ox = edge_x(points, ring, other, &next, y);
            match ox.total_cmp(&x) {
                Ordering::Less => true,
                Ordering::Greater => false,
                Ordering::Equal => other < e,
            }
        });
        active.insert(pos, e);
    };
    let remove_edge = |active: &mut Vec<usize>, e: usize| {
        if let Some(pos) = active.iter().position(|&other| other == e) {
            active.remove(pos);
        }
    };
    let left_edge = |active: &[usize], x: f64, y: f64| -> Option<usize> {
        let pos = active.partition_point(|&other| edge_x(points, ring, other, &next, y) <= x);
        active.get(pos.checked_sub(1)?).copied()
    };

    for &v in &order {
        let p = prev[v];
        let n = next[v];
        let pv = points[ring[v]];
        let prev_below = below(points, ring, p, v);
        let next_below = below(points, ring, n, v);
        let convex = cross2(points[ring[p]], pv, points[ring[n]]) > 0.0;
        if prev_below && next_below {
            if convex {
                // Start
                insert_edge(&mut active, v, pv[1]);
                helper[v] = v;
            } else {
                // Split
                let ej = left_edge(&active, pv[0], pv[1])?;
                diagonals.push((v, helper[ej]));
                helper[ej] = v;
                insert_edge(&mut active, v, pv[1]);
                helper[v] = v;
            }
        } else if !prev_below && !next_below {
            if convex {
                // End
                if is_merge[helper[p]] {
                    diagonals.push((v, helper[p]));
                }
                remove_edge(&mut active, p);
            } else {
                // Merge
                if is_merge[helper[p]] {
                    diagonals.push((v, helper[p]));
                }
                remove_edge(&mut active, p);
                let ej = left_edge(&active, pv[0], pv[1])?;
                if is_merge[helper[ej]] {
                    diagonals.push((v, helper[ej]));
                }
                helper[ej] = v;
            }
        } else if next_below && !prev_below {
            // Regular, interior to the right
            if is_merge[helper[p]] {
                diagonals.push((v, helper[p]));
            }
            remove_edge(&mut active, p);
            insert_edge(&mut active, v, pv[1]);
            helper[v] = v;
        } else {
            // Regular, interior to the left
            let ej = left_edge(&active, pv[0], pv[1])?;
            if is_merge[helper[ej]] {
                diagonals.push((v, helper[ej]));
            }
            helper[ej] = v;
        }
    }

    let faces = split_faces(points, ring, &next, &diagonals)?;
    let expected = m.checked_sub(2)?;
    let mut triangles = Vec::with_capacity(expected);
    for face in faces {
        triangulate_monotone(points, ring, &face, &mut triangles)?;
    }
    (triangles.len() == expected).then_some(triangles)
}

fn split_faces(
    points: &[Uv],
    ring: &[usize],
    next: &[usize],
    diagonals: &[(usize, usize)],
) -> Option<Vec<Vec<usize>>> {
    let m = ring.len();
    // Build directed half-edges: polygon boundary + both directions per diagonal.
    let mut edges: Vec<(usize, usize)> = Vec::with_capacity(
        m.checked_mul(2)?
            .checked_add(diagonals.len().checked_mul(2)?)?,
    );
    let mut out_edges: Vec<Vec<usize>> = (0..m).map(|_| Vec::new()).collect();
    let mut visited: Vec<bool> = Vec::with_capacity(
        m.checked_mul(2)?
            .checked_add(diagonals.len().checked_mul(2)?)?,
    );
    let mut add = |u: usize, v: usize, skip: bool| {
        let id = edges.len();
        edges.push((u, v));
        out_edges[u].push(id);
        visited.push(skip);
    };
    for (u, &v) in next.iter().enumerate() {
        add(u, v, false);
        add(v, u, true);
    }
    for &(u, v) in diagonals {
        add(u, v, false);
        add(v, u, false);
    }
    // Sort outgoing half-edges counterclockwise around each vertex.
    for (u, list) in out_edges.iter_mut().enumerate() {
        let pu = points[ring[u]];
        list.sort_unstable_by(|&a, &b| {
            let pa = points[ring[edges[a].1]];
            let pb = points[ring[edges[b].1]];
            let aa = (pa[1] - pu[1]).portable_atan2(pa[0] - pu[0]);
            let ab = (pb[1] - pu[1]).portable_atan2(pb[0] - pu[0]);
            aa.total_cmp(&ab)
        });
    }
    // Trace each interior face counterclockwise using the sorted adjacency lists.
    let mut faces = Vec::new();
    for start in 0..edges.len() {
        if visited[start] {
            continue;
        }
        let mut face = Vec::new();
        let mut cur = start;
        loop {
            if visited[cur] {
                break;
            }
            visited[cur] = true;
            let (u, v) = edges[cur];
            face.push(u);
            let adj = &out_edges[v];
            let twin_pos = adj.iter().position(|&id| edges[id].1 == u)?;
            let next_pos = twin_pos.checked_sub(1).unwrap_or(adj.len().checked_sub(1)?);
            cur = adj[next_pos];
            if cur == start {
                break;
            }
            if face.len() > edges.len() {
                return None;
            }
        }
        if face.len() >= 3 {
            let poly: Vec<Uv> = face.iter().map(|&idx| points[ring[idx]]).collect();
            if signed_area(&poly) > 0.0 {
                faces.push(face);
            }
        }
    }
    Some(faces)
}

fn triangulate_monotone(
    points: &[Uv],
    ring: &[usize],
    face: &[usize],
    out: &mut Vec<[usize; 3]>,
) -> Option<()> {
    let k = face.len();
    if k < 3 {
        return None;
    }
    if k == 3 {
        push_ccw(points, out, ring[face[0]], ring[face[1]], ring[face[2]]);
        return Some(());
    }
    // Find top (highest y, then lowest x) and bottom positions in `face`.
    let mut top_pos = 0_usize;
    let mut bot_pos = 0_usize;
    for pos in 1..k {
        if below(points, ring, face[top_pos], face[pos]) {
            top_pos = pos;
        }
        if below(points, ring, face[pos], face[bot_pos]) {
            bot_pos = pos;
        }
    }
    let last_pos = k.checked_sub(1)?;
    let advance = |pos: usize| pos.checked_add(1).filter(|&n| n < k).unwrap_or(0);
    let step_back = |pos: usize| pos.checked_sub(1).unwrap_or(last_pos);
    // Left chain goes CCW from top_pos to bot_pos; right chain goes CW from top_pos to bot_pos.
    let mut left_chain = Vec::new();
    let mut pos = top_pos;
    loop {
        left_chain.push(face[pos]);
        if pos == bot_pos {
            break;
        }
        pos = advance(pos);
        if left_chain.len() > k {
            return None;
        }
    }
    let mut right_chain = Vec::new();
    let mut pos = step_back(top_pos);
    while pos != bot_pos {
        right_chain.push(face[pos]);
        pos = step_back(pos);
        if right_chain.len() > k {
            return None;
        }
    }
    // Merge the two descending chains into one sorted list of (vertex, is_left).
    let mut sorted: Vec<(usize, bool)> = Vec::with_capacity(k);
    let (mut li, mut ri) = (0_usize, 0_usize);
    while li < left_chain.len() && ri < right_chain.len() {
        if below(points, ring, right_chain[ri], left_chain[li]) {
            sorted.push((left_chain[li], true));
            li = li.checked_add(1)?;
        } else {
            sorted.push((right_chain[ri], false));
            ri = ri.checked_add(1)?;
        }
    }
    for &v in &left_chain[li..] {
        sorted.push((v, true));
    }
    for &v in &right_chain[ri..] {
        sorted.push((v, false));
    }
    if sorted.len() != k {
        return None;
    }

    let mut stack = vec![sorted[0], sorted[1]];
    let last_idx = k.checked_sub(1)?;
    for &(u, u_left) in &sorted[2..last_idx] {
        let &(_, top_left) = stack.last()?;
        if u_left == top_left {
            let mut last = stack.pop()?.0;
            while let Some(&(v, _)) = stack.last() {
                let turn = cross2(points[ring[last]], points[ring[u]], points[ring[v]]);
                let inside = if u_left { turn > 0.0 } else { turn < 0.0 };
                if !inside {
                    break;
                }
                push_ccw(points, out, ring[u], ring[last], ring[v]);
                last = stack.pop()?.0;
            }
            stack.push((last, u_left));
            stack.push((u, u_left));
        } else {
            let mut prev_v = stack.pop()?.0;
            let saved_top = prev_v;
            while let Some((v, _)) = stack.pop() {
                push_ccw(points, out, ring[u], ring[prev_v], ring[v]);
                prev_v = v;
            }
            stack.push((saved_top, top_left));
            stack.push((u, u_left));
        }
    }
    let u = sorted[last_idx].0;
    let mut prev_v = stack.pop()?.0;
    while let Some((v, _)) = stack.pop() {
        push_ccw(points, out, ring[u], ring[prev_v], ring[v]);
        prev_v = v;
    }
    Some(())
}
