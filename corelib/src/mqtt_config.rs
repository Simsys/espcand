//! Bounded, transport-independent MQTT configuration. No MQTT client or CAN TX.
use core::fmt::Write;
use heapless::{String, Vec};
use crate::Error;

pub const MAX_POINTS: usize = 32;
pub const LINE_CAP: usize = 224;
pub type Line = String<LINE_CAP>;
pub type Points = Vec<Line, MAX_POINTS>;
pub const IMAGE_SIZE: usize = 3 * 4096;
const MAGIC: &[u8; 8] = b"ESPCFG02";
const HEADER_SIZE: usize = 16;

fn bad<T>() -> Result<T, Error> { Err(Error::ParseError) }
pub fn line(s: &str) -> Result<Line, Error> { Line::try_from(s).map_err(|_| Error::BufIsFull) }
fn name_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 40 && s.as_bytes()[0].is_ascii_alphabetic()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
fn field_ok(s: &str, max: usize) -> bool {
    s.len() <= max && !s.chars().any(|c| c.is_control() || c == ',' || c == '$')
}
fn hex(s: &str) -> Result<u16, Error> {
    u16::from_str_radix(s, 16).map_err(|_| Error::ParseError)
}
fn dec<T: core::str::FromStr>(s: &str) -> Result<T, Error> {
    s.parse().map_err(|_| Error::ParseError)
}
fn opt_hex(s: &str) -> Result<Option<u16>, Error> {
    if s == "-" { Ok(None) } else { Ok(Some(hex(s)?)) }
}
fn finite(s: &str) -> Result<f64, Error> {
    let v: f64 = dec(s)?;
    if v.is_finite() { Ok(v) } else { bad() }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode { Analysis, Mqtt }
impl Mode {
    pub fn as_str(self) -> &'static str { match self { Self::Analysis => "analysis", Self::Mqtt => "mqtt" } }
    pub fn parse(s: &str) -> Result<Self, Error> { match s { "analysis" => Ok(Self::Analysis), "mqtt" => Ok(Self::Mqtt), _ => bad() } }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format { I16, U16, Bool, Hex, Enum }
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source<'a> {
    Passive { id: u16, prefix: &'a str, offset: u8 },
    Poll { receiver: u16, index: u16, interval: u32 },
}
#[derive(Clone, Copy)]
pub struct DataPoint<'a> {
    pub name: &'a str,
    pub source: Source<'a>,
    pub format: Format,
    pub scale: f64,
    pub unit: &'a str,
    pub timeout: u32,
    pub invalid: Option<u16>,
    pub mask: Option<u16>,
    pub values: &'a str,
    pub write_range: Option<(f64, f64)>,
    pub writable: bool,
}
impl<'a> DataPoint<'a> {
    /// Canonical wire row (without LF). All fields mandatory; '-' means absent.
    pub fn parse(row: &'a str) -> Result<Self, Error> {
        if row.len() > LINE_CAP || row.chars().any(char::is_control) { return bad(); }
        let mut f = row.split(',');
        let mut next = || f.next().ok_or(Error::ParseError);
        if next()? != "$mqtt-data" { return bad(); }
        let kind = next()?;
        let name = next()?;
        if !name_ok(name) { return bad(); }
        let id = hex(next()?)?;
        let index = next()?;
        let offset_or_period = next()?;
        let source = match kind {
            "passive" => {
                let offset: u8 = dec(offset_or_period)?;
                if id > 0x7ff || offset > 5 || index.is_empty() || index.len() % 2 != 0
                    || index.len() > offset as usize * 2 || !index.bytes().all(|b| b.is_ascii_hexdigit()) { return bad(); }
                Source::Passive { id, prefix: index, offset }
            }
            "poll" => {
                let index = hex(index)?;
                let interval = dec(offset_or_period)?;
                if !crate::elster::valid_unicast(id) || index == 0xfa || !(1..=86400).contains(&interval) { return bad(); }
                Source::Poll { receiver: id, index, interval }
            }
            _ => return bad(),
        };
        let format = match next()? { "i16" => Format::I16, "u16" => Format::U16, "bool" => Format::Bool,
            "hex" => Format::Hex, "enum" => Format::Enum, _ => return bad() };
        let scale = finite(next()?)?;
        let unit = next()?;
        let timeout: u32 = dec(next()?)?;
        let invalid = opt_hex(next()?)?;
        let mask = opt_hex(next()?)?;
        let values = next()?;
        let access = next()?;
        let min = next()?;
        let max = next()?;
        if f.next().is_some() || !field_ok(unit, 12) || timeout == 0 || timeout > 86400
            || scale <= 0.0 || mask == Some(0) { return bad(); }
        if !matches!(format, Format::I16 | Format::U16) && scale != 1.0 { return bad(); }
        if format == Format::Enum {
            if mask.is_some() || !unit.is_empty() || values == "-" { return bad(); }
            let mut seen: Vec<(&str,u16), 8> = Vec::new();
            for entry in values.split(';') {
                let (key, raw) = entry.split_once('=').ok_or(Error::ParseError)?;
                let raw = hex(raw)?;
                if !name_ok(key) || key.len() > 16 || raw == 0x8000 || invalid == Some(raw)
                    || seen.iter().any(|(k,r)| *k == key || *r == raw) { return bad(); }
                seen.push((key, raw)).map_err(|_| Error::BufIsFull)?;
            }
        } else if values != "-" { return bad(); }
        let writable = match access { "r" => false, "rw" => true, _ => return bad() };
        let write_range = if min == "-" && max == "-" { None } else {
            let a = finite(min)?; let b = finite(max)?;
            if a > b { return bad(); }
            Some((a,b))
        };
        let point = Self { name, source, format, scale, unit, timeout, invalid, mask, values, write_range, writable };
        if !point.valid_write() { return bad(); }
        Ok(point)
    }

    // Independent safety whitelist: a downloaded definition cannot authorize new writes.
    fn valid_write(&self) -> bool {
        if !self.writable { return self.write_range.is_none(); }
        let Source::Poll { receiver, index, .. } = self.source else { return false; };
        if self.mask.is_some() { return false; }
        if self.format == Format::Enum {
            if self.write_range.is_some() { return false; }
            let allowed: &[(&str,u16)] = match (receiver,index) {
                (0x301,0x0112) => &[("off",0x0100),("auto",0x0b00),("day",0x0300),("night",0x0400)],
                (0x180,0x025f) => &[("off",0),("on",0x0100)],
                _ => return false,
            };
            return self.values.split(';').all(|e| e.split_once('=').is_some_and(|(k,r)|
                hex(r).is_ok_and(|v| allowed.contains(&(k,v)))));
        }
        let (lo,hi) = match (receiver,index) {
            (0x180,0x0013) => (45.0,50.0),
            (0x301,0x0005) => (15.0,24.0),
            (0x301,0x0008) => (12.0,22.0),
            _ => return false,
        };
        matches!(self.format, Format::I16 | Format::U16) && self.scale == 0.1
            && self.unit == "°C" && self.write_range.is_some_and(|(a,b)| a >= lo && b <= hi)
    }
}

/// Stored rows are validated on both upload and reload; no duplicate names.
pub fn add_point(points: &mut Points, row: &str, replace: bool) -> Result<(), Error> {
    let name = DataPoint::parse(row)?.name;
    let new = line(row)?;
    if let Some(i) = points.iter().position(|p| DataPoint::parse(p).is_ok_and(|d| d.name == name)) {
        if !replace { return bad(); }
        points[i] = new;
    } else { points.push(new).map_err(|_| Error::BufIsFull)?; }
    Ok(())
}

#[derive(PartialEq, Clone)]
pub struct Host {
    pub host: String<96>,
    pub port: u16,
    pub user: String<64>,
    pub password: String<96>,
    pub client_id: String<48>,
    pub topic: String<80>,
    pub own_id: u16,
}
impl Default for Host {
    fn default() -> Self {
        Self { host: String::new(), port: 1883, user: String::new(), password: String::new(),
            client_id: String::try_from("espcand").unwrap(), topic: String::try_from("tecalor").unwrap(), own_id: 0x680 }
    }
}
impl Host {
    pub fn set(&mut self, field: &str, value: &str) -> Result<(), Error> {
        fn set_field<const N: usize>(dst: &mut String<N>, value: &str) -> Result<(), Error> {
            if !field_ok(value, N) { return bad(); }
            *dst = String::try_from(value).map_err(|_| Error::BufIsFull)?;
            Ok(())
        }
        match field {
            "host" if value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'.'|b'-')) => set_field(&mut self.host, value),
            "port" => { let port = dec(value)?; if port == 0 { return bad(); } self.port = port; Ok(()) }
            "own_id" => {
                let id = hex(value)?;
                if !crate::elster::valid_unicast(id) || matches!(id, 0x180 | 0x301 | 0x601) { return bad(); }
                self.own_id = id; Ok(())
            }
            "user" => set_field(&mut self.user, value),
            // Password is the last field; allow commas and dollars, but not control chars.
            "password" if !value.chars().any(char::is_control) => {
                self.password = String::try_from(value).map_err(|_| Error::BufIsFull)?; Ok(())
            }
            "client_id" if !value.is_empty() => set_field(&mut self.client_id,value),
            "topic" if !value.is_empty() && !value.chars().any(|c| matches!(c, '#' | '+')) => set_field(&mut self.topic,value),
            _ => bad(),
        }
    }
}
#[derive(PartialEq)]
pub struct MqttConfig { pub mode: Mode, pub host: Host, pub points: Points }
impl Default for MqttConfig {
    fn default() -> Self { Self { mode: Mode::Analysis, host: Host::default(), points: Points::new() } }
}

