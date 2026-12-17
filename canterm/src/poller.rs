use std::time::{Duration, Instant};
use corelib::{elster::{encode_read, Format, Telegram}, elster_tx::{Decision, TxControl}};
use crate::{config::ElsterTxConfig, tecalor::Tecalor};

#[derive(Debug)]
struct Pending { slot: usize, request: Telegram, deadline: Instant, ack: bool, answer: Option<u16> }
#[derive(Debug, Default)]
pub struct Poller {
    pub enabled: bool,
    pending: Option<Pending>,
    due: Vec<Option<Instant>>,
    cursor: usize,
    sent: u64,
    ok: u64,
    unsupported: u64,
    timeouts: u64,
    busy: u64,
}
impl Poller {
    pub fn pending(&self) -> bool { self.pending.is_some() }
    pub fn stop(&mut self) { self.enabled = false; }
    pub fn disconnect(&mut self) { self.pending = None; self.enabled = false; }
    pub fn status(&self) -> String {
        format!("<Poll: enabled={} pending={} sent={} ok={} unsupported={} timeout={} busy={}> ", self.enabled,self.pending(),self.sent,self.ok,self.unsupported,self.timeouts,self.busy)
    }
    pub fn receive(&mut self, line: &str) {
        if let Some(p) = self.pending.as_mut() {
            if Instant::now() >= p.deadline { return; }
            if line.strip_prefix("$txok,").and_then(|s|u16::from_str_radix(s,16).ok()) == Some(p.request.sender) { p.ack=true; }
            if let Some(t)=crate::elster_table::decode_line(line) {
                if t.is_answer_to(&p.request) { p.answer=t.value; }
            }
        }
    }
    pub fn tick(&mut self, now: Instant, t: &mut Tecalor, control: &mut TxControl, ms: u64, cfg: ElsterTxConfig, source: u16, allow: bool) -> Result<Option<String>, String> {
        if let Some(p)=self.pending.as_ref() {
            if !p.ack && now>=p.deadline { self.disconnect(); return Err("Poll stopped: TX confirmation timeout".into()); }
            if p.ack && (p.answer.is_some() || now>=p.deadline) {
                let p=self.pending.take().unwrap();
                match p.answer {
                    Some(raw) => { if raw==0x8000 { self.unsupported+=1; } else { self.ok+=1; } t.poll_value(p.slot,raw); }
                    None => self.timeouts+=1,
                }
            } else { return Ok(None); }
        }
        if !self.enabled || !allow { control.cancel_wait(); return Ok(None); }
        let n=t.parameter_count();
        self.due.resize(n,None);
        let candidate=(0..n).map(|i|(self.cursor+i)%n).find_map(|i| {
            let (receiver,index,interval)=t.poll_spec(i)?;
            if self.due[i].is_some_and(|d|now<d) {return None;}
            Some((i,receiver,index,interval))
        });
        let Some((i,receiver,index,interval))=candidate else {control.cancel_wait();return Ok(None);};
        if receiver==source { self.stop(); return Err("Poll stopped: receiver equals own CAN ID".into()); }
        match control.decision(ms,cfg.min_interval_ms,cfg.busload_window_ms,cfg.bitrate,cfg.busload_limit_percent,cfg.max_busload_wait_ms) {
            Decision::Interval | Decision::Busy => return Ok(None),
            Decision::BusyLimit => { self.busy+=1; self.due[i]=Some(now+Duration::from_secs(interval)); self.cursor=(i+1)%n; control.cancel_wait(); return Err("Poll: skipped due to bus load".into()); }
            Decision::Ready => {}
        }
        let f=encode_read(source,receiver,index,Format::Long).ok_or("Invalid poll request")?;
        let request=Telegram::decode(source,f.data()).ok_or("Invalid poll telegram")?;
        let data=f.data().iter().map(|b|format!("{b:02x}")).collect::<Vec<_>>().join("");
        self.due[i]=Some(now+Duration::from_secs(interval)); self.cursor=(i+1)%n;
        self.pending=Some(Pending{slot:i,request,deadline:now+Duration::from_millis(cfg.response_timeout_ms),ack:false,answer:None});
        self.sent+=1; control.sent(ms);
        Ok(Some(format!("$fts,{source:x},7,{data}\n")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disabled_and_matching_response() {
        let mut t=Tecalor::from_toml("[[parameter]]\nname='test'\nreceiver=384\nindex=3\npoll_interval=300\npoll_enabled=true\n").unwrap();
        let mut p=Poller::default();
        let mut c=TxControl::default();
        let now=Instant::now();
        let cfg=ElsterTxConfig::default();
        assert!(p.tick(now,&mut t,&mut c,0,cfg,0x680,true).unwrap().is_none());
        p.enabled=true;
        assert!(p.tick(now,&mut t,&mut c,0,cfg,0x680,false).unwrap().is_none());
        assert_eq!(p.tick(now,&mut t,&mut c,0,cfg,0x680,true).unwrap().as_deref(),Some("$fts,680,7,3100fa00030000\n"));
        p.receive("$rf,301,7,d200fa00030100");
        assert!(p.pending.as_ref().unwrap().answer.is_none());
        p.receive("$rf,180,7,d200fa00030100");
        p.receive("$txok,680");
        assert!(p.tick(now,&mut t,&mut c,1,cfg,0x680,true).unwrap().is_none());
        assert_eq!(p.ok,1);
        assert!(!p.pending());
    }
}
