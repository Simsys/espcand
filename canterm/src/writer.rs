use std::time::{Duration, Instant};
use corelib::{elster::{encode_write, Format}, elster_tx::{Decision, TxControl}};
use crate::config::ElsterTxConfig;

#[derive(Debug)]
struct Pending { deadline: Instant, ack: bool }
#[derive(Debug)]
pub struct Writer {
    source: u16, receiver: u16, index: u16, target: u16,
    pending: Option<Pending>,
    pub may_have_written: bool,
}
impl Writer {
    pub fn new(source:u16, receiver:u16, index:u16, target:u16) -> Self {
        Self { source, receiver, index, target, pending:None, may_have_written:false }
    }
    pub fn receive(&mut self, line:&str) {
        if let Some(p)=self.pending.as_mut() {
            if Instant::now() >= p.deadline {return;}
            if line.strip_prefix("$txok,").and_then(|s|u16::from_str_radix(s,16).ok())==Some(self.source) {p.ack=true;}
        }
    }
    // Send one validated write; TX confirmation is not an application ACK.
    pub fn tick(&mut self, now:Instant, control:&mut TxControl, ms:u64, cfg:ElsterTxConfig) -> Result<(Option<String>,Option<String>),String> {
        if let Some(p)=self.pending.as_ref() {
            if p.ack {return Ok((None,Some(format!("Sent: {:04X}",self.target))));}
            if now>=p.deadline {return Err("TX confirmation timeout".into());}
            return Ok((None,None));
        }
        match control.decision(ms,cfg.min_interval_ms,cfg.busload_window_ms,cfg.bitrate,cfg.busload_limit_percent,cfg.max_busload_wait_ms) {
            Decision::Interval|Decision::Busy => return Ok((None,None)),
            Decision::BusyLimit => return Err("Bus load limit".into()),
            Decision::Ready => {}
        }
        let f=encode_write(self.source,self.receiver,self.index,self.target,Format::Long).ok_or("Invalid telegram")?;
        let data=f.data().iter().map(|b|format!("{b:02x}")).collect::<Vec<_>>().join("");
        self.pending=Some(Pending{deadline:now+Duration::from_millis(cfg.response_timeout_ms),ack:false});
        self.may_have_written=true;
        control.sent(ms);
        Ok((Some(format!("$fts,{:x},7,{data}\n",self.source)),None))
    }
}
/// Both operations own the same exclusive request slot in the event loop.
#[derive(Debug)]
pub enum Operation {
    Parameter(Writer),
    Clock(crate::datetime::Clock),
}

impl Operation {
    pub fn label(&self) -> &'static str {
        match self { Self::Parameter(_) => "Write", Self::Clock(_) => "Datetime" }
    }
    pub fn may_have_written(&self) -> bool {
        match self {
            Self::Parameter(w) => w.may_have_written,
            Self::Clock(w) => w.may_have_written,
        }
    }
    pub fn receive(&mut self, line: &str) {
        match self {
            Self::Parameter(w) => w.receive(line),
            Self::Clock(w) => w.receive(line),
        }
    }
    pub fn tick(&mut self, now: Instant, control: &mut TxControl, ms: u64, cfg: ElsterTxConfig)
        -> Result<(Option<String>, Option<String>), String>
    {
        match self {
            Self::Parameter(w) => w.tick(now, control, ms, cfg),
            Self::Clock(w) => w.tick(now, control, ms, cfg),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_write_and_ack_only() {
        let mut w=Writer::new(0x680,0x180,3,475);
        let mut c=TxControl::default(); let n=Instant::now(); let cfg=ElsterTxConfig::default();
        assert_eq!(w.tick(n,&mut c,0,cfg).unwrap().0.as_deref(),Some("$fts,680,7,3000fa000301db\n"));
        w.receive("$rf,180,7,d200fa000301db"); w.receive("$txok,301");
        assert_eq!(w.tick(n,&mut c,600,cfg).unwrap(),(None,None));
        w.receive("$txok,680");
        assert_eq!(w.tick(n,&mut c,601,cfg).unwrap(),(None,Some("Sent: 01DB".into())));
    }
    #[test]
    fn timeout_does_not_retry() {
        let mut w=Writer::new(0x680,0x180,3,475);
        let mut c=TxControl::default(); let n=Instant::now(); let cfg=ElsterTxConfig::default();
        w.tick(n,&mut c,0,cfg).unwrap();
        assert!(w.tick(n+Duration::from_secs(3),&mut c,3000,cfg).is_err());
        assert!(w.may_have_written);
    }
}
