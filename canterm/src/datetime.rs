//! Serialized, acknowledged WPM clock transaction. No generic raw writes.
use std::{collections::VecDeque, time::{Duration, Instant}};
use corelib::{
    elster::{encode_read, encode_write, valid_unicast, Format, Telegram},
    elster_clock::{Date, DateTime, DAY, MONTH, YEAR, TIME, SECOND, WPM, high},
    elster_tx::{Decision, TxControl},
};
use crate::config::ElsterTxConfig;

#[derive(Debug, Clone, Copy)]
enum Mode { Read, Manual(DateTime), Sync }

fn parse_datetime(text: &str) -> Result<DateTime, String> {
    let bad = || "Expected valid YYYY-MM-DD,HH:MM:SS (years 2000–2099)".to_owned();
    if text.len() != 19 || !text.is_ascii() { return Err(bad()); }
    let b = text.as_bytes();
    if b[4] != b'-' || b[7] != b'-' || b[10] != b',' || b[13] != b':' || b[16] != b':' {
        return Err(bad());
    }
    let digits = |part: &str| -> Result<u16, String> {
        if !part.bytes().all(|b| b.is_ascii_digit()) { return Err(bad()); }
        part.parse().map_err(|_| bad())
    };
    let date = Date::new(digits(&text[..4])?, digits(&text[5..7])? as u8,
        digits(&text[8..10])? as u8).ok_or_else(bad)?;
    DateTime::new(date, digits(&text[11..13])? as u8, digits(&text[14..16])? as u8,
        digits(&text[17..])? as u8).ok_or_else(bad)
}

// CANterm runs on Linux. Use the OS's local civil time (including TZ/DST),
// without another Rust dependency. The ESP port will supply its own clock.
fn local_now() -> Result<DateTime, String> {
    let output = std::process::Command::new("date").arg("+%Y-%m-%d,%H:%M:%S")
        .output().map_err(|e| format!("Cannot read local PC time: {e}"))?;
    if !output.status.success() { return Err("Cannot read local PC time".into()); }
    let text = std::str::from_utf8(&output.stdout).map_err(|_| "Invalid PC time")?;
    parse_datetime(text.trim())
}

pub fn is_command(input: &str) -> bool {
    input == "datetime?" || input == "datetime" || input.starts_with("datetime,")
}

