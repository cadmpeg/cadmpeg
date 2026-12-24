//! Tests for the `parameter_classes` module.

use super::super::names::{class_declarations, object_names};
use super::super::scalars::named_scalars;
use super::super::{COMPACT_SCALAR_HEADER, SCALAR_HEADER, VALUE_ONLY_SCALAR_HEADER};
use super::{
    only_assignments, stated_parameters, ClassSlot, ConfigurationMap, StatedParameter, Statement,
};
use crate::records::{ArchiveParameterClass, FeatureInputLane};
use crate::test_support::carchive::{config_object_stream, config_object_stream_declaring};
use crate::test_support::container::{make_block, outer_header, scan};

/// The map count the synthetic `Config-0` stream of
/// [`config_object_stream_declaring`] ends at; it declares its class at 7.
const CONFIGURATION_MAP_COUNT: u32 = 9;

/// The class index the name records of these streams take.
const NAME_CLASS: u16 = 0x72;

/// A `ResolvedFeatures` stream assembled from named parts.
struct Stream(Vec<u8>);

impl Stream {
    /// A compound-file stream, which opens with a u16 and states no map
    /// count; `counted` opens with the map count `count` instead.
    fn compound() -> Self {
        Self(vec![0x20, 0x00])
    }

    /// A stream that opens with its first class declaration.
    fn declared() -> Self {
        Self(Vec::new())
    }

    fn counted(count: u32) -> Self {
        let mut bytes = count.to_le_bytes().to_vec();
        bytes.extend_from_slice(&[0x02, 0x00]);
        Self(bytes)
    }

    fn declare(&mut self, class: &str) -> &mut Self {
        self.0.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
        self.0
            .extend_from_slice(&u16::try_from(class.len()).unwrap().to_le_bytes());
        self.0.extend_from_slice(class.as_bytes());
        self
    }

    fn token(&mut self, index: u16) -> &mut Self {
        self.0.extend_from_slice(&(0x8000 | index).to_le_bytes());
        self
    }

    fn zero_word(&mut self) -> &mut Self {
        self.0.extend_from_slice(&[0; 4]);
        self
    }

    fn name_record(&mut self, name: &str) -> &mut Self {
        self.0
            .extend_from_slice(&(0x8000 | NAME_CLASS).to_le_bytes());
        self.0.extend_from_slice(&[0xff, 0xfe, 0xff]);
        self.0
            .push(u8::try_from(name.encode_utf16().count()).unwrap());
        for unit in name.encode_utf16() {
            self.0.extend_from_slice(&unit.to_le_bytes());
        }
        self
    }

    /// The name record and the primary-layout scalar of `role` (`0`
    /// driving, `1` display) holding the cell `value`.
    fn scalar(&mut self, name: &str, value: &[u8], role: u8, object: u32) -> &mut Self {
        self.name_record(name);
        self.0.extend_from_slice(SCALAR_HEADER);
        self.0.extend_from_slice(value);
        let trailer = self.0.len();
        self.0.resize(trailer + 35, 0);
        self.0[trailer + 3..trailer + 7].copy_from_slice(&object.to_le_bytes());
        self.0[trailer + 24..trailer + 29].copy_from_slice(&[0, 0, 0, 2, 0]);
        self.0[trailer + 29] = role;
        self
    }

    /// The name record and a count scalar behind `header`: the i32 `count`,
    /// then its trailer of three zero bytes and the scalar's object
    /// identifier.
    fn count(&mut self, name: &str, header: &[u8], count: i32, object: u32) -> &mut Self {
        self.name_record(name);
        self.0.extend_from_slice(header);
        self.0.extend_from_slice(&count.to_le_bytes());
        self.0.extend_from_slice(&[0, 0, 0]);
        self.0.extend_from_slice(&object.to_le_bytes());
        self.0.resize(self.0.len() + 40, 0);
        self
    }

    /// The name record and a value-only scalar whose f64 `value` follows
    /// four zero bytes after its header, then its trailer of three zero
    /// bytes and the scalar's object identifier.
    fn padded(&mut self, name: &str, value: f64, object: u32) -> &mut Self {
        self.name_record(name);
        self.0.extend_from_slice(VALUE_ONLY_SCALAR_HEADER);
        self.0.extend_from_slice(&[0; 4]);
        self.0.extend_from_slice(&value.to_le_bytes());
        self.0.extend_from_slice(&[0, 0, 0]);
        self.0.extend_from_slice(&object.to_le_bytes());
        self.0.resize(self.0.len() + 40, 0);
        self
    }

    /// A pattern-count dimension that declares its relation and parameter
    /// classes in place, named `N9` and holding 3. Its declaration precedes
    /// a name record, from which the name reader learns the name class; at
    /// the end of a stream it precedes every token's first use, so it gives
    /// no token a class.
    fn closing_count(&mut self) -> &mut Self {
        self.declare("sgCircularPattCntDim")
            .zero_word()
            .declare("moIntegerParameter_c")
            .scalar("N9", &3i32.to_le_bytes(), 0, 20)
    }

    /// The lane the decoder's own readers make of the stream.
    fn lane(&self) -> FeatureInputLane {
        let payload = self.0.as_slice();
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(payload, &arena, &policy)
                .expect("test context");
        let names = object_names(&ctx, payload, "lane").unwrap();
        let scalars = named_scalars(payload, "lane", &names).unwrap();
        FeatureInputLane {
            id: "lane".into(),
            configuration: None,
            native_payload: payload.to_vec().into(),
            classes: class_declarations(payload, "lane").unwrap(),
            names,
            scalars,
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        }
    }
}

