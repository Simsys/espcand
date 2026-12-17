use std::time::{Duration, Instant};
use corelib::{elster::{encode_read, encode_write, Format, Telegram}, elster_tx::{Decision, TxControl}};
use crate::config::ElsterTxConfig;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase { Before, Write, Verify }
#[derive(Debug)]
struct Pending { request: Telegram, deadline: Instant, ack: bool, answer: Option<u16> }
#[derive(Debug)]
pub struct Writer {
    source: u16, receiver: u16, index: u16, target: u16,
    phase: Phase, pending: Option<Pending>, old: Option<u16>,
    pub may_have_written: bool,
}
impl Writer {
    pub fn new(source:u16, receiver:u16, index:u16, target:u16) -> Self {
        Self { source, receiver, index, target, phase:Phase::Before, pending:None, old:None, may_have_written:false }
    }
    pub fn receive(&mut self, line:&str) {
        if let Some(p)=self.pending.as_mut() {
            if Instant::now() >= p.deadline {return;}
            if line.strip_prefix("$txok,").and_then(|s|u16::from_str_radix(s,16).ok())==Some(self.source) {p.ack=true;}
            if let Some(t)=crate::elster_table::decode_line(line) {
                if t.is_answer_to(&p.request) {p.answer=t.value;}
            }
        }
    }
    // Ok((command, completion message)); errors never retry a write.
    pub fn tick(&mut self, now:Instant, control:&mut TxControl, ms:u64, cfg:ElsterTxConfig) -> Result<(Option<String>,Option<String>),String> {
        if let Some(p)=self.pending.as_ref() {
            if p.ack && (self.phase==Phase::Write || p.answer.is_some()) {
                let p=self.pending.take().unwrap();
                match self.phase {
                    Phase::Before => {
                        let old=p.answer.unwrap();
                        if old==0x8000 {return Err("Parameter unsupported".into());}
                        self.old=Some(old);
                        if old==self.target {return Ok((None,Some(format!("Already set: {old:04X}; no write sent"))));}
                        self.phase=Phase::Write;
                    }
                    Phase::Write => self.phase=Phase::Verify,
                    Phase::Verify => {
                        let actual=p.answer.unwrap();
                        if actual!=self.target {return Err(format!("Readback mismatch: expected {:04X}, got {actual:04X}",self.target));}
                        return Ok((None,Some(format!("Verified: {:04X} -> {actual:04X}",self.old.unwrap()))));
                    }
                }
            } else if now>=p.deadline {return Err("TX confirmation or read response timeout".into());}
            else {return Ok((None,None));}
        }
        match control.decision(ms,cfg.min_interval_ms,cfg.busload_window_ms,cfg.bitrate,cfg.busload_limit_percent,cfg.max_busload_wait_ms) {
            Decision::Interval|Decision::Busy => return Ok((None,None)),
            Decision::BusyLimit => return Err("Bus load limit".into()),
            Decision::Ready => {}
        }
        let f=if self.phase==Phase::Write {encode_write(self.source,self.receiver,self.index,self.target,Format::Long)} else {encode_read(self.source,self.receiver,self.index,Format::Long)}.ok_or("Invalid telegram")?;
        let request=Telegram::decode(self.source,f.data()).ok_or("Invalid telegram")?;
        let data=f.data().iter().map(|b|format!("{b:02x}")).collect::<Vec<_>>().join("");
        self.pending=Some(Pending{request,deadline:now+Duration::from_millis(cfg.response_timeout_ms),ack:false,answer:None});
        if self.phase==Phase::Write {self.may_have_written=true;}
        control.sent(ms);
        Ok((Some(format!("$fts,{:x},7,{data}\n",self.source)),None))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn verified_write() {
        let mut w=Writer::new(0x680,0x180,3,475);
        let mut c=TxControl::default(); let n=Instant::now(); let cfg=ElsterTxConfig::default();
        assert_eq!(w.tick(n,&mut c,0,cfg).unwrap().0.as_deref(),Some("$fts,680,7,3100fa00030000\n"));
        w.receive("$rf,301,7,d200fa000301c2"); w.receive("$txok,680");
        assert!(w.tick(n,&mut c,600,cfg).unwrap().0.is_none());
        w.receive("$rf,180,7,d200fa000301c2");
        assert_eq!(w.tick(n,&mut c,600,cfg).unwrap().0.as_deref(),Some("$fts,680,7,3000fa000301db\n"));
        w.receive("$txok,680");
        assert_eq!(w.tick(n,&mut c,1200,cfg).unwrap().0.as_deref(),Some("$fts,680,7,3100fa00030000\n"));
        w.receive("$rf,180,7,d200fa000301db"); w.receive("$txok,680");
        assert!(w.tick(n,&mut c,1201,cfg).unwrap().1.is_some());
    }
    #[test]
    fn unsupported_never_writes() {
        let mut w=Writer::new(0x680,0x180,3,475); let mut c=TxControl::default(); let n=Instant::now(); let cfg=ElsterTxConfig::default();
        w.tick(n,&mut c,0,cfg).unwrap(); w.receive("$txok,680"); w.receive("$rf,180,7,d200fa00038000");
        assert!(w.tick(n,&mut c,600,cfg).is_err()); assert!(!w.may_have_written);
    }
}
