// SPDX-License-Identifier: Apache-2.0
//! The SSE parser over arbitrary chunkings, and the event codec of the wire types.

use omlx_ewp::sse::{SseItem, SseParser};
use omlx_ewp::types::{ErrorInfo, Event, Queued};

const STREAM: &[u8] =
    b": ka\r\n\r\nevent: queued\r\ndata: {\"id\":\"g\",\"model\":\"m\"}\r\n\r\ndata: a\ndata:b\nid: 7\n\n";

fn expected() -> Vec<SseItem> {
    vec![
        SseItem::Comment("ka".to_owned()),
        SseItem::Event {
            event: "queued".to_owned(),
            data: r#"{"id":"g","model":"m"}"#.to_owned(),
        },
        SseItem::Event {
            event: "message".to_owned(),
            data: "a\nb".to_owned(),
        },
    ]
}

#[test]
fn every_split_point_yields_the_same_items() {
    for split in 0..=STREAM.len() {
        let mut parser = SseParser::new();
        let mut items = parser.push(&STREAM[..split]);
        items.extend(parser.push(&STREAM[split..]));
        assert_eq!(items, expected(), "split at {split}");
        assert!(parser.is_idle());
    }
    let mut parser = SseParser::new();
    let items: Vec<SseItem> = STREAM
        .iter()
        .flat_map(|byte| parser.push(&[*byte]))
        .collect();
    assert_eq!(items, expected());
}

#[test]
fn an_unterminated_event_stays_buffered() {
    let mut parser = SseParser::new();
    assert_eq!(
        parser.push(b"event: out\ndata: {}\n"),
        Vec::<SseItem>::new()
    );
    assert!(!parser.is_idle());
    assert_eq!(
        parser.push(b"\n"),
        [SseItem::Event {
            event: "out".to_owned(),
            data: "{}".to_owned()
        }]
    );
    assert_eq!(parser.push(b"event: lone\n\n"), Vec::<SseItem>::new());
    assert!(parser.is_idle());
}

#[test]
fn events_encode_and_decode_by_name() {
    let queued = Event::Queued(Queued {
        id: "g".to_owned(),
        model: "m".to_owned(),
    });
    assert_eq!(queued.name(), "queued");
    assert_eq!(queued.data().unwrap(), r#"{"id":"g","model":"m"}"#);
    assert!(!queued.is_terminal());
    assert_eq!(
        Event::decode("queued", r#"{"id":"g","model":"m","later":true}"#).unwrap(),
        Some(queued)
    );
    let error = Event::decode("error", r#"{"code":"internal","message":"x"}"#)
        .unwrap()
        .unwrap();
    assert_eq!(
        error,
        Event::Error(ErrorInfo {
            code: "internal".to_owned(),
            message: "x".to_owned()
        })
    );
    assert!(error.is_terminal());
    assert_eq!(Event::decode("progress", "{}").unwrap(), None);
    assert!(Event::decode("out", r#"{"new_text":"x"}"#).is_err());
    let out = Event::decode(
        "out",
        r#"{"new_text":"x","finished":true,"finish_reason":"stop","prompt_tokens":1,"completion_tokens":2}"#,
    )
    .unwrap()
    .unwrap();
    assert!(out.is_terminal());
}