/// The lane the decoder reads from a part whose `Config-0` stream is
/// `config` and whose `Config-0-ResolvedFeatures` stream is `stream`, and the
/// `Config-N` class map the decoder gives that lane.
fn continued_lane(config: &[u8], stream: &Stream) -> (FeatureInputLane, Option<ConfigurationMap>) {
    let mut file = outer_header();
    file.extend_from_slice(&make_block(0x20, "Contents/Config-0", config));
    file.extend_from_slice(&make_block(
        0x21,
        "Contents/Config-0-ResolvedFeatures",
        &stream.0,
    ));
    let scan = scan(&file);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let (mut lanes, _, _, _, mut maps, _, _, _) = super::super::assembly::lanes(
        &ctx,
        &scan,
        &mut cadmpeg_ir::annotations::Annotations::default(),
        &mut Vec::new(),
        &mut [],
    )
    .unwrap();
    assert_eq!(lanes.len(), 1);
    let lane = lanes.remove(0);
    let configuration = maps.remove(&lane.id);
    (lane, configuration)
}

fn metres(value: f64) -> [u8; 8] {
    value.to_le_bytes()
}

/// What each scalar states of its parameter, by scalar name in stream
/// order, where the lane continues `configuration`.
fn statements_in(
    lane: &FeatureInputLane,
    configuration: Option<&ConfigurationMap>,
) -> Vec<(String, Option<Statement>)> {
    let stated = stated_parameters(lane, configuration);
    let names = lane
        .names
        .iter()
        .map(|name| (name.id.as_str(), name.value.as_str()))
        .collect::<std::collections::HashMap<_, _>>();
    lane.scalars
        .iter()
        .map(|scalar| {
            (
                names[scalar.name.as_str()].to_owned(),
                stated.get(scalar.id.as_str()).copied(),
            )
        })
        .collect()
}

/// The parameter each scalar states, in a class read or assumed, by scalar
/// name in stream order, where the lane continues `configuration`; a
/// contested scalar states none.
fn stated_in(
    lane: &FeatureInputLane,
    configuration: Option<&ConfigurationMap>,
) -> Vec<(String, Option<StatedParameter>)> {
    statements_in(lane, configuration)
        .into_iter()
        .map(|(name, statement)| (name, statement.and_then(Statement::parameter)))
        .collect()
}

/// The names of the scalars whose class token the sources name differently,
/// in stream order.
fn contested_in(lane: &FeatureInputLane, configuration: Option<&ConfigurationMap>) -> Vec<String> {
    statements_in(lane, configuration)
        .into_iter()
        .filter(|(_, statement)| *statement == Some(Statement::Contested))
        .map(|(name, _)| name)
        .collect()
}

/// The parameter each scalar of a lane that continues no `Config-N` map
/// states, by scalar name in stream order.
fn stated_by_name(lane: &FeatureInputLane) -> Vec<(String, Option<StatedParameter>)> {
    stated_in(lane, None)
}

#[test]
fn a_scalar_states_the_parameter_class_declared_or_named_by_its_token() {
    let mut stream = Stream::compound();
    stream
        .declare("sgPntPntDist")
        .zero_word()
        .declare("moLengthParameter_c")
        .scalar("D1", &metres(0.025), 0, 7)
        .token(300)
        .zero_word()
        .token(302)
        .scalar("D2", &metres(0.017), 0, 8)
        .declare("sgAnglDim")
        .zero_word()
        .declare("moAngleParameter_c")
        .scalar("D3", &metres(0.5), 0, 9)
        .token(300)
        .zero_word()
        .token(302)
        .scalar("D4", &metres(0.04), 1, 10)
        .token(410)
        .zero_word()
        .token(412)
        .scalar("D5", &metres(0.25), 0, 11);
    assert_eq!(
        stated_by_name(&stream.lane()),
        vec![
            ("D1".into(), Some(StatedParameter::Length(0.025))),
            ("D2".into(), Some(StatedParameter::Length(0.017))),
            ("D3".into(), Some(StatedParameter::Angle(0.5))),
            ("D4".into(), Some(StatedParameter::Length(0.04))),
            ("D5".into(), Some(StatedParameter::Angle(0.25))),
        ]
    );
}

#[test]
fn a_count_states_its_four_byte_cell() {
    let mut stream = Stream::compound();
    stream
        .declare("sgCircularPattCntDim")
        .zero_word()
        .declare("moIntegerParameter_c")
        .scalar("D3", &5i32.to_le_bytes(), 0, 7);
    assert_eq!(
        stated_by_name(&stream.lane()),
        vec![("D3".into(), Some(StatedParameter::Count(5)))]
    );
}

#[test]
fn a_count_behind_the_compact_header_states_the_cell_after_it() {
    let mut compact = Stream::compound();
    compact
        .declare("sgCircularPattCntDim")
        .zero_word()
        .declare("moIntegerParameter_c")
        .count("D3", COMPACT_SCALAR_HEADER, 3, 7);
    assert_eq!(
        stated_by_name(&compact.lane()),
        vec![("D3".into(), Some(StatedParameter::Count(3)))]
    );
    // A zero count behind the value-only header has the compact header's
    // bytes; its trailer follows the zero count.
    let mut value_only = Stream::compound();
    value_only
        .declare("sgCircularPattCntDim")
        .zero_word()
        .declare("moIntegerParameter_c")
        .count("D3", VALUE_ONLY_SCALAR_HEADER, 0, 7);
    assert_eq!(
        stated_by_name(&value_only.lane()),
        vec![("D3".into(), Some(StatedParameter::Count(0)))]
    );
}