/// TCP line framing independent of network packet boundaries, including CRLF.
pub struct Framer { bytes: Vec<u8, { LINE_CAP + 1 }>, overflow: bool }
impl Default for Framer {
    fn default() -> Self { Self { bytes: Vec::new(), overflow: false } }
}
impl Framer {
    pub fn push(&mut self, byte: u8) -> Option<Result<Line, Error>> {
        if byte != b'\n' {
            if self.bytes.push(byte).is_err() { self.overflow = true; }
            return None;
        }
        let result = if self.overflow { Err(Error::BufIsFull) } else {
            if self.bytes.last() == Some(&b'\r') { self.bytes.pop(); }
            match core::str::from_utf8(&self.bytes) {
                Ok(s) if s.starts_with('$') && !s.chars().any(char::is_control) => line(s),
                _ => bad(),
            }
        };
        self.bytes.clear(); self.overflow = false;
        Some(result)
    }
}

// Unified flash image: magic, generation, CRC32, then binary length + old CAN snapshot
// + newline-delimited MQTT settings and data. Two slots on ESP provide rollback.
fn image_crc(bytes: &[u8; IMAGE_SIZE]) -> u32 {
    let mut crc = !0u32;
    // Cover generation and payload, skipping the checksum itself.
    for &b in bytes[8..12].iter().chain(bytes[HEADER_SIZE..].iter()) {
        crc ^= b as u32;
        for _ in 0..8 { crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1)); }
    }
    !crc
}
pub fn encode_image(out: &mut [u8; IMAGE_SIZE], generation: u32, can: &[u8], cfg: &MqttConfig) -> Result<(), Error> {
    out.fill(0xff);
    out[..8].copy_from_slice(MAGIC);
    out[8..12].copy_from_slice(&generation.to_le_bytes());
    if can.len() > crate::config_snapshot::CONF_BUFFER_SIZE { return bad(); }
    let mut pos = HEADER_SIZE;
    fn append(out: &mut [u8], pos: &mut usize, bytes: &[u8]) -> Result<(), Error> {
        let end = *pos + bytes.len();
        if end > out.len() { return Err(Error::BufIsFull); }
        out[*pos..end].copy_from_slice(bytes); *pos = end; Ok(())
    }
    append(out,&mut pos,&(can.len() as u16).to_le_bytes())?;
    append(out,&mut pos,can)?;
    let mut row = Line::new();
    writeln!(&mut row,"$mode,{}",cfg.mode.as_str()).map_err(|_| Error::BufIsFull)?;
    append(out,&mut pos,row.as_bytes())?;
    row.clear();
    let host = &cfg.host;
    let mut port = String::<5>::new();
    write!(&mut port,"{}",host.port).map_err(|_| Error::BufIsFull)?;
    for (field,value) in [("host",host.host.as_str()),("port",port.as_str()),("user",host.user.as_str()),("password",host.password.as_str()),("client_id",host.client_id.as_str()),("topic",host.topic.as_str())] {
        row.clear();
        writeln!(&mut row,"$mqtt,{field},{value}").map_err(|_| Error::BufIsFull)?;
        append(out,&mut pos,row.as_bytes())?;
    }
    if host.own_id != 0x680 {
        row.clear();
        writeln!(&mut row,"$mqtt,own_id,{:03X}",host.own_id).map_err(|_| Error::BufIsFull)?;
        append(out,&mut pos,row.as_bytes())?;
    }
    for p in &cfg.points {
        append(out,&mut pos,p.as_bytes())?;
        append(out,&mut pos,b"\n")?;
    }
    append(out,&mut pos,b"$end\n")?;
    let crc = image_crc(out);
    out[12..16].copy_from_slice(&crc.to_le_bytes());
    Ok(())
}

