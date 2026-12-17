use corelib::elster::{encode_read, Format, Telegram};
use crate::elster_table::ElsterTable;
use std::{collections::VecDeque, fs::File, io::Write, time::{Duration, Instant}};

use corelib::elster_tx::{TxControl, Decision};
use crate::config::ElsterTxConfig;
#[derive(Debug)]
struct Pending { request: Telegram, deadline: Instant, ack: bool, answer: Option<u16> }
#[derive(Debug)]
pub struct Scanner { source: u16, jobs: VecDeque<(u16,u16)>, discovery: bool, messages: Vec<String>, pending: Option<Pending>, attempt: u8, busy_reported: bool, pub paused: bool, file: File, pub path: String, done: usize, total: usize }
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
        Self{source,jobs,discovery,messages:Vec::new(),pending:None,attempt:0,busy_reported:false,paused:false,file,path,done:0,total}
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
    pub fn receive(&mut self,line:&str) {
        if let Some(p)=self.pending.as_mut() {
            if line.strip_prefix("$txok,").and_then(|s|hex(s).ok())==Some(self.source) { p.ack=true; }
            if let Some(t)=crate::elster_table::decode_line(line) {
                if t.is_answer_to(&p.request) && p.answer.is_none() { p.answer=t.value; }
            }
        }
    }
    pub fn finished(&self)->bool { self.jobs.is_empty() && self.pending.is_none() }
    pub fn progress(&self)->String { format!("{}/{}",self.done,self.total) }
    pub fn tick(&mut self, now:Instant, table:&ElsterTable, control:&mut TxControl, ms:u64, cfg:ElsterTxConfig)->Result<Option<String>,String> {
        if let Some(p)=self.pending.as_ref() {
            if now>=p.deadline && !p.ack { return Err("TX confirmation timeout".into()); }
            if p.ack && (p.answer.is_some() || now>=p.deadline) {
                let p=self.pending.take().unwrap();
                if p.answer.is_none() && self.attempt < cfg.retries {
                    self.attempt+=1;
                    self.jobs.push_front((p.request.receiver.unwrap(),p.request.index));
                    return Ok(None);
                }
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
        if self.paused || self.pending.is_some() || self.jobs.is_empty() {control.cancel_wait(); self.busy_reported=false; return Ok(None);}
        match control.decision(ms,cfg.min_interval_ms,cfg.busload_window_ms,cfg.bitrate,cfg.busload_limit_percent,cfg.max_busload_wait_ms) {
            Decision::Interval => return Ok(None),
            Decision::Busy => {if !self.busy_reported {self.messages.push("<Elster TX: waiting for bus load>".into()); self.busy_reported=true;} return Ok(None);},
            Decision::BusyLimit => return Err("Bus load wait limit exceeded".into()),
            Decision::Ready => {if self.busy_reported {self.messages.push("<Elster TX: bus available>".into()); self.busy_reported=false;}}
        }
        let Some((target,index))=self.jobs.pop_front() else {return Ok(None);};
        let f=encode_read(self.source,target,index,Format::Long).ok_or("Cannot encode read")?;
        let request=Telegram::decode(self.source,f.data()).ok_or("Cannot decode request")?;
        let data=f.data().iter().map(|b|format!("{b:02x}")).collect::<Vec<_>>().join("");
        self.pending=Some(Pending{request,deadline:now+Duration::from_millis(cfg.response_timeout_ms),ack:false,answer:None});
        control.sent(ms);
        Ok(Some(format!("$fts,{:x},7,{data}\n",self.source)))
    }
}
#[cfg(test)]
mod tests {
 use super::*;
 #[test] fn discovery_ranges(){
    let jobs=discovery_plan("",0x680).unwrap(); assert_eq!(jobs.len(),255); assert!(jobs.contains(&(0x301,0xb))); assert!(!jobs.contains(&(0x680,0xb)));
    let full=discovery_plan("full",0x680).unwrap(); assert_eq!(full.len(),2031); assert!(!full.contains(&(0x379,0xb)));
    assert_eq!(discovery_plan("180",0x680).unwrap().pop_front(),Some((0x180,0xb))); assert!(discovery_plan("680",0x680).is_err());
 }
 #[test] fn ranges(){let t=ElsterTable::default(); let (_,v)=plan("301,00f9,00fb",&t).unwrap(); assert_eq!(v.into_iter().collect::<Vec<_>>(),vec![249,251]); assert!(plan("680",&t).is_err());}
 #[test] fn matching(){let q=encode_read(0x680,0x301,5,Format::Long).unwrap();let request=Telegram::decode(0x680,q.data()).unwrap();let a=crate::elster_table::decode_line("$rf,301,7,d200fa000500d2").unwrap();assert!(a.is_answer_to(&request));assert!(!crate::elster_table::decode_line("$rf,601,7,d200fa000500d2").unwrap().is_answer_to(&request));}
}