#[test]
fn a_proven_real_class_reads_a_framing_ambiguous_scalar_without_changing_its_native_index() {
    let mut stream = Stream::compound();
    stream
        .declare("moLengthParameter_c")
        .count("D1", COMPACT_SCALAR_HEADER, 0, 7);
    let lane = stream.lane();
    assert_eq!(lane.scalars[0].value, None);
    assert_eq!(
        stated_by_name(&lane),
        vec![("D1".into(), Some(StatedParameter::Length(0.0)))]
    );

    let mut length = Stream::compound();
    length
        .declare("moLengthParameter_c")
        .count("D1", COMPACT_SCALAR_HEADER, 0x3fe8_0000, 7);
    let lane = length.lane();
    assert_eq!(lane.scalars[0].value, None);
    assert_eq!(
        stated_by_name(&lane),
        vec![("D1".into(), Some(StatedParameter::Length(0.75)))]
    );

    let mut count = Stream::compound();
    count
        .declare("moIntegerParameter_c")
        .count("D1", COMPACT_SCALAR_HEADER, 0, 7);
    let lane = count.lane();
    assert_eq!(lane.scalars[0].value, None);
    assert_eq!(
        stated_by_name(&lane),
        vec![("D1".into(), Some(StatedParameter::Count(0)))]
    );
}

#[test]
fn a_class_proven_ambiguous_scalar_keeps_a_valid_native_index() {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    let mut stream = Stream::compound();
    stream
        .declare("moLengthParameter_c")
        .count("D1", COMPACT_SCALAR_HEADER, 0, 7);
    let mut source = crate::test_support::container::sldprt_with_body(
        &crate::test_support::parasolid::triangle_body(),
    );
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &stream.0,
    ));
    let decoded = crate::SldprtCodec
        .decode(&mut std::io::Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let namespace = decoded.ir().native.namespace_any("sldprt").unwrap();
    let native = crate::test_support::native::load_under(
        namespace,
        cadmpeg_core::decode::ResourceLimits::default(),
        cadmpeg_ir::units::Tolerances::default().linear,
    )
    .unwrap();
    let lane = &native.feature_input_lanes[0];
    assert_eq!(lane.scalars[0].value.unwrap().get(), 0.0);
    assert_eq!(
        stated_by_name(lane),
        vec![("D1".into(), Some(StatedParameter::Length(0.0)))]
    );
}

#[test]
fn a_counted_lane_keeps_a_config_only_real_out_of_its_native_index() {
    let mut stream = Stream::counted(CONFIGURATION_MAP_COUNT);
    stream
        .declare("sgPntPntDist")
        .zero_word()
        .declare("moAngleParameter_c")
        .scalar("A1", &metres(0.5), 0, 8)
        .token(9)
        .zero_word()
        .token(7)
        .count("D1", COMPACT_SCALAR_HEADER, 0, 7);
    let (lane, configuration) = continued_lane(&config_object_stream(), &stream);
    assert_eq!(lane.scalars[1].value, None);
    assert_eq!(
        stated_in(&lane, configuration.as_ref()),
        vec![
            ("A1".into(), Some(StatedParameter::Angle(0.5))),
            ("D1".into(), Some(StatedParameter::Length(0.0)))
        ]
    );
}

#[test]
fn a_direct_nonzero_count_cell_states_its_count_without_a_class_map() {
    let mut stream = Stream::compound();
    stream
        .declare("moLengthParameter_c")
        .scalar("D1", &metres(0.1), 0, 7)
        .token(0x42)
        .count("D4", VALUE_ONLY_SCALAR_HEADER, 2, 53);
    let mut lane = stream.lane();
    assert_eq!(lane.scalars[1].value, None);
    assert_eq!(
        stated_by_name(&lane),
        vec![
            ("D1".into(), Some(StatedParameter::Length(0.1))),
            ("D4".into(), Some(StatedParameter::Count(2)))
        ]
    );
    lane.scalars[1].archive_class = Some(ArchiveParameterClass::Length);
    assert_eq!(stated_by_name(&lane)[1], ("D4".into(), None));
}

/// The class that the walk gives the object of a scalar settles a zero cell.
#[test]
fn a_zero_count_needs_the_class_that_the_walk_gives_its_object() {
    let mut stream = Stream::compound();
    stream
        .declare("moLengthParameter_c")
        .scalar("D1", &metres(0.1), 0, 7)
        .token(0x42)
        .count("D4", VALUE_ONLY_SCALAR_HEADER, 0, 53);
    let mut lane = stream.lane();
    lane.scalars[1].value = None;
    for (class, stated) in [
        (None, None),
        (Some(ArchiveParameterClass::Length), None),
        (
            Some(ArchiveParameterClass::Integer),
            Some(StatedParameter::Count(0)),
        ),
    ] {
        lane.scalars[1].archive_class = class;
        assert_eq!(stated_by_name(&lane)[1], ("D4".into(), stated));
    }
}

#[test]
fn a_zero_prefix_with_a_shifted_real_does_not_establish_a_count() {
    let mut stream = Stream::compound();
    stream
        .declare("moLengthParameter_c")
        .scalar("D1", &metres(0.1), 0, 7)
        .token(0x42)
        .name_record("D4");
    stream.0.extend_from_slice(VALUE_ONLY_SCALAR_HEADER);
    stream.0.extend_from_slice(&0.75_f64.to_le_bytes());
    stream.0.extend_from_slice(&[0, 0, 0]);
    stream.0.extend_from_slice(&53_u32.to_le_bytes());
    stream.0.resize(stream.0.len() + 40, 0);
    let lane = stream.lane();
    assert_eq!(lane.scalars[1].value, None);
    assert_eq!(stated_by_name(&lane)[1], ("D4".into(), None));
}

