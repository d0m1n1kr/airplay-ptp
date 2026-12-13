// SPDX-License-Identifier: LGPL-3.0-or-later
//! Estimating the grandmaster's clock from raw offsets.
//!
//! A raw offset is the grandmaster time a Follow_Up carries minus the local time it arrived. On
//! its way a packet can only be delayed, never sped up, so every delay makes the raw offset
//! smaller, and the offsets of the packets that were least delayed lie on top. Over the last
//! sixteen seconds the largest offset of each second gives a point; a line through those points,
//! robust against outliers (Theil-Sen: the median of the slopes between every two points, and
//! the median of the intercepts), gives offset and drift at once, and one sample that seems early
//! (an overshooting correction field) only moves one point. The clock is that line, at the time
//! asked for.

use std::collections::VecDeque;

const WINDOW_NS: i64 = 16_000_000_000;
const SLICE_NS: i64 = 1_000_000_000;
/// Samples it takes before there is an estimate.
pub const READY_AFTER: usize = 4;
/// Clocks don't drift apart faster than this (500 ppm); a steeper line is noise.
const MAX_SLOPE: f64 = 500e-6;

#[derive(Debug, Clone, Default)]
pub struct Estimator {
    /// (local time, raw offset), both relative to the first sample, in ns.
    samples: VecDeque<(i64, i64)>,
    base: Option<(u64, u64)>,   // (local time, raw offset) of the first sample
}

impl Estimator {
    /// A raw offset (grandmaster minus local, wrapping, in ns) measured at local time `at`.
    pub fn add(&mut self, raw: u64, at: u64) {
        let (base_at, base_raw) = *self.base.get_or_insert((at, raw));
        let sample = (at.wrapping_sub(base_at) as i64, raw.wrapping_sub(base_raw) as i64);
        self.samples.push_back(sample);
        while self.samples.front().is_some_and(|&(t, _)| sample.0 - t > WINDOW_NS) {
            self.samples.pop_front();
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The estimated offset at local time `at` (wrapping, ns); None until there are a few samples.
    pub fn offset(&self, at: u64) -> Option<u64> {
        let (base_at, base_raw) = self.base?;
        if self.samples.len() < READY_AFTER {
            return None;
        }
        let points = self.points();
        let t = at.wrapping_sub(base_at) as i64 as f64;
        let value = if points.len() < 3 {
            // Too short to tell a drift: the second largest of all samples.
            let mut values: Vec<i64> = self.samples.iter().map(|&(_, v)| v).collect();
            values.sort_unstable();
            values[values.len() - 2] as f64
        } else {
            let mut slopes = Vec::with_capacity(points.len() * (points.len() - 1) / 2);
            for (i, &(ti, vi)) in points.iter().enumerate() {
                for &(tj, vj) in &points[i + 1..] {
                    if tj != ti {
                        slopes.push((vj - vi) / (tj - ti));
                    }
                }
            }
            let slope = median(&mut slopes).clamp(-MAX_SLOPE, MAX_SLOPE);
            // Where the line lies: the median of the points' intercepts. (Along their top instead,
            // the clock came out a millisecond ahead of nqptp's on real packets: points that seem
            // early, from overshooting correction fields, are more common than one in sixteen.)
            let mut intercepts: Vec<f64> = points.iter().map(|&(ti, vi)| vi - slope * ti).collect();
            median(&mut intercepts) + slope * t
        };
        Some(base_raw.wrapping_add(value.round() as i64 as u64))
    }

    /// The top of each second of the window: (time, offset) of its largest offset.
    fn points(&self) -> Vec<(f64, f64)> {
        let mut points = Vec::new();
        let mut slice: Vec<(i64, i64)> = Vec::new();
        let mut slice_start = None;
        let flush = |slice: &mut Vec<(i64, i64)>, points: &mut Vec<(f64, f64)>| {
            if slice.is_empty() {
                return;
            }
            slice.sort_unstable_by_key(|&(_, v)| v);
            let (t, v) = slice[slice.len() - 1];
            points.push((t as f64, v as f64));
            slice.clear();
        };
        for &(t, v) in &self.samples {
            let start = *slice_start.get_or_insert(t);
            if t - start >= SLICE_NS {
                flush(&mut slice, &mut points);
                slice_start = Some(t);
            }
            slice.push((t, v));
        }
        flush(&mut slice, &mut points);
        points
    }
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_unstable_by(|a, b| a.total_cmp(b));
    let n = values.len();
    if n == 0 {
        0.0
    } else if n % 2 == 1 {
        values[n / 2]
    } else {
        (values[n / 2 - 1] + values[n / 2]) / 2.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: u64 = 1_000_000_000;

    /// A clock 1 s ahead that drifts by `ppm`, seen through packets delayed by `delay(i)` ns,
    /// eight a second.
    fn run(ppm: f64, seconds: u64, delay: impl Fn(u64) -> u64) -> (Estimator, u64, f64) {
        let mut estimator = Estimator::default();
        let start = 100 * S;
        let mut at = start;
        for i in 0..seconds * 8 {
            at = start + i * S / 8;
            let truth = S as f64 + ppm * 1e-6 * (at - start) as f64;
            estimator.add((truth as u64).wrapping_sub(delay(i)), at);
        }
        let truth = S as f64 + ppm * 1e-6 * (at - start) as f64;
        (estimator, at, truth)
    }

    fn error_us(estimator: &Estimator, at: u64, truth: f64) -> f64 {
        (estimator.offset(at).unwrap() as f64 - truth) / 1000.0
    }

    #[test]
    fn steady_packets_give_the_offset() {
        let (e, at, truth) = run(0.0, 10, |_| 300_000);
        assert!(error_us(&e, at, truth).abs() < 301.0, "late by the constant delay only");
    }

    #[test]
    fn delays_dont_pull_it_down() {
        // Wi-Fi in power save: most packets up to 0.7 s late, some on time.
        let (e, at, truth) = run(0.0, 16, |i| if i % 5 == 0 { 200_000 } else { (i * 7919 % 700) * 1_000_000 });
        let error = error_us(&e, at, truth);
        assert!(error.abs() < 250.0, "{error} µs");
    }

    #[test]
    fn one_sample_that_seems_early_doesnt_count() {
        let (e, at, truth) = run(0.0, 6, |i| if i == 20 { 0u64.wrapping_sub(600_000_000) } else { 100_000 });
        assert!(error_us(&e, at, truth).abs() < 150.0);
    }

    #[test]
    fn drift_is_followed() {
        // 100 ppm: 1.6 ms over the window. Every second a packet or two get through at once.
        let (e, at, truth) = run(100.0, 16, |i| if i % 4 == 0 { 50_000 } else { (i * 104_729 % 5_000) * 1_000 });
        let error = error_us(&e, at, truth);
        assert!(error.abs() < 120.0, "{error} µs");
    }

    #[test]
    fn seconds_without_an_undelayed_packet_cost_a_little() {
        // Half the seconds bring no packet faster than 1-3 ms: the estimate is that much late at most.
        let (e, at, truth) = run(100.0, 16, |i| (i * 104_729 % 5_000) * 1_000);
        let error = error_us(&e, at, truth);
        assert!(error < 0.0 && error > -1_000.0, "{error} µs");
    }

    #[test]
    fn nothing_from_a_few() {
        let mut e = Estimator::default();
        for i in 0..3 {
            e.add(S, 100 * S + i * S / 8);
        }
        assert_eq!(e.offset(101 * S), None);
    }
}
