use std::{collections::VecDeque, time::{Duration, Instant}};

#[derive(Debug)]
pub struct Replay {
    events: VecDeque<(Duration, f64, String)>,
    speed: f64,
    started: Instant,
    paused: Option<Instant>,
    pub total: usize,
}

impl Replay {
    pub fn parse(text: &str, speed: f64) -> Result<Self, String> {
        if !speed.is_finite() || !(0.0..=10000.0).contains(&speed) || (speed > 0.0 && speed < 0.01) {
            return Err("Speed must be 0 or 0.01..10000".into());
        }
        let mut events = VecDeque::new();
        let mut first = None;
        let mut previous = 0.0_f64;
        for (i, line) in text.lines().enumerate() {
            if line.trim().is_empty() { continue; }
            let error = || format!("Invalid log line {}", i + 1);
            let (stamp, payload) = line.split_once(',').ok_or_else(error)?;
            let stamp: f64 = stamp.parse().map_err(|_| error())?;
            if !stamp.is_finite() || stamp < 0.0 || payload.is_empty() { return Err(error()); }
            let origin = *first.get_or_insert(stamp);
            let offset = (stamp - origin).max(previous);
            previous = offset;
            let delay = if speed == 0.0 { 0.0 } else { offset / speed };
            let delay = Duration::try_from_secs_f64(delay).map_err(|_| error())?;
            events.push_back((delay, stamp, payload.to_owned()));
        }
        let total = events.len();
        if total == 0 { return Err("Empty log".into()); }
        Ok(Self { events, speed, started: Instant::now(), paused: None, total })
    }
    pub fn toggle_pause(&mut self) -> bool {
        let now = Instant::now();
        if let Some(at) = self.paused.take() { self.started += now.duration_since(at); false }
        else { self.paused = Some(now); true }
    }
    pub fn next_due(&mut self) -> Option<(f64, String)> {
        if self.paused.is_some() { return None; }
        if self.events.front().is_some_and(|(delay, _, _)| self.speed == 0.0 || *delay <= self.started.elapsed()) {
            self.events.pop_front().map(|(_, stamp, line)| (stamp, line))
        } else { None }
    }
    pub fn remaining(&self) -> usize { self.events.len() }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fast_and_pause() {
        let mut r = Replay::parse("100.001,$rf,180,7,60791601050000\n101.002,TX,$fts,680,7,3100fa00050000\n", 0.0).unwrap();
        assert!(r.toggle_pause());
        assert!(r.next_due().is_none());
        assert!(!r.toggle_pause());
        assert!(r.next_due().unwrap().1.starts_with("$rf,"));
        assert!(r.next_due().unwrap().1.starts_with("TX,"));
        assert_eq!(r.remaining(), 0);
    }
    #[test]
    fn timing_and_invalid() {
        let mut r = Replay::parse("100.0,$echo\n200.0,$echo\n", 10.0).unwrap();
        assert_eq!(r.events[1].0, Duration::from_secs(10));
        assert!(r.next_due().is_some());
        assert!(r.next_due().is_none());
        assert!(Replay::parse("NaN,$echo", 1.0).is_err());
        assert!(Replay::parse("100,$echo", -1.0).is_err());
    }
}