#[test]
fn a_framed_compact_scalar_disambiguates_a_later_count() {
    let mut stream = Stream::compound();
    stream.declare("moLengthParameter_c").name_record("D1");
    stream.0.extend_from_slice(COMPACT_SCALAR_HEADER);
    stream.0.extend_from_slice(&metres(0.1));
    let trailer = stream.0.len();
    stream.0.resize(trailer + 55, 0);
    stream.0[trailer + 3..trailer + 7].copy_from_slice(&7_u32.to_le_bytes());
    stream.0[trailer + 21..trailer + 27].copy_from_slice(&[1, 0, 0, 0, 2, 0]);
    stream.0[trailer + 39..trailer + 43].fill(0xff);
    stream.0[trailer + 47..trailer + 51].fill(0xff);
    stream.token(0x42).count("D4", COMPACT_SCALAR_HEADER, 2, 53);
    let lane = stream.lane();
    assert_eq!(
        lane.scalars[0].role,
        crate::records::FeatureInputScalarRole::Driving
    );
    assert_eq!(
        stated_by_name(&lane)[1],
        ("D4".into(), Some(StatedParameter::Count(2)))
    );

    for padding in [0, 8] {
        let mut mixed = Stream(stream.0.clone());
        mixed.declare("moLengthParameter_c").name_record("D5");
        mixed.0.extend_from_slice(VALUE_ONLY_SCALAR_HEADER);
        mixed.0.resize(mixed.0.len() + padding, 0);
        mixed.0.extend_from_slice(&metres(0.1));
        mixed.0.extend_from_slice(&[0, 0, 0]);
        mixed.0.extend_from_slice(&55_u32.to_le_bytes());
        mixed.0.resize(mixed.0.len() + 40, 0);
        let mixed = mixed.lane();
        assert!(mixed.scalars[2].value.is_some());
        assert_eq!(stated_by_name(&mixed)[1], ("D4".into(), None));
    }

    stream
        .declare("moLengthParameter_c")
        .scalar("D5", &metres(0.2), 0, 55);
    assert_eq!(stated_by_name(&stream.lane())[1], ("D4".into(), None));
}

#[test]
fn a_length_class_does_not_turn_a_count_framed_cell_into_an_f64() {
    let mut stream = Stream::compound();
    stream
        .declare("moLengthParameter_c")
        .count("D1", VALUE_ONLY_SCALAR_HEADER, 1, 106);
    let lane = stream.lane();
    assert_eq!(lane.scalars[0].value, None);
    assert_eq!(stated_by_name(&lane), vec![("D1".into(), None)]);
}

#[test]
fn competing_count_trailers_leave_the_count_and_object_id_unread() {
    let mut stream = Stream::compound();
    stream.declare("moIntegerParameter_c").name_record("D1");
    stream.0.extend_from_slice(VALUE_ONLY_SCALAR_HEADER);
    stream.0.extend_from_slice(&[0; 8]);
    stream.0.extend_from_slice(&2_i32.to_le_bytes());
    stream.0.extend_from_slice(&[0, 0, 0]);
    stream.0.extend_from_slice(&217_u32.to_le_bytes());
    stream.0.resize(stream.0.len() + 40, 0);
    let lane = stream.lane();
    assert_eq!(lane.scalars[0].value, None);
    assert_eq!(lane.scalars[0].object_id, None);
    assert_eq!(stated_by_name(&lane), vec![("D1".into(), None)]);
}

#[test]
fn a_proven_count_is_added_to_the_feature_without_an_f64() {
    use crate::records::{Feature, FeatureHistory, FeatureInputName, FeatureSource, ObjectId};
    let mut stream = Stream::compound();
    stream
        .declare("moIntegerParameter_c")
        .scalar("D2", &1_i32.to_le_bytes(), 0, 106);
    let mut lane = stream.lane();
    lane.names.push(FeatureInputName {
        id: "feature-name".into(),
        parent: "lane".into(),
        ordinal: 99,
        offset: 0,
        object_id: ObjectId::from_value(7),
        value: "Pattern".into(),
    });
    lane.scalars[0].feature_ref = Some("feature".into());
    let feature = Feature {
        id: "feature".into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(7),
        ordinal: 0,
        name: "Pattern".into(),
        kind: "Pattern".into(),
        input_class: Some("moLPattern_c".into()),
        suppressed: false,
        parameters: std::collections::BTreeMap::default(),
        dimension_properties: std::collections::BTreeMap::default(),
        properties: std::collections::BTreeMap::default(),
        text: None,
        content: Vec::new(),
    };
    let mut histories = [FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: std::collections::BTreeMap::default(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![feature],
    }];
    super::super::parameters::enrich_history_parameters(&mut histories, [&lane], false);
    assert_eq!(
        histories[0].features[0]
            .parameters
            .get("D2")
            .map(String::as_str),
        Some("1")
    );
    let feature_id = cadmpeg_ir::design::ids::FeatureId::mint("synthetic:test:id#feature").unwrap();
    let node = crate::design_read::nodes::Node {
        id: feature_id.clone(),
        name: None,
        suppressed: false,
        native_ref: "feature".into(),
        role: crate::design_read::nodes::Role::Other,
        references: Vec::new(),
        repeats: None,
    };
    let mut parameters = [crate::design_read::parameters::Parameter {
        id: cadmpeg_ir::design::ids::ParameterId::mint("synthetic:test:id#parameter").unwrap(),
        owner: Some(feature_id),
        ordinal: 0,
        name: "D2".into(),
        expression: "1".into(),
        display: None,
        value: Some(crate::design_read::parameters::ParameterValue::Integer(1)),
        dependencies: Vec::new(),
        properties: std::collections::BTreeMap::default(),
        pmi: None,
        native_ref: None,
    }];
    super::super::projections::bind_parameter_scalars(
        &mut parameters,
        std::slice::from_ref(&node),
        &histories,
        [&lane],
    )
    .unwrap();
    assert_eq!(
        parameters[0].native_ref.as_deref(),
        Some(lane.scalars[0].id.as_str())
    );

    histories[0].features[0]
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("D2"), "2".into());
    super::super::parameters::enrich_history_parameters(&mut histories, [&lane], true);
    assert_eq!(histories[0].features[0].parameters["D2"], "2");

    let mut unread_lane = lane.clone();
    unread_lane.classes.clear();
    histories[0].features[0].parameters.clear();
    super::super::parameters::enrich_history_parameters(&mut histories, [&unread_lane], false);
    assert_eq!(
        histories[0].features[0]
            .parameters
            .get("D2")
            .map(String::as_str),
        Some("")
    );
    parameters[0].value = None;
    parameters[0].native_ref = None;
    super::super::projections::bind_parameter_scalars(
        &mut parameters,
        &[node],
        &histories,
        [&unread_lane],
    )
    .unwrap();
    assert_eq!(
        parameters[0].native_ref.as_deref(),
        Some(unread_lane.scalars[0].id.as_str())
    );
}

