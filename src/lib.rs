// SPDX-License-Identifier: LGPL-3.0-or-later
//! The clock an AirPlay 2 receiver keeps in step with its sender.
//!
//! AirPlay 2 speakers in a group play every sample at the same moment because they share one
//! clock: the group's grandmaster, chosen with PTP (IEEE 1588 / 802.1AS). It sends a Sync and a
//! Follow_Up eight times a second; the Follow_Up carries the grandmaster's time when the Sync
//! left. A receiver subtracts its own time of reception; delays in the network make a packet
//! late, never early, so the least delayed packets show the clock (see `estimate`).
//!
//! No I/O here: packets and times are handed in.

pub mod clock;
pub mod message;
pub mod estimate;

pub use clock::{MasterClock, TimingClock};
pub use message::{Message, parse};
