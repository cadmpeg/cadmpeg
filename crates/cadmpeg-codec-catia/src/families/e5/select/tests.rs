use super::{contains_all, Cover, Placement, StoredResults};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::FinitePoint3;

fn row(x: i32) -> FinitePoint3 {
    FinitePoint3::new(Point3::new(f64::from(x), 0.0, 0.0)).expect("finite fixture point")
}

fn results(populations: &[&[i32]], exact: bool) -> StoredResults {
    let populations: Vec<Vec<FinitePoint3>> = populations
        .iter()
        .map(|population| population.iter().copied().map(row).collect())
        .collect();
    StoredResults::new(&populations, exact)
}

/// Rosters of one face given by the positions of their lifted vertices. `None`
/// is a roster of two faces without lifted vertices.
fn cover(stored: &StoredResults, rosters: &[Option<&[i32]>], equal: bool) -> Cover {
    let faces: Vec<usize> = rosters
        .iter()
        .map(|roster| if roster.is_some() { 1 } else { 2 })
        .collect();
    stored.cover(&place(stored, rosters), &faces, |_, _| equal)
}

fn place(stored: &StoredResults, rosters: &[Option<&[i32]>]) -> Vec<Placement> {
    rosters
        .iter()
        .map(|roster| {
            roster.map_or(Placement::Unlifted, |vertices| {
                let points: Vec<Point3> = vertices.iter().map(|&x| row(x).get()).collect();
                stored.place(&points)
            })
        })
        .collect()
}

fn selected(rosters: &[usize], unread: usize) -> Cover {
    Cover {
        rosters: rosters.to_vec(),
        unread,
        shorter: false,
    }
}

#[test]
fn an_earlier_stage_yields_to_the_roster_that_contains_it() {
    let stored = results(&[&[0, 1, 2, 3]], true);
    let stages: [Option<&[i32]>; 4] = [
        Some(&[0, 1]),
        Some(&[0, 1, 2]),
        Some(&[3, 2, 1, 0]),
        Some(&[0, 1, 9]),
    ];
    assert_eq!(cover(&stored, &stages, false), selected(&[2], 0));
}

#[test]
fn a_position_stored_twice_admits_the_contained_roster() {
    let stored = results(&[&[0, 1, 2, 3], &[0, 1]], true);
    let rosters: [Option<&[i32]>; 2] = [Some(&[0, 1]), Some(&[0, 1, 2, 3])];
    assert_eq!(cover(&stored, &rosters, false), selected(&[0, 1], 0));
}

#[test]
fn equal_rosters_collapse_only_when_their_shapes_are_equal() {
    let rosters: [Option<&[i32]>; 2] = [Some(&[0, 1]), Some(&[1, 0])];
    let once = results(&[&[0, 1]], true);
    assert_eq!(cover(&once, &rosters, true), selected(&[0], 0));
    assert_eq!(cover(&once, &rosters, false), selected(&[], 1));
    let twice = results(&[&[0, 1], &[0, 1]], true);
    assert_eq!(cover(&twice, &rosters, true), selected(&[0, 1], 0));
}

#[test]
fn a_partly_covered_table_selects_no_roster() {
    let stored = results(&[&[0, 1, 2], &[5, 6]], true);
    let rosters: [Option<&[i32]>; 2] = [Some(&[0, 1]), Some(&[5, 6])];
    assert_eq!(cover(&stored, &rosters, false), selected(&[1], 1));
}

#[test]
fn a_whole_table_selects_its_roster_among_overlapping_rosters() {
    // Tables 1 and 2 share positions 2 and 3 with the first table.
    let stored = results(&[&[0, 1, 2, 3], &[2, 3], &[2, 3, 4]], true);
    let rosters: [Option<&[i32]>; 4] = [
        Some(&[2, 3]),
        Some(&[0, 1, 2]),
        Some(&[0, 1, 2, 3]),
        Some(&[2, 3, 4]),
    ];
    assert_eq!(cover(&stored, &rosters, false), selected(&[0, 2, 3], 0));
}

#[test]
fn several_rosters_account_for_one_table() {
    let stored = results(&[&[0, 1, 1, 2, 3]], true);
    let rosters: [Option<&[i32]>; 3] = [Some(&[0]), Some(&[0, 1]), Some(&[1, 2, 3])];
    assert_eq!(cover(&stored, &rosters, false), selected(&[1, 2], 0));
}

#[test]
fn a_mesh_selects_the_longest_roster_on_its_vertices() {
    // Position 7 is a mesh vertex that is not a body vertex.
    let stored = results(&[&[0, 0, 1, 2, 7]], false);
    let rosters: [Option<&[i32]>; 2] = [Some(&[0, 1]), Some(&[0, 1, 2])];
    assert_eq!(cover(&stored, &rosters, false), selected(&[1], 0));
    let unknown: [Option<&[i32]>; 2] = [None, Some(&[0, 1, 2])];
    assert_eq!(cover(&stored, &unknown, false), selected(&[], 1));
}

#[test]
fn a_mesh_selects_the_most_faces_on_the_same_vertices() {
    let rosters: [Option<&[i32]>; 3] = [Some(&[0, 1, 2]), Some(&[0, 1, 2]), Some(&[2, 1, 0])];
    let select = |exact| {
        let stored = results(&[&[0, 1, 2]], exact);
        stored.cover(&place(&stored, &rosters), &[1, 1, 2], |_, _| false)
    };
    let longest = Cover {
        shorter: true,
        ..selected(&[2], 0)
    };
    assert_eq!(select(false), longest);
    assert_eq!(select(true), selected(&[], 1));
}

#[test]
fn vertices_place_on_stored_positions_within_the_tolerance() {
    let stored = results(&[&[0, 1]], true);
    let near = |x: f64| Point3::new(x, 0.0, 0.0);
    assert_eq!(
        stored.place(&[near(1.001), near(-0.001)]),
        Placement::Stored(vec![1, 0])
    );
    assert_eq!(stored.place(&[near(1.003)]), Placement::Unstored);
    assert_eq!(stored.place(&[near(0.0), near(0.0)]), Placement::Unstored);
}

#[test]
fn containment_counts_repeated_positions() {
    assert!(contains_all(&[1, 1, 2], &[1, 1]));
    assert!(!contains_all(&[1, 2], &[1, 1]));
}

#[test]
fn a_result_accounts_for_each_table_with_its_own_vertices() {
    let stored = results(&[&[0, 1], &[2, 3], &[0, 1]], true);
    let unread = |vertices: &[i32]| {
        stored.unaccounted(&vertices.iter().copied().map(row).collect::<Vec<_>>())
    };
    assert_eq!(unread(&[0, 1, 2, 3, 0, 1]), 0);
    assert_eq!(unread(&[0, 1, 2, 3]), 1);
    assert_eq!(unread(&[0, 2, 3]), 2);
    assert_eq!(unread(&[]), 3);
    let spanning = results(&[&[0, 1, 2, 3], &[0, 1], &[2, 3]], true);
    let vertices: Vec<_> = [0, 1, 2, 3].map(row).to_vec();
    assert_eq!(spanning.unaccounted(&vertices), 1);
}