#[test]
fn a_token_no_declaration_of_the_lane_answers_states_no_class() {
    // The token is used before the lane's only parameter-class declaration,
    // so it names a class declared outside the lane.
    let mut stream = Stream::compound();
    stream
        .token(280)
        .zero_word()
        .token(282)
        .scalar("D1", &metres(0.012), 0, 7)
        .declare("sgAnglDim")
        .zero_word()
        .declare("moAngleParameter_c")
        .scalar("A1", &metres(0.7), 0, 8)
        .token(300)
        .zero_word()
        .token(282)
        .scalar("D2", &metres(0.003), 0, 9);
    assert_eq!(
        stated_by_name(&stream.lane()),
        vec![
            ("D1".into(), None),
            ("A1".into(), Some(StatedParameter::Angle(0.7))),
            ("D2".into(), None),
        ]
    );
}

#[test]
fn two_assignments_of_tokens_to_declarations_state_no_class() {
    // One token and two declarations before its first use: either class fits.
    let mut stream = Stream::compound();
    stream
        .declare("sgPntPntDist")
        .zero_word()
        .declare("moLengthParameter_c")
        .scalar("D1", &metres(0.01), 0, 7)
        .declare("sgAnglDim")
        .zero_word()
        .declare("moAngleParameter_c")
        .scalar("A1", &metres(0.2), 0, 8)
        .token(500)
        .zero_word()
        .token(502)
        .scalar("D2", &metres(0.02), 0, 9);
    let stated = stated_by_name(&stream.lane());
    assert_eq!(stated[2], ("D2".into(), None));
}

#[test]
fn a_token_every_assignment_gives_one_class_has_that_class() {
    // Token 502 is first used before the integer declaration, so every
    // assignment gives it the length class; token 602 is first used after
    // both the integer and the angle declarations.
    let mut stream = Stream::compound();
    stream
        .declare("sgPntPntDist")
        .zero_word()
        .declare("moLengthParameter_c")
        .scalar("D1", &metres(0.01), 0, 7)
        .token(500)
        .zero_word()
        .token(502)
        .scalar("D2", &metres(0.02), 0, 8)
        .declare("sgCircularPattCntDim")
        .zero_word()
        .declare("moIntegerParameter_c")
        .scalar("D3", &4i32.to_le_bytes(), 0, 9)
        .declare("sgAnglDim")
        .zero_word()
        .declare("moAngleParameter_c")
        .scalar("A1", &metres(0.3), 0, 10)
        .token(600)
        .zero_word()
        .token(602)
        .scalar("A2", &metres(0.4), 0, 11);
    let stated = stated_by_name(&stream.lane());
    assert_eq!(
        stated[1],
        ("D2".into(), Some(StatedParameter::Length(0.02)))
    );
    assert_eq!(stated[4], ("A2".into(), None));
}

/// A lane whose value-only scalars declare the scaler and the angle class and
/// then name them with the tokens 402 and 404, each behind a class token and
/// the word `word`.
fn feature_dimension_lane(word: u32) -> FeatureInputLane {
    let mut stream = Stream::compound();
    stream
        .declare("moScalerParameter_c")
        .padded("D2", 0.37, 7)
        .declare("moAngleParameter_c")
        .padded("D4", 1.1, 8);
    for (token, name, value, object) in [(402, "D6", 0.62, 9), (404, "D5", 2.3, 10)] {
        stream.token(400);
        stream.0.extend_from_slice(&word.to_le_bytes());
        stream.token(token).padded(name, value, object);
    }
    stream.closing_count();
    stream.lane()
}

#[test]
fn a_feature_dimension_token_takes_its_declared_class() {
    for word in [1, 2] {
        let stated = stated_by_name(&feature_dimension_lane(word));
        assert_eq!(
            stated[2..4],
            [
                ("D6".into(), Some(StatedParameter::Scaler(0.62))),
                ("D5".into(), Some(StatedParameter::Angle(2.3))),
            ],
            "{word}"
        );
    }
}

#[test]
fn a_value_only_scalar_behind_another_word_names_no_token() {
    for word in [0, 3] {
        let stated = stated_by_name(&feature_dimension_lane(word));
        assert_eq!(
            stated[2..4],
            [("D6".into(), None), ("D5".into(), None)],
            "{word}"
        );
    }
}

#[test]
fn a_parameter_class_declared_twice_names_no_token() {
    let mut stream = Stream::compound();
    stream
        .declare("sgPntPntDist")
        .zero_word()
        .declare("moLengthParameter_c")
        .scalar("D1", &metres(0.01), 0, 7)
        .declare("moLengthParameter_c")
        .scalar("D2", &metres(0.02), 0, 8)
        .token(500)
        .zero_word()
        .token(502)
        .scalar("D3", &metres(0.03), 0, 9);
    assert_eq!(
        stated_by_name(&stream.lane()),
        vec![
            ("D1".into(), Some(StatedParameter::Length(0.01))),
            ("D2".into(), Some(StatedParameter::Length(0.02))),
            ("D3".into(), None),
        ]
    );
}

