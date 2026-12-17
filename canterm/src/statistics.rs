//! Passive statistics, using source timestamps rather than replay wall time.
use std::{collections::BTreeMap, io::{self, Write}, path::Path};
use ratatui::{Frame, crossterm::event::KeyCode, layout::{Constraint, Layout}, widgets::{Block, Paragraph, Row, Table}};
use crate::elster_table::{decode_line, ElsterTable};
use corelib::elster::device_name;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Key { sender: u16, receiver: Option<u16>, broadcast: bool, index: u16, command: u8 }
#[derive(Debug)]
struct Entry { count: u64, first: f64, last: f64, intervals: u64, sum: f64, min_gap: f64, max_gap: f64, raw: Option<u16>, values: BTreeMap<u16,u64> }
impl Entry {
    fn new(t: f64) -> Self { Self { count:0, first:t,last:t,intervals:0,sum:0.,min_gap:f64::INFINITY,max_gap:0.,raw:None,values:BTreeMap::new() } }
    fn add(&mut self,t:f64,v:Option<u16>) {
        if self.count > 0 && t >= self.last { let d=t-self.last; self.intervals+=1; self.sum+=d; self.min_gap=self.min_gap.min(d); self.max_gap=self.max_gap.max(d); }
        self.count+=1; self.last=t; self.raw=v;
        if let Some(v)=v { *self.values.entry(v).or_default()+=1; }
    }
    fn gaps(&self)->[String;3] { if self.intervals==0 { return Default::default(); } [format!("{:.3}",self.min_gap),format!("{:.3}",self.sum/self.intervals as f64),format!("{:.3}",self.max_gap)] }
}
#[derive(Debug,Default)]
pub struct Statistics { entries:BTreeMap<Key,Entry>, pub open:bool, offset:usize, page:usize, sort:u8 }
fn hex(v:Option<u16>)->String { v.map(|v|format!("{v:04X}")).unwrap_or_default() }
fn csv(s:&str)->String { format!("\"{}\"",s.replace('"',"\"\"")) }
impl Statistics {
    pub fn clear(&mut self) { self.entries.clear(); self.offset=0; }
    pub fn observe(&mut self,line:&str,t:f64) {
        if !t.is_finite() || t<0. { return; }
        if let Some(f)=decode_line(line) {
            let key=Key {sender:f.sender,receiver:f.receiver.or(f.broadcast),broadcast:f.broadcast.is_some(),index:f.index,command:f.command.code()};
            self.entries.entry(key).or_insert_with(||Entry::new(t)).add(t,f.value);
        }
    }
    fn ordered(&self)->Vec<(&Key,&Entry)> { let mut rows:Vec<_>=self.entries.iter().collect(); match self.sort {1=>rows.sort_by_key(|(_,e)|std::cmp::Reverse(e.count)),2=>rows.sort_by(|(_,a),(_,b)|b.max_gap.total_cmp(&a.max_gap)),_=>{}} rows }
    pub fn key(&mut self,key:KeyCode) { match key {KeyCode::Esc=>self.open=false,KeyCode::Up=>self.offset=self.offset.saturating_sub(1),KeyCode::Down=>self.offset=self.offset.saturating_add(1),KeyCode::PageUp=>self.offset=self.offset.saturating_sub(self.page.max(1)),KeyCode::PageDown=>self.offset=self.offset.saturating_add(self.page.max(1)),KeyCode::Home=>self.offset=0,KeyCode::End=>self.offset=usize::MAX,KeyCode::Char('s')=>{self.sort=(self.sort+1)%3;self.offset=0;},_=>{}} }
    pub fn render(&mut self,frame:&mut Frame,table:&ElsterTable) {
        let areas=Layout::vertical([Constraint::Fill(1),Constraint::Length(1)]).split(frame.area());
        self.page=areas[0].height.saturating_sub(3) as usize;
        self.offset=self.offset.min(self.entries.len().saturating_sub(self.page.max(1)));
        let rows=self.ordered();
        let visible=rows.iter().skip(self.offset).take(self.page).map(|(k,e)| {
            let name=table.describe_value(k.index,None).0;
            let dest=if k.broadcast {"BC"} else {k.receiver.map(|v|device_name(v,table.own_can_id)).unwrap_or("???")};
            let [min,avg,max]=e.gaps();
            Row::new(vec![format!("{}>{dest} {:03X}>{}",device_name(k.sender,table.own_can_id),k.sender,k.receiver.map(|v|format!("{v:03X}")).unwrap_or_default()),format!("c{:X} {:04X}",k.command,k.index),name,e.count.to_string(),min,avg,max,hex(e.raw),format!("{}..{}",hex(e.values.keys().next().copied()),hex(e.values.keys().next_back().copied())),e.values.len().to_string()])
        });
        let widths=[Constraint::Length(19),Constraint::Length(8),Constraint::Fill(1),Constraint::Length(7),Constraint::Length(8),Constraint::Length(8),Constraint::Length(8),Constraint::Length(5),Constraint::Length(10),Constraint::Length(6)];
        frame.render_widget(Table::new(visible,widths).header(Row::new(["Address","Type/Idx","Name","Count","Min s","Avg s","Max s","Last","Raw range","Unique"])).block(Block::bordered().title(" Elster statistics ")),areas[0]);
        frame.render_widget(Paragraph::new(format!("F9/Esc close | arrows/PgUp/PgDn/Home/End | s sort: {} | {} groups",["address","count","max gap"][self.sort as usize],rows.len())),areas[1]);
    }
    pub fn save(&self,path:&Path,table:&ElsterTable)->io::Result<()> {
        let mut f=std::io::BufWriter::new(std::fs::OpenOptions::new().write(true).create_new(true).open(path)?);
        writeln!(f,"sender,receiver,broadcast,command,index,name,count,first_unix,last_unix,interval_count,min_s,avg_s,max_s,last_raw,min_raw,max_raw,raw_frequencies")?;
        for (k,e) in &self.entries { let [min,avg,max]=e.gaps(); let freq=e.values.iter().map(|(v,n)|format!("{v:04X}:{n}")).collect::<Vec<_>>().join(";");
            writeln!(f,"{:03X},{},{},{:X},{:04X},{},{},{:.3},{:.3},{},{},{},{},{},{},{},{}",k.sender,k.receiver.map(|v|format!("{v:03X}")).unwrap_or_default(),k.broadcast,k.command,k.index,csv(&table.describe_value(k.index,None).0),e.count,e.first,e.last,e.intervals,min,avg,max,hex(e.raw),hex(e.values.keys().next().copied()),hex(e.values.keys().next_back().copied()),csv(&freq))?;
        } f.flush()
    }
}
#[cfg(test)] mod tests { use super::*;
    #[test] fn groups_and_intervals() { let mut s=Statistics::default(); for (t,line) in [(100.,"$rf,180,7,60791601050000"),(102.,"$rf,180,7,60791601060000"),(106.,"$rf,180,7,60791601050000"),(107.,"$rf,180,7,61011600000000")] {s.observe(line,t);} let e=s.entries.values().find(|e|e.count==3).unwrap(); assert_eq!(e.gaps(),["2.000","3.000","4.000"]); assert_eq!(e.values[&261],2); assert_eq!(s.entries.len(),2); s.clear(); assert!(s.entries.is_empty()); }
    #[test] fn backwards_time_and_invalid() { let mut s=Statistics::default(); s.observe("$rf,180,7,60791601050000",10.); s.observe("$rf,180,7,60791601050000",9.); s.observe("bad",11.); let e=s.entries.values().next().unwrap(); assert_eq!(e.count,2); assert_eq!(e.intervals,0); }
}
