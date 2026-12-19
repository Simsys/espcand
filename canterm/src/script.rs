use crate::scanner::ScanCommand;
use std::{collections::VecDeque, time::{Duration, Instant}};

#[derive(Debug)]
pub enum Step { Send(String), Wait(Duration), Mark(String), Pause(String), Scan(ScanCommand) }

#[derive(Debug)]
pub struct Script {
    pub steps: VecDeque<Step>,
    pub paused: bool,
    pub until: Instant,
    pub awaiting: Option<(u32, Instant)>,
}

impl Script {
    pub fn ready(&self, now: Instant, scan_active: bool) -> bool {
        !self.paused && !scan_active && self.awaiting.is_none() && now >= self.until
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut steps = VecDeque::new();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') { continue; }
            let step = if let Some(ms) = line.strip_prefix("wait,") {
                Step::Wait(Duration::from_millis(ms.parse::<u64>().ok().filter(|n| *n <= 86_400_000).ok_or_else(|| format!("Invalid wait at line {}", i+1))?))
            } else if let Some(s) = line.strip_prefix("mark,") { Step::Mark(s.into()) }
            else if let Some(s) = line.strip_prefix("pause,") { Step::Pause(s.into()) }
            else if let Some(cmd) = ScanCommand::parse(line) { Step::Scan(cmd) }
            else if line == "mqtt,upload" || crate::mqtt_upload::is_password(line) || crate::datetime::is_command(line) || line.starts_with('$') || line.starts_with("script,") || (line == "log" || line.starts_with("log,") || line.starts_with("log ")) || line == "help" {
                return Err(format!("Invalid command at line {}", i+1));
            } else { Step::Send(line.into()) };
            steps.push_back(step);
        }
        Ok(Self { steps, paused: false, until: Instant::now(), awaiting: None })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scan_and_discovery_steps() {
        let s = Script::parse("scan,180\nscan,301,table\nscan,601,0287,0289\ndiscover\ndiscover,180\ndiscover,full\nmark,done").unwrap();
        for (i, spec) in ["180", "301,table", "601,0287,0289"].iter().enumerate() {
            assert!(matches!(&s.steps[i], Step::Scan(ScanCommand::Scan(v)) if v.as_str() == *spec));
        }
        for (i, spec) in ["", "180", "full"].iter().enumerate() {
            assert!(matches!(&s.steps[i+3], Step::Scan(ScanCommand::Discover(v)) if v.as_str() == *spec));
        }
        assert!(matches!(&s.steps[6], Step::Mark(_)));
    }

    #[test]
    fn waits_for_scan_even_when_no_steps_remain() {
        let mut s = Script::parse("scan,180,0287,0287").unwrap();
        let now = s.until;
        assert!(s.ready(now, false));
        s.steps.pop_front();
        assert!(!s.ready(now, true));
        s.paused = true;
        assert!(!s.ready(now, false));
        s.paused = false;
        assert!(s.ready(now, false));
        s.awaiting = Some((0x680, now));
        assert!(!s.ready(now, false));
    }

    #[test]
    fn parse_script() {
        let s = Script::parse("# test\nmark,start\nfts,123,7,11223344556677\nwait,100\npause,continue\n").unwrap();
        assert_eq!(s.steps.len(), 4);
        assert!(Script::parse("wait,no").is_err());
        assert!(Script::parse("log,start,test.log").is_err());
        assert!(Script::parse("log,stop").is_err());
    }
}