#[test]
fn a_token_below_the_stream_map_count_names_a_configuration_class() {
    let mut stream = Stream::counted(400);
    stream
        .declare("sgPntPntDist")
        .zero_word()
        .declare("moLengthParameter_c")
        .scalar("D1", &metres(0.01), 0, 7)
        .token(401)
        .zero_word()
        .token(120)
        .scalar("D2", &metres(0.02), 0, 8);
    assert_eq!(
        stated_by_name(&stream.lane()),
        vec![
            ("D1".into(), Some(StatedParameter::Length(0.01))),
            ("D2".into(), None),
        ]
    );
}

#[test]
fn a_stream_that_opens_with_a_declaration_states_no_map_count() {
    // Its first four bytes are the declaration marker, which read as a u32
    // would put every token below the count.
    let mut stream = Stream::declared();
    stream
        .declare("sgPntPntDist")
        .zero_word()
        .declare("moLengthParameter_c")
        .scalar("D1", &metres(0.01), 0, 7)
        .token(401)
        .zero_word()
        .token(469)
        .scalar("D2", &metres(0.02), 0, 8);
    assert_eq!(
        stated_by_name(&stream.lane()),
        vec![
            ("D1".into(), Some(StatedParameter::Length(0.01))),
            ("D2".into(), Some(StatedParameter::Length(0.02))),
        ]
    );
}

#[test]
fn a_padded_value_only_scalar_states_its_f64_and_no_count() {
    // The f64 after the padding states a length. Under the integer class its
    // cell is eight bytes wide, its trailer beginning after the f64, so it
    // holds no count, whether or not the f64's low half is zero.
    let mut length = Stream::compound();
    length
        .declare("sgPntPntDist")
        .zero_word()
        .declare("moLengthParameter_c")
        .padded("D1", 0.0127, 7);
    assert_eq!(
        stated_by_name(&length.lane()),
        vec![("D1".into(), Some(StatedParameter::Length(0.0127)))]
    );
    for value in [0.0127, 2.0] {
        let mut count = Stream::compound();
        count
            .declare("sgCircularPattCntDim")
            .zero_word()
            .declare("moIntegerParameter_c")
            .padded("D2", value, 8);
        let lane = count.lane();
        assert_eq!(lane.scalars.len(), 1);
        assert_eq!(stated_by_name(&lane), vec![("D2".into(), None)]);
    }
}

#[test]
fn a_token_below_the_map_count_names_the_class_config_n_declares() {
    // `Config-0` declares `moLengthParameter_c` at 7; the lane's own
    // declarations take 9 on.
    let mut stream = Stream::counted(CONFIGURATION_MAP_COUNT);
    stream
        .declare("sgPntPntDist")
        .zero_word()
        .declare("moAngleParameter_c")
        .scalar("A1", &metres(0.5), 0, 7)
        .token(9)
        .zero_word()
        .token(7)
        .scalar("D1", &metres(0.017), 0, 8);
    let (lane, configuration) = continued_lane(&config_object_stream(), &stream);
    assert_eq!(
        stated_in(&lane, configuration.as_ref()),
        vec![
            ("A1".into(), Some(StatedParameter::Angle(0.5))),
            ("D1".into(), Some(StatedParameter::Length(0.017))),
        ]
    );
}

#[test]
fn a_token_config_n_holds_no_parameter_class_at_names_none() {
    // `Config-0` holds `moNoteData_c` at 7. The lane's own length class
    // takes 11, after `sgPntPntDist` and its object at 9 and 10.
    let mut stream = Stream::counted(CONFIGURATION_MAP_COUNT);
    stream
        .declare("sgPntPntDist")
        .zero_word()
        .declare("moLengthParameter_c")
        .scalar("D1", &metres(0.01), 0, 7)
        .token(9)
        .zero_word()
        .token(7)
        .scalar("D2", &metres(0.02), 0, 8)
        .token(9)
        .zero_word()
        .token(11)
        .scalar("D3", &metres(0.03), 0, 9);
    let (lane, configuration) =
        continued_lane(&config_object_stream_declaring("moNoteData_c"), &stream);
    assert_eq!(
        stated_in(&lane, configuration.as_ref()),
        vec![
            ("D1".into(), Some(StatedParameter::Length(0.01))),
            ("D2".into(), None),
            ("D3".into(), Some(StatedParameter::Length(0.03))),
        ]
    );
}

#[test]
fn a_token_below_a_count_the_config_n_walk_misses_names_none() {
    // `Config-0` ends at 9, so its walk does not reconcile with the count
    // 12. Token 7 lies below the count and names no class; the lane's own
    // length class at 14 keeps its tokens.
    let mut stream = Stream::counted(12);
    stream
        .declare("sgPntPntDist")
        .zero_word()
        .declare("moLengthParameter_c")
        .scalar("D1", &metres(0.01), 0, 7)
        .token(12)
        .zero_word()
        .token(7)
        .scalar("D2", &metres(0.02), 0, 8)
        .token(12)
        .zero_word()
        .token(14)
        .scalar("D3", &metres(0.03), 0, 9);
    let (lane, configuration) = continued_lane(&config_object_stream(), &stream);
    assert_eq!(configuration, None);
    assert_eq!(
        stated_in(&lane, configuration.as_ref()),
        vec![
            ("D1".into(), Some(StatedParameter::Length(0.01))),
            ("D2".into(), None),
            ("D3".into(), Some(StatedParameter::Length(0.03))),
        ]
    );
}

