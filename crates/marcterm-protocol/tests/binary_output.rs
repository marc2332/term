use marcterm_protocol::{EncodedFrame as Message, SharedTerminalEvent, TerminalEvent};

#[test]
fn binary_output_preserves_every_byte_and_sequence() {
    let data: Vec<u8> = (0..=255).collect();
    let event = SharedTerminalEvent::new(TerminalEvent::Output {
        sequence: 0x0102030405060708,
        data: data.clone(),
    });
    for _ in 0..2 {
        let Message::Binary(bytes) = event.binary_message().unwrap() else {
            panic!("Expected binary output");
        };
        assert_eq!(&bytes[..9], &[1, 1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(&bytes[9..], data);
    }
    let Message::Text(text) = event.message().unwrap() else {
        panic!("Expected legacy JSON output");
    };
    let json: serde_json::Value = serde_json::from_slice(&text).unwrap();
    assert_eq!(json["data"], serde_json::json!(data));
}

#[test]
fn binary_protocol_keeps_control_events_as_json() {
    let event = SharedTerminalEvent::new(TerminalEvent::Resized {
        sequence: 42,
        rows: 24,
        columns: 80,
    });
    assert!(matches!(event.binary_message().unwrap(), Message::Text(_)));
}
