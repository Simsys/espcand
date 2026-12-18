use corelib::elster::{Telegram, TelegramType, device_name};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Debug, Deserialize)]
struct Entry { index: u16, name: String, kind: Kind }
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
#[allow(clippy::enum_variant_names)]
enum Kind { EtDefault, EtDecVal, EtCentVal, EtMilVal, EtByte, EtBool, EtLittleBool,
    EtDoubleVal, EtTripleVal, EtLittleEndian, EtBetriebsart, EtZeit, EtDatum,
    EtTimeDomain, EtDevNr, EtErrNr, EtDevId }
#[derive(Deserialize)]
struct Table { parameter: Vec<Entry> }
#[derive(Debug)]
pub struct ElsterTable { entries: HashMap<u16, Entry>, pub own_can_id: u16 }
impl Default for ElsterTable { fn default() -> Self { Self { entries: HashMap::new(), own_can_id: 0x680 } } }
impl ElsterTable {
    pub fn from_toml(source: &str) -> Result<Self, toml::de::Error> {
        let table: Table = toml::from_str(source)?;
        let mut entries = HashMap::new();
        for entry in table.parameter { entries.entry(entry.index).or_insert(entry); }
        Ok(Self { entries, ..Self::default() })
    }
    pub fn describe(&self, line: &str) -> Option<String> {
        let tx;
        let line = if let Some(rest) = line.strip_prefix("$fts,") {
            tx = format!("$rf,{rest}");
            tx.as_str()
        } else { line };
        let t = decode_line(line)?;
        let receiver = t.receiver.or(t.broadcast).map(|v| format!("{v:03X}")).unwrap_or_else(|| "*".into());
        let sender_name = device_name(t.sender, self.own_can_id);
        let receiver_name = t.receiver.map(|id| device_name(id, self.own_can_id)).unwrap_or("BC");
        let entry = self.entries.get(&t.index);
        let name = entry.map(|e| e.name.as_str()).unwrap_or("unknown");
        let value = if t.command == TelegramType::Read { "READ".into() } else if let Some(v) = t.value {
            let decoded = entry.map(|e| e.kind.format(v)).unwrap_or_else(|| "?".into());
            format!("{decoded} [0x{v:04X}]")
        } else { "no value".into() };
        Some(format!("{sender_name}>{receiver_name} [{:03X}>{receiver}] c{:X} {:04X} {name} {value}", t.sender,t.command.code(),t.index))
    }
}
pub(crate) fn decode_line(line: &str) -> Option<Telegram> {
        let mut fields = line.split(',');
        if fields.next()? != "$rf" { return None; }
        let id = u16::from_str_radix(fields.next()?, 16).ok()?;
        let dlc = usize::from_str_radix(fields.next()?, 16).ok()?;
        let data = fields.next()?;
        if fields.next().is_some() || !(3..=7).contains(&dlc) || data.len() != 2*dlc || !data.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
        let mut bytes = [0; 7];
        for (i, b) in bytes[..dlc].iter_mut().enumerate() { *b = u8::from_str_radix(&data[2*i..2*i+2],16).ok()?; }
        Telegram::decode(id, &bytes[..dlc])
}
impl ElsterTable {
    pub(crate) fn indices(&self) -> Vec<u16> { self.entries.keys().copied().collect() }
    pub(crate) fn describe_value(&self,index:u16,value:Option<u16>)->(String,String) {
        let e=self.entries.get(&index);
        (e.map(|e|e.name.clone()).unwrap_or_default(), value.map(|v|e.map(|e|e.kind.format(v)).unwrap_or_else(|| "?".into())).unwrap_or_default())
    }
}
impl Kind {
    fn format(&self, v: u16) -> String {
        if v == 0x8000 { return "n/a".into(); }
        let signed = v as i16 as f64;
        let hi = v >> 8; let lo = v & 255;
        match self {
            Self::EtDefault => format!("{}", v as i16),
            Self::EtDecVal => format!("{:.1}", signed/10.0),
            Self::EtCentVal => format!("{:.2}", signed/100.0),
            Self::EtMilVal => format!("{:.3}", signed/1000.0),
            Self::EtByte => format!("{}", v as i8),
            Self::EtLittleEndian => (v.swap_bytes() as i16).to_string(),
            Self::EtBool | Self::EtLittleBool => match v { 0 => "off", 1 if matches!(self,Self::EtBool) => "on", 256 if matches!(self,Self::EtLittleBool) => "on", _ => "?" }.into(),
            Self::EtBetriebsart => if lo == 0 { ["Notbetrieb","Bereitschaft","Automatik","Tagbetrieb","Absenkbetrieb","Warmwasser"].get(hi as usize).copied().unwrap_or("?").into() } else { "?".into() },
            Self::EtZeit => format!("{lo:02}:{hi:02}"),
            Self::EtDatum => format!("{hi:02}.{lo:02}."),
            Self::EtTimeDomain => if v & 0x8080 != 0 { "unused".into() } else { format!("{:02}:{:02}-{:02}:{:02}",hi/4,15*(hi%4),lo/4,15*(lo%4)) },
            Self::EtDevNr => if v >= 128 { "--".into() } else { (v+1).to_string() },
            Self::EtDevId => format!("{hi}-{lo:02}"),
            Self::EtErrNr => format!("ERR {v}"),
            Self::EtDoubleVal | Self::EtTripleVal => "multiword (partial)".into(),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_little_endian() { assert_eq!(Kind::EtLittleEndian.format(0xfeff), "-2"); }
    #[test]
    fn device_addresses() {
        let t = ElsterTable::from_toml(include_str!("../elster.toml")).unwrap();
        assert_eq!(t.describe("$rf,301,7,c0010401230000").unwrap(),
            "FEK>IWS [301>601] c0 0004 VORLAUFSOLLTEMP 29.1 [0x0123]");
        assert!(t.describe("$rf,680,7,6101fa00050000").unwrap().starts_with("ESP>FEK [680>301] "));
        assert!(t.describe("$rf,480,7,30000401230000").unwrap().starts_with("???>WPM [480>180] "));
        assert!(t.describe("$rf,301,7,80000401230000").unwrap().starts_with("FEK>??? [301>400] "));
        assert!(t.describe("$rf,180,7,60791601050000").unwrap().starts_with("WPM>BC [180>379] "));
    }
    #[test] fn table_and_frames() {
        let t = ElsterTable::from_toml(include_str!("../elster.toml")).unwrap();
        assert_eq!(t.entries.len(), 3609);
        assert!(t.describe("$rf,180,7,60791601050000").unwrap().contains("RUECKLAUFISTTEMP 26.1"));
        assert!(t.describe("$rf,680,7,6101fa00050000").unwrap().contains("READ"));
        assert!(t.describe("$rf,180,7,60791680000000").unwrap().contains("n/a"));
        assert!(t.describe("$rf,180,87,60791601050000").is_none());
    }
}
