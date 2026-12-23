//! Bipartite distinct-domain matching.
//!
//! Pure combinatorics over caller-supplied domains; no byte knowledge.

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use std::collections::VecDeque;

/// Charge one matching visit to the caller's slice.
///
/// Returns `false` when the caller's slice is used up; the search then ends
/// without a matching.
fn charge_matching_work(budget: &WorkBudget) -> bool {
    !budget.exhausted() && budget.remaining() != 0 && budget.charge()
}

pub(crate) fn distinct_domain_matching<'a>(
    ctx: &DecodeContext<'_>,
    domains: impl IntoIterator<Item = &'a [usize]>,
    point_count: usize,
    budget: &WorkBudget,
) -> Result<Option<Vec<usize>>, CodecError> {
    let mut admitted_domains = Vec::new();
    for domain in domains {
        admitted_domains.push(domain);
    }
    let domains = admitted_domains;
    if domains.len() > point_count {
        return Ok(None);
    }
    let mut owner = ctx.alloc_filled(point_count, None::<usize>, "catia_match_owners")?;
    let mut matched = ctx.alloc_filled(domains.len(), false, "catia_match_flags")?;
    let mut matched_count = 0usize;
    while matched_count < domains.len() {
        let mut distance =
            ctx.alloc_filled(domains.len(), None::<usize>, "catia_match_distance")?;
        let mut queue = VecDeque::new();
        for root in 0..domains.len() {
            if !matched[root] {
                distance[root] = Some(0);
                queue.push_back(root);
            }
        }
        let mut shortest = None;
        while let Some(root) = queue.pop_front() {
            let Some(root_distance) = distance[root] else {
                continue;
            };
            if shortest.is_some_and(|bound| root_distance >= bound) {
                continue;
            }
            for &point in domains[root] {
                if !charge_matching_work(budget) {
                    return Ok(None);
                }
                if point >= point_count {
                    continue;
                }
                if let Some(next) = owner[point] {
                    if distance[next].is_none() {
                        distance[next] = Some(root_distance + 1);
                        queue.push_back(next);
                    }
                } else {
                    shortest = Some(root_distance);
                }
            }
        }
        let Some(shortest) = shortest else {
            return Ok(None);
        };
        let mut cursor = ctx.alloc_filled(domains.len(), 0usize, "catia_match_cursor")?;
        let mut incoming = ctx.alloc_filled(domains.len(), None, "catia_match_incoming")?;
        let mut augmented = 0usize;
        for start in 0..domains.len() {
            if matched[start] || distance[start] != Some(0) {
                continue;
            }
            let mut roots = Vec::new();
            roots.push(start);
            let mut free_point = None;
            while let Some(&root) = roots.last() {
                let mut advanced = false;
                let root_distance = distance[root];
                while cursor[root] < domains[root].len() {
                    let point = domains[root][cursor[root]];
                    cursor[root] += 1;
                    if !charge_matching_work(budget) {
                        return Ok(None);
                    }
                    if point >= point_count {
                        continue;
                    }
                    match owner[point] {
                        None if root_distance == Some(shortest) => {
                            free_point = Some(point);
                            advanced = true;
                            break;
                        }
                        Some(next)
                            if root_distance
                                .is_some_and(|value| distance[next] == Some(value + 1)) =>
                        {
                            incoming[next] = Some(point);
                            roots.push(next);
                            advanced = true;
                            break;
                        }
                        _ => {}
                    }
                }
                if free_point.is_some() {
                    break;
                }
                if !advanced {
                    distance[root] = None;
                    roots.pop();
                }
            }
            let Some(mut point) = free_point else {
                continue;
            };
            for (index, &root) in roots.iter().enumerate().rev() {
                owner[point] = Some(root);
                if index != 0 {
                    let Some(previous) = incoming[root] else {
                        return Ok(None);
                    };
                    point = previous;
                }
            }
            matched[start] = true;
            matched_count += 1;
            augmented += 1;
        }
        if augmented == 0 {
            return Ok(None);
        }
    }
    let mut assignment = ctx.alloc_filled(domains.len(), None, "catia_match_assignment")?;
    for (point, domain) in owner.into_iter().enumerate() {
        if let Some(domain) = domain {
            assignment[domain] = Some(point);
        }
    }
    let mut completed = Vec::new();
    for point in assignment {
        let Some(point) = point else {
            return Ok(None);
        };
        completed.push(point);
    }
    Ok(Some(completed))
}

