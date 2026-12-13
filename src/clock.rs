// SPDX-License-Identifier: LGPL-3.0-or-later
//! Following one timing peer's view of the grandmaster, as an AirPlay 2 receiver does.
//!
//! The sender names its timing peers in SETUP; the first is the clock to follow. Several peers
//! may send Sync and Follow_Up; each reports the grandmaster's time, but only the chosen one
//! counts. The grandmaster itself is named in that peer's Announce messages.

use crate::estimate::Estimator;
use crate::message::{Kind, Message};

/// What a receiver needs to play in step: grandmaster time = local time + offset (wrapping).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MasterClock {
    pub grandmaster_id: u64,
    /// Local time, in ns, of the Sync the offset was last updated with.
    pub local_time: u64,
    pub offset: u64,
}

impl MasterClock {
    /// The grandmaster's time at local time `local`.
    pub fn master_time(&self, local: u64) -> u64 {
        local.wrapping_add(self.offset)
    }
}

#[derive(Debug, Default)]
pub struct TimingClock {
    /// The timing peer whose messages count, as an address string; none: no clock.
    peer: Option<String>,
    grandmaster_id: u64,
    /// The grandmaster the estimator's samples are of.
    estimated_for: u64,
    estimator: Estimator,
    current: Option<MasterClock>,
}

impl TimingClock {
    /// Follows `peer` from now on (the first timing peer the sender names); None: none.
    pub fn follow(&mut self, peer: Option<&str>) {
        if self.peer.as_deref() != peer {
            *self = Self { peer: peer.map(str::to_owned), ..Self::default() };
        }
    }

    pub fn current(&self) -> Option<MasterClock> {
        self.current
    }

    /// A message from `source` that arrived at local time `at` (ns). Returns the clock when it
    /// was updated.
    pub fn receive(&mut self, source: &str, message: &Message, at: u64) -> Option<MasterClock> {
        if self.peer.as_deref() != Some(source) {
            return None;
        }
        match message.kind {
            Kind::Announce { grandmaster_id, .. } => {
                self.grandmaster_id = grandmaster_id;
                None
            }
            Kind::Sync => None,
            Kind::FollowUp { precise_origin_ns } => {
                if self.grandmaster_id == 0 {
                    return None; // no Announce yet: whose time this is isn't known
                }
                // The offset is taken when the Follow_Up arrives, which follows its Sync at once.
                let origin = precise_origin_ns.wrapping_add(message.correction_ns as u64);
                let raw = origin.wrapping_sub(at);
                if self.estimated_for != self.grandmaster_id {
                    self.estimator.reset();   // another grandmaster: another clock
                    self.estimated_for = self.grandmaster_id;
                }
                self.estimator.add(raw, at);
                let offset = self.estimator.offset(at)?;
                self.current = Some(MasterClock { grandmaster_id: self.grandmaster_id, local_time: at, offset });
                self.current
            }
            Kind::Other(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::Kind;

    fn message(kind: Kind) -> Message {
        Message { kind, sequence_id: 1, clock_id: 7, correction_ns: 0 }
    }

    const GM: u64 = 0x2807_08ff_fefd_1493;

    #[test]
    fn follows_only_the_chosen_peer_once_it_named_the_grandmaster() {
        let mut clock = TimingClock::default();
        clock.follow(Some("192.0.2.10"));
        let follow_up = |origin: u64| message(Kind::FollowUp { precise_origin_ns: origin });
        assert_eq!(clock.receive("192.0.2.10", &follow_up(5_000_000_000), 1_000), None, "no Announce yet");
        clock.receive("192.0.2.10", &message(Kind::Announce { grandmaster_id: GM, priority1: 248, priority2: 248, steps_removed: 1 }), 2_000);
        assert_eq!(clock.receive("192.0.2.20", &follow_up(5_000_000_000), 3_000), None, "another peer doesn't count");
        for at in [4_000, 5_000, 6_000] {
            assert_eq!(clock.receive("192.0.2.10", &follow_up(5_000_000_000 + at), at), None, "not ready from a few");
        }
        let master = clock.receive("192.0.2.10", &follow_up(5_000_007_000), 7_000).unwrap();
        assert_eq!((master.grandmaster_id, master.offset), (GM, 5_000_000_000));
        assert_eq!(master.master_time(10_000), 5_000_010_000);
    }

    #[test]
    fn one_sample_that_seems_early_doesnt_count() {
        // Offsets of 1 s, give or take delays; one is 600 ms too large, as when the correction overshoots.
        let mut clock = TimingClock::default();
        clock.follow(Some("p"));
        clock.receive("p", &message(Kind::Announce { grandmaster_id: GM, priority1: 248, priority2: 248, steps_removed: 1 }), 0);
        let mut last = None;
        for (i, extra) in [0u64, 600_000_000, 2_000_000, 0, 30_000_000, 0, 1_000_000].iter().enumerate() {
            let at = 10_000_000_000 + i as u64 * 125_000_000;
            let delayed = if *extra == 600_000_000 { 0 } else { *extra };   // delays make it smaller
            let origin = at + 1_000_000_000 - delayed + if *extra == 600_000_000 { 600_000_000 } else { 0 };
            last = clock.receive("p", &message(Kind::FollowUp { precise_origin_ns: origin }), at).or(last);
        }
        let offset = last.unwrap().offset;
        assert!(offset <= 1_000_000_000 && offset > 990_000_000, "{offset}");
    }

    #[test]
    fn a_new_peer_starts_afresh() {
        let mut clock = TimingClock::default();
        clock.follow(Some("192.0.2.10"));
        clock.receive("192.0.2.10", &message(Kind::Announce { grandmaster_id: GM, priority1: 248, priority2: 248, steps_removed: 1 }), 0);
        for at in 1..=4 {
            clock.receive("192.0.2.10", &message(Kind::FollowUp { precise_origin_ns: 9_000 + at }), at);
        }
        assert!(clock.current().is_some());
        clock.follow(Some("192.0.2.20"));
        assert_eq!(clock.current(), None);
    }
}
