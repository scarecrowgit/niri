use std::collections::VecDeque;
use std::time::Duration;

const HISTORY_LIMIT: Duration = Duration::from_millis(150);
const DECELERATION_TOUCHPAD: f64 = 0.997;

#[derive(Debug, Default)] // ashd: Default
pub struct SwipeTracker {
    history: VecDeque<Event>,
    pos: f64,
}

#[derive(Debug, Clone, Copy)]
struct Event {
    delta: f64,
    timestamp: Duration,
}

impl SwipeTracker {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            history: VecDeque::new(),
            pos: 0.,
        }
    }

    /// Pushes a new reading into the tracker.
    pub fn push(&mut self, delta: f64, timestamp: Duration) {
        // For the events that we care about, timestamps should always increase
        // monotonically.
        if let Some(last) = self.history.back() {
            if timestamp < last.timestamp {
                trace!(
                    "ignoring event with timestamp {timestamp:?} earlier than last {:?}",
                    last.timestamp
                );
                return;
            }
        }

        self.history.push_back(Event { delta, timestamp });
        self.pos += delta;

        self.trim_history();
    }

    /// Returns the current gesture position.
    pub fn pos(&self) -> f64 {
        self.pos
    }

    /// Computes the current gesture velocity.
    pub fn velocity(&self) -> f64 {
        let (Some(first), Some(last)) = (self.history.front(), self.history.back()) else {
            return 0.;
        };

        let total_time = (last.timestamp - first.timestamp).as_secs_f64();
        if total_time == 0. {
            return 0.;
        }

        let total_delta = self.history.iter().map(|event| event.delta).sum::<f64>();
        total_delta / total_time
    }

    /// ashd: velocity over the `window` before `now` (a release time): the motion of the events
    /// inside the window divided by the time it took, counted from the window start or from the
    /// first event if that is later, and never less than `min_span`.
    ///
    /// [`Self::velocity`] divides by the time between the first and the last event, which
    /// leaves out the time the first event's delta took: over a handful of events (a short
    /// nudge of a 1000 Hz mouse is three or four, a millisecond apart) that makes a few pixels
    /// read as thousands of pixels per second. Here a short burst counts as a short movement.
    pub fn velocity_before(&self, now: Duration, window: Duration, min_span: Duration) -> f64 {
        let from = now.saturating_sub(window);
        let mut delta = 0.;
        let mut first = None;
        for event in self.history.iter().filter(|e| e.timestamp > from && e.timestamp <= now) {
            delta += event.delta;
            first.get_or_insert(event.timestamp);
        }
        let Some(first) = first else {
            return 0.;
        };
        // The first event's delta happened before its timestamp: count one event interval for
        // it when we know it (the event before is outside the window), else start at `first`.
        let start = self
            .history
            .iter()
            .rev()
            .find(|e| e.timestamp < first)
            .map_or(first, |e| e.timestamp.max(from));
        let span = now.saturating_sub(start).max(min_span).as_secs_f64();
        delta / span
    }

    /// Computes the gesture end position after decelerating to a halt.
    pub fn projected_end_pos(&self) -> f64 {
        let vel = self.velocity();
        self.pos - vel / (1000. * DECELERATION_TOUCHPAD.ln())
    }

    fn trim_history(&mut self) {
        let Some(&Event { timestamp, .. }) = self.history.back() else {
            return;
        };

        while let Some(first) = self.history.front() {
            if timestamp <= first.timestamp + HISTORY_LIMIT {
                break;
            }

            let _ = self.history.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Duration = Duration::from_millis(80);
    const MIN_SPAN: Duration = Duration::from_millis(40);

    fn ms(v: u64) -> Duration {
        Duration::from_millis(v)
    }

    #[test]
    fn a_nudge_is_slow() {
        // Three 1000 Hz events of 2-3 px, released 3 ms later.
        let mut t = SwipeTracker::new();
        for (i, d) in [2., 3., 2.].into_iter().enumerate() {
            t.push(d, ms(100 + i as u64));
        }
        t.push(0., ms(105));
        // The old estimate: 7 px in 5 ms.
        assert!(t.velocity() > 1000.);
        // Now: 7 px over at least 40 ms.
        assert_eq!(t.velocity_before(ms(105), WINDOW, MIN_SPAN), 7. / 0.040);
    }

    #[test]
    fn a_steady_drag_keeps_its_speed() {
        // 2 px per ms for 200 ms: 2000 px/s.
        let mut t = SwipeTracker::new();
        for i in 0..=200 {
            t.push(2., ms(i));
        }
        let v = t.velocity_before(ms(200), WINDOW, MIN_SPAN);
        assert!((v - 2000.).abs() < 1e-6, "{v}");
    }

    #[test]
    fn a_short_flick_counts_its_own_duration() {
        // Pointer still (a last event at 1000 ms), then 300 px over 50 ms (6 px/ms) and an
        // immediate release.
        let mut t = SwipeTracker::new();
        t.push(0., ms(1000));
        for i in 1..=50 {
            t.push(6., ms(1000 + i));
        }
        let v = t.velocity_before(ms(1050), WINDOW, MIN_SPAN);
        assert!((v - 6000.).abs() < 1e-6, "{v}");
    }

    #[test]
    fn nothing_in_the_window_is_still() {
        let mut t = SwipeTracker::new();
        t.push(50., ms(0));
        assert_eq!(t.velocity_before(ms(500), WINDOW, MIN_SPAN), 0.);
    }
}