#[test]
fn a_token_beside_a_relation_class_declared_in_place_has_its_parameter_class() {
    // Token 282 is used before the lane's only parameter-class declaration,
    // the angle class, so the lane's declarations name it nothing; the
    // length relation declared beside its first use names it a length, and
    // its later use beside a relation token takes that class.
    let mut stream = Stream::compound();
    stream
        .declare("sgPntPntDist")
        .zero_word()
        .token(282)
        .scalar("D1", &metres(0.012), 0, 7)
        .declare("sgAnglDim")
        .zero_word()
        .declare("moAngleParameter_c")
        .scalar("A1", &metres(0.7), 0, 8)
        .token(300)
        .zero_word()
        .token(282)
        .scalar("D2", &metres(0.003), 1, 9)
        .declare("sgCircularPattCntDim")
        .zero_word()
        .token(290)
        .count("N1", COMPACT_SCALAR_HEADER, 4, 10);
    assert_eq!(
        stated_by_name(&stream.lane()),
        vec![
            ("D1".into(), Some(StatedParameter::Length(0.012))),
            ("A1".into(), Some(StatedParameter::Angle(0.7))),
            ("D2".into(), Some(StatedParameter::Length(0.003))),
            ("N1".into(), Some(StatedParameter::Count(4))),
        ]
    );
}

#[test]
fn a_relation_class_of_no_stated_kind_names_no_token() {
    // `sgArcLenDist` takes the relation slot, but §2 states no parameter
    // class for it; a declaration not followed by the zero u32 is no
    // relation object.
    let mut stream = Stream::compound();
    stream
        .declare("sgArcLenDist")
        .zero_word()
        .token(282)
        .scalar("D1", &metres(0.012), 0, 7)
        .declare("sgPntPntDist")
        .token(284)
        .scalar("D2", &metres(0.02), 0, 8)
        .closing_count();
    assert_eq!(
        stated_by_name(&stream.lane()),
        vec![
            ("D1".into(), None),
            ("D2".into(), None),
            ("N9".into(), Some(StatedParameter::Count(3))),
        ]
    );
}

#[test]
fn a_token_below_a_count_the_config_n_walk_misses_takes_its_relation_class() {
    // As in the test above, the walk of `Config-0` does not reconcile with
    // the count 12. Token 7 lies below the count, and the length relation
    // declared beside it names its class.
    let mut stream = Stream::counted(12);
    stream
        .declare("sgPntPntDist")
        .zero_word()
        .token(7)
        .scalar("D1", &metres(0.02), 0, 7)
        .closing_count();
    let (lane, configuration) = continued_lane(&config_object_stream(), &stream);
    assert_eq!(
        stated_in(&lane, configuration.as_ref()),
        vec![
            ("D1".into(), Some(StatedParameter::Length(0.02))),
            ("N9".into(), Some(StatedParameter::Count(3))),
        ]
    );
}

#[test]
fn a_token_the_reconciled_walk_places_no_class_at_takes_its_relation_class() {
    // The walk of `Config-0` reconciles with the count 9 and places classes
    // at 2, 4 and 7 only. It is silent at token 8, which the length
    // relation declared beside it names.
    let mut stream = Stream::counted(CONFIGURATION_MAP_COUNT);
    stream
        .declare("sgPntPntDist")
        .zero_word()
        .token(8)
        .scalar("D1", &metres(0.02), 0, 7)
        .closing_count();
    let (lane, configuration) = continued_lane(&config_object_stream(), &stream);
    assert!(configuration.is_some());
    assert_eq!(
        stated_in(&lane, configuration.as_ref()),
        vec![
            ("D1".into(), Some(StatedParameter::Length(0.02))),
            ("N9".into(), Some(StatedParameter::Count(3))),
        ]
    );
}

#[test]
fn a_relation_class_the_config_n_map_contradicts_names_no_class() {
    // `Config-0` holds the angle class at 7, and a length relation is
    // declared beside token 7: the scalar is contested.
    let mut stream = Stream::counted(CONFIGURATION_MAP_COUNT);
    stream
        .declare("sgPntPntDist")
        .zero_word()
        .token(7)
        .scalar("D1", &metres(0.02), 0, 7)
        .closing_count();
    let (lane, configuration) = continued_lane(
        &config_object_stream_declaring("moAngleParameter_c"),
        &stream,
    );
    assert_eq!(
        stated_in(&lane, configuration.as_ref()),
        vec![
            ("D1".into(), None),
            ("N9".into(), Some(StatedParameter::Count(3))),
        ]
    );
    assert_eq!(contested_in(&lane, configuration.as_ref()), vec!["D1"]);
    // A class that is no parameter class at 7 contradicts it too.
    let (lane, configuration) =
        continued_lane(&config_object_stream_declaring("moNoteData_c"), &stream);
    assert_eq!(contested_in(&lane, configuration.as_ref()), vec!["D1"]);
}

#[test]
fn a_relation_class_the_lane_declarations_contradict_names_no_class() {
    // The lane's only parameter declaration, the angle class, precedes the
    // first use of token 510, so the order rule names it an angle; the
    // length relation declared beside it names it a length.
    let mut stream = Stream::compound();
    stream
        .declare("sgAnglDim")
        .zero_word()
        .declare("moAngleParameter_c")
        .scalar("A1", &metres(0.3), 0, 7)
        .declare("sgPntPntDist")
        .zero_word()
        .token(510)
        .scalar("D1", &metres(0.02), 0, 8);
    let lane = stream.lane();
    assert_eq!(
        stated_by_name(&lane),
        vec![
            ("A1".into(), Some(StatedParameter::Angle(0.3))),
            ("D1".into(), None),
        ]
    );
    assert_eq!(contested_in(&lane, None), vec!["D1"]);
}

