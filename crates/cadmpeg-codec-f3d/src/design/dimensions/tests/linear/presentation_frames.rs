// SPDX-License-Identifier: Apache-2.0
use super::super::presentation_frame;
use super::{
    parameter_record, parse_design_parameter_record, Point2, SketchConstraintDefinition,
    SketchEntity, SketchEntityId, SketchGeometry, SketchId,
};
use crate::design::dimensions::{frame_readings, governing_presentation_definition};
use crate::records::dimensions::DesignDimensionPresentationFrame;

fn frame(id: &str, operands: [u32; 2]) -> DesignDimensionPresentationFrame {
    DesignDimensionPresentationFrame {
        governing_owner_record_index: 7,
        ..presentation_frame(format!("stream:presentation#{id}"), operands)
    }
}

#[test]
fn owner_with_several_frames_takes_the_one_that_measures_its_parameter() {
    let sketch = SketchId::mint("generated:test:sketch#frames").unwrap();
    let point = |record_index: u32, u, v| {
        SketchEntity::new(
            SketchEntityId::mint(format!("generated:test:entity#{record_index}")).unwrap(),
            sketch.clone(),
            SketchGeometry::point(Point2::new(u, v)).unwrap(),
        )
    };
    let entities = [
        point(11, 0.0, 0.0),
        point(12, 0.0, 51.75),
        point(21, 0.0, 0.0),
        point(22, 916.75, 0.0),
    ];
    let projected = entities
        .iter()
        .map(|entity| {
            let record_index = entity
                .id()
                .as_str()
                .rsplit_once('#')
                .and_then(|(_, index)| index.parse::<u32>().ok())
                .unwrap();
            (("stream", record_index), entity)
        })
        .collect::<std::collections::HashMap<_, _>>();
    let parameter = parse_design_parameter_record(&parameter_record(
        Some(7),
        "5.175",
        "Linear Dimension-6",
        Some("cm"),
        "d55",
        5.175,
    ))
    .unwrap();
    let parameter_id =
        cadmpeg_ir::design::ids::ParameterId::mint("synthetic:test:id#parameter:d55")
            .expect("identity grammar");
    let measuring = frame("measuring", [11, 12]);
    let stale = frame("stale", [21, 22]);
    let resolve = |frames: &[&DesignDimensionPresentationFrame]| {
        governing_presentation_definition(
            frames.iter().copied(),
            "stream",
            &projected,
            super::super::driving(&parameter, &parameter_id),
            1.0e-6,
        )
    };
    for frames in [[&stale, &measuring], [&measuring, &stale]] {
        assert!(matches!(
            resolve(&frames),
            Some(SketchConstraintDefinition::VerticalDistance { first, second, .. })
                if first == cadmpeg_ir::design::stated_relation::SketchLocus::Entity(entities[0].id().clone())
                    && second == cadmpeg_ir::design::stated_relation::SketchLocus::Entity(entities[1].id().clone())
        ));
    }
    assert!(resolve(&[&stale]).is_none());
    assert!(resolve(&[&measuring, &measuring]).is_none());
}

#[test]
fn presentation_frame_with_the_driven_text_style_states_its_parameter_driven() {
    let parameter = parse_design_parameter_record(&parameter_record(
        Some(7),
        "5.175",
        "Linear Dimension-6",
        Some("cm"),
        "d55",
        5.175,
    ))
    .unwrap();
    let stream = crate::ids::native_stream(&parameter.id).unwrap();
    let parameters =
        std::collections::HashMap::from([((stream, parameter.record_index), &parameter)]);
    // The property block, the 129-byte linear measurement, then the text
    // frame's style byte, four style values, its byte and its zero byte.
    let driven = |properties: &[u8], style: u8, marker: u8, governing: u32| {
        let mut bytes = properties.to_vec();
        bytes.extend([0; 129]);
        bytes.push(style);
        bytes.extend([0; 16]);
        bytes.extend([marker, 0]);
        let mut presented = frame("driven", [11, 12]);
        presented.id = format!("{stream}:presentation#driven");
        presented.governing_parameter_record_index = governing;
        presented.presentation_bytes = bytes.into();
        frame_readings(&[presented], &[], &[], &parameters)
            .get(&(stream, parameter.record_index))
            .is_some_and(|reading| reading.driven)
    };
    let index = parameter.record_index;
    let mut genesis = Vec::new();
    crate::design::test_support::push_genesis_block(&mut genesis, 2);
    for properties in [&[0][..], &[1, 0, 0, 0, 0][..], &genesis[..]] {
        assert!(driven(properties, 1, 1, index), "{properties:?}");
        assert!(!driven(properties, 0, 1, index), "{properties:?}");
    }
    assert!(!driven(&[0], 1, 2, index));
    assert!(!driven(&[2], 1, 1, index));
    assert!(!driven(&[1, 2, 0, 0, 0], 1, 1, index));
    assert!(!driven(&[0], 1, 1, index + 1));
}
