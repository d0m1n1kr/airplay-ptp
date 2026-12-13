# airplay-ptp

The clock an AirPlay 2 receiver keeps in step with its sender, in Rust: PTP as AirPlay 2 uses
it. Part of an AirPlay 2 speaker for iPad (and anything else Rust runs on).

The sender's Follow_Up messages carry the grandmaster's time; minus the local time they arrive,
that is a raw offset. Delays only ever make it smaller, so the clock is a line along the least
delayed samples: the largest offset of each second over the last sixteen, and through those a
Theil-Sen line (median of the pairwise slopes, median intercept), which gives offset and drift.

No I/O in the library: PTP messages and their reception times are handed in, and it says what
the grandmaster's clock reads at a given local time.

## Checked against nqptp

[nqptp](https://github.com/mikebrady/nqptp), which shairport-sync uses, serves as the yardstick;
none of its code or rules are in this crate. `tools/ptp_capture.py` records, on a machine where
nqptp runs (read-only, as root), the PTP packets arriving on UDP 319/320 and once a second what
nqptp has written to its shared memory. `ptp-replay` feeds the packets through this crate and
compares:

```bash
ssh pi 'sudo python3 - 120' < tools/ptp_capture.py > capture.jsonl
cargo run --release --features replay --bin ptp-replay -- capture.jsonl
```

Two minutes of an iPhone playing to a Samsung soundbar (the grandmaster) and a Raspberry Pi with
nqptp, followed from the iPhone as nqptp did: this crate's grandmaster time was within 2 µs of
nqptp's (median), 1.2 ms at most.

## Licence

LGPL-3.0-or-later, see [LICENSE](LICENSE) and [COPYING](COPYING) (the GPL it builds on), like
shairplay-rust, which it is used with.
