//! Replay and live subscription ordering, independent of SSE or ACP.
use crate::host::BufferedEvent;
use futures_util::{
    stream::{self, Stream},
    StreamExt,
};
use std::{pin::Pin, sync::Arc};
use tokio::sync::broadcast;

pub enum StreamItem {
    Event(BufferedEvent),
    ResyncRequired { dropped: u64 },
}

pub fn replay_stream(
    replay: Vec<BufferedEvent>,
    receiver: broadcast::Receiver<BufferedEvent>,
    after: Option<u64>,
) -> impl Stream<Item = StreamItem> {
    let cursor = replay
        .last()
        .map(|event| event.seq)
        .unwrap_or_default()
        .max(after.unwrap_or_default());
    stream::iter(replay.into_iter().map(StreamItem::Event)).chain(live_events(receiver, cursor))
}

fn live_events(
    receiver: broadcast::Receiver<BufferedEvent>,
    cursor: u64,
) -> impl Stream<Item = StreamItem> {
    stream::unfold((receiver, cursor), |(mut receiver, cursor)| async move {
        let mut lagged = false;
        loop {
            match receiver.recv().await {
                Ok(event) if event.seq <= cursor => continue,
                Ok(event) => {
                    // The receiver may have discarded events already delivered
                    // by replay. Count only what is missing after the cursor.
                    let dropped = if lagged {
                        event.seq.saturating_sub(cursor.saturating_add(1))
                    } else {
                        0
                    };
                    let next_cursor = event.seq;
                    return Some(((dropped, event), (receiver, next_cursor)));
                }
                Err(broadcast::error::RecvError::Lagged(_)) => lagged = true,
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    })
    .flat_map(|(dropped, event)| {
        let gap = (dropped > 0).then_some(StreamItem::ResyncRequired { dropped });
        stream::iter(
            gap.into_iter()
                .chain(std::iter::once(StreamItem::Event(event))),
        )
    })
}

/// A snapshot of the replay boundary, acquired after subscribing to live events.
pub struct Subscription {
    pub ready: serde_json::Value,
    pub replay: Vec<BufferedEvent>,
    pub receiver: broadcast::Receiver<BufferedEvent>,
    pub gap: bool,
    pub after: Option<u64>,
}
impl Subscription {
    pub async fn new(session: &crate::host::HostSession, after: Option<u64>) -> Self {
        let receiver = session.subscribe();
        let (_, gap, replay) = session.buffered_replay(after).await;
        Self {
            ready: session.ready(),
            replay: replay.into_iter().map(Arc::unwrap_or_clone).collect(),
            receiver,
            gap,
            after,
        }
    }
}

/// An ordered replay and live stream. Buffered payloads are shared with other
/// subscribers until each event is polled. Dropping the stream releases them.
pub struct StreamingSubscription {
    pub ready: serde_json::Value,
    pub gap: bool,
    pub events: Pin<Box<dyn Stream<Item = StreamItem> + Send>>,
}

impl StreamingSubscription {
    pub async fn new(session: &crate::host::HostSession, after: Option<u64>) -> Self {
        let receiver = session.subscribe();
        let (latest, gap, replay) = session.buffered_replay(after).await;
        let cursor = latest.max(after.unwrap_or_default());
        let replay = replay
            .into_iter()
            .map(|event| StreamItem::Event(Arc::unwrap_or_clone(event)));
        Self {
            ready: session.ready(),
            gap,
            events: Box::pin(stream::iter(replay).chain(live_events(receiver, cursor))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(seq: u64) -> BufferedEvent {
        BufferedEvent {
            seq,
            value: serde_json::json!({"type": "session_entry_committed"}),
        }
    }

    #[tokio::test]
    async fn receiver_lag_covered_by_replay_does_not_request_resync() {
        let (sender, receiver) = broadcast::channel(2);
        sender.send(frame(2)).unwrap();
        let mut stream = std::pin::pin!(replay_stream(vec![frame(2)], receiver, Some(1)));
        sender.send(frame(3)).unwrap();
        sender.send(frame(4)).unwrap();
        assert!(matches!(stream.next().await, Some(StreamItem::Event(event)) if event.seq == 2));
        assert!(matches!(stream.next().await, Some(StreamItem::Event(event)) if event.seq == 3));
        assert!(matches!(stream.next().await, Some(StreamItem::Event(event)) if event.seq == 4));
    }

    #[tokio::test]
    async fn receiver_lag_reports_only_events_missing_after_replay() {
        let (sender, receiver) = broadcast::channel(2);
        sender.send(frame(2)).unwrap();
        let mut stream = std::pin::pin!(replay_stream(vec![frame(2)], receiver, Some(1)));
        for seq in 3..=5 {
            sender.send(frame(seq)).unwrap();
        }
        assert!(matches!(stream.next().await, Some(StreamItem::Event(event)) if event.seq == 2));
        assert!(matches!(
            stream.next().await,
            Some(StreamItem::ResyncRequired { dropped: 1 })
        ));
        assert!(matches!(stream.next().await, Some(StreamItem::Event(event)) if event.seq == 4));
        assert!(matches!(stream.next().await, Some(StreamItem::Event(event)) if event.seq == 5));
    }
}