pub(crate) fn retain_distinct_matching_supports(
    ctx: &DecodeContext<'_>,
    domains: &mut [Vec<usize>],
    point_count: usize,
    matching: &[usize],
    budget: &WorkBudget,
) -> Result<Option<bool>, CodecError> {
    if domains.len() != matching.len()
        || domains.len() > point_count
        || matching.iter().any(|point| *point >= point_count)
    {
        return Ok(None);
    }
    let Some(node_count) = domains.len().checked_add(point_count) else {
        return Ok(None);
    };
    let mut graph = ctx.alloc_filled(node_count, Vec::new(), "catia_match_support_graph")?;
    let mut reverse = ctx.alloc_filled(node_count, Vec::new(), "catia_match_support_reverse")?;
    let mut matched_points = ctx.alloc_filled(point_count, false, "catia_match_support_points")?;
    for (domain, values) in domains.iter().enumerate() {
        if !values.contains(&matching[domain]) || matched_points[matching[domain]] {
            return Ok(None);
        }
        matched_points[matching[domain]] = true;
        for &point in values {
            if point >= point_count {
                return Ok(None);
            }
            if !charge_matching_work(budget) {
                return Ok(None);
            }
            let point_node = domains.len() + point;
            let (from, to) = if point == matching[domain] {
                (point_node, domain)
            } else {
                (domain, point_node)
            };
            graph[from].push(to);
            reverse[to].push(from);
        }
    }

    let mut visited = ctx.alloc_filled(node_count, false, "catia_match_support_visit")?;
    let mut finish_order = Vec::new();
    for start in 0..node_count {
        if visited[start] {
            continue;
        }
        visited[start] = true;
        let mut stack = Vec::new();
        stack.push((start, 0usize));
        while let Some((node, edge_index)) = stack.pop() {
            if let Some(&next) = graph[node].get(edge_index) {
                stack.push((node, edge_index + 1));
                if !charge_matching_work(budget) {
                    return Ok(None);
                }
                if !visited[next] {
                    visited[next] = true;
                    stack.push((next, 0));
                }
            } else {
                finish_order.push(node);
            }
        }
    }

    let mut component = ctx.alloc_filled(node_count, None, "catia_match_support_components")?;
    let mut component_count = 0usize;
    for &start in finish_order.iter().rev() {
        if component[start].is_some() {
            continue;
        }
        component[start] = Some(component_count);
        let mut stack = Vec::new();
        stack.push(start);
        while let Some(node) = stack.pop() {
            for &next in &reverse[node] {
                if !charge_matching_work(budget) {
                    return Ok(None);
                }
                if component[next].is_none() {
                    component[next] = Some(component_count);
                    stack.push(next);
                }
            }
        }
        component_count += 1;
    }

    let mut reaches_free = ctx.alloc_filled(node_count, false, "catia_match_support_free")?;
    let mut queue = VecDeque::new();
    for (point, matched) in matched_points.into_iter().enumerate() {
        if !matched {
            let node = domains.len() + point;
            reaches_free[node] = true;
            queue.push_back(node);
        }
    }
    while let Some(node) = queue.pop_front() {
        for &previous in &reverse[node] {
            if !charge_matching_work(budget) {
                return Ok(None);
            }
            if !reaches_free[previous] {
                reaches_free[previous] = true;
                queue.push_back(previous);
            }
        }
    }

    let domain_count = domains.len();
    let mut changed = false;
    for (domain, values) in domains.iter_mut().enumerate() {
        let before = values.len();
        values.retain(|point| {
            *point == matching[domain]
                || component[domain] == component[domain_count + *point]
                || reaches_free[domain_count + *point]
        });
        changed |= values.len() != before;
    }
    Ok(Some(changed))
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, WorkBudget};

    use super::{distinct_domain_matching, retain_distinct_matching_supports};

    #[test]
    fn used_up_caller_slice_skips_the_matching_without_fusing_the_session() {
        crate::test_support::with_service_context(|ctx| {
            let budget = WorkBudget::new(1);
            let domains: [&[usize]; 2] = [&[0, 1], &[0, 1]];
            assert_eq!(
                distinct_domain_matching(ctx, domains, 2, &budget)
                    .expect("caller slice exhaustion is not a session refusal"),
                None
            );
            assert!(budget.exhausted() || budget.remaining() == 0);
            assert!(ctx.resource_refusal().is_none());
            assert!(
                distinct_domain_matching(ctx, domains, 2, &WorkBudget::new(1_000))
                    .expect("a sufficient caller slice completes")
                    .is_some()
            );
        });
    }

    #[test]
    fn matching_supports_retain_alternating_cycles_and_paths_to_free_points() {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &DecodePolicy::service())
            .expect("build the decode context");
        let mut domains = [vec![0, 1], vec![0, 2]];

        assert_eq!(
            retain_distinct_matching_supports(
                &ctx,
                &mut domains,
                3,
                &[1, 0],
                &WorkBudget::new(1_000)
            )
            .expect("retain distinct matching supports"),
            Some(false)
        );
        assert_eq!(domains, [vec![0, 1], vec![0, 2]]);
    }

    #[test]
    fn matching_supports_remove_edges_outside_every_complete_matching() {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &DecodePolicy::service())
            .expect("build the decode context");
        let mut domains = [vec![0, 1], vec![0]];

        assert_eq!(
            retain_distinct_matching_supports(
                &ctx,
                &mut domains,
                2,
                &[1, 0],
                &WorkBudget::new(1_000)
            )
            .expect("retain distinct matching supports"),
            Some(true)
        );
        assert_eq!(domains, [vec![1], vec![0]]);
    }

    #[test]
    fn matching_support_pruning_matches_forced_edge_search() {
        const POINT_COUNT: usize = 4;
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &DecodePolicy::service())
            .expect("build the decode context");
        for first_mask in 1u8..1 << POINT_COUNT {
            for second_mask in 1u8..1 << POINT_COUNT {
                for third_mask in 1u8..1 << POINT_COUNT {
                    let original = [first_mask, second_mask, third_mask].map(|mask| {
                        (0..POINT_COUNT)
                            .filter(|point| mask & (1 << point) != 0)
                            .collect::<Vec<_>>()
                    });
                    let Some(matching) = distinct_domain_matching(
                        &ctx,
                        original.iter().map(Vec::as_slice),
                        POINT_COUNT,
                        &WorkBudget::new(1_000),
                    )
                    .expect("find a distinct domain matching") else {
                        continue;
                    };
                    let mut pruned = original.clone();
                    retain_distinct_matching_supports(
                        &ctx,
                        &mut pruned,
                        POINT_COUNT,
                        &matching,
                        &WorkBudget::new(1_000),
                    )
                    .expect("retain distinct matching supports")
                    .expect("valid matching");
                    for (domain, values) in original.iter().enumerate() {
                        for &point in values {
                            let mut forced = original.clone();
                            forced[domain] = vec![point];
                            let supported = distinct_domain_matching(
                                &ctx,
                                forced.iter().map(Vec::as_slice),
                                POINT_COUNT,
                                &WorkBudget::new(1_000),
                            )
                            .expect("find a distinct domain matching")
                            .is_some();
                            assert_eq!(
                                pruned[domain].contains(&point),
                                supported,
                                "domains={original:?}, edge=({domain}, {point})"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn matching_more_domains_than_points_has_no_solution() {
        let domains = [vec![0]];
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &policy)
            .expect("build the decode context");
        assert!(distinct_domain_matching(
            &ctx,
            domains.iter().map(Vec::as_slice),
            0,
            &WorkBudget::new(1_000),
        )
        .expect("find a distinct domain matching")
        .is_none());
    }

    #[test]
    fn matching_supports_refuse_a_point_outside_the_point_count() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &policy)
            .expect("build the decode context");
        let mut domains = [vec![0, 2]];
        assert!(retain_distinct_matching_supports(
            &ctx,
            &mut domains,
            2,
            &[0],
            &WorkBudget::new(1_000)
        )
        .expect("retain distinct matching supports")
        .is_none());
    }
}
