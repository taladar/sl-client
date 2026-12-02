//! A bounded, priority-ordered admission gate.
//!
//! A store `acquire`s a [`GatePermit`] before doing bounded fetch/decode work;
//! when a permit is released the highest-priority waiter is admitted. A waiter
//! cancelled while queued (its acquiring future dropped) is removed before it
//! ever runs, so cancelling one request never starves another. This is the
//! intricate concurrency worth not duplicating across the per-asset stores.

use keyed_priority_queue::KeyedPriorityQueue;
use parking_lot::Mutex;

use crate::priority::Priority;
use crate::stats::GateStats;

/// The mutable state of a [`PriorityGate`]: the free-slot count and the
/// priority-ordered set of waiting request ids.
#[derive(Debug)]
struct GateState {
    /// Remaining concurrent work slots.
    slots: usize,
    /// Waiting request ids, ordered by priority (highest served first).
    waiters: KeyedPriorityQueue<u64, Priority>,
}

/// A bounded, priority-ordered admission gate. Callers `acquire` a permit before
/// doing bounded work; when a permit is released the highest-priority waiter is
/// admitted. A waiter cancelled while queued is removed before it runs.
#[expect(
    clippy::module_name_repetitions,
    reason = "re-exported at the crate root, where `PriorityGate` reads clearly"
)]
#[derive(Debug)]
pub struct PriorityGate {
    /// The gate's mutable state.
    state: Mutex<GateState>,
    /// Signalled whenever a slot frees or priorities change, to re-poll waiters.
    wake: event_listener::Event,
    /// Total concurrency: the slot count the gate was built with, fixed for its
    /// lifetime and the ceiling [`Self::release`] returns slots up to.
    capacity: usize,
}

impl PriorityGate {
    /// A gate admitting `capacity` concurrent permits.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            state: Mutex::new(GateState {
                slots: capacity,
                waiters: KeyedPriorityQueue::new(),
            }),
            wake: event_listener::Event::new(),
            capacity,
        }
    }

    /// Acquires a permit for request `id` at `priority`, waiting behind
    /// higher-priority requests. If the returned future is dropped before it
    /// resolves, the waiter is removed from the queue.
    pub async fn acquire(&self, id: u64, priority: Priority) -> GatePermit<'_> {
        {
            let mut state = self.state.lock();
            let _existing = state.waiters.push(id, priority);
        }
        // Remove the waiter if this future is dropped before it acquires.
        let mut cleanup = WaiterCleanup {
            gate: self,
            id,
            armed: true,
        };
        loop {
            let listener = self.wake.listen();
            let acquired = {
                let mut state = self.state.lock();
                let is_top = state.waiters.peek().is_some_and(|(top, _)| *top == id);
                let claim = is_top && state.slots > 0;
                if claim {
                    state.slots = state.slots.saturating_sub(1);
                    let _removed = state.waiters.remove(&id);
                }
                drop(state);
                claim
            };
            if acquired {
                cleanup.armed = false;
                return GatePermit { gate: self };
            }
            listener.await;
        }
    }

    /// Re-prioritizes a queued waiter and wakes the gate to re-evaluate.
    pub fn set_priority(&self, id: u64, priority: Priority) {
        {
            let mut state = self.state.lock();
            if state.waiters.get_priority(&id).is_some() {
                let _old = state.waiters.set_priority(&id, priority);
            }
        }
        let _notified = self.wake.notify(usize::MAX);
    }

    /// Removes a waiter (e.g. a cancelled request) from the queue.
    pub fn remove(&self, id: u64) {
        {
            let mut state = self.state.lock();
            let _removed = state.waiters.remove(&id);
        }
        let _notified = self.wake.notify(usize::MAX);
    }

    /// A point-in-time snapshot of the gate's capacity, in-flight, and waiting
    /// figures.
    #[must_use]
    pub fn stats(&self) -> GateStats {
        let capacity = self.capacity;
        let state = self.state.lock();
        let slots = state.slots;
        let waiting = state.waiters.len();
        drop(state);
        GateStats {
            capacity,
            in_flight: capacity.saturating_sub(slots),
            waiting,
        }
    }

    /// Releases one permit, waking waiters to admit the next one.
    fn release(&self) {
        {
            let mut state = self.state.lock();
            state.slots = state.slots.saturating_add(1).min(self.capacity);
        }
        let _notified = self.wake.notify(usize::MAX);
    }
}

/// A held admission permit; releases its slot back to the gate on drop.
#[expect(
    clippy::module_name_repetitions,
    reason = "re-exported at the crate root, where `GatePermit` reads clearly"
)]
#[derive(Debug)]
pub struct GatePermit<'gate> {
    /// The gate to release back to.
    gate: &'gate PriorityGate,
}

impl Drop for GatePermit<'_> {
    fn drop(&mut self) {
        self.gate.release();
    }
}

/// Removes a still-queued waiter from the gate if the acquiring future is
/// dropped before it obtains a permit.
struct WaiterCleanup<'gate> {
    /// The gate to clean up in.
    gate: &'gate PriorityGate,
    /// The waiting request id.
    id: u64,
    /// Whether cleanup is still needed (cleared once a permit is acquired).
    armed: bool,
}

