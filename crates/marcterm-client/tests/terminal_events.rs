use futures::FutureExt;
use marcterm_client::{StreamEvent, TerminalEvents};

#[tokio::test]
async fn queued_output_is_combined_without_waiting_for_more() {
    let (sender, receiver) = async_channel::bounded(16);
    let mut events = TerminalEvents::new(receiver);
    for data in [b"\x1b[".as_slice(), b"31m", &[0, 128, 255]] {
        sender
            .send(StreamEvent::Output(data.to_vec()))
            .await
            .unwrap();
    }

    let event = events.recv().now_or_never().unwrap().unwrap();
    assert!(matches!(event, StreamEvent::Output(data) if data == b"\x1b[31m\x00\x80\xff"));
    assert!(events.recv().now_or_never().is_none());

    sender
        .send(StreamEvent::Output(b"sparse".to_vec()))
        .await
        .unwrap();
    let event = events.recv().now_or_never().unwrap().unwrap();
    assert!(matches!(event, StreamEvent::Output(data) if data == b"sparse"));
}

#[tokio::test]
async fn every_control_event_stays_between_its_output_chunks() {
    for barrier in [
        StreamEvent::Resized {
            rows: 24,
            columns: 80,
        },
        StreamEvent::Ready,
        StreamEvent::ControlChanged(false),
        StreamEvent::Disconnected("reconnecting".into()),
        StreamEvent::Exit(7),
    ] {
        let expected = format!("{barrier:?}");
        let (sender, receiver) = async_channel::bounded(16);
        let mut events = TerminalEvents::new(receiver);
        for event in [
            StreamEvent::Output(b"before".to_vec()),
            barrier,
            StreamEvent::Output(b"after".to_vec()),
        ] {
            sender.send(event).await.unwrap();
        }
        drop(sender);

        assert!(
            matches!(events.recv().await.unwrap(), StreamEvent::Output(data) if data == b"before")
        );
        assert_eq!(format!("{:?}", events.recv().await.unwrap()), expected);
        assert!(
            matches!(events.recv().await.unwrap(), StreamEvent::Output(data) if data == b"after")
        );
        assert!(events.recv().await.is_err());
    }
}

#[tokio::test]
async fn batching_is_byte_bounded_and_retains_the_next_chunk() {
    let (sender, receiver) = async_channel::bounded(16);
    let mut events = TerminalEvents::new(receiver);
    for data in [
        vec![1; 40 * 1024],
        vec![2; 40 * 1024],
        vec![3; 24 * 1024],
        vec![4],
    ] {
        sender.send(StreamEvent::Output(data)).await.unwrap();
    }
    drop(sender);

    assert!(
        matches!(events.recv().await.unwrap(), StreamEvent::Output(data) if data == vec![1; 40 * 1024])
    );
    let StreamEvent::Output(data) = events.recv().await.unwrap() else {
        panic!("Expected output")
    };
    assert_eq!(data.len(), 64 * 1024);
    assert!(data[..40 * 1024].iter().all(|byte| *byte == 2));
    assert!(data[40 * 1024..].iter().all(|byte| *byte == 3));
    assert!(matches!(events.recv().await.unwrap(), StreamEvent::Output(data) if data == [4]));
    assert!(events.recv().await.is_err());
}

#[tokio::test]
async fn oversized_snapshots_are_not_split_or_dropped() {
    let (sender, receiver) = async_channel::bounded(16);
    let mut events = TerminalEvents::new(receiver);
    sender
        .send(StreamEvent::Output(vec![1; 128 * 1024]))
        .await
        .unwrap();
    sender.send(StreamEvent::Output(vec![2])).await.unwrap();
    drop(sender);

    assert!(
        matches!(events.recv().await.unwrap(), StreamEvent::Output(data) if data == vec![1; 128 * 1024])
    );
    assert!(matches!(events.recv().await.unwrap(), StreamEvent::Output(data) if data == [2]));
}

#[tokio::test]
async fn tiny_output_batches_have_an_event_budget() {
    let (sender, receiver) = async_channel::bounded(64);
    let mut events = TerminalEvents::new(receiver);
    for _ in 0..40 {
        sender.send(StreamEvent::Output(vec![1])).await.unwrap();
    }
    drop(sender);

    assert!(matches!(events.recv().await.unwrap(), StreamEvent::Output(data) if data.len() == 32));
    assert!(matches!(events.recv().await.unwrap(), StreamEvent::Output(data) if data.len() == 8));
    assert!(events.recv().await.is_err());
}
