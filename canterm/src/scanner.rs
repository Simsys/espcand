use corelib::elster::{encode_read, Format, Telegram};
use crate::elster_table::ElsterTable;
use std::{collections::VecDeque, fs::File, io::Write, time::{Duration, Instant}};

use corelib::elster_tx::TxControl;
use crate::config::ElsterTxConfig;
const MAX_RETRIES: u8 = 2;
const TX_ERROR_BACKOFF_MS: u64 = 100;
#[derive(Debug)]
struct Pending { request: Telegram, deadline: Instant, ack: bool, answer: Option<u16>, tx_error: Option<&'static str> }
#[derive(Debug)]
pub struct Scanner { source: u16, jobs: VecDeque<(u16,u16)>, discovery: bool, messages: Vec<String>, pending: Option<Pending>, attempt: u8, retry_at: Option<Instant>, pub paused: bool, file: File, pub path: String, done: usize, total: usize }
fn hex(s: &str) -> Result<u16,String> { u16::from_str_radix(s,16).map_err(|_| format!("Invalid hex: {s}")) }
fn plan(spec: &str, table: &ElsterTable) -> Result<(u16,VecDeque<u16>),String> {
    let fields: Vec<_> = spec.split(',').collect();
    let target = hex(fields[0])?;
    if !matches!(target,0x180|0x301|0x601) { return Err("Target must be 180, 301 or 601".into()); }
    let mut indices: Vec<u16> = match fields.as_slice() {
        [_] => (0..=0x200).collect(),
        [_,"table"] => table.indices(),
        [_,a,b] => { let (a,b)=(hex(a)?,hex(b)?); if a>b {return Err("Reversed range".into());} (a..=b).collect() },
        _ => return Err("scan,<target>[,table|,<first>,<last>]".into()),
    };
    indices.retain(|i| *i != 0xfa); indices.sort_unstable(); indices.dedup();
    if indices.is_empty() { return Err("Empty scan".into()); }
    Ok((target,indices.into()))
}
fn discovery_plan(spec:&str,source:u16)->Result<VecDeque<(u16,u16)>,String> {
    use corelib::elster::valid_unicast;
    if !valid_unicast(source) {return Err("Invalid source CAN ID".into());}
    let targets:Vec<u16>=match spec {
        "" => (0..16).flat_map(|group| (0..16).map(move |member| group*0x80+member)).collect(),
        "full" => (0..=0x7ff).collect(),
        s => {let id=hex(s)?; if !valid_unicast(id)||id==source {return Err("Invalid or conflicting target CAN ID".into());} vec![id]},
    };
    Ok(targets.into_iter().filter(|&id|valid_unicast(id)&&id!=source).map(|id|(id,0x000b)).collect())
}
fn csv(s: &str) -> String { format!("\"{}\"",s.replace('"',"\"\"")) }
/// Local commands shared by the terminal and script runner.
#[derive(Debug, PartialEq, Eq)]
pub enum ScanCommand {
    Scan(String),
    Discover(String),
}

impl ScanCommand {
    pub fn parse(line: &str) -> Option<Self> {
        if line == "scan" {
            Some(Self::Scan(String::new()))
        } else if let Some(spec) = line.strip_prefix("scan,") {
            Some(Self::Scan(spec.to_owned()))
        } else if line == "discover" {
            Some(Self::Discover(String::new()))
        } else {
            line.strip_prefix("discover,").map(|spec| Self::Discover(spec.to_owned()))
        }
    }

