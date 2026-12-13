// SPDX-License-Identifier: Apache-2.0

use super::{
    codes, ctx, display_record, named_block, occurrence, owned, prototype, reference,
    synthetic_scan, tree_with, IDENTITY, ROTATED, SHIFTED_X, SHIFTED_X_10, TURN_X, TURN_Z, TURN_ZX,
};
use crate::assembly::{placement, project, project_with_display};
use crate::loss::SldprtLossCode;

#[test]
fn each_flexible_occurrence_is_reported_with_its_sub_assembly_placements_kept() {
    let sub_assembly = format!(
        r#"<swModel id="5" swFileRef="6"><swReference id="14" swName="Pin" swReferenceNumber="1" swModelRef="8" swTransform="{SHIFTED_X}"/></swModel>"#
    );
    let placed = |id: &str, flexible: &str| {
        format!(
            r#"<swReference id="{id}" swName="Sub" swReferenceNumber="{id}" swModelRef="5"{flexible} swTransform="{IDENTITY}"/>"#
        )
    };
    let flexible = SldprtLossCode::AssemblyFlexiblePlacementsNotTransferred
        .kind()
        .local_code()
        .to_string();

    let references = [
        placed("4", r#" swFlexible="YES""#),
        placed("7", r#" swFlexible="NO""#),
        placed("10", ""),
        placed("11", r#" swFlexible="YES""#),
    ]
    .concat();
    let projection = project(&ctx(), &tree_with(&references, &sub_assembly)).expect("project");
    let messages = projection
        .losses()
        .iter()
        .filter(|loss| loss.code.local_code() == flexible)
        .map(|loss| loss.message.clone())
        .collect::<Vec<_>>();
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].starts_with("2 occurrence(s) are flexible or hold"));
    assert!(messages[0].contains("Sub-4"));
    assert!(messages[0].contains("Sub-11"));
    assert!(!messages[0].contains("Sub-7"));
    assert!(!messages[0].contains("Sub-10"));
    assert_eq!(
        occurrence(&projection, "sldprt:assembly:occurrence#14").transform,
        placement(SHIFTED_X)
    );

    let rigid = [placed("7", r#" swFlexible="NO""#), placed("10", "")].concat();
    let projection = project(&ctx(), &tree_with(&rigid, &sub_assembly)).expect("project");
    assert!(!codes(&projection).contains(&flexible));
}

/// Assert that the occurrence `id` has the placement `rows`, in millimetres.
fn assert_placed(projection: &crate::assembly::AssemblyProjection, id: &str, rows: [[f64; 4]; 3]) {
    let actual = occurrence(projection, id)
        .transform
        .expect("a placement")
        .affine_rows();
    for (actual, expected) in actual.iter().flatten().zip(rows.iter().flatten()) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "{id}: {actual} {expected}"
        );
    }
}

fn sub_instance(id: &str, name: &str, model: &str, flexible: &str, transform: &str) -> String {
    format!(
        r#"<swReference id="{id}" swName="{name}" swReferenceNumber="{id}" swModelRef="{model}" swFlexible="{flexible}" swTransform="{transform}"/>"#
    )
}

/// Sub-assembly model 5 places `Pin-14` 3 mm along x and `Pin-15` at the
/// origin.
fn two_pins() -> String {
    format!(
        r#"<swModel id="5" swFileRef="6">{}{}</swModel>"#,
        reference("14", "8", SHIFTED_X),
        reference("15", "8", IDENTITY)
    )
}

/// A flexible instance `Sub-4`, turned about z, and a rigid instance `Sub-7`
/// of model 5.
fn one_flexible_tree() -> String {
    let references = [
        sub_instance("4", "Sub", "5", "YES", ROTATED),
        sub_instance("7", "Sub", "5", "NO", IDENTITY),
    ]
    .concat();
    tree_with(&references, &two_pins())
}

/// `Sub-4` moved `Pin-14` to 5 mm along x, and turned `Pin-15` about x and
/// moved it 7 mm along z. The records hold placements from the root.
fn moved_records() -> [Vec<u8>; 3] {
    [
        display_record("Sub-4@Top", Some(TURN_Z), [0.0, 0.02, 0.0]),
        display_record("Sub-4@Top/Pin-14@Sub", Some(TURN_Z), [0.0, 0.025, 0.0]),
        display_record("Sub-4@Top/Pin-15@Sub", Some(TURN_ZX), [0.0, 0.02, 0.007]),
    ]
}

fn flexible_loss_messages(projection: &crate::assembly::AssemblyProjection) -> Vec<String> {
    let code = SldprtLossCode::AssemblyFlexiblePlacementsNotTransferred.kind();
    projection
        .losses()
        .iter()
        .filter(|loss| loss.code == code)
        .map(|loss| loss.message.clone())
        .collect()
}

#[test]
fn a_moved_flexible_instance_has_its_own_definition_with_solved_placements() {
    let display = moved_records().concat();
    let projection = project_with_display(&ctx(), &one_flexible_tree(), &display).expect("project");

    assert!(flexible_loss_messages(&projection).is_empty());
    assert_eq!(
        prototype(&projection, "sldprt:assembly:occurrence#4")
            .id
            .as_str(),
        "sldprt:assembly:solved-model#5-4"
    );
    assert_eq!(
        owned(&projection, "sldprt:assembly:solved-model#5-4"),
        [
            "sldprt:assembly:solved-occurrence#14-4",
            "sldprt:assembly:solved-occurrence#15-4"
        ]
    );
    assert_placed(
        &projection,
        "sldprt:assembly:solved-occurrence#14-4",
        [
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
    );
    let [x, y, z] = TURN_X;
    assert_placed(
        &projection,
        "sldprt:assembly:solved-occurrence#15-4",
        [
            [x[0], x[1], x[2], 0.0],
            [y[0], y[1], y[2], 0.0],
            [z[0], z[1], z[2], 7.0],
        ],
    );
    assert_eq!(
        occurrence(&projection, "sldprt:assembly:occurrence#4").transform,
        placement(ROTATED)
    );
    assert_eq!(
        prototype(&projection, "sldprt:assembly:occurrence#7")
            .id
            .as_str(),
        "sldprt:assembly:model#5"
    );
    assert_eq!(
        occurrence(&projection, "sldprt:assembly:occurrence#14").transform,
        placement(SHIFTED_X)
    );
    assert_eq!(
        occurrence(&projection, "sldprt:assembly:occurrence#15").transform,
        placement(IDENTITY)
    );
}

#[test]
fn a_flexible_instance_that_moved_no_component_shares_the_model_definition() {
    let display = [
        display_record("Sub-4@Top", Some(TURN_Z), [0.0, 0.02, 0.0]),
        display_record("Sub-4@Top/Pin-14@Sub", Some(TURN_Z), [0.0, 0.023, 0.0]),
        display_record("Sub-4@Top/Pin-15@Sub", Some(TURN_Z), [0.0, 0.02, 0.0]),
    ]
    .concat();
    let projection = project_with_display(&ctx(), &one_flexible_tree(), &display).expect("project");

    assert!(flexible_loss_messages(&projection).is_empty());
    for id in [
        "sldprt:assembly:occurrence#4",
        "sldprt:assembly:occurrence#7",
    ] {
        assert_eq!(
            prototype(&projection, id).id.as_str(),
            "sldprt:assembly:model#5"
        );
    }
    assert_eq!(
        occurrence(&projection, "sldprt:assembly:occurrence#14").transform,
        placement(SHIFTED_X)
    );
}

#[test]
fn a_component_without_one_display_record_keeps_its_model_placement() {
    let [flexible, first, second] = moved_records();
    let conflicting = display_record("Sub-4@Top/Pin-15@Sub", None, [0.0, 0.0, 0.0]);
    for others in [Vec::new(), [second, conflicting].concat()] {
        let display = [flexible.clone(), first.clone(), others].concat();
        let projection =
            project_with_display(&ctx(), &one_flexible_tree(), &display).expect("project");

        let messages = flexible_loss_messages(&projection);
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(messages[0].contains("`Sub-4`"), "{}", messages[0]);
        assert_placed(
            &projection,
            "sldprt:assembly:solved-occurrence#14-4",
            [
                [1.0, 0.0, 0.0, 5.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ],
        );
        assert_eq!(
            occurrence(&projection, "sldprt:assembly:solved-occurrence#15-4").transform,
            placement(IDENTITY)
        );
    }
}

#[test]
fn a_flexible_instance_that_the_display_data_places_elsewhere_is_not_solved() {
    let [_, first, second] = moved_records();
    let elsewhere = display_record("Sub-4@Top", Some(TURN_Z), [0.0, 0.021, 0.0]);
    for flexible in [Vec::new(), elsewhere] {
        let display = [flexible, first.clone(), second.clone()].concat();
        let projection =
            project_with_display(&ctx(), &one_flexible_tree(), &display).expect("project");

        assert_eq!(flexible_loss_messages(&projection).len(), 1);
        assert_eq!(
            prototype(&projection, "sldprt:assembly:occurrence#4")
                .id
                .as_str(),
            "sldprt:assembly:model#5"
        );
        assert_eq!(
            occurrence(&projection, "sldprt:assembly:occurrence#14").transform,
            placement(SHIFTED_X)
        );
    }
}

/// Model 20 places `Sub-21`, a flexible instance of model 5, and the root
/// places it as `Hub-30` (rigid) and `Hub-31` (flexible).
#[test]
fn flexible_instances_in_sub_assemblies_are_solved_for_each_path() {
    let models = format!(
        r#"{}<swModel id="20" swFileRef="6">{}</swModel>"#,
        two_pins(),
        sub_instance("21", "Sub", "5", "YES", IDENTITY)
    );
    let references = [
        sub_instance("30", "Hub", "20", "NO", SHIFTED_X_10),
        sub_instance("31", "Hub", "20", "YES", IDENTITY),
    ]
    .concat();
    let display = [
        display_record("Hub-30@Top/Sub-21@Hub", None, [0.01, 0.0, 0.0]),
        display_record("Hub-30@Top/Sub-21@Hub/Pin-14@Sub", None, [0.014, 0.0, 0.0]),
        display_record("Hub-30@Top/Sub-21@Hub/Pin-15@Sub", None, [0.01, 0.0, 0.0]),
        display_record("Hub-31@Top", None, [0.0, 0.0, 0.0]),
        display_record("Hub-31@Top/Sub-21@Hub", None, [0.0, 0.002, 0.0]),
        display_record(
            "Hub-31@Top/Sub-21@Hub/Pin-14@Sub",
            None,
            [0.006, 0.002, 0.0],
        ),
        display_record("Hub-31@Top/Sub-21@Hub/Pin-15@Sub", None, [0.0, 0.002, 0.0]),
    ]
    .concat();
    let projection =
        project_with_display(&ctx(), &tree_with(&references, &models), &display).expect("project");

    assert!(flexible_loss_messages(&projection).is_empty());
    let along = |x: f64, y: f64| [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, 0.0]];
    assert_eq!(
        owned(&projection, "sldprt:assembly:solved-model#20-30"),
        ["sldprt:assembly:solved-occurrence#21-30"]
    );
    assert_placed(
        &projection,
        "sldprt:assembly:solved-occurrence#14-21-30",
        along(4.0, 0.0),
    );
    assert_placed(
        &projection,
        "sldprt:assembly:solved-occurrence#21-31",
        along(0.0, 2.0),
    );
    assert_placed(
        &projection,
        "sldprt:assembly:solved-occurrence#14-21-31",
        along(6.0, 0.0),
    );
    assert_eq!(
        prototype(&projection, "sldprt:assembly:solved-occurrence#21-31")
            .id
            .as_str(),
        "sldprt:assembly:solved-model#5-21-31"
    );
}

#[test]
fn a_rigid_instance_that_no_record_reaches_below_is_reported() {
    let models = format!(
        r#"{}<swModel id="20" swFileRef="6">{}</swModel>"#,
        two_pins(),
        sub_instance("21", "Sub", "5", "YES", IDENTITY)
    );
    let references = sub_instance("30", "Hub", "20", "NO", SHIFTED_X_10);
    let projection = project(&ctx(), &tree_with(&references, &models)).expect("project");

    let messages = flexible_loss_messages(&projection);
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains("`Hub-30`"), "{}", messages[0]);
    assert_eq!(
        prototype(&projection, "sldprt:assembly:occurrence#30")
            .id
            .as_str(),
        "sldprt:assembly:model#20"
    );
}

#[test]
fn the_display_data_section_of_a_scanned_assembly_places_flexible_components() {
    let tree = one_flexible_tree();
    let scan = synthetic_scan(
        vec![
            named_block("swXmlContents/COMPINSTANCETREE", tree.into_bytes()),
            named_block("Contents/DisplayLists", moved_records().concat()),
        ],
        Vec::new(),
    );
    let projection = crate::assembly::read(&ctx(), &scan)
        .expect("read")
        .expect("an assembly");

    assert!(flexible_loss_messages(&projection).is_empty());
    assert_placed(
        &projection,
        "sldprt:assembly:solved-occurrence#14-4",
        [
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
    );
}
