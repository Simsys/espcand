//! Collect the bridge's capture stream into a CSV, independently of logging.
use std::{fs::OpenOptions, io::{self, Write}, path::PathBuf, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};

const MAX_POINTS: usize = 512;
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug)]
struct Point {
    sequence: u16,
    time_us: u32,
    txd: u8,
    rxd: u8,
    gap_us: u32,
}

impl Point {
    fn parse(line: &str) -> Option<Self> {
        let mut f = line.split(',');
        let result = Self {
            sequence: f.next()?.parse().ok()?,
            time_us: f.next()?.parse().ok()?,
            txd: f.next()?.parse().ok()?,
            rxd: f.next()?.parse().ok()?,
            gap_us: f.next()?.parse().ok()?,
        };
        (f.next().is_none() && result.txd <= 1 && result.rxd <= 1).then_some(result)
    }
}

#[derive(Debug)]
struct Capture {
    frame: String,
    points: Vec<Point>,
    valid: bool,
    updated: Instant,
}

impl Capture {
    fn new(frame: &str) -> Self {
        Self { frame: frame.to_owned(), points: Vec::new(), valid: true, updated: Instant::now() }
    }

    fn append(&mut self, line: &str) {
        self.updated = Instant::now();
        match Point::parse(line) {
            Some(p) if self.points.len() < MAX_POINTS => {
                if p.sequence as usize != self.points.len() ||
                    self.points.last().is_some_and(|last| p.time_us < last.time_us) {
                    self.valid = false;
                }
                self.points.push(p);
            }
            _ => self.valid = false,
        }
    }

    fn save(&self, status: &str, count: Option<usize>, trigger: Option<u32>, max_gap: Option<u32>) -> io::Result<String> {
        let complete = self.valid && count == Some(self.points.len()) && status == "ok" && trigger.is_some_and(|t| t != u32::MAX);
        let epoch = SystemTime::now().duration_since(UNIX_EPOCH).map_err(io::Error::other)?.as_millis();
        // Never overwrite an earlier measurement, including two in the same ms.
        let mut suffix = 0u32;
        let (path, mut file) = loop {
            let path = PathBuf::from(format!("capture-{epoch}-{suffix}.csv"));
            match OpenOptions::new().create_new(true).write(true).open(&path) {
                Ok(file) => break (path, file),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => suffix += 1,
                Err(e) => return Err(e),
            }
        };
        file.write_all(&self.csv(status, count, trigger, max_gap, complete))?;
        file.flush()?;
        Ok(format!("<Capture {}: {} points, max gap {} us — {}>",
            if complete { "saved" } else { "INCOMPLETE" }, self.points.len(),
            max_gap.map_or_else(|| "?".into(), |v| v.to_string()), path.display()))
    }

    fn csv(&self, status: &str, count: Option<usize>, trigger: Option<u32>, max_gap: Option<u32>, complete: bool) -> Vec<u8> {
        let mut data = Vec::new();
        // Write to Vec cannot produce an I/O error.
        writeln!(data, "# frame={}", self.frame).unwrap();
        writeln!(data, "# status={status}").unwrap();
        writeln!(data, "# complete={complete}").unwrap();
        writeln!(data, "# expected_points={}", count.map_or_else(|| "unknown".into(), |v| v.to_string())).unwrap();
        writeln!(data, "# trigger_us={}", trigger.filter(|v| *v != u32::MAX).map_or_else(|| "unknown".into(), |v| v.to_string())).unwrap();
        writeln!(data, "# max_gap_us={}", max_gap.map_or_else(|| "unknown".into(), |v| v.to_string())).unwrap();
        writeln!(data, "sequence,time_us,txd,rxd,gap_us").unwrap();
        for p in &self.points {
            writeln!(data, "{},{},{},{},{}", p.sequence, p.time_us, p.txd, p.rxd, p.gap_us).unwrap();
        }
        data
    }
}

