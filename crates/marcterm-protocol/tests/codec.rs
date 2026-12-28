use marcterm_protocol::{
    ClientCommand, ConnectionEvent, ControlCommand, EncodedFrame, ServerMessage,
    SharedTerminalEvent, TerminalEvent, TerminalSize,
};
use serde_json::json;

#[test]
fn resize_preserves_legacy_fields_and_carries_optional_pixels() {
    let legacy = json!({"type":"resize", "rows":26, "columns":98});
    let ClientCommand::Resize(size) = serde_json::from_value(legacy.clone()).unwrap() else {
        panic!("Expected resize");
    };
    assert_eq!(size, TerminalSize::new(26, 98));
    assert_eq!(
        serde_json::to_value(ClientCommand::Resize(size)).unwrap(),
        legacy
    );

    let command = ControlCommand::TerminalResize {
        session_id: "session".into(),
        attachment_id: "attachment".into(),
        generation: 7,
        size: TerminalSize {
            pixel_width: 1078,
            pixel_height: 624,
            ..size
        },
    };
    assert_eq!(
        serde_json::to_value(command).unwrap(),
        json!({
            "type": "terminal_resize", "session_id":"session", "attachment_id":"attachment",
            "generation":7, "rows":26, "columns":98, "pixel_width":1078, "pixel_height":624
        })
    );
}

#[test]
fn binary_frames_round_trip_without_copying_cached_encoding() {
    for event in [
        TerminalEvent::Output {
            sequence: 9,
            data: (0..=255).collect(),
        },
        TerminalEvent::Snapshot {
            sequence: 40,
            rows: 24,
            columns: 80,
            data: b"\x1bc\x1b[3J".to_vec(),
        },
    ] {
        let expected = serde_json::to_value(&event).unwrap();
        let shared = SharedTerminalEvent::new(event);
        let first = shared.binary_message().unwrap();
        let EncodedFrame::Binary(first_bytes) = &first else {
            panic!("Expected binary frame");
        };
        let EncodedFrame::Binary(second_bytes) = shared.binary_message().unwrap() else {
            panic!("Expected binary frame");
        };
        assert_eq!(first_bytes.as_ptr(), second_bytes.as_ptr());
        let ServerMessage::Event(restored) = ServerMessage::decode(first, true).unwrap() else {
            panic!("Expected event");
        };
        assert_eq!(serde_json::to_value(restored).unwrap(), expected);
    }
}

#[test]
fn connection_messages_keep_existing_json_shapes() {
    let resized = SharedTerminalEvent::new(TerminalEvent::Resized {
        sequence: 42,
        rows: 24,
        columns: 80,
    });
    let EncodedFrame::Text(bytes) = resized.binary_message().unwrap() else {
        panic!("Expected resize as JSON in binary mode");
    };
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
        json!({"type":"resized", "sequence":42, "rows":24, "columns":80})
    );

    for (event, expected) in [
        (
            ConnectionEvent::Ready {
                next_sequence: 42,
                controlling: Some(true),
            },
            serde_json::json!({"type":"ready", "next_sequence":42, "controlling":true}),
        ),
        (
            ConnectionEvent::Control { controlling: false },
            serde_json::json!({"type":"control", "controlling":false}),
        ),
    ] {
        let frame = ServerMessage::Connection(event).encode().unwrap();
        let EncodedFrame::Text(bytes) = &frame else {
            panic!("Expected JSON frame");
        };
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(bytes).unwrap(),
            expected
        );
        assert!(matches!(
            ServerMessage::decode(frame, false).unwrap(),
            ServerMessage::Connection(_)
        ));
    }
    let frame = EncodedFrame::Text(
        b"{\"type\":\"ready\",\"next_sequence\":0}"
            .as_slice()
            .into(),
    );
    assert!(matches!(
        ServerMessage::decode(frame, false).unwrap(),
        ServerMessage::Connection(ConnectionEvent::Ready {
            controlling: None,
            ..
        })
    ));
}

#[test]
fn binary_requires_negotiation_and_valid_headers() {
    for bytes in [
        vec![],
        vec![1; 8],
        vec![2; 12],
        vec![3; 9],
        [vec![2], vec![0; 12]].concat(),
    ] {
        assert!(ServerMessage::decode(EncodedFrame::Binary(bytes.into()), true).is_err());
    }
    let encoded = SharedTerminalEvent::new(TerminalEvent::Output {
        sequence: 0,
        data: Vec::new(),
    })
    .binary_message()
    .unwrap();
    assert!(ServerMessage::decode(encoded, false).is_err());
}