    pub fn start(self, table: &ElsterTable, source: u16) -> Result<Scanner, String> {
        match self {
            Self::Scan(spec) => Scanner::start(&spec, table, source),
            Self::Discover(spec) => Scanner::discover(&spec, source),
        }
    }
}

impl Scanner {
    pub fn start(spec: &str, table: &ElsterTable, source: u16) -> Result<Self,String> {
        let (target,indices)=plan(spec,table)?;
        if !corelib::elster::valid_unicast(source) || source == target { return Err("Invalid or conflicting source CAN ID".into()); }
        let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e|e.to_string())?.as_millis();
        let path=format!("scan-{target:03x}-{stamp}.csv");
        let mut file=File::options().write(true).create_new(true).open(&path).map_err(|e|e.to_string())?;
        writeln!(file,"target,index,status,raw,name,value").map_err(|e|e.to_string())?;
        let jobs=indices.into_iter().map(|index|(target,index)).collect();
        Ok(Self::new(source,jobs,false,file,path))
    }
    fn new(source:u16,jobs:VecDeque<(u16,u16)>,discovery:bool,file:File,path:String)->Self {
        let total=jobs.len();
        Self{source,jobs,discovery,messages:Vec::new(),pending:None,attempt:0,retry_at:None,paused:false,file,path,done:0,total}
    }
    pub fn label(&self)->&'static str { if self.discovery { "Discovery" } else { "Scan" } }
    pub fn take_messages(&mut self)->Vec<String> { std::mem::take(&mut self.messages) }
    pub fn discover(spec:&str,source:u16)->Result<Self,String> {
        let jobs=discovery_plan(spec,source)?;
        let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e|e.to_string())?.as_millis();
        let path=format!("discover-{stamp}.csv");
        let mut file=File::options().write(true).create_new(true).open(&path).map_err(|e|e.to_string())?;
        writeln!(file,"target,index,status,raw,name,value").map_err(|e|e.to_string())?;
        Ok(Self::new(source,jobs,true,file,path))
    }
    /// Return true only for retryable TX errors belonging to this scan.
    /// The main loop continues to abort on bus-off, invalid commands, and
    /// errors outside this read-only operation.
    pub fn receive(&mut self,line:&str) -> bool {
        if let Some(p)=self.pending.as_mut() {
            if let Some((id,reason))=line.strip_prefix("$txerr,").and_then(|s|s.split_once(',')) {
                if hex(id).ok()==Some(self.source) {
                    let reason=match reason {
                        "timeout"=>"timeout", "aborted"=>"aborted",
                        "mqtt_poll_pending"=>"mqtt_poll_pending",
                        "overrun"=>"overrun", "bit"=>"bit", "stuff"=>"stuff",
                        "crc"=>"crc", "form"=>"form", "ack"=>"ack", "other"=>"other",
                        _=>return false,
                    };
                    p.tx_error=Some(reason);
                    return true;
                }
            }
            if line.strip_prefix("$txok,").and_then(|s|hex(s).ok())==Some(self.source) { p.ack=true; }
            if let Some(t)=crate::elster_table::decode_line(line) {
                if t.is_answer_to(&p.request) && p.answer.is_none() { p.answer=t.value; }
            }
        }
        false
    }
    fn retry(&mut self, now:Instant, p:Pending, reason:&str, backoff_ms:u64) {
        self.attempt+=1;
        let target=p.request.receiver.unwrap();
        self.jobs.push_front((target,p.request.index));
        self.retry_at=Some(now+Duration::from_millis(backoff_ms));
        let label=self.label();
        self.messages.push(format!("<{label} {target:03X}/{:04X}: {reason}; retry {}/{}>",
            p.request.index,self.attempt,MAX_RETRIES));
    }
    pub fn finished(&self)->bool { self.jobs.is_empty() && self.pending.is_none() }
    pub fn progress(&self)->String { format!("{}/{}",self.done,self.total) }
    pub fn tick(&mut self, now:Instant, table:&ElsterTable, control:&mut TxControl, ms:u64, cfg:ElsterTxConfig)->Result<Option<String>,String> {
        if let Some(p)=self.pending.as_ref() {
            let tx_failure=p.tx_error.or_else(||(now>=p.deadline && !p.ack).then_some("TX confirmation timeout"));
            if let Some(reason)=tx_failure {
                let p=self.pending.take().unwrap();
                if self.attempt >= MAX_RETRIES {
                    return Err(format!("{reason} at {:03X}/{:04X} after {} attempts",
                        p.request.receiver.unwrap(),p.request.index,self.attempt+1));
                }
                // Retry the identical read only, never advance to another
                // index while its transmission result is uncertain.
                let backoff=if reason=="mqtt_poll_pending" {cfg.response_timeout_ms.max(2000)}
                    else if p.tx_error.is_some() {TX_ERROR_BACKOFF_MS} else {0};
                self.retry(now,p,reason,backoff);
            } else if p.ack && (p.answer.is_some() || now>=p.deadline) {
                let p=self.pending.take().unwrap();
                if p.answer.is_none() && self.attempt < cfg.retries.min(MAX_RETRIES) {
                    self.retry(now,p,"response timeout",0);
                } else {
                    self.attempt=0;
                    let status=match p.answer {Some(0x8000)=>"unsupported",Some(_)=>"ok",None=>"timeout"};
                    let (name,value)=table.describe_value(p.request.index,p.answer);
                    let raw=p.answer.map(|v|format!("{v:04X}")).unwrap_or_default();
                    writeln!(self.file,"{:03X},{:04X},{status},{raw},{},{}",p.request.receiver.unwrap(),p.request.index,csv(&name),csv(&value)).and_then(|_|self.file.flush()).map_err(|e|e.to_string())?;
                    if self.discovery {
                        let target=p.request.receiver.unwrap();
                        if let Some(raw)=p.answer {
                            if p.request.index==0x000b {
                                self.messages.push(format!("<Discovery {target:03X}: device ID {raw:04X} ({status})>"));
                                self.jobs.push_front((target,0x019a));
                                self.jobs.push_front((target,0x0199));
                                self.total+=2;
                            } else {
                                self.messages.push(format!("<Discovery {target:03X}: {name} {value} [{raw:04X}]>"));
                            }
                        }
                    }
                    self.done+=1;
                }
            }
        }
        // A scan/discovery has exactly one outstanding request. CAN
        // arbitration handles bus access; don't impose artificial pacing.
        control.cancel_wait();
        if self.paused || self.pending.is_some() || self.jobs.is_empty() || self.retry_at.is_some_and(|at|now<at) {return Ok(None);}
        self.retry_at=None;
        let Some((target,index))=self.jobs.pop_front() else {return Ok(None);};
        let f=encode_read(self.source,target,index,Format::Long).ok_or("Cannot encode read")?;
        let request=Telegram::decode(self.source,f.data()).ok_or("Cannot decode request")?;
        let data=f.data().iter().map(|b|format!("{b:02x}")).collect::<Vec<_>>().join("");
        self.pending=Some(Pending{request,deadline:now+Duration::from_millis(cfg.response_timeout_ms),ack:false,answer:None,tx_error:None});
        control.sent(ms);
        Ok(Some(format!("$fts,{:x},7,{data}\n",self.source)))
    }
}
#[cfg(test)]
mod tests {
 use super::*;
 #[test]
 fn scripted_scan_waits_for_last_response() {
    let path = std::env::temp_dir().join(format!(
        "canterm-script-test-{}-{}.csv", std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    let file = File::options().write(true).create_new(true).open(&path).unwrap();
    let mut scan = Scanner::new(0x680, VecDeque::from([(0x180, 0x0287)]), false, file, path.to_string_lossy().into_owned());
    let mut script = crate::script::Script::parse("scan,180,0287,0287\nmark,done").unwrap();
    let now = script.until;
    script.steps.pop_front();
    let table = ElsterTable::default();
    let mut tx = TxControl::default();
    let cfg = ElsterTxConfig::default();
    assert_eq!(scan.tick(now, &table, &mut tx, 0, cfg).unwrap().as_deref(), Some("$fts,680,7,3100fa02870000\n"));
    scan.receive("$txok,680");
    assert!(scan.tick(now, &table, &mut tx, 1, cfg).unwrap().is_none());
    assert!(!script.ready(now, !scan.finished()));
    scan.receive("$rf,180,7,d200fa02870100");
    assert!(scan.tick(now, &table, &mut tx, 2, cfg).unwrap().is_none());
    assert!(scan.finished());
    assert!(script.ready(now, !scan.finished()));
    drop(scan);
    let csv = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(csv.starts_with("180,0287,ok,0100,"));
 }
 fn test_scan(jobs:VecDeque<(u16,u16)>, discovery:bool)->(Scanner,std::path::PathBuf) {
    let path=std::env::temp_dir().join(format!(
        "canterm-fast-scan-{}-{}-{discovery}.csv",std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    let file=File::options().write(true).create_new(true).open(&path).unwrap();
    (Scanner::new(0x680,jobs,discovery,file,path.to_string_lossy().into_owned()),path)
 }
 #[test]
 fn scan_next_request_immediately_after_ack_and_response() {
    let (mut scan,path)=test_scan(VecDeque::from([(0x180,0x0287),(0x180,0x0288)]),false);
    let now=Instant::now();
    let mut tx=TxControl::default();
    let table=ElsterTable::default();
    let cfg=ElsterTxConfig::default();
    // Even a full load estimate and a recent previous transmission cannot
    // prevent the scan's next request once its protocol prerequisites are met.
    tx.sent(0);
    for _ in 0..50 {tx.observe(1,7,false);}
    assert_eq!(scan.tick(now,&table,&mut tx,1,cfg).unwrap().as_deref(),Some("$fts,680,7,3100fa02870000\n"));
    scan.receive("$rf,180,7,d200fa02870100");
    assert!(scan.tick(now,&table,&mut tx,2,cfg).unwrap().is_none());
    scan.receive("$txok,680");
    assert_eq!(scan.tick(now,&table,&mut tx,3,cfg).unwrap().as_deref(),Some("$fts,680,7,3100fa02880000\n"));
    scan.receive("$txok,680");
    // No answer: still wait for the configured response timeout.
    assert!(scan.tick(now+Duration::from_millis(1999),&table,&mut tx,2002,cfg).unwrap().is_none());
    assert!(!scan.finished());
    assert!(scan.tick(now+Duration::from_millis(2000),&table,&mut tx,2003,cfg).unwrap().is_none());
    assert!(scan.finished());
    drop(scan);
    let rows=std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert!(rows.contains("180,0287,ok,0100,"));
    assert!(rows.contains("180,0288,timeout,"));
 }
 #[test]
 fn discovery_reads_software_without_pacing() {
    let (mut scan,path)=test_scan(VecDeque::from([(0x301,0x000b)]),true);
    let now=Instant::now();
    let mut tx=TxControl::default();
    let table=ElsterTable::default();
    let cfg=ElsterTxConfig::default();
    assert_eq!(scan.tick(now,&table,&mut tx,0,cfg).unwrap().as_deref(),Some("$fts,680,7,6101fa000b0000\n"));
    scan.receive("$txok,680");
    assert!(scan.tick(now,&table,&mut tx,1,cfg).unwrap().is_none());
    scan.receive("$rf,301,7,d200fa000bc300");
    assert_eq!(scan.tick(now,&table,&mut tx,2,cfg).unwrap().as_deref(),Some("$fts,680,7,6101fa01990000\n"));
    scan.receive("$txok,680"); scan.receive("$rf,301,7,d200fa019900c3");
    assert_eq!(scan.tick(now,&table,&mut tx,3,cfg).unwrap().as_deref(),Some("$fts,680,7,6101fa019a0000\n"));
    scan.receive("$rf,301,7,d200fa019a0000"); scan.receive("$txok,680");
    assert!(scan.tick(now,&table,&mut tx,4,cfg).unwrap().is_none());
    assert!(scan.finished());
    assert_eq!(scan.progress(),"3/3");
    drop(scan);
    std::fs::remove_file(path).unwrap();
 }
 #[test]
 fn tx_confirmation_timeout_retries_same_index_twice_then_aborts() {
    let (mut scan,path)=test_scan(VecDeque::from([(0x301,0x00b0),(0x301,0x00b1)]),false);
    let now=Instant::now();
    let mut tx=TxControl::default();
    let table=ElsterTable::default();
    let cfg=ElsterTxConfig::default();
    let cmd="$fts,680,7,6101fa00b00000\n";
    for ms in [0,2000,4000] {
        assert_eq!(scan.tick(now+Duration::from_millis(ms),&table,&mut tx,ms,cfg).unwrap().as_deref(),Some(cmd));
        assert_eq!(scan.progress(),"0/2");
    }
    let err=scan.tick(now+Duration::from_millis(6000),&table,&mut tx,6000,cfg).unwrap_err();
    assert!(err.contains("TX confirmation timeout at 301/00B0 after 3 attempts"));
    assert_eq!(scan.take_messages().len(),2);
    drop(scan);
    assert!(std::fs::read_to_string(&path).unwrap().is_empty());
    std::fs::remove_file(path).unwrap();
 }
 #[test]
 fn retry_success_advances_and_resets_budget() {
    let (mut scan,path)=test_scan(VecDeque::from([(0x301,0x00b0),(0x301,0x00b1)]),false);
    let now=Instant::now();
    let mut tx=TxControl::default();
    let table=ElsterTable::default();
    let cfg=ElsterTxConfig::default();
    let cmd="$fts,680,7,6101fa00b00000\n";
    assert_eq!(scan.tick(now,&table,&mut tx,0,cfg).unwrap().as_deref(),Some(cmd));
    assert!(!scan.receive("$txerr,301,timeout"));
    assert!(!scan.receive("$txerr,680,busoff"));
    assert!(scan.receive("$txerr,680,aborted"));
    assert!(scan.tick(now,&table,&mut tx,0,cfg).unwrap().is_none());
    assert!(scan.tick(now+Duration::from_millis(99),&table,&mut tx,99,cfg).unwrap().is_none());
    assert_eq!(scan.tick(now+Duration::from_millis(100),&table,&mut tx,100,cfg).unwrap().as_deref(),Some(cmd));
    scan.receive("$rf,301,7,d200fa00b00100"); scan.receive("$txok,680");
    assert_eq!(scan.tick(now+Duration::from_millis(110),&table,&mut tx,110,cfg).unwrap().as_deref(),Some("$fts,680,7,6101fa00b10000\n"));
    assert_eq!(scan.progress(),"1/2");
    assert_eq!(scan.attempt,0);
    // A missing parameter answer (with TX confirmation) still times out
    // without automatic retries by default.
    scan.receive("$txok,680");
    assert!(scan.tick(now+Duration::from_millis(2110),&table,&mut tx,2110,cfg).unwrap().is_none());
    assert!(scan.finished());
    drop(scan);
    let csv=std::fs::read_to_string(&path).unwrap();
    assert_eq!(csv.lines().count(),2);
    assert!(csv.contains("301,00B0,ok,0100,"));
    assert!(csv.contains("301,00B1,timeout,"));
    std::fs::remove_file(path).unwrap();
 }
 #[test] fn discovery_ranges(){
    let jobs=discovery_plan("",0x680).unwrap(); assert_eq!(jobs.len(),255); assert!(jobs.contains(&(0x301,0xb))); assert!(!jobs.contains(&(0x680,0xb)));
    let full=discovery_plan("full",0x680).unwrap(); assert_eq!(full.len(),2031); assert!(!full.contains(&(0x379,0xb)));
    assert_eq!(discovery_plan("180",0x680).unwrap().pop_front(),Some((0x180,0xb))); assert!(discovery_plan("680",0x680).is_err());
 }
 #[test] fn ranges(){let t=ElsterTable::default(); let (_,v)=plan("301,00f9,00fb",&t).unwrap(); assert_eq!(v.into_iter().collect::<Vec<_>>(),vec![249,251]); assert!(plan("680",&t).is_err());}
 #[test] fn matching(){let q=encode_read(0x680,0x301,5,Format::Long).unwrap();let request=Telegram::decode(0x680,q.data()).unwrap();let a=crate::elster_table::decode_line("$rf,301,7,d200fa000500d2").unwrap();assert!(a.is_answer_to(&request));assert!(!crate::elster_table::decode_line("$rf,601,7,d200fa000500d2").unwrap().is_answer_to(&request));}
}