pub fn decode_image<'a>(bytes: &'a [u8; IMAGE_SIZE], cfg: &mut MqttConfig) -> Result<(u32, &'a [u8]), Error> {
    if &bytes[..8] != MAGIC { return bad(); }
    let generation = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
    let crc = u32::from_le_bytes(bytes[12..16].try_into().unwrap());
    if image_crc(bytes) != crc { return bad(); }
    let size = u16::from_le_bytes(bytes[16..18].try_into().unwrap()) as usize;
    if size > crate::config_snapshot::CONF_BUFFER_SIZE || size == 0 { return bad(); }
    let can = &bytes[18..18+size];
    cfg.mode = Mode::Analysis;
    cfg.host = Host::default();
    cfg.points.clear();
    let mut lines = bytes[18+size..].split(|b| *b == b'\n');
    let mut next = || core::str::from_utf8(lines.next().ok_or(Error::EndNotFound)?).map_err(|_| Error::ParseError);
    cfg.mode = Mode::parse(next()?.strip_prefix("$mode,").ok_or(Error::ParseError)?)?;
    for field in ["host","port","user","password","client_id","topic"] {
        let rest = next()?.strip_prefix("$mqtt,").ok_or(Error::ParseError)?;
        let (key,value) = rest.split_once(',').ok_or(Error::ParseError)?;
        if key != field { return bad(); }
        cfg.host.set(key,value)?;
    }
    let mut row = next()?;
    if let Some(id) = row.strip_prefix("$mqtt,own_id,") {
        cfg.host.set("own_id",id)?;
        row = next()?;
    }
    loop {
        if row == "$end" { return Ok((generation,can)); }
        add_point(&mut cfg.points,row,false)?;
        row = next()?;
    }
}
pub fn newer(a: u32, b: u32) -> bool { a != b && a.wrapping_sub(b) < 0x8000_0000 }

