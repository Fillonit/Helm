use helm_protocol::EventEnvelope;
use tokio::sync::broadcast;

#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<EventEnvelope>,
}

impl EventBus {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(1024);
        EventBus { tx }
    }

    pub fn publish(&self, env: EventEnvelope) {
        // Err means no active subscribers — that's fine, events are already persisted.
        let _ = self.tx.send(env);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EventEnvelope> {
        self.tx.subscribe()
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use helm_protocol::{SessionEvent, SessionState};

    fn env(seq: i64) -> EventEnvelope {
        EventEnvelope {
            session_id: 1,
            seq,
            event: SessionEvent::Status {
                state: SessionState::Running,
            },
        }
    }

    #[tokio::test]
    async fn subscriber_receives_published_events() {
        let bus = EventBus::new();
        let mut rx = bus.subscribe();
        bus.publish(env(1));
        assert_eq!(rx.recv().await.unwrap().seq, 1);
    }

    #[tokio::test]
    async fn publish_without_subscribers_does_not_panic() {
        let bus = EventBus::new();
        bus.publish(env(1)); // must not panic or error
    }

    #[tokio::test]
    async fn multiple_subscribers_each_get_events() {
        let bus = EventBus::new();
        let mut a = bus.subscribe();
        let mut b = bus.subscribe();
        bus.publish(env(7));
        assert_eq!(a.recv().await.unwrap().seq, 7);
        assert_eq!(b.recv().await.unwrap().seq, 7);
    }
}
