use corelib::elster::{encode_read, Format, Telegram};
use crate::elster_table::ElsterTable;
use std::{collections::VecDeque, fs::File, io::Write, time::{Duration, Instant}};
const SOURCE: u16 = 0x680;
const GAP: Duration = Duration::from_millis(250);
const TIMEOUT: Duration = Duration::from_secs(2);
#[derive(Debug)]
struct Pending { request: Telegram, deadline: Instant, ack: bool, answer: Option<u16> }
#[derive(Debug)]
pub struct Scanner { target: u16, indices: VecDeque<u16>, pending: Option<Pending>, next: Instant, pub paused: bool, file: File, pub path: String, done: usize, total: usize }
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
fn csv(s: &str) -> String { format!("\"{}\"",s.replace('"',"\"\"")) }
impl Scanner {
    pub fn start(spec: &str, table: &ElsterTable) -> Result<Self,String> {
        let (target,indices)=plan(spec,table)?;
        let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e|e.to_string())?.as_millis();
        let path=format!("scan-{target:03x}-{stamp}.csv");
        let mut file=File::options().write(true).create_new(true).open(&path).map_err(|e|e.to_string())?;
        writeln!(file,"target,index,status,raw,name,value").map_err(|e|e.to_string())?;
        let total=indices.len();
        Ok(Self{target,indices,pending:None,next:Instant::now(),paused:false,file,path,done:0,total})
    }
    pub fn receive(&mut self,line:&str) {
        if let Some(p)=self.pending.as_mut() {
            if line.strip_prefix("$txok,").and_then(|s|hex(s).ok())==Some(SOURCE) { p.ack=true; }
            if let Some(t)=crate::elster_table::decode_line(line) {
                if t.is_answer_to(&p.request) && t.command==2 && p.answer.is_none() { p.answer=t.value; }
            }
        }
    }
    pub fn finished(&self)->bool { self.indices.is_empty() && self.pending.is_none() }
    pub fn progress(&self)->String { format!("{}/{}",self.done,self.total) }
    pub fn tick(&mut self, now:Instant, table:&ElsterTable)->Result<Option<String>,String> {
        if let Some(p)=self.pending.as_ref() {
            if now>=p.deadline && !p.ack { return Err("TX confirmation timeout".into()); }
            if p.ack && (p.answer.is_some() || now>=p.deadline) {
                let p=self.pending.take().unwrap();
                let status=match p.answer {Some(0x8000)=>"unsupported",Some(_)=>"ok",None=>"timeout"};
                let (name,value)=table.describe_value(p.request.index,p.answer);
                let raw=p.answer.map(|v|format!("{v:04X}")).unwrap_or_default();
                writeln!(self.file,"{:03X},{:04X},{status},{raw},{},{}",self.target,p.request.index,csv(&name),csv(&value)).and_then(|_|self.file.flush()).map_err(|e|e.to_string())?;
                self.done+=1; self.next=now+GAP;
            }
        }
        if self.paused || self.pending.is_some() || now<self.next {return Ok(None);}
        let Some(index)=self.indices.pop_front() else {return Ok(None);};
        let f=encode_read(SOURCE,self.target,index,Format::Long).ok_or("Cannot encode read")?;
        let request=Telegram::decode(SOURCE,f.data()).ok_or("Cannot decode request")?;
        let data=f.data().iter().map(|b|format!("{b:02x}")).collect::<Vec<_>>().join("");
        self.pending=Some(Pending{request,deadline:now+TIMEOUT,ack:false,answer:None});
        Ok(Some(format!("$fts,{SOURCE:x},7,{data}\n")))
    }
}
#[cfg(test)]
mod tests {
 use super::*;
 #[test] fn ranges(){let t=ElsterTable::default(); let (_,v)=plan("301,00f9,00fb",&t).unwrap(); assert_eq!(v.into_iter().collect::<Vec<_>>(),vec![249,251]); assert!(plan("680",&t).is_err());}
 #[test] fn matching(){let q=encode_read(SOURCE,0x301,5,Format::Long).unwrap();let request=Telegram::decode(SOURCE,q.data()).unwrap();let a=crate::elster_table::decode_line("$rf,301,7,d200fa000500d2").unwrap();assert!(a.is_answer_to(&request));assert!(!crate::elster_table::decode_line("$rf,601,7,d200fa000500d2").unwrap().is_answer_to(&request));}
}
