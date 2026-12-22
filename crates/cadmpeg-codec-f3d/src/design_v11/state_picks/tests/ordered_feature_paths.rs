// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::container::{Container, OrderedKind, UnorderedKind};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::design::refs::Member;

#[test]
fn ordered_feature_paths_strictly_precedes_handles_nested_and_unordered() {
    let fid = |name: &str| FeatureId::mint(format!("f3d:model:feature#{name}")).unwrap();
    let cid = |name: &str| ContainerId::mint(format!("f3d:model:container#{name}")).unwrap();

    let f_early = fid("early");
    let f_nested_a = fid("nested_a");
    let f_nested_b = fid("nested_b");
    let f_late = fid("late");
    let f_unordered = fid("unordered");

    let containers = vec![
        Container::Ordered {
            id: cid("root"),
            name: None,
            kind: OrderedKind::Timeline,
            members: vec![
                Member::Feature(f_early.clone()),
                Member::Container(cid("sub")),
                Member::Feature(f_late.clone()),
            ],
            folders: Vec::new(),
            rollback: None,
            placement: None,
        },
        Container::Ordered {
            id: cid("sub"),
            name: None,
            kind: OrderedKind::Timeline,
            members: vec![
                Member::Feature(f_nested_a.clone()),
                Member::Feature(f_nested_b.clone()),
            ],
            folders: Vec::new(),
            rollback: None,
            placement: None,
        },
        Container::Unordered {
            id: cid("group"),
            name: None,
            kind: UnorderedKind::Group,
            members: [Member::Feature(f_unordered.clone())].into_iter().collect(),
        },
    ];
    let order = super::super::OrderedFeaturePaths::build(&containers);
    assert!(order.strictly_precedes(&f_early, &f_nested_a));
    assert!(order.strictly_precedes(&f_nested_a, &f_nested_b));
    assert!(order.strictly_precedes(&f_nested_b, &f_late));
    assert!(!order.strictly_precedes(&f_early, &f_early));
    assert!(!order.strictly_precedes(&f_late, &f_early));
    assert!(!order.strictly_precedes(&f_nested_b, &f_nested_a));
    assert!(!order.strictly_precedes(&f_unordered, &f_late));
    assert!(!order.strictly_precedes(&f_early, &f_unordered));
}
