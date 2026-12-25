//! Tests for the `parameter_classes` module.

use super::super::names::{class_declarations, object_names};
use super::super::scalars::named_scalars;
use super::super::{COMPACT_SCALAR_HEADER, SCALAR_HEADER};
use super::{
    only_assignments, stated_parameters, ClassSlot, ConfigurationMap, StatedParameter, Statement,
};
use crate::records::FeatureInputLane;
use crate::test_support::carchive::config_object_stream_declaring;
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
