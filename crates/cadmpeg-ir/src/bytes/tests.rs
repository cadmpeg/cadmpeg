// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use std::fmt::Debug;

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::ids::UnknownId;
use crate::tessellation::{ChannelAddressing, TessellationChannel};
use crate::unknown::UnknownRecord;

fn assert_base64_round_trip_and_rejection<T>(value: &T, path: &[&str])
where
    T: Serialize + DeserializeOwned + PartialEq + Debug,
{
    let mut json = json::to_value(value).unwrap();
    let mut at = &json;
    for step in path {
        at = &at[*step];
    }
    assert_eq!(*at, cadmpeg_core::json!("AQID"));
    assert_eq!(json::from_value::<T>(json.clone()).unwrap(), *value);
    let mut at = &mut json;
    for step in path {
        at = &mut at[*step];
    }
    *at = serde_json::Value::String("%%%".into());
    assert!(json::from_value::<T>(json).is_err());
}

#[test]
fn byte_payloads_use_nonempty_base64_and_reject_invalid_text() {
    assert_base64_round_trip_and_rejection(
        &UnknownRecord::retained(
            UnknownId::mint("synthetic:test:unknown#0").expect("valid identity"),
            0,
            vec![1, 2, 3],
            Vec::new(),
        ),
        &["retention", "data"],
    );
    assert_base64_round_trip_and_rejection(
        &TessellationChannel::new(
            ChannelAddressing::Vertex {},
            3,
            crate::codec_name!("test:channel"),
            None,
            vec![1, 2, 3],
        )
        .expect("valid channel"),
        &["data"],
    );
}

#[test]
fn native_base64_stream_refuses_retained_limit_and_preserves_json_bytes() {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};

    #[derive(Serialize)]
    struct Record<'a> {
        id: &'static str,
        #[serde(serialize_with = "crate::bytes::serialize")]
        payload: &'a [u8],
    }

    let bytes = [0x5a; 769];
    let record = Record {
        id: "test:native:base64#1",
        payload: &bytes,
    };
    let expected = format!(
        "{{\"id\":\"test:native:base64#1\",\"payload\":\"{}\"}}",
        STANDARD.encode(bytes)
    );
    assert_eq!(json::to_string(&record).unwrap(), expected);

    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = u64::try_from(expected.len()).unwrap() - 1;
    let (limited, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let error = crate::native::arena_from(
        &limited,
        [Ok::<_, crate::native::NativeConvertError>(&record)],
    )
    .unwrap_err();
    assert!(matches!(
        cadmpeg_core::CodecError::from(error),
        cadmpeg_core::CodecError::ResourceLimit(limit)
            if limit.dimension == ResourceDimension::RetainedBytes
                && limit.operation == "serialize native record"
    ));

    let (service, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let stored = crate::native::arena_from(
        &service,
        [Ok::<_, crate::native::NativeConvertError>(&record)],
    )
    .unwrap();
    assert_eq!(json::to_string(&stored[0]).unwrap(), expected);
}

#[test]
fn parallel_base64_pads_only_the_final_chunk_and_stops_at_a_write_error() {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    struct Fail(usize);
    impl std::fmt::Write for Fail {
        fn write_str(&mut self, _: &str) -> std::fmt::Result {
            self.0 += 1;
            Err(std::fmt::Error)
        }
    }
    let bytes: Vec<_> = (0..=255u8).cycle().take((3 << 20) * 4 + 2).collect();
    for len in [
        1 << 20,
        (1 << 20) + 1,
        bytes.len() - 2,
        bytes.len() - 1,
        bytes.len(),
    ] {
        let mut actual = String::new();
        super::encode_parallel(&bytes[..len], 4, &mut actual).unwrap();
        assert_eq!(actual, STANDARD.encode(&bytes[..len]));
    }
    let mut fail = Fail(0);
    assert!(super::encode_parallel(&bytes, 4, &mut fail).is_err());
    assert_eq!(fail.0, 1);
}