#[test]
fn a_token_beside_relation_classes_of_two_kinds_names_no_class() {
    let mut stream = Stream::compound();
    stream
        .declare("sgPntPntDist")
        .zero_word()
        .token(282)
        .scalar("D1", &metres(0.02), 0, 7)
        .declare("sgAnglDim")
        .zero_word()
        .token(282)
        .scalar("D2", &metres(0.3), 0, 8)
        .closing_count();
    let lane = stream.lane();
    assert_eq!(contested_in(&lane, None), vec!["D1", "D2"]);
}

#[test]
fn a_compound_lane_reads_no_config_n_map() {
    // The compound-file stream states no count, so no walk of `Config-0`
    // reconciles; `Config-0` holds an angle at 7. Token 7 takes the class of
    // the length relation declared beside it.
    let mut stream = Stream::compound();
    stream
        .declare("sgPntPntDist")
        .zero_word()
        .token(7)
        .scalar("D1", &metres(0.02), 0, 7)
        .closing_count();
    let (lane, configuration) = continued_lane(
        &config_object_stream_declaring("moAngleParameter_c"),
        &stream,
    );
    assert_eq!(configuration, None);
    assert_eq!(
        stated_in(&lane, None),
        vec![
            ("D1".into(), Some(StatedParameter::Length(0.02))),
            ("N9".into(), Some(StatedParameter::Count(3))),
        ]
    );
}

#[test]
fn a_compound_lane_token_only_its_declarations_name_is_assumed() {
    // A compound-file stream does not state the index at which `Config-0`
    // ends, so token 302 has the length class from the lane's declarations
    // alone. Token 402 also has the angle relation declared beside it. A
    // stream that opens with its own map states both tokens' classes.
    let body = |stream: &mut Stream| {
        stream
            .declare("sgPntPntDist")
            .zero_word()
            .declare("moLengthParameter_c")
            .scalar("D1", &metres(0.025), 0, 7)
            .token(300)
            .zero_word()
            .token(302)
            .scalar("D2", &metres(0.017), 0, 8)
            .declare("sgAnglDim")
            .zero_word()
            .declare("moAngleParameter_c")
            .scalar("A1", &metres(0.5), 0, 9)
            .declare("sgValG3Dim")
            .zero_word()
            .token(402)
            .scalar("A2", &metres(0.25), 0, 10);
    };
    let mut compound = Stream::compound();
    body(&mut compound);
    assert_eq!(
        statements_in(&compound.lane(), None),
        vec![
            (
                "D1".into(),
                Some(Statement::Parameter(StatedParameter::Length(0.025)))
            ),
            (
                "D2".into(),
                Some(Statement::Assumed(StatedParameter::Length(0.017)))
            ),
            (
                "A1".into(),
                Some(Statement::Parameter(StatedParameter::Angle(0.5)))
            ),
            (
                "A2".into(),
                Some(Statement::Parameter(StatedParameter::Angle(0.25)))
            ),
        ]
    );
    let mut own = Stream::declared();
    body(&mut own);
    assert!(
        statements_in(&own.lane(), None)
            .iter()
            .all(|(_, statement)| matches!(statement, Some(Statement::Parameter(_)))),
        "{:?}",
        statements_in(&own.lane(), None)
    );
}

#[test]
fn a_token_takes_the_one_declaration_every_ordered_assignment_gives_it() {
    use ClassSlot::{Parameter, Relation};
    let assigned = |tokens: &[(u16, u64, ClassSlot)], declarations: &[(u64, ClassSlot)]| {
        only_assignments(tokens.len(), declarations.len(), |token, declaration| {
            let (_, first_use, slot) = tokens[token];
            let (offset, taken) = declarations[declaration];
            taken == slot && offset < first_use
        })
    };
    // Token 10, first used at 100, can take only the declaration at 50;
    // token 12, used at 200, then takes the declaration at 150.
    assert_eq!(
        assigned(
            &[(10, 100, Relation), (12, 200, Relation)],
            &[(50, Relation), (150, Relation), (250, Relation)]
        ),
        vec![Some(0), Some(1)]
    );
    // Two declarations precede the one token's first use.
    assert_eq!(
        assigned(&[(10, 300, Relation)], &[(50, Relation), (150, Relation)]),
        vec![None]
    );
    // No assignment gives the second token a declaration before its use.
    assert_eq!(
        assigned(
            &[(10, 100, Relation), (12, 120, Relation)],
            &[(50, Relation), (150, Relation)]
        ),
        vec![None, None]
    );
    // A parameter token after a relation token takes a parameter declaration
    // after the relation token's: of the two relation declarations before
    // the first use, only the one before the parameter declaration leaves
    // the parameter token one.
    assert_eq!(
        assigned(
            &[(10, 300, Relation), (12, 300, Parameter)],
            &[(50, Relation), (100, Parameter), (150, Relation)]
        ),
        vec![Some(0), Some(1)]
    );
}

#[test]
fn ambiguous_assignments_do_not_trigger_the_fallback() {
    assert!(super::has_assignment(1, 2, |_, _| true));
    assert_eq!(super::only_assignments(1, 2, |_, _| true), [None]);
    assert!(!super::has_assignment(2, 2, |_, d| d == 0));
    assert!(super::has_assignment(0, 0, |_, _| false));
}

#[test]
fn a_line_to_plane_distance_is_a_length_relation() {
    assert_eq!(
        super::relation_kind("sgLine3DPlaneDist"),
        Some(ArchiveParameterClass::Length)
    );
    assert!(crate::carchive::rules::rule("sgLine3DPlaneDist").is_some());
}
