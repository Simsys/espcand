use std::{collections::VecDeque, time::{Duration, Instant}};

#[derive(Debug)]
pub enum Step { Send(String), Wait(Duration), Mark(String), Pause(String) }

#[derive(Debug)]
pub struct Script {
    pub steps: VecDeque<Step>,
    pub paused: bool,
    pub until: Instant,
    pub awaiting: Option<(u32, Instant)>,
}

impl Script {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut steps = VecDeque::new();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') { continue; }
            let step = if let Some(ms) = line.strip_prefix("wait,") {
                Step::Wait(Duration::from_millis(ms.parse::<u64>().ok().filter(|n| *n <= 86_400_000).ok_or_else(|| format!("Invalid wait at line {}", i+1))?))
            } else if let Some(s) = line.strip_prefix("mark,") { Step::Mark(s.into()) }
            else if let Some(s) = line.strip_prefix("pause,") { Step::Pause(s.into()) }
            else if line.starts_with('$') || line.starts_with("script,") || line.starts_with("log ") || line == "help" {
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
    fn parse_script() {
        let s = Script::parse("# test\nmark,start\nfts,123,7,11223344556677\nwait,100\npause,continue\n").unwrap();
        assert_eq!(s.steps.len(), 4);
        assert!(Script::parse("wait,no").is_err());
    }
}
