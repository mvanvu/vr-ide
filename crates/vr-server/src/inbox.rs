//! PTY input waiting for its stream's handler, bounded by bytes rather than frames.
//!
//! The client's PTY input credit (PROTO 2) counts bytes, so a client within its credit may split
//! them into as many frames as it likes. Data frames are therefore joined into one byte queue and
//! Credit frames into one sum: what the queue holds depends on the bytes alone, never on how many
//! frames carried them (SEC-R6, SEC-R29). More bytes than [`INBOX_BYTES`] means the client went
//! past its credit, and the push fails with [`PushError::Full`].

use std::collections::VecDeque;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::dispatch::Inbound;
use crate::limits::{INBOX_BYTES, MAX_DATA};

#[derive(Default)]
struct State {
    data: VecDeque<u8>,
    /// Output credit granted by the client and not yet handed on.
    credit: u64,
    /// The client sent End; handed on once, after every byte before it.
    end: bool,
    end_taken: bool,
    sender_gone: bool,
    receiver_gone: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    ready: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PushError {
    /// More queued bytes than any client within its credit can have sent.
    Full,
    /// The handler no longer reads input.
    Gone,
}

/// A new, empty inbox: the connection loop pushes, the stream's handler receives.
pub(crate) fn pair() -> (Sender, Receiver) {
    let shared = Arc::new(Shared::default());
    (Sender(Arc::clone(&shared)), Receiver(shared))
}

/// The connection loop's end. Dropping it ends the input: the handler sees `Disconnected` once
/// everything queued was received.
pub(crate) struct Sender(Arc<Shared>);

impl Sender {
    pub(crate) fn push(&self, item: Inbound) -> Result<(), PushError> {
        let mut s = self.0.lock();
        if s.receiver_gone {
            return Err(PushError::Gone);
        }
        match item {
            // Data after End is never written, as the handler stops writing at End.
            Inbound::Data(d) if s.end || d.is_empty() => return Ok(()),
            Inbound::Data(d) => {
                let need = s.data.len().saturating_add(d.len());
                if need > INBOX_BYTES {
                    return Err(PushError::Full);
                }
                // Grow by doubling as usual, but never past the bound: plain growth could leave
                // close to twice `INBOX_BYTES` allocated after a partial drain.
                if need > s.data.capacity() {
                    let target = need
                        .max(s.data.capacity().saturating_mul(2))
                        .min(INBOX_BYTES);
                    let len = s.data.len();
                    s.data.reserve_exact(target - len);
                }
                s.data.extend(d);
            }
            Inbound::Credit(n) => s.credit = s.credit.saturating_add(u64::from(n)),
            Inbound::End => s.end = true,
        }
        drop(s);
        self.0.ready.notify_one();
        Ok(())
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        self.0.lock().sender_gone = true;
        self.0.ready.notify_one();
    }
}

/// The handler's end. Credit comes first (it only feeds output); bytes keep their order, in
/// chunks of at most `MAX_DATA`, and End follows the last of them.
pub(crate) struct Receiver(Arc<Shared>);

impl Receiver {
    pub(crate) fn recv_timeout(&self, timeout: Duration) -> Result<Inbound, RecvTimeoutError> {
        let deadline = Instant::now().checked_add(timeout);
        let mut s = self.0.lock();
        loop {
            if s.credit > 0 {
                let n = u32::try_from(s.credit).unwrap_or(u32::MAX);
                s.credit -= u64::from(n);
                return Ok(Inbound::Credit(n));
            }
            if !s.data.is_empty() {
                let n = s.data.len().min(MAX_DATA);
                let chunk: Vec<u8> = s.data.drain(..n).collect();
                // A paste's buffer is not kept for a terminal that goes back to typing.
                if s.data.is_empty() && s.data.capacity() > MAX_DATA {
                    s.data = VecDeque::new();
                }
                return Ok(Inbound::Data(chunk));
            }
            if s.end && !s.end_taken {
                s.end_taken = true;
                return Ok(Inbound::End);
            }
            if s.sender_gone {
                return Err(RecvTimeoutError::Disconnected);
            }
            s = match deadline {
                Some(d) => {
                    let left = d.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Err(RecvTimeoutError::Timeout);
                    }
                    self.0
                        .ready
                        .wait_timeout(s, left)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
                None => self.0.ready.wait(s).unwrap_or_else(PoisonError::into_inner),
            };
        }
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        let mut s = self.0.lock();
        s.receiver_gone = true;
        s.data = VecDeque::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Duration = Duration::ZERO;

    #[test]
    fn inbox_joins_tiny_frames_and_keeps_the_byte_order() {
        let (tx, rx) = pair();
        for b in 0..=255u8 {
            tx.push(Inbound::Data(vec![b])).expect("push");
            tx.push(Inbound::Credit(1)).expect("credit");
        }
        tx.push(Inbound::End).expect("end");
        tx.push(Inbound::Data(b"after end".to_vec()))
            .expect("ignored");
        assert_eq!(rx.recv_timeout(NOW), Ok(Inbound::Credit(256)));
        assert_eq!(rx.recv_timeout(NOW), Ok(Inbound::Data((0..=255).collect())));
        assert_eq!(rx.recv_timeout(NOW), Ok(Inbound::End));
        assert_eq!(rx.recv_timeout(NOW), Err(RecvTimeoutError::Timeout));
        drop(tx);
        assert_eq!(rx.recv_timeout(NOW), Err(RecvTimeoutError::Disconnected));
    }

    #[test]
    fn inbox_holds_exactly_its_bytes_and_hands_them_on_in_frame_sized_chunks() {
        let (tx, rx) = pair();
        tx.push(Inbound::Data(vec![1; INBOX_BYTES - 1]))
            .expect("fits");
        tx.push(Inbound::Data(vec![2])).expect("last byte fits");
        assert_eq!(tx.push(Inbound::Data(vec![3])), Err(PushError::Full));
        // Credit takes no room, however much of it comes.
        for _ in 0..10_000 {
            tx.push(Inbound::Credit(u32::MAX)).expect("credit");
        }
        let mut credit = 0u64;
        let mut bytes = 0usize;
        while let Ok(i) = rx.recv_timeout(NOW) {
            match i {
                Inbound::Credit(n) => credit += u64::from(n),
                Inbound::Data(d) => {
                    assert!(d.len() <= MAX_DATA, "chunk of {}", d.len());
                    bytes += d.len();
                }
                Inbound::End => panic!("no End was sent"),
            }
        }
        assert_eq!(credit, 10_000 * u64::from(u32::MAX));
        assert_eq!(bytes, INBOX_BYTES);
        tx.push(Inbound::Data(vec![4; INBOX_BYTES]))
            .expect("room again");
    }

    #[test]
    fn inbox_buffer_never_grows_past_its_bound_across_pushes_and_partial_drains() {
        const K: usize = 1024;
        let (tx, rx) = pair();
        let cap = |rx: &Receiver| rx.0.lock().data.capacity();
        // The reviewer's case: 192 KiB in, 64 KiB out, 128 KiB in.
        tx.push(Inbound::Data(vec![1; 192 * K])).expect("push");
        assert!(cap(&rx) <= INBOX_BYTES, "capacity {}", cap(&rx));
        assert!(matches!(rx.recv_timeout(NOW), Ok(Inbound::Data(d)) if d.len() == MAX_DATA));
        tx.push(Inbound::Data(vec![2; 128 * K])).expect("push");
        assert!(cap(&rx) <= INBOX_BYTES, "capacity {}", cap(&rx));
        // Tiny frames and odd sizes between partial drains, always filled to the bound.
        for round in 0..200usize {
            let _ = rx.recv_timeout(NOW);
            let room = INBOX_BYTES - rx.0.lock().data.len();
            let n = (round * 7919 % (64 * K)).clamp(1, room.max(1));
            if room > 0 {
                tx.push(Inbound::Data(vec![3; n])).expect("push");
            }
            for _ in 0..(room - n.min(room)).min(64) {
                tx.push(Inbound::Data(vec![4])).expect("push");
            }
            assert!(
                cap(&rx) <= INBOX_BYTES,
                "round {round}: capacity {}",
                cap(&rx)
            );
        }
    }

    #[test]
    fn inbox_push_fails_gone_once_the_handler_dropped_its_end() {
        let (tx, rx) = pair();
        drop(rx);
        assert_eq!(tx.push(Inbound::Data(vec![1])), Err(PushError::Gone));
        assert_eq!(tx.push(Inbound::Credit(1)), Err(PushError::Gone));
    }

    #[test]
    fn inbox_receive_wakes_on_a_push_from_another_thread() {
        let (tx, rx) = pair();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            tx.push(Inbound::Data(b"k".to_vec())).expect("push");
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(10)),
            Ok(Inbound::Data(b"k".to_vec()))
        );
        t.join().expect("join");
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(10)),
            Err(RecvTimeoutError::Disconnected)
        );
    }
}