#[derive(Debug, Default)]
pub struct CaptureReceiver {
    current: Option<Capture>,
}

impl CaptureReceiver {
    fn finish(&mut self, status: &str, count: Option<usize>, trigger: Option<u32>, max_gap: Option<u32>) -> Option<String> {
        self.current.take().map(|capture| match capture.save(status, count, trigger, max_gap) {
            Ok(msg) => msg,
            Err(e) => format!("<Capture save failed: {e}>"),
        })
    }

    pub fn interrupt(&mut self, reason: &str) -> Option<String> {
        self.finish(reason, None, None, None)
    }

    pub fn expire(&mut self) -> Option<String> {
        if self.current.as_ref().is_some_and(|c| c.updated.elapsed() >= TIMEOUT) {
            self.interrupt("timeout")
        } else { None }
    }

    /// Returns true for capture protocol lines; the raw lines are still logged.
    pub fn receive(&mut self, line: &str) -> (bool, Option<String>) {
        if let Some(frame) = line.strip_prefix("$capture!,begin,") {
            let message = self.interrupt("new_capture");
            self.current = Some(Capture::new(frame));
            (true, message.or_else(|| Some(format!("<Capture receiving: {frame}>"))))
        } else if let Some(point) = line.strip_prefix("$cp,") {
            if let Some(c) = &mut self.current { c.append(point); }
            (true, None)
        } else if let Some(end) = line.strip_prefix("$capture!,end,") {
            let mut fields = end.split(',');
            let count = fields.next().and_then(|v| v.parse::<usize>().ok());
            let trigger = fields.next().and_then(|v| v.parse::<u32>().ok());
            let gap = fields.next().and_then(|v| v.parse::<u32>().ok());
            let status = fields.next().unwrap_or("invalid_end");
            let status = if count.is_none() || trigger.is_none() || gap.is_none() || fields.next().is_some()
                || !matches!(status, "ok" | "truncated" | "initial_low" | "no_trigger" | "short") { "invalid_end" } else { status };
            let msg = self.finish(status, count, trigger, gap)
                .unwrap_or_else(|| "<Capture end without header>".to_owned());
            (true, Some(msg))
        } else if let Some(reason) = line.strip_prefix("$capture!,reject,") {
            (true, Some(format!("<Capture rejected: {reason}>")))
        } else { (false, None) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn points_and_csv() {
        let mut capture = Capture::new("680,7,6101fa000b0000");
        capture.append("0,0,1,1,0");
        capture.append("1,50,0,0,2");
        assert!(capture.valid);
        let csv = String::from_utf8(capture.csv("ok", Some(2), Some(50), Some(2), true)).unwrap();
        assert!(csv.contains("# trigger_us=50\n"));
        assert!(csv.ends_with("0,0,1,1,0\n1,50,0,0,2\n"));
    }

    #[test]
    fn passive_capture_csv() {
        let mut capture = Capture::new("rx");
        capture.append("0,2,1,0,2");
        capture.append("1,48,1,1,3");
        capture.append("2,98,1,0,2");
        assert!(capture.valid);
        let csv = String::from_utf8(capture.csv("ok", Some(3), Some(2), Some(3), true)).unwrap();
        assert!(csv.starts_with("# frame=rx\n# status=ok\n# complete=true\n"));
        assert!(csv.ends_with("0,2,1,0,2\n1,48,1,1,3\n2,98,1,0,2\n"));
    }

    #[test]
    fn missing_invalid_and_backwards_points() {
        let mut capture = Capture::new("123,1,00");
        capture.append("0,10,1,1,1");
        capture.append("2,20,1,0,1");
        assert!(!capture.valid);
        let mut capture = Capture::new("123,1,00");
        capture.append("0,10,1,1,1");
        capture.append("1,9,0,0,1");
        assert!(!capture.valid);
        assert!(Point::parse("0,0,2,1,0").is_none());
    }
}