impl Drop for WaiterCleanup<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.gate.remove(self.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PriorityGate;
    use crate::priority::Priority;
    use pretty_assertions::assert_eq;
    use std::pin::Pin;
    use std::task::{Context, Poll, Waker};

    #[test]
    fn gate_admits_up_to_capacity_then_serialises() {
        let gate = PriorityGate::new(2);
        let first = pollster::block_on(gate.acquire(1, Priority::new(1)));
        let second = pollster::block_on(gate.acquire(2, Priority::new(1)));
        // Both slots are taken, so a third acquirer has to wait for one.
        let mut third = Box::pin(gate.acquire(3, Priority::new(1)));
        assert!(poll_once(&mut third).is_pending());
        assert_eq!(gate.stats().in_flight, 2);
        assert_eq!(gate.stats().waiting, 1);
        // Releasing one permit lets it through.
        drop(first);
        assert!(poll_once(&mut third).is_ready());
        drop(second);
        assert_eq!(gate.stats().in_flight, 0);
    }

    /// Polls `future` once with a waker that does nothing, so a test can step
    /// several acquirers by hand in a fixed order.
    fn poll_once<F: Future>(future: &mut Pin<Box<F>>) -> Poll<F::Output> {
        let mut context = Context::from_waker(Waker::noop());
        future.as_mut().poll(&mut context)
    }

    #[test]
    fn a_released_permit_goes_to_the_highest_priority_waiter() {
        let gate = PriorityGate::new(1);
        let held = pollster::block_on(gate.acquire(1, Priority::new(1)));
        // Queued in the order low, high: arrival order must not decide.
        let mut low = Box::pin(gate.acquire(2, Priority::new(1)));
        let mut high = Box::pin(gate.acquire(3, Priority::new(9)));
        assert!(poll_once(&mut low).is_pending());
        assert!(poll_once(&mut high).is_pending());
        assert_eq!(gate.stats().waiting, 2);

        drop(held);
        // The low waiter is polled first and still does not get the slot.
        assert!(poll_once(&mut low).is_pending());
        let Poll::Ready(permit) = poll_once(&mut high) else {
            unreachable!("the highest-priority waiter was not admitted");
        };
        assert!(poll_once(&mut low).is_pending());
        drop(permit);
        assert!(poll_once(&mut low).is_ready());
    }

    #[test]
    fn set_priority_reorders_a_queued_waiter() {
        let gate = PriorityGate::new(1);
        let held = pollster::block_on(gate.acquire(1, Priority::new(1)));
        let mut first = Box::pin(gate.acquire(2, Priority::new(5)));
        let mut second = Box::pin(gate.acquire(3, Priority::new(2)));
        assert!(poll_once(&mut first).is_pending());
        assert!(poll_once(&mut second).is_pending());

        // Raising the second waiter above the first changes who is admitted.
        gate.set_priority(3, Priority::new(8));
        // An id that is not queued is ignored rather than added.
        gate.set_priority(99, Priority::new(100));
        assert_eq!(gate.stats().waiting, 2);
        drop(held);
        assert!(poll_once(&mut first).is_pending());
        assert!(poll_once(&mut second).is_ready());
    }

    #[test]
    fn remove_takes_a_waiter_out_of_the_queue() {
        let gate = PriorityGate::new(1);
        let held = pollster::block_on(gate.acquire(1, Priority::new(1)));
        let mut top = Box::pin(gate.acquire(2, Priority::new(9)));
        let mut next = Box::pin(gate.acquire(3, Priority::new(1)));
        assert!(poll_once(&mut top).is_pending());
        assert!(poll_once(&mut next).is_pending());

        gate.remove(2);
        assert_eq!(gate.stats().waiting, 1);
        drop(held);
        // With the top waiter removed, the next one is admitted.
        assert!(poll_once(&mut next).is_ready());
    }

    #[test]
    fn a_cancelled_waiter_never_starves_another() {
        let gate = PriorityGate::new(1);
        let held = pollster::block_on(gate.acquire(1, Priority::new(1)));
        let mut top = Box::pin(gate.acquire(2, Priority::new(9)));
        let mut next = Box::pin(gate.acquire(3, Priority::new(1)));
        assert!(poll_once(&mut top).is_pending());
        assert!(poll_once(&mut next).is_pending());

        // Dropping the unresolved top acquirer must dequeue it: left queued, it
        // would sit at the head forever and the slot would never be claimed.
        drop(top);
        assert_eq!(gate.stats().waiting, 1);
        drop(held);
        assert!(poll_once(&mut next).is_ready());
        assert_eq!(gate.stats().waiting, 0);
    }

    #[test]
    fn stats_report_capacity_in_flight_and_waiting() {
        pollster::block_on(async {
            let gate = PriorityGate::new(1);
            // Empty gate: nothing in flight, nobody waiting.
            let idle = gate.stats();
            assert_eq!(idle.capacity, 1);
            assert_eq!(idle.in_flight, 0);
            assert_eq!(idle.waiting, 0);
            // Holding the only permit shows one slot in flight.
            let held = gate.acquire(1, Priority::new(1)).await;
            let busy = gate.stats();
            assert_eq!(busy.in_flight, 1);
            assert_eq!(busy.waiting, 0);
            drop(held);
            assert_eq!(gate.stats().in_flight, 0);
        });
    }
}
