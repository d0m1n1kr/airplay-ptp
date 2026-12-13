// SPDX-License-Identifier: LGPL-3.0-or-later
//! Replays a capture of PTP packets (JSON lines from ptp_capture.py) through TimingClock and
//! compares the result with what nqptp, which saw the same packets, wrote at the same time.
//!
//!     ptp-replay CAPTURE.jsonl [PEER_IP] [NQPTP_FILE]
//!
//! Without PEER_IP every source is tried, and the one that matches nqptp best is shown.

use std::collections::BTreeMap;
use std::fs;

use airplay_ptp::{TimingClock, parse};
use serde_json::Value;

struct Packet {
    at: u64,
    source: String,
    data: Vec<u8>,
}

struct Snapshot {
    at: u64,
    local_time: u64,
    offset: u64,
    grandmaster_id: u64,
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap_or(0)).collect()
}

/// The differences between our offset and nqptp's, in µs, where both had a clock.
fn compare(packets: &[Packet], snapshots: &[&Snapshot], peer: &str) -> Vec<f64> {
    let mut clock = TimingClock::default();
    clock.follow(Some(peer));
    // Our clock as it stood after every update: (local time, offset)
    let mut history = Vec::new();
    for packet in packets {
        if let Ok(message) = parse(&packet.data) {
            if let Some(master) = clock.receive(&packet.source, &message, packet.at) {
                history.push(master);
            }
        }
    }
    let mut differences = Vec::new();
    for snapshot in snapshots {
        if snapshot.local_time == 0 {
            continue;
        }
        // Ours, as it stood at the Follow_Up nqptp last used: the latest update at or before its local time
        // (allowing for our capture's stamp coming a little earlier or later than nqptp's).
        let ours = history.iter().filter(|m| m.local_time <= snapshot.local_time + 2_000_000).last();
        if let Some(ours) = ours {
            if ours.grandmaster_id == snapshot.grandmaster_id {
                // Both as grandmaster time at nqptp's local time.
                let mine = ours.master_time(snapshot.local_time);
                let theirs = snapshot.local_time.wrapping_add(snapshot.offset);
                let difference = mine.wrapping_sub(theirs) as i64 as f64 / 1000.0;
                if std::env::var_os("SERIES").is_some() {
                    println!("  {peer} {:>4} s: {difference:+9.1} µs", (snapshot.at - packets[0].at) / 1_000_000_000);
                }
                differences.push(difference);
            }
        }
    }
    differences
}

fn main() {
    let arguments: Vec<String> = std::env::args().collect();
    let path = arguments.get(1).expect("usage: ptp-replay CAPTURE.jsonl [PEER_IP] [NQPTP_FILE]");
    let mut packets = Vec::new();
    let mut snapshots: BTreeMap<String, Vec<Snapshot>> = BTreeMap::new();
    for line in fs::read_to_string(path).expect("capture").lines() {
        let Ok(row) = serde_json::from_str::<Value>(line) else { continue };
        let at = row["mono_ns"].as_u64().unwrap_or(0);
        match row["kind"].as_str() {
            Some("packet") => packets.push(Packet { at, source: row["src"].as_str().unwrap_or("").to_owned(), data: hex(row["hex"].as_str().unwrap_or("")) }),
            Some("nqptp") => snapshots.entry(row["file"].as_str().unwrap_or("").to_owned()).or_default().push(Snapshot {
                at,
                local_time: row["local_time"].as_u64().unwrap_or(0),
                offset: row["offset"].as_u64().unwrap_or(0),
                grandmaster_id: row["master_clock_id"].as_u64().unwrap_or(0),
            }),
            _ => {}
        }
    }
    let sources: Vec<String> = {
        let mut s: Vec<String> = packets.iter().map(|p| p.source.clone()).collect();
        s.sort();
        s.dedup();
        s
    };
    println!("{} packets from {:?}; nqptp interfaces: {:?}", packets.len(), sources, snapshots.keys().collect::<Vec<_>>());
    let peers: Vec<String> = arguments.get(2).map(|p| vec![p.clone()]).unwrap_or(sources);
    for (file, rows) in &snapshots {
        if let Some(only) = arguments.get(3) {
            if file != only {
                continue;
            }
        }
        let live: Vec<&Snapshot> = rows.iter().filter(|s| s.local_time != 0).collect();
        if live.is_empty() {
            println!("{file}: nqptp has no clock (not playing there)");
            continue;
        }
        for peer in &peers {
            let mut differences = compare(&packets, &live, peer);
            if differences.is_empty() {
                println!("{file} following {peer}: nothing to compare");
                continue;
            }
            differences.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let median = differences[differences.len() / 2];
            let worst = differences.iter().fold(0.0f64, |w, d| w.max(d.abs()));
            println!(
                "{file} following {peer}: {} comparisons, ours minus nqptp's: median {median:+.1} µs, worst {worst:.1} µs (first snapshot {} s, last {} s into the capture)",
                differences.len(),
                (live[0].at.saturating_sub(packets[0].at)) / 1_000_000_000,
                (live[live.len() - 1].at.saturating_sub(packets[0].at)) / 1_000_000_000
            );
        }
    }
}