#[derive(Debug, Clone, Copy)]
enum Job { Read(u16), Write(u16, u16), Verify(u16, u16) }
impl Job {
    fn index(self) -> u16 {
        match self { Self::Read(i) | Self::Write(i, _) | Self::Verify(i, _) => i }
    }
    fn is_write(self) -> bool { matches!(self, Self::Write(..)) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase { Before, Date, Time, Seconds, After }

#[derive(Debug)]
struct Pending {
    job: Job,
    request: Telegram,
    deadline: Instant,
    ack: bool,
    answer: Option<(u16, Instant)>,
}

#[derive(Debug)]
pub struct Clock {
    source: u16,
    mode: Mode,
    phase: Phase,
    jobs: VecDeque<Job>,
    pending: Option<Pending>,
    samples: Vec<(u16, Instant)>,
    read_retried: bool,
    target_date: Option<Date>,
    time_written: Option<u16>,
    expected: Option<(DateTime, Instant)>,
    started: Instant,
    not_before: Instant,
    pub may_have_written: bool,
}

impl Clock {
    pub fn new(input: &str, source: u16) -> Result<Self, String> {
        if !valid_unicast(source) || source == WPM { return Err("Invalid clock source CAN ID".into()); }
        let mode = if input == "datetime?" { Mode::Read }
            else if input == "datetime,sync" { Mode::Sync }
            else { Mode::Manual(parse_datetime(input.strip_prefix("datetime,")
                .ok_or("Use datetime?, datetime,sync or datetime,YYYY-MM-DD,HH:MM:SS")?)?) };
        let now = Instant::now();
        let mut clock = Self {
            source, mode, phase: Phase::Before, jobs: VecDeque::new(), pending: None,
            samples: Vec::new(), read_retried: false, target_date: None, time_written: None,
            expected: None, started: now, not_before: now, may_have_written: false,
        };
        clock.read_snapshot();
        Ok(clock)
    }

    fn read_snapshot(&mut self) {
        self.samples.clear();
        // Compare the minute before and after the date/seconds reads to avoid
        // accepting a mixed minute or a mixed date at midnight.
        self.jobs.extend([TIME, YEAR, MONTH, DAY, SECOND, TIME].map(Job::Read));
    }

    fn snapshot(&self) -> Result<Option<(DateTime, Instant)>, String> {
        let s = &self.samples;
        if s.len() != 6 { return Err("Incomplete clock snapshot".into()); }
        if s[0].0 != s[5].0 { return Ok(None); }
        let dt = DateTime::from_raw(s[1].0, s[2].0, s[3].0, s[0].0, s[4].0)
            .ok_or("Invalid WPM date/time")?;
        Ok(Some((dt, s[4].1)))
    }

    fn target(&self, local: &mut impl FnMut() -> Result<DateTime, String>) -> Result<DateTime, String> {
        match self.mode {
            Mode::Manual(dt) => Ok(dt),
            Mode::Sync => local(),
            Mode::Read => Err("Invalid clock operation".into()),
        }
    }

    pub fn receive(&mut self, line: &str) { self.receive_at(line, Instant::now()); }

    fn receive_at(&mut self, line: &str, now: Instant) {
        if let Some(p) = self.pending.as_mut() {
            if now >= p.deadline { return; }
            if line.strip_prefix("$txok,").and_then(|id| u16::from_str_radix(id, 16).ok()) == Some(self.source) {
                p.ack = true;
            }
            if let Some(t) = crate::elster_table::decode_line(line) {
                if t.is_answer_to(&p.request) && p.answer.is_none() {
                    p.answer = t.value.map(|raw| (raw, now));
                }
            }
        }
    }

    pub fn tick(&mut self, now: Instant, control: &mut TxControl, ms: u64, cfg: ElsterTxConfig)
        -> Result<(Option<String>, Option<String>), String>
    {
        self.tick_with(now, control, ms, cfg, local_now)
    }

    fn tick_with(&mut self, now: Instant, control: &mut TxControl, ms: u64,
        cfg: ElsterTxConfig, mut local: impl FnMut() -> Result<DateTime, String>)
        -> Result<(Option<String>, Option<String>), String>
    {
        if now.duration_since(self.started) >= Duration::from_secs(90) {
            return Err("Clock transaction time limit".into());
        }
        if let Some(p) = self.pending.as_ref() {
            if p.ack && (p.job.is_write() || p.answer.is_some()) {
                let p = self.pending.take().unwrap();
                if let Some((raw, at)) = p.answer {
                    if raw == 0x8000 { return Err(format!("Clock index {:04X} unsupported", p.job.index())); }
                    match p.job {
                        Job::Read(_) => self.samples.push((raw, at)),
                        Job::Verify(i, expected) if raw != expected => {
                            return Err(format!("Date readback {:04X}: expected {expected:04X}, got {raw:04X}", i));
                        }
                        _ => {}
                    }
                }
                // Dynamic write phases advance only when the corresponding
                // write has actually been sent and acknowledged. An elapsed
                // tick or an empty queue alone is not a completion event.
                match p.job {
                    Job::Write(TIME, _) => self.phase = Phase::Seconds,
                    Job::Write(SECOND, _) => {
                        self.phase = Phase::After;
                        self.read_retried = false;
                        self.read_snapshot();
                    }
                    _ => {}
                }
            } else if now >= p.deadline {
                return Err("Clock TX confirmation or response timeout".into());
            } else { return Ok((None, None)); }
        }

        // Advance only after every job of the current phase was acknowledged.
        if self.jobs.is_empty() {
            match self.phase {
                Phase::Before | Phase::After => {
                    let Some((actual, at)) = self.snapshot()? else {
                        if self.read_retried { return Err("Clock changed during read; retry command".into()); }
                        self.read_retried = true;
                        self.read_snapshot();
                        return Ok((None, None));
                    };
                    if self.phase == Phase::After {
                        let (expected, sent) = self.expected.ok_or("Missing clock reference")?;
                        let elapsed = at.saturating_duration_since(sent).as_secs() as i64;
                        let delta = actual.seconds() - expected.seconds() - elapsed;
                        if delta.abs() > 3 {
                            return Err(format!("Clock readback mismatch: {actual}, deviation {delta:+} s"));
                        }
                        return Ok((None, Some(format!("Verified: {actual} (deviation {delta:+} s)"))));
                    }
                    if matches!(self.mode, Mode::Read) { return Ok((None, Some(actual.to_string()))); }
                    // Do not change calendar fields close to WPM midnight: the
                    // running clock could otherwise advance the intermediate date.
                    if actual.hour == 23 && actual.minute >= 57 {
                        return Err("WPM near midnight; retry after midnight".into());
                    }
                    let target = self.target(&mut local)?;
                    self.target_date = Some(target.date);
                    for (i, raw) in actual.date.writes_to(target.date).into_iter().flatten() {
                        self.jobs.extend([Job::Write(i, raw), Job::Verify(i, raw)]);
                    }
                    self.phase = Phase::Date;
                }
                Phase::Date => self.phase = Phase::Time,
                // Both phases remain active while waiting for TX pacing,
                // bus-load clearance or the next minute. Completion is
                // handled above when the matching write is acknowledged.
                Phase::Time | Phase::Seconds => {}
            }
        }

        if now < self.not_before { return Ok((None, None)); }
        match control.decision(ms, cfg.min_interval_ms, cfg.busload_window_ms, cfg.bitrate,
            cfg.busload_limit_percent, cfg.max_busload_wait_ms) {
            Decision::Interval | Decision::Busy => return Ok((None, None)),
            Decision::BusyLimit => return Err("Bus load limit".into()),
            Decision::Ready => {}
        }

        let job = if let Some(job) = self.jobs.pop_front() {
            job
        } else {
            // Dynamic time fields are calculated at submission, not at command
            // start. Manual time refers to the final seconds write.
            match self.phase {
                Phase::Date => return Ok((None, None)),
                Phase::Time => {
                    let dt = self.target(&mut local)?;
                    if Some(dt.date) != self.target_date { return Err("Target date changed; repeat synchronization".into()); }
                    if matches!(self.mode, Mode::Sync) && dt.second >= 55 {
                        self.not_before = now + Duration::from_secs(u64::from(60 - dt.second));
                        return Ok((None, None));
                    }
                    let raw = dt.time_raw();
                    self.time_written = Some(raw);
                    Job::Write(TIME, raw)
                }
                Phase::Seconds => {
                    let dt = self.target(&mut local)?;
                    if Some(dt.date) != self.target_date || Some(dt.time_raw()) != self.time_written {
                        return Err("Target minute changed during time write; repeat synchronization".into());
                    }
                    self.expected = Some((dt, now));
                    Job::Write(SECOND, high(dt.second))
                }
                _ => return Err("Invalid clock transaction state".into()),
            }
        };
        let frame = match job {
            Job::Write(i, raw) => encode_write(self.source, WPM, i, raw, Format::Long),
            _ => encode_read(self.source, WPM, job.index(), Format::Long),
        }.ok_or("Cannot encode clock telegram")?;
        let request = Telegram::decode(self.source, frame.data()).ok_or("Cannot decode clock request")?;
        let data = frame.data().iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join("");
        self.pending = Some(Pending { job, request, deadline: now + Duration::from_millis(cfg.response_timeout_ms),
            ack: false, answer: None });
        if job.is_write() { self.may_have_written = true; }
        control.sent(ms);
        Ok((Some(format!("$fts,{:x},7,{data}\n", self.source)), None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn rejects_invalid_commands() {
        for input in ["datetime,2025-02-29,12:00:00", "datetime,2100-01-01,00:00:00",
            "datetime,2026-13-01,00:00:00", "datetime,2026-12-18,24:00:00",
            "datetime,2026-12-18,12:00:60", "datetime,2026-12-18,12:00",
            "datetime", "datetime,2026-12-18,12:00:0x"] {
            assert!(Clock::new(input, 0x680).is_err(), "{input}");
        }
        assert!(Clock::new("datetime,2024-02-29,12:00:00", 0x680).is_ok());
        assert!(Clock::new("datetime?", WPM).is_err());
    }

    // Fake WPM with immediate TX acknowledgement and matching response,
    // normal 600-ms TX pacing and a 20-ms event-loop tick.
    fn run(input: &str, old: DateTime, fail_index: Option<u16>, mut local: impl FnMut() -> Result<DateTime, String>)
        -> (Result<String, String>, Vec<(u16, u16)>)
    {
        let mut clock = Clock::new(input, 0x680).unwrap();
        let start = clock.started;
        let mut control = TxControl::default();
        let cfg = ElsterTxConfig::default();
        let mut registers = BTreeMap::from([
            (YEAR, high((old.date.year - 2000) as u8)), (MONTH, high(old.date.month)),
            (DAY, high(old.date.day)), (TIME, old.time_raw()), (SECOND, high(old.second)),
        ]);
        let mut writes = Vec::new();
        let mut seconds_set_at = None;
        for ms in (0..30_000).step_by(20) {
            let now = start + Duration::from_millis(ms);
            match clock.tick_with(now, &mut control, ms, cfg, &mut local) {
                Err(e) => return (Err(e), writes),
                Ok((_, Some(message))) => return (Ok(message), writes),
                Ok((Some(cmd), None)) => {
                    let p = clock.pending.as_ref().unwrap();
                    let index = p.job.index();
                    let request = p.request;
                    let data = cmd.trim().split(',').last().unwrap();
                    assert_eq!(data.len(), 14);
                    if let Job::Write(_, raw) = p.job {
                        assert_eq!(request.value, Some(raw));
                        writes.push((index, raw));
                        if fail_index != Some(index) {
                            registers.insert(index, raw);
                            if index == SECOND { seconds_set_at = Some((ms, raw)); }
                        }
                        assert!(DateTime::from_raw(registers[&YEAR], registers[&MONTH],
                            registers[&DAY], registers[&TIME], registers[&SECOND]).is_some(),
                            "invalid intermediate date");
                    } else {
                        // Different sender must not satisfy the pending read.
                        clock.receive_at(&format!("$rf,301,7,d200fa{index:04x}1234"), now);
                        let raw = if index == SECOND {
                            if let Some((at, raw)) = seconds_set_at {
                                high(((raw >> 8) as u64 + (ms - at) / 1000) as u8)
                            } else { registers[&index] }
                        } else { registers[&index] };
                        clock.receive_at(&format!("$rf,180,7,d200fa{index:04x}{raw:04x}"), now);
                    }
                    clock.receive_at("$txok,680", now);
                }
                Ok((None, None)) => {}
            }
        }
        panic!("Clock did not finish")
    }

    #[test]
    fn read_and_set_time_without_date_writes() {
        let old = parse_datetime("2026-12-18,12:17:44").unwrap();
        let (result, writes) = run("datetime?", old, None, || panic!("not sync"));
        assert_eq!(result.unwrap(), "2026-12-18 12:17:44");
        assert!(writes.is_empty());
        let (result, writes) = run("datetime,2026-12-18,12:35:12", old, None, || panic!("not sync"));
        assert!(result.unwrap().contains("Verified:"));
        assert_eq!(writes, vec![(TIME, 0x230c), (SECOND, 0x0c00)]);
    }

    #[test]
    fn date_change_and_failed_readback() {
        let old = parse_datetime("2024-01-31,12:00:00").unwrap();
        let cmd = "datetime,2025-02-28,13:10:02";
        let (result, writes) = run(cmd, old, None, || panic!("not sync"));
        assert!(result.unwrap().contains("2025-02-28 13:10:05"));
        assert_eq!(writes, vec![(DAY, 0x0100), (YEAR, 0x1900), (MONTH, 0x0200),
            (DAY, 0x1c00), (TIME, 0x0a0d), (SECOND, 0x0200)]);
        let (result, writes) = run(cmd, old, Some(YEAR), || panic!("not sync"));
        assert!(result.unwrap_err().contains("readback"));
        assert_eq!(writes, vec![(DAY, 0x0100), (YEAR, 0x1900)]);
    }

    #[test]
    fn sync_samples_pc_time_again_before_seconds() {
        let old = parse_datetime("2026-12-18,12:17:44").unwrap();
        let mut samples = [
            "2026-12-18,12:35:10", "2026-12-18,12:35:12", "2026-12-18,12:35:14",
        ].into_iter();
        let (result, writes) = run("datetime,sync", old, None, || parse_datetime(samples.next().unwrap()));
        assert!(result.unwrap().contains("12:35:17"));
        assert_eq!(writes, vec![(TIME, 0x230c), (SECOND, 0x0e00)]);
        let mut samples = [
            "2026-12-18,12:35:30", "2026-12-18,12:35:54", "2026-12-18,12:36:00",
        ].into_iter();
        let (result, writes) = run("datetime,sync", old, None, || parse_datetime(samples.next().unwrap()));
        assert!(result.unwrap_err().contains("minute changed"));
        assert_eq!(writes, vec![(TIME, 0x230c)]);
    }

    #[test]
    fn waits_at_minute_boundary_before_sending_time() {
        let old = parse_datetime("2026-12-18,12:17:44").unwrap();
        let mut samples = [
            "2026-12-18,12:35:54", "2026-12-18,12:35:58",
            "2026-12-18,12:36:00", "2026-12-18,12:36:01",
        ].into_iter();
        let (result, writes) = run("datetime,sync", old, None, || parse_datetime(samples.next().unwrap()));
        assert!(result.unwrap().contains("Verified:"));
        assert_eq!(writes, vec![(TIME, 0x240c), (SECOND, 0x0100)]);
    }

    #[test]
    fn timeout_without_ack_does_not_write() {
        let mut c = Clock::new("datetime,2026-12-18,12:35:00", 0x680).unwrap();
        let now = c.started;
        let cfg = ElsterTxConfig::default();
        let mut tx = TxControl::default();
        c.tick(now, &mut tx, 0, cfg).unwrap();
        c.receive_at("$rf,180,7,d200fa0009230c", now);
        assert!(c.tick(now + Duration::from_millis(cfg.response_timeout_ms), &mut tx,
            cfg.response_timeout_ms, cfg).is_err());
        assert!(!c.may_have_written);
    }
}
