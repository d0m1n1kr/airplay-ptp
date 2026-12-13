// SPDX-License-Identifier: LGPL-3.0-or-later
//! The PTP messages an AirPlay 2 sender sends, as far as a receiver needs them.

use std::fmt;

pub const SYNC: u8 = 0x0;
pub const FOLLOW_UP: u8 = 0x8;
pub const ANNOUNCE: u8 = 0xB;
pub const SIGNALING: u8 = 0xC;

const HEADER: usize = 34;

/// A PTP message, header and what of the body matters here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub kind: Kind,
    pub sequence_id: u16,
    /// The clock that sent it.
    pub clock_id: u64,
    /// The correction field, in nanoseconds (it is sent in 1/65536 ns).
    pub correction_ns: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Sync,
    /// The grandmaster's time, in nanoseconds, when the Sync of the same sequence id left.
    FollowUp { precise_origin_ns: u64 },
    Announce { grandmaster_id: u64, priority1: u8, priority2: u8, steps_removed: u16 },
    Other(u8),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    TooShort { kind: u8, length: usize },
    NotPtpV2(u8),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::TooShort { kind, length } => write!(f, "message type {kind:#x} too short: {length} bytes"),
            Error::NotPtpV2(version) => write!(f, "not PTP version 2 (version byte {version:#x})"),
        }
    }
}

impl std::error::Error for Error {}

fn u16_at(data: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([data[at], data[at + 1]])
}

fn u64_at(data: &[u8], at: usize) -> u64 {
    u64::from_be_bytes(data[at..at + 8].try_into().expect("eight bytes"))
}

/// A timestamp as PTP writes it: 48 bits of seconds, 32 of nanoseconds.
fn timestamp_at(data: &[u8], at: usize) -> u64 {
    let seconds = (u64::from(u16_at(data, at)) << 32) | u64::from(u32::from_be_bytes(data[at + 2..at + 6].try_into().expect("four")));
    let nanoseconds = u64::from(u32::from_be_bytes(data[at + 6..at + 10].try_into().expect("four")));
    seconds.wrapping_mul(1_000_000_000).wrapping_add(nanoseconds)
}

/// Reads a PTP message as it arrives on UDP 319 (Sync) or 320 (the others).
pub fn parse(data: &[u8]) -> Result<Message, Error> {
    let kind = data.first().map_or(0xFF, |byte| byte & 0x0F);
    let too_short = |needed: usize| if data.len() < needed { Err(Error::TooShort { kind, length: data.len() }) } else { Ok(()) };
    too_short(HEADER)?;
    if data[1] & 0x0F != 2 {
        return Err(Error::NotPtpV2(data[1]));
    }
    let correction_ns = (u64_at(data, 8) as i64) / 65536;
    let header = |kind| Message { kind, sequence_id: u16_at(data, 30), clock_id: u64_at(data, 20), correction_ns };
    Ok(match kind {
        SYNC => header(Kind::Sync),
        FOLLOW_UP => {
            too_short(HEADER + 10)?;
            header(Kind::FollowUp { precise_origin_ns: timestamp_at(data, HEADER) })
        }
        ANNOUNCE => {
            too_short(HEADER + 30)?;
            // origin timestamp (10), UTC offset (2), reserved (1), priority1, clock quality (4), priority2, identity (8), steps removed (2)
            header(Kind::Announce {
                priority1: data[HEADER + 13],
                priority2: data[HEADER + 18],
                grandmaster_id: u64_at(data, HEADER + 19),
                steps_removed: u16_at(data, HEADER + 27),
            })
        }
        other => header(Kind::Other(other)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(kind: u8, length: usize) -> Vec<u8> {
        let mut data = vec![0u8; length];
        data[0] = 0x10 | kind;
        data[1] = 0x02;
        data[20..28].copy_from_slice(&0x7838_4df2_895d_0008u64.to_be_bytes());
        data[30..32].copy_from_slice(&4711u16.to_be_bytes());
        data
    }

    #[test]
    fn follow_up_carries_the_grandmasters_time() {
        let mut data = header(FOLLOW_UP, 76);
        data[8..16].copy_from_slice(&(3i64 * 65536).to_be_bytes());
        data[34..36].copy_from_slice(&1u16.to_be_bytes()); // 2^32 seconds
        data[36..40].copy_from_slice(&5u32.to_be_bytes());
        data[40..44].copy_from_slice(&123u32.to_be_bytes());
        let message = parse(&data).unwrap();
        assert_eq!(message.kind, Kind::FollowUp { precise_origin_ns: ((1u64 << 32) + 5) * 1_000_000_000 + 123 });
        assert_eq!((message.sequence_id, message.clock_id, message.correction_ns), (4711, 0x7838_4df2_895d_0008, 3));
    }

    #[test]
    fn announce_names_the_grandmaster() {
        // As a Samsung soundbar sent it, with its own clock as grandmaster.
        let data = header(ANNOUNCE, 76);
        let mut data = data;
        data[47] = 248;
        data[52] = 249;
        data[53..61].copy_from_slice(&0x2807_08ff_fefd_1493u64.to_be_bytes());
        data[61..63].copy_from_slice(&1u16.to_be_bytes());
        assert_eq!(parse(&data).unwrap().kind, Kind::Announce { grandmaster_id: 0x2807_08ff_fefd_1493, priority1: 248, priority2: 249, steps_removed: 1 });
    }

    #[test]
    fn short_or_foreign_messages_are_refused() {
        assert_eq!(parse(&header(FOLLOW_UP, 40)), Err(Error::TooShort { kind: FOLLOW_UP, length: 40 }));
        let mut v1 = header(SYNC, 44);
        v1[1] = 0x01;
        assert_eq!(parse(&v1), Err(Error::NotPtpV2(0x01)));
        assert_eq!(parse(&header(SIGNALING, 44)).unwrap().kind, Kind::Other(SIGNALING));
    }
}
