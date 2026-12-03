//! Bounded, nonblocking bridge. Alacritty calls listeners while holding the grid
//! lock, so blocking on a full UI channel would deadlock rendering.
use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use alacritty_terminal::event::{Event, EventListener};
use futures::{Stream, task::AtomicWaker};

const CAPACITY: usize = 128;
const MAX_PAYLOAD: usize = 16 * 1024;

#[derive(Default)]
struct Pending {
    queue: VecDeque<Event>,
    title: Option<Event>,
    exit: Option<Event>,
    redraw: bool,
    bell: bool,
    dropped: u64,
    senders: usize,
    closed: bool,
}

#[derive(Default)]
struct Shared {
    pending: Mutex<Pending>,
    waker: AtomicWaker,
}

pub struct Listener(Arc<Shared>);
pub struct EventReceiver(Arc<Shared>);

pub fn channel() -> (Listener, EventReceiver) {
    let shared = Arc::new(Shared::default());
    shared.pending.lock().unwrap().senders = 1;
    (Listener(shared.clone()), EventReceiver(shared))
}

impl Clone for Listener {
    fn clone(&self) -> Self {
        self.0.pending.lock().unwrap().senders += 1;
        Self(self.0.clone())
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.0.pending.lock().unwrap().senders -= 1;
        self.0.waker.wake();
    }
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let mut pending = self.0.pending.lock().unwrap();
        if pending.closed {
            return;
        }
        match event {
            Event::Wakeup | Event::MouseCursorDirty | Event::CursorBlinkingChange => {
                pending.redraw = true
            }
            Event::Bell => pending.bell = true,
            Event::Title(mut title) => {
                let mut end = title.len().min(MAX_PAYLOAD);
                while !title.is_char_boundary(end) {
                    end -= 1;
                }
                title.truncate(end);
                pending.title = Some(Event::Title(title));
            }
            Event::ResetTitle => pending.title = Some(event),
            Event::Exit | Event::ChildExit(_) => pending.exit = Some(event),
            event => {
                let oversized = match &event {
                    Event::ClipboardStore(_, text) | Event::PtyWrite(text) => {
                        text.len() > MAX_PAYLOAD
                    }
                    _ => false,
                };
                if oversized || pending.queue.len() == CAPACITY {
                    // Loss is explicit and observable. These are protocol/control
                    // events, not PTY output bytes (already stored in the grid).
                    pending.dropped = pending.dropped.saturating_add(1);
                    pending.redraw = true;
                } else {
                    pending.queue.push_back(event);
                }
            }
        }
        drop(pending);
        self.0.waker.wake();
    }
}

impl EventReceiver {
    pub fn try_recv(&mut self) -> Option<Event> {
        pop(&mut self.0.pending.lock().unwrap())
    }

    pub fn take_dropped(&self) -> u64 {
        std::mem::take(&mut self.0.pending.lock().unwrap().dropped)
    }
}

fn pop(p: &mut Pending) -> Option<Event> {
    if let Some(event) = p.exit.take() {
        return Some(event);
    }
    if let Some(event) = p.title.take() {
        return Some(event);
    }
    if std::mem::take(&mut p.redraw) {
        return Some(Event::Wakeup);
    }
    if std::mem::take(&mut p.bell) {
        return Some(Event::Bell);
    }
    p.queue.pop_front()
}

impl Stream for EventReceiver {
    type Item = Event;
    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Event>> {
        // Register before checking state so a concurrent send cannot be missed.
        self.0.waker.register(cx.waker());
        let mut pending = self.0.pending.lock().unwrap();
        if let Some(event) = pop(&mut pending) {
            return Poll::Ready(Some(event));
        }
        if pending.senders == 0 {
            Poll::Ready(None)
        } else {
            Poll::Pending
        }
    }
}

impl Drop for EventReceiver {
    fn drop(&mut self) {
        let mut pending = self.0.pending.lock().unwrap();
        pending.closed = true;
        pending.queue.clear();
        pending.title = None;
        pending.exit = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;

    #[test]
    fn flood_is_bounded_and_exit_cannot_be_lost() {
        let (tx, mut rx) = channel();
        for _ in 0..10_000 {
            tx.send_event(Event::Wakeup);
            tx.send_event(Event::Title("latest".into()));
            tx.send_event(Event::PtyWrite("reply".into()));
        }
        assert_eq!(rx.0.pending.lock().unwrap().queue.len(), CAPACITY);
        assert_eq!(rx.take_dropped(), 10_000 - CAPACITY as u64);
        tx.send_event(Event::Exit);
        assert!(matches!(rx.try_recv(), Some(Event::Exit)));
        assert!(matches!(rx.try_recv(), Some(Event::Title(t)) if t == "latest"));
        assert!(matches!(rx.try_recv(), Some(Event::Wakeup)));
    }

    #[test]
    fn protocol_order_payload_bound_and_sender_closure() {
        let (tx, mut rx) = channel();
        tx.send_event(Event::PtyWrite("a".into()));
        tx.send_event(Event::PtyWrite("b".into()));
        tx.send_event(Event::PtyWrite("x".repeat(MAX_PAYLOAD + 1)));
        assert_eq!(rx.take_dropped(), 1);
        assert!(matches!(rx.try_recv(), Some(Event::Wakeup)));
        for expected in ["a", "b"] {
            assert!(matches!(rx.try_recv(), Some(Event::PtyWrite(s)) if s == expected));
        }
        let clone = tx.clone();
        drop(tx);
        clone.send_event(Event::Bell);
        drop(clone);
        assert!(matches!(
            futures::executor::block_on(rx.next()),
            Some(Event::Bell)
        ));
        assert!(futures::executor::block_on(rx.next()).is_none());
    }

    #[test]
    fn concurrent_producer_wakes_receiver_without_unbounded_backlog() {
        let (tx, mut rx) = channel();
        let worker = std::thread::spawn(move || {
            for _ in 0..10_000 {
                tx.send_event(Event::Wakeup);
            }
        });
        futures::executor::block_on(async { while rx.next().await.is_some() {} });
        worker.join().unwrap();
        assert_eq!(rx.take_dropped(), 0);
    }
}