#[cfg(test)]
mod tests {
    use super::*;
    const POINT: &str = "$mqtt-data,passive,outdoor_temperature,180,60790c,3,i16,0.1,°C,400,8000,-,-,r,-,-";
    #[test]
    fn points_and_write_whitelist() {
        let mut p = Points::new();
        add_point(&mut p,POINT,false).unwrap();
        assert!(add_point(&mut p,POINT,false).is_err());
        assert!(add_point(&mut p,POINT,true).is_ok());
        let w = "$mqtt-data,poll,room_day_target_temperature,301,0005,300,i16,0.1,°C,900,8000,-,-,rw,15,24";
        assert!(DataPoint::parse(w).is_ok());
        assert!(DataPoint::parse(&w.replace("0005","0006")).is_err());
        assert!(DataPoint::parse(&w.replace(",24",",25")).is_err());
        assert!(DataPoint::parse(&w.replace("0.1","1")).is_err());
    }
    #[test]
    fn image_roundtrip_and_crc() {
        let mut cfg = MqttConfig::default();
        cfg.host.set("password","secret,$password").unwrap();
        cfg.host.set("own_id","681").unwrap();
        cfg.mode = Mode::Mqtt;
        add_point(&mut cfg.points, POINT, false).unwrap();
        let mut bytes = [0;IMAGE_SIZE];
        let can = b"legacy snapshot";
        encode_image(&mut bytes, 7, can, &cfg).unwrap();
        let mut other = MqttConfig::default();
        assert_eq!(decode_image(&bytes,&mut other).unwrap(), (7,&can[..]));
        assert!(cfg == other);
        bytes[42] ^= 1;
        assert!(decode_image(&bytes,&mut other).is_err());
        assert!(newer(0,u32::MAX));
    }
    #[test]
    fn full_capacity_snapshot() {
        let mut cfg = MqttConfig::default();
        for n in 0..MAX_POINTS {
            let mut row = Line::new();
            write!(&mut row,"$mqtt-data,poll,point_{n},180,01d6,60,i16,0.1,°C,120,8000,-,-,r,-,-").unwrap();
            add_point(&mut cfg.points,&row,false).unwrap();
        }
        assert!(add_point(&mut cfg.points, POINT, false).is_err());
        let snapshot = crate::config_snapshot::Snapshot::new(crate::CanTiming::for_rate(crate::CanBitRate::B20k));
        let can = snapshot.encode().unwrap();
        let mut bytes = [0; IMAGE_SIZE];
        encode_image(&mut bytes, 42, can.as_slice(), &cfg).unwrap();
        let mut recovered = MqttConfig::default();
        let (generation, raw) = decode_image(&bytes, &mut recovered).unwrap();
        assert_eq!(generation, 42);
        assert!(recovered == cfg);
        assert_eq!(crate::config_snapshot::Snapshot::decode(raw, snapshot.timing).unwrap(),snapshot);
    }

    #[test]
    fn tcp_framing() {
        let mut f = Framer::default();
        for b in b"$echo\r" { assert!(f.push(*b).is_none()); }
        assert_eq!(f.push(b'\n').unwrap().unwrap().as_str(), "$echo");
        f.push(b'$');
        for _ in 0..LINE_CAP { f.push(b'x'); }
        assert!(f.push(b'\n').unwrap().is_err());
        for b in b"$mode?" { assert!(f.push(*b).is_none()); }
        assert_eq!(f.push(b'\n').unwrap().unwrap().as_str(), "$mode?");
    }
}
