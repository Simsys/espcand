//! MQTT telemetry and exclusive direct write scheduling; clock in monotonic milliseconds, independent of IO.
use core::fmt::Write;
use heapless::{String, Vec};
use crate::{elster::{self, Encoded, Telegram, TelegramType}, mqtt_config::{DataPoint, Format, Line, Mode, Points, Source, MAX_POINTS}};

pub type Name = String<40>;
pub type Value = String<48>;
pub const RESPONSE_MS: u64 = 2000;
const WRITE_DEADLINE_MS: u64 = 20_000;
use crate::mqtt_write::{self,Job};
#[derive(Clone, Copy)]
enum Input {
    Passive { id: u16, prefix: [u8; 5], len: usize, offset: usize },
    Poll { receiver: u16, index: u16, period: u64 },
}
struct Entry {
    row: Line,
    input: Input,
    timeout: u64,
    raw: Option<u16>,
    seen: u64,
    due: u64,
}
#[derive(Clone, Copy)]
struct Pending { request: Telegram, until: u64, autonomous: bool }
pub struct Engine {
    entries: Vec<Entry, MAX_POINTS>,
    mode: Mode,
    own_id: u16,
    generation: u32,
    pending: Option<Pending>,
    cursor: usize,
    writer: Option<Job>,
    can_ready: bool,
    broker_ready: bool,
    result: Option<Line>,
    result_epoch: u32,
}
impl Default for Engine {
    fn default() -> Self {
        Self { entries: Vec::new(), mode: Mode::Analysis, own_id: 0x680,
            generation: 0, pending: None, cursor: 0, writer: None,
            can_ready: false, broker_ready: false, result: None, result_epoch: 0 }
    }
}
impl Engine {
    pub fn configure(&mut self, mode: Mode, own_id: u16, points: &Points) {
        if self.mode == mode && self.own_id == own_id && self.entries.len() == points.len()
            && self.entries.iter().zip(points).all(|(e,p)| &e.row == p) { return; }
        self.cancel_write("config_changed");
        self.mode = mode;
        self.own_id = own_id;
        self.generation = self.generation.wrapping_add(1);
        self.pending = None;
        self.cursor = 0;
        self.entries.clear();
        for row in points {
            let Ok(p) = DataPoint::parse(row) else { continue; };
            let input = match p.source {
                Source::Passive { id, prefix, offset } => {
                    let mut bytes = [0; 5];
                    for i in 0..prefix.len()/2 {
                        bytes[i] = u8::from_str_radix(&prefix[i*2..i*2+2],16).unwrap();
                    }
                    Input::Passive { id, prefix: bytes, len: prefix.len()/2, offset: offset as usize }
                }
                Source::Poll { receiver, index, interval } =>
                    Input::Poll { receiver, index, period: u64::from(interval)*1000 },
            };
            let _ = self.entries.push(Entry { row: row.clone(), input, timeout: u64::from(p.timeout)*1000,
                raw: None, seen: 0, due: 0 });
        }
    }
    pub fn generation(&self) -> u32 { self.generation }
    pub fn definition(&self, slot: usize) -> Option<&str> {
        self.entries.get(slot).map(|e| e.row.as_str())
    }
    pub fn expire(&mut self, now: u64) {
        if self.pending.is_some_and(|p| now >= p.until) {
            self.pending = None;
        }
        if self.writer.as_ref().is_some_and(|w| now >= w.until) { self.cancel_write("timeout"); }
    }
    pub fn autonomous_pending(&mut self, now: u64) -> bool {
        self.expire(now);
        self.pending.is_some_and(|p| p.autonomous)
    }
    pub fn cancel_pending(&mut self) { self.cancel_write("cancelled"); self.pending = None; }
    pub fn set_can_ready(&mut self, ready: bool) {
        self.can_ready = ready;
        if !ready { self.cancel_write("can_unavailable"); }
    }
    pub fn set_broker_ready(&mut self, ready: bool) {
        self.broker_ready = ready;
        if !ready { self.cancel_write("mqtt_unavailable"); }
    }
    pub fn write_available(&self) -> bool {
        self.mode == Mode::Mqtt && self.can_ready && self.broker_ready
    }
    pub fn write_result(&self) -> Option<(u32,Line)> {
        self.result.as_ref().map(|r| (self.result_epoch,r.clone()))
    }
    fn record(&mut self, name: &str, status: &str, raw: Option<u16>) {
        // Only safe name tokens reach a diagnostic payload, never user input.
        if name.is_empty() || name.len()>40 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b==b'_') { return; }
        let mut row = Line::new();
        let _ = write!(&mut row,"{name},{status}");
        if let Some(raw) = raw { let _ = write!(&mut row,",{raw:04X}"); }
        self.result_epoch = self.result_epoch.wrapping_add(1);
        self.result = Some(row);
    }
    pub fn reject_write(&mut self, name: &str, reason: &'static str) {
        self.record(name,reason,None);
    }
    pub fn request_write(&mut self, now: u64, name: &str, value: &str) {
        self.expire(now);
        if !self.write_available() { self.record(name,"unavailable",None); return; }
        if self.writer.is_some() { self.record(name,"busy",None); return; }
        let Some(p) = self.entries.iter().find_map(|e| DataPoint::parse(&e.row).ok().filter(|p| p.name==name)) else {
            self.record(name,"unknown_point",None); return;
        };
        let Some((receiver,index,target)) = mqtt_write::target(&p,value) else {
            self.record(name,"invalid_or_read_only",None); return;
        };
        if receiver == self.own_id { self.record(name,"invalid_or_read_only",None); return; }
        let Ok(name) = Name::try_from(name) else { return; };
        self.record(&name,"queued",Some(target));
        self.writer = Some(Job {name,source:self.own_id,receiver,index,target,
            until:now.saturating_add(WRITE_DEADLINE_MS),in_flight:false});
    }
    pub fn cancel_write(&mut self, reason: &'static str) {
        if let Some(w) = self.writer.take() {
            if w.in_flight {
                let mut status = String::<48>::new();
                let _ = write!(&mut status,"unconfirmed_{reason}");
                self.record(&w.name,&status,None);
            } else {
                self.record(&w.name,reason,None);
            }
        }
    }
    // A CAN TX completion is a link-layer success, not application confirmation.
    // Keep the last known state during TX; do not generate offline/online events.
    pub fn will_transmit(&mut self, f: Encoded) {
        if let Some(w) = self.writer.as_mut() {
            if w.frame() == Some(f) { w.in_flight = true; }
        }
    }
    pub fn receive(&mut self, now: u64, id: u16, data: &[u8]) {
        if self.mode != Mode::Mqtt { return; }
        self.expire(now);
        // Existing tecalor.toml passive layouts. A prefix never matches beyond its configured offset.
        if data.len() == 7 {
            for e in &mut self.entries {
                if let Input::Passive { id: source, prefix, len, offset } = e.input {
                    if id == source && data.starts_with(&prefix[..len]) {
                        e.raw = Some(u16::from_be_bytes([data[offset], data[offset+1]]));
                        e.seen = now;
                    }
                }
            }
        }
        let Some(p) = self.pending else { return; };
        let Some(answer) = Telegram::decode(id,data) else { return; };
        if !answer.is_answer_to(&p.request) { return; }
        self.pending = None;
        for e in &mut self.entries {
            if let Input::Poll { receiver,index,period } = e.input {
                if receiver == id && index == answer.index {
                    e.raw = answer.value;
                    e.seen = now;
                    e.due = now.saturating_add(period);
                }
            }
        }
    }
    // Observe successful reads (including CANterm reads) only for our configured address.
    pub fn sent(&mut self, now: u64, id: u16, data: &[u8]) {
        if self.mode != Mode::Mqtt || id != self.own_id { return; }
        self.expire(now);
        let Some(q) = Telegram::decode(id,data) else { return; };
        if q.command != TelegramType::Read { return; }
        // A new manual request supersedes a previous manual request.
        self.pending = Some(Pending { request: q, until: now.saturating_add(RESPONSE_MS), autonomous: false });
        for e in &mut self.entries {
            if let Input::Poll { receiver,index,period } = e.input {
                if Some(receiver) == q.receiver && index == q.index {
                    e.due = now.saturating_add(period);
                }
            }
        }
    }
    // Call only when no analysis client is connected and the bus is safe to use.
    pub fn candidate(&mut self, now: u64) -> Option<Encoded> {
        self.expire(now);
        if self.mode != Mode::Mqtt || self.pending.is_some() { return None; }
        if let Some(w) = self.writer.as_ref() {
            return if self.write_available() { w.frame() } else { None };
        }
        for i in 0..self.entries.len() {
            let slot = (self.cursor+i)%self.entries.len();
            let e = &self.entries[slot];
            if let Input::Poll { receiver,index,.. } = e.input {
                if receiver != self.own_id && now >= e.due {
                    return elster::encode_read(self.own_id,receiver,index,elster::Format::Long);
                }
            }
        }
        None
    }
    // Schedule after an attempted send, even on failure. No rapid retries.
    pub fn attempted(&mut self, now: u64, f: Encoded, ok: bool) {
        // A successful write updates the commanded point directly. Its usual
        // periodic poll still observes later changes by the FEK/WPM.
        if self.writer.as_ref().is_some_and(|w|w.frame()==Some(f)) {
            let w = self.writer.take().unwrap();
            if ok {
                for e in &mut self.entries {
                    if let Input::Poll {receiver,index,period} = e.input {
                        if receiver == w.receiver && index == w.index {
                            e.raw = Some(w.target);
                            e.seen = now;
                            e.due = now.saturating_add(period);
                        }
                    }
                }
                self.record(&w.name,"sent",Some(w.target));
            } else {
                self.record(&w.name,"tx_error",None);
            }
            return;
        }
        self.sent(now,f.sender,f.data());
        if !ok { self.pending = None; }
        else if let Some(p) = self.pending.as_mut() { p.autonomous = true; }
        if let Some(q) = Telegram::decode(f.sender,f.data()) {
            if let Some(i) = self.entries.iter().position(|e| matches!(e.input,
                Input::Poll { receiver,index,.. } if Some(receiver)==q.receiver && index==q.index)) {
                self.cursor = (i+1)%self.entries.len();
            }
        }
    }
    pub fn snapshot(&self, slot: usize, now: u64) -> Option<(Name, Option<Value>)> {
        let e = self.entries.get(slot)?;
        let p = DataPoint::parse(&e.row).ok()?;
        let name = Name::try_from(p.name).ok()?;
        let value = e.raw.filter(|_| now.saturating_sub(e.seen) < e.timeout)
            .and_then(|raw| format_value(&p,raw));
        Some((name,value))
    }
}
pub fn format_value(p: &DataPoint<'_>, raw: u16) -> Option<Value> {
    if p.invalid == Some(raw) || (matches!(p.source,Source::Poll { .. }) && raw == 0x8000) { return None; }
    let raw = raw & p.mask.unwrap_or(u16::MAX);
    let mut out = Value::new();
    match p.format {
        Format::Bool => out.push_str(if raw == 0 { "off" } else { "on" }).ok()?,
        Format::Hex => write!(&mut out,"0x{raw:04X}").ok()?,
        Format::Enum => {
            let key = p.values.split(';').find_map(|e| {
                let (key,v) = e.split_once('=')?;
                (u16::from_str_radix(v,16).ok()? == raw).then_some(key)
            })?;
            out.push_str(key).ok()?;
        }
        Format::I16 | Format::U16 => {
            let n = if p.format == Format::I16 && p.mask.is_none() { raw as i16 as f64 } else { raw as f64 };
            let value = n*p.scale;
            if !value.is_finite() { return None; }
            write!(&mut out,"{value:.6}").ok()?;
            while out.ends_with('0') { out.pop(); }
            if out.ends_with('.') { out.pop(); }
            if out.as_str() == "-0" { out.clear(); out.push('0').ok()?; }
        }
    }
    Some(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::mqtt_config::add_point;
    fn setup() -> Engine {
        let mut points = Points::new();
        add_point(&mut points,"$mqtt-data,passive,outdoor_temperature,180,60790c,3,i16,0.1,°C,120,8000,-,-,r,-,-",false).unwrap();
        add_point(&mut points,"$mqtt-data,poll,room_day_target_temperature,301,0005,300,i16,0.1,°C,900,8000,-,-,rw,15,24",false).unwrap();
        let mut e = Engine::default();
        e.configure(Mode::Mqtt,0x680,&points);
        e
    }
    fn ready() -> Engine {
        let mut e = setup();
        e.set_can_ready(true);
        e.set_broker_ready(true);
        e
    }
    #[test]
    fn one_write_then_normal_poll() {
        let mut e = ready();
        let initial=e.candidate(0).unwrap();
        e.attempted(1,initial,true);
        e.receive(2,0x301,&[0xd2,0,0xfa,0,5,0,210]);
        e.request_write(3,"room_day_target_temperature","21.5");
        let f=e.candidate(3).unwrap();
        assert_eq!(f.data(), &[0x60,1,0xfa,0,5,0,215]);
        e.will_transmit(f);
        assert_eq!(e.snapshot(1,3).unwrap().1.unwrap().as_str(),"21");
        e.attempted(10,f,true);
        assert_eq!(e.snapshot(1,10).unwrap().1.unwrap().as_str(),"21.5");
        assert_eq!(e.write_result().unwrap().1.as_str(),"room_day_target_temperature,sent,00D7");
        assert!(e.candidate(11).is_none());
        let next=e.candidate(300010).unwrap();
        assert_eq!(next.data(),initial.data());
        e.attempted(300011,next,true);
        e.receive(300012,0x301,&[0xd2,0,0xfa,0,5,0,212]);
        assert_eq!(e.snapshot(1,300012).unwrap().1.unwrap().as_str(),"21.2");
    }
    #[test]
    fn invalid_value_and_disconnect_do_not_send() {
        let mut e = ready();
        e.request_write(0,"room_day_target_temperature","25");
        assert!(e.writer.is_none());
        e.request_write(2,"room_day_target_temperature","21.5");
        e.set_can_ready(false);
        assert!(e.writer.is_none());
        assert_eq!(e.write_result().unwrap().1.as_str(),"room_day_target_temperature,can_unavailable");
    }
    #[test]
    fn failed_write_keeps_last_known_state_and_no_retry() {
        let mut e = ready();
        let read=e.candidate(0).unwrap(); e.attempted(0,read,true);
        e.receive(1,0x301,&[0xd2,0,0xfa,0,5,0,210]);
        e.request_write(2,"room_day_target_temperature","21.5");
        let f=e.candidate(2).unwrap(); e.will_transmit(f); e.attempted(3,f,false);
        assert_eq!(e.write_result().unwrap().1.as_str(),"room_day_target_temperature,tx_error");
        assert!(e.writer.is_none());
        assert_eq!(e.snapshot(1,3).unwrap().1.unwrap().as_str(),"21");
        assert!(e.candidate(4).is_none());
    }
    #[test]
    fn next_poll_after_reply_without_guard() {
        let mut points=Points::new();
        add_point(&mut points,"$mqtt-data,poll,one,180,01d6,30,i16,0.1,°C,90,8000,-,-,r,-,-",false).unwrap();
        add_point(&mut points,"$mqtt-data,poll,two,180,01d4,30,i16,0.1,°C,90,8000,-,-,r,-,-",false).unwrap();
        let mut e=Engine::default();
        e.configure(Mode::Mqtt,0x680,&points);
        let first=e.candidate(0).unwrap();
        e.attempted(5,first,true);
        assert!(e.candidate(6).is_none());
        e.receive(10,0x180,&[0xd2,0,0xfa,1,0xd6,0,200]);
        assert!(!e.autonomous_pending(10));
        let next=e.candidate(10).unwrap();
        assert_eq!(next.data(), &[0x31,0,0xfa,1,0xd4,0,0]);
        e.attempted(15,next,true);
        assert!(e.autonomous_pending(2014));
        assert!(!e.autonomous_pending(2015));
    }
    #[test]
    fn passive_negative_and_timeout() {
        let mut e = setup();
        e.receive(10,0x180,&[0x60,0x79,0x0c,0xff,0xf4,0,0]);
        assert_eq!(e.snapshot(0,10).unwrap().1.unwrap().as_str(),"-1.2");
        assert!(e.snapshot(0,120010).unwrap().1.is_none());
        e.receive(20,0x180,&[0x60,0x79,0x0c,0x80,0,0,0]);
        assert!(e.snapshot(0,20).unwrap().1.is_none());
    }
    #[test]
    fn poll_matches_sender_receiver_index_and_timeout() {
        let mut e = setup();
        let f = e.candidate(0).unwrap();
        assert_eq!(f.data(), &[0x61,1,0xfa,0,5,0,0]);
        e.attempted(10,f,true);
        assert!(e.candidate(500).is_none());
        assert!(e.autonomous_pending(500));
        e.receive(20,0x601,&[0xd2,0,0xfa,0,5,0,210]);
        assert!(e.snapshot(1,20).unwrap().1.is_none());
        e.receive(30,0x301,&[0xd2,0,0xfa,0,5,0,215]);
        assert!(!e.autonomous_pending(30));
        assert_eq!(e.snapshot(1,30).unwrap().1.unwrap().as_str(),"21.5");
        assert!(e.candidate(300029).is_none());
        let next = e.candidate(300030).unwrap();
        e.attempted(300030,next,true);
        e.receive(302031,0x301,&[0xd2,0,0xfa,0,5,0,220]);
        assert_eq!(e.snapshot(1,302031).unwrap().1.unwrap().as_str(),"21.5");
    }
    #[test]
    fn mask_and_enum_format() {
        let p = DataPoint::parse("$mqtt-data,passive,compressor_running,601,600152,3,bool,1,,540,-,0100,-,r,-,-").unwrap();
        assert_eq!(format_value(&p,0x0102).unwrap().as_str(),"on");
        assert_eq!(format_value(&p,0x0002).unwrap().as_str(),"off");
        let p = DataPoint::parse("$mqtt-data,poll,operating_mode,301,0112,300,enum,1,,900,8000,-,off=0100;auto=0b00;day=0300;night=0400,rw,-,-").unwrap();
        assert_eq!(format_value(&p,0x0b00).unwrap().as_str(),"auto");
        assert!(format_value(&p,0x8000).is_none());
        assert!(format_value(&p,0xabcd).is_none());
    }
    #[test]
    fn disabled_and_failed_attempt() {
        let mut e = setup();
        let f = e.candidate(0).unwrap();
        e.attempted(0,f,false);
        assert!(e.candidate(1).is_none());
        e.configure(Mode::Analysis,0x680,&Points::new());
        assert!(e.candidate(999999).is_none());
    }
}
