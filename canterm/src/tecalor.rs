use std::{collections::{BTreeMap, BTreeSet}, time::Instant};
use ratatui::{Frame, layout::Rect, style::Stylize, widgets::{Block, List, ListItem}};

use serde::Deserialize;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum OutputFormat {
    #[default]
    Decimal,
    Bool,
    Hex,
    Enum,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Parameter {
    name: String,
    receiver: Option<u16>,
    index: Option<u16>,
    poll_interval: Option<u64>,
    #[serde(default)]
    poll_enabled: bool,
    #[serde(default)]
    write_enabled: bool,
    write_min: Option<f64>,
    write_max: Option<f64>,
    can_id: Option<u32>,
    prefix: Option<Vec<u8>>,
    #[serde(default = "default_offset")]
    offset: usize,
    #[serde(default)]
    unsigned: bool,
    #[serde(default = "default_scale")]
    scale: f64,
    #[serde(default)]
    unit: String,
    #[serde(default)]
    format: OutputFormat,
    #[serde(default)]
    values: BTreeMap<String, u16>,
    mask: Option<u16>,
    invalid: Option<u16>,
    #[serde(default = "default_timeout")]
    timeout: u64,
}
fn default_timeout() -> u64 { 600 }
fn default_scale() -> f64 { 1.0 }
fn default_offset() -> usize { 3 }

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Parameters { parameter: Vec<Parameter> }

#[derive(Debug, Default)]
pub struct Tecalor {
    parameters: Vec<Parameter>,
    values: Vec<Option<(f64, f64)>>,
    origin: Option<Instant>,
    replay_time: Option<f64>,
}

impl Tecalor {
    pub fn from_toml(text: &str) -> color_eyre::Result<Self> {
        let Parameters { parameter: parameters } = toml::from_str(text)?;
        for p in &parameters {
            color_eyre::eyre::ensure!(p.offset <= 5 && p.scale.is_finite(), "Invalid offset/scale: {}", p.name);
            color_eyre::eyre::ensure!(p.timeout > 0, "Timeout must be positive: {}", p.name);
            color_eyre::eyre::ensure!(p.mask != Some(0), "Empty mask: {}", p.name);
            color_eyre::eyre::ensure!(p.format == OutputFormat::Decimal || p.scale == 1.0, "Bool/hex/enum require scale 1: {}", p.name);
            if p.format == OutputFormat::Enum {
                let mut raw_values = BTreeSet::new();
                color_eyre::eyre::ensure!(
                    !p.values.is_empty() && p.mask.is_none() && p.unit.is_empty()
                        && p.write_min.is_none() && p.write_max.is_none()
                        && p.values.iter().all(|(name, &raw)| {
                            name.bytes().next().is_some_and(|b| b.is_ascii_alphabetic())
                                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                                && raw != 0x8000 && p.invalid != Some(raw)
                                && raw_values.insert(raw)
                        }),
                    "Invalid enum configuration: {}", p.name
                );
            } else {
                color_eyre::eyre::ensure!(p.values.is_empty(), "Values require enum format: {}", p.name);
            }
            match (p.receiver, p.index, p.poll_interval) {
                (Some(r), Some(i), Some(period)) if corelib::elster::valid_unicast(r) && i != 0xfa && (1..=86400).contains(&period) && p.can_id.is_none() && p.prefix.is_none() => {},
                (None,None,None) if !p.poll_enabled => {},
                _ => {
                    color_eyre::eyre::bail!("Invalid poll configuration: {}", p.name);
                }
            }
            if p.write_enabled {
                let numeric = p.receiver.is_some()
                    && p.index.is_some_and(|i| matches!(i, 0x0003 | 0x0005 | 0x0006 | 0x0007 | 0x0008 | 0x0013 | 0x0068))
                    && p.mask.is_none() && p.format == OutputFormat::Decimal && p.scale > 0.0
                    && p.write_min.zip(p.write_max).is_some_and(|(a,b)| a.is_finite() && b.is_finite() && a <= b);
                let enumerated = p.format == OutputFormat::Enum
                    && ((p.receiver == Some(0x301) && p.index == Some(0x0112))
                        || (p.receiver == Some(0x180) && p.index == Some(0x025f)
                            && p.values.len() == 2
                            && p.values.get("off") == Some(&0x0000)
                            && p.values.get("on") == Some(&0x0100)));
                color_eyre::eyre::ensure!(numeric || enumerated, "Invalid write configuration: {}", p.name);
            }
            match (p.can_id, &p.prefix) {
                (Some(id), Some(prefix)) if id <= 0x7ff && !prefix.is_empty() && prefix.len() <= p.offset => {},
                (None, None) => {},
                _ => {
                    color_eyre::eyre::bail!("Invalid CAN ID/prefix: {}", p.name);
                }            
            }
        }
        let values = vec![None; parameters.len()];
        Ok(Self { parameters, values, ..Self::default() })
    }

    pub fn mqtt_rows(&self, own_id: u16) -> Result<Vec<String>, String> {
        use corelib::mqtt_config::{DataPoint, MAX_POINTS};
        let mut rows = Vec::new();
        let mut names = BTreeSet::new();
        for p in &self.parameters {
            if !names.insert(&p.name) { return Err(format!("Duplicate data point: {}", p.name)); }
            let source = if let (Some(id), Some(prefix)) = (p.can_id, &p.prefix) {
                let pattern: String = prefix.iter().map(|b| format!("{b:02x}")).collect();
                format!("passive,{},{id:03x},{pattern},{}", p.name, p.offset)
            } else if let (Some(receiver), Some(index), Some(period)) = (p.receiver, p.index, p.poll_interval) {
                if !p.poll_enabled { return Err(format!("Polling disabled: {}", p.name)); }
                if receiver == own_id { return Err(format!("Receiver is own CAN address: {}", p.name)); }
                format!("poll,{},{receiver:03x},{index:04x},{period}",p.name)
            } else { return Err(format!("Missing data source: {}", p.name)); };
            let format = match p.format {
                OutputFormat::Decimal if p.unsigned || p.mask.is_some() => "u16",
                OutputFormat::Decimal => "i16",
                OutputFormat::Bool => "bool",
                OutputFormat::Hex => "hex",
                OutputFormat::Enum => "enum",
            };
            let opt_hex = |v: Option<u16>| v.map_or_else(|| "-".to_owned(), |v| format!("{v:04x}"));
            let values = if p.values.is_empty() { "-".to_owned() } else {
                p.values.iter().map(|(k,v)| format!("{k}={v:04x}")).collect::<Vec<_>>().join(";")
            };
            let (min,max) = (p.write_min.map_or_else(|| "-".to_owned(), |v| v.to_string()),
                p.write_max.map_or_else(|| "-".to_owned(), |v| v.to_string()));
            let row = format!("$mqtt-data,{source},{format},{},{},{},{},{},{values},{},{min},{max}",
                p.scale,p.unit,p.timeout,opt_hex(p.invalid),opt_hex(p.mask),if p.write_enabled {"rw"} else {"r"});
            DataPoint::parse(&row).map_err(|e| format!("Invalid MQTT data point {}: {e:?}",p.name))?;
            rows.push(row);
        }
        if rows.len() > MAX_POINTS { return Err(format!("Too many data points (maximum {MAX_POINTS})")); }
        Ok(rows)
    }

    fn now(&self) -> f64 {
        self.replay_time.unwrap_or_else(|| self.origin.map_or(0.0, |t| t.elapsed().as_secs_f64()))
    }

    pub fn advance_replay(&mut self, stamp: f64) {
        self.replay_time = Some(self.replay_time.map_or(stamp, |t| t.max(stamp)));
    }

    pub fn receive(&mut self, line: &str) {
        self.origin.get_or_insert_with(Instant::now);
        let now = self.now();
        let mut fields = line.split(',');
        if fields.next() != Some("$rf") { return; }
        let Some(id) = fields.next().and_then(|s| u32::from_str_radix(s, 16).ok()) else { return; };
        if fields.next().and_then(|s| u8::from_str_radix(s, 16).ok()) != Some(7) { return; }
        let Some(data) = fields.next() else { return; };
        if fields.next().is_some() || data.len() != 14 || !data.bytes().all(|b| b.is_ascii_hexdigit()) { return; }
        let mut bytes = [0u8; 7];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = u8::from_str_radix(&data[i*2..i*2+2], 16).unwrap();
        }
        for (p, value) in self.parameters.iter().zip(self.values.iter_mut()) {
            if p.can_id != Some(id) || !p.prefix.as_ref().is_some_and(|prefix| bytes.starts_with(prefix)) { continue; }
            let raw = u16::from_be_bytes([bytes[p.offset], bytes[p.offset + 1]]);
            *value = if p.invalid == Some(raw) || (p.format == OutputFormat::Enum && raw == 0x8000) { None } else {
                let raw = raw & p.mask.unwrap_or(u16::MAX);
                let number = if p.unsigned || p.mask.is_some() || p.format != OutputFormat::Decimal {
                    raw as f64
                } else { raw as i16 as f64 };
                Some((number * p.scale, now))
            };
        }
    }

    pub fn write_spec(&self, name: &str, value: &str, source: u16) -> Result<(u16,u16,u16),String> {
        let mut matches=self.parameters.iter().filter(|p|p.name==name);
        let p=matches.next().ok_or("Unknown parameter")?;
        if matches.next().is_some() || !p.write_enabled {return Err("Parameter not uniquely enabled for writing".into());}
        let raw = if p.format == OutputFormat::Enum {
            *p.values.get(value).ok_or("Unknown enum value")?
        } else {
            let value = value.parse::<f64>().map_err(|_| "Invalid number")?;
            if !value.is_finite() || value<p.write_min.unwrap() || value>p.write_max.unwrap() {return Err("Value outside configured range".into());}
            let n=value/p.scale;
            let rounded=n.round();
            let (min,max)=if p.unsigned {(0.0,65535.0)} else {(-32768.0,32767.0)};
            if !n.is_finite() || (n-rounded).abs()>1e-7 || rounded<min || rounded>max {return Err("Value not representable exactly".into());}
            rounded as i32 as u16
        };
        if raw==0x8000 || p.invalid==Some(raw) || p.receiver==Some(source) {return Err("Invalid value or receiver".into());}
        Ok((p.receiver.unwrap(),p.index.unwrap(),raw))
    }

    pub fn parameter_count(&self) -> usize { self.parameters.len() }
    pub fn poll_spec(&self, i: usize) -> Option<(u16,u16,u64)> {
        let p=self.parameters.get(i)?;
        if !p.poll_enabled { return None; }
        Some((p.receiver?,p.index?,p.poll_interval?))
    }
    pub fn poll_value(&mut self, i: usize, raw: u16) {
        self.origin.get_or_insert_with(Instant::now);
        let now=self.now();
        let p=&self.parameters[i];
        self.values[i]=if raw==0x8000 || p.invalid==Some(raw) { None } else {
            let raw=raw & p.mask.unwrap_or(u16::MAX);
            let number=if p.unsigned || p.mask.is_some() || p.format!=OutputFormat::Decimal {raw as f64} else {raw as i16 as f64};
            Some((number*p.scale,now))
        };
    }

    pub fn reset(&mut self) {
        self.values.fill(None);
        self.origin = None;
        self.replay_time = None;
    }

    fn stale(now: f64, time: f64, timeout: u64) -> bool {
        now - time > timeout as f64
    }

    fn display_value(p: &Parameter, raw: f64) -> String {
        match p.format {
            OutputFormat::Decimal if p.scale == 1.0 => format!("{raw:.0}"),
            OutputFormat::Decimal => format!("{raw:.1}"),
            OutputFormat::Bool => if raw != 0.0 { "on" } else { "off" }.to_owned(),
            OutputFormat::Hex => format!("0x{:04X}", raw as u16),
            OutputFormat::Enum => p.values.iter()
                .find(|(_, value)| **value == raw as u16)
                .map(|(name, _)| name.clone())
                .unwrap_or_else(|| format!("0x{:04X}", raw as u16)),
        }
    }

    fn display_row(name: &str, value: &str, unit: &str, stale: bool,
                   name_width: usize, value_width: usize, unit_width: usize) -> String {
        let name_pad = name_width.saturating_sub(name.width());
        let value_pad = value_width.saturating_sub(value.width());
        let unit_pad = unit_width.saturating_sub(unit.width());
        format!("{name}{:name_pad$} {:value_pad$}{value} {unit}{:unit_pad$}{}",
                "", "", "", if stale { " !" } else { "" })
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let name_width = self.parameters.iter().map(|p| p.name.width()).max().unwrap_or(0);
        let unit_width = self.parameters.iter().map(|p| p.unit.width()).max().unwrap_or(0);
        let displayed: Vec<_> = self.parameters.iter().zip(&self.values)
            .map(|(p, value)| value.map_or_else(|| "---".to_owned(), |(raw, _)| Self::display_value(p, raw)))
            .collect();
        let value_width = displayed.iter().map(|s| s.width()).max().unwrap_or(0).max(6);
        let now = self.now();
        let mut rows: Vec<ListItem> = self.parameters.iter().zip(&self.values).zip(&displayed)
            .map(|((p, value), text)| {
                let stale = value.is_some_and(|(_, time)| Self::stale(now, time, p.timeout));
                let unit = if value.is_some() { p.unit.as_str() } else { "" };
                let item = ListItem::new(Self::display_row(&p.name, text, unit, stale,
                    name_width, value_width, unit_width));
                if stale { item.yellow() } else if value.is_some() { item.green() } else { item }
            }).collect();
        rows.push(ListItem::new("! Timeout"));
        frame.render_widget(List::new(rows).block(Block::bordered().title(" Tecalor Live Data ")), area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(t: &Tecalor, name: &str) -> f64 {
        let index = t.parameters.iter().position(|p| p.name == name)
            .unwrap_or_else(|| panic!("Missing parameter: {name}"));
        t.values[index].unwrap_or_else(|| panic!("Missing value: {name}")).0
    }

    #[test]
    fn mqtt_export() {
        let t = Tecalor::from_toml(include_str!("../tecalor.toml")).unwrap();
        let rows = t.mqtt_rows(0x680).unwrap();
        assert_eq!(rows.len(), 21);
        assert!(!rows.iter().any(|r| r.contains(",buffer_target_temperature,")));
        assert!(rows.iter().all(|s| corelib::mqtt_config::DataPoint::parse(s).is_ok()));
        assert!(rows.iter().any(|r| r.starts_with("$mqtt-data,passive,compressor_running,601,600152,3,bool,")));
        assert!(rows.iter().any(|r| r.starts_with("$mqtt-data,poll,operating_mode,301,0112,300,enum,")));
    }

    #[test]
    fn mqtt_discovery_all_configured_points() {
        use corelib::{mqtt_config::DataPoint, mqtt_discovery as d, mqtt_wire};
        let t = Tecalor::from_toml(include_str!("../tecalor.toml")).unwrap();
        let rows = t.mqtt_rows(0x680).unwrap();
        let id = d::device_id(&[0xdc,6,0x75,0x66,0x87,0xac]);
        let mut topics = std::collections::BTreeSet::new();
        let mut binary = 0;
        let mut writable = 0;
        for row in &rows {
            let p = DataPoint::parse(row).unwrap();
            let key = d::Key::from_point(&p).unwrap();
            if key.domain == d::Domain::BinarySensor { binary += 1; }
            let topic = key.topic(&id).unwrap();
            assert!(topics.insert(topic.as_str().to_owned()));
            let json = d::config("tecalor",&id,&p).unwrap();
            assert!(json.contains(format!("\"state_topic\":\"tecalor/data/{}\"",p.name).as_str()));
            assert!(json.contains(format!("\"topic\":\"tecalor/valid/{}\"",p.name).as_str()));
            assert!(json.contains("\"availability_mode\":\"all\""));
            if p.writable {
                writable += 1;
                assert!(key.domain.writable());
                assert!(json.contains(format!("\"command_topic\":\"tecalor/set/{}\"",p.name).as_str()));
                assert!(json.contains("\"optimistic\":false"));
                assert!(json.contains("\"retain\":false"));
            } else {
                assert!(!key.domain.writable());
                assert!(!json.contains("command_topic"));
            }
            assert!(mqtt_wire::publish_prefix(&topic,json.len(),1,true).is_ok());
        }
        assert_eq!(topics.len(),21);
        assert_eq!(binary,2);
        assert_eq!(writable,5);
    }

    #[test]
    fn display_columns_align() {
        let a = Tecalor::display_row("room_temperature", "21.4", "°C", false, 33, 6, 2);
        let b = Tecalor::display_row("room_effective_target_temperature", "---", "", false, 33, 6, 2);
        let c = Tecalor::display_row("room_humidity", "37.0", "%", true, 33, 6, 2);
        assert_eq!(a.find("21.4"), c.find("37.0"));
        assert_eq!(a.find("°C"), c.find('%'));
        assert_eq!(a.find("21.4").unwrap() + 4, b.find("---").unwrap() + 3);
        assert!(c.ends_with(" !"));
    }

    #[test]
    fn enum_mode_display_and_write() {
        let mut t = Tecalor::from_toml(include_str!("../tecalor.toml")).unwrap();
        let i = t.parameters.iter().position(|p| p.name == "operating_mode").unwrap();
        assert_eq!(t.poll_spec(i), Some((0x301, 0x0112, 300)));
        for (name, raw) in [("off", 0x0100), ("auto", 0x0b00), ("day", 0x0300), ("night", 0x0400)] {
            t.poll_value(i, raw);
            assert_eq!(Tecalor::display_value(&t.parameters[i], value(&t, "operating_mode")), name);
            assert_eq!(t.write_spec("operating_mode", name, 0x680).unwrap(), (0x301, 0x0112, raw));
        }
        t.poll_value(i, 0x0900);
        assert_eq!(Tecalor::display_value(&t.parameters[i], value(&t, "operating_mode")), "0x0900");
        t.poll_value(i, 0x8000);
        assert!(t.values[i].is_none());
        for v in ["unknown", "0x0B00", "2816", "11"] {
            assert!(t.write_spec("operating_mode", v, 0x680).is_err());
        }
        assert!(t.write_spec("Betriebsart WPM", "auto", 0x680).is_err());
        assert!(t.write_spec("operating_mode", "auto", 0x301).is_err());
        assert_eq!(t.write_spec("room_day_target_temperature", "21.5", 0x680).unwrap(), (0x301, 5, 215));
        assert!(t.write_spec("room_day_target_temperature", "24.1", 0x680).is_err());
        assert!(t.write_spec("room_day_target_temperature", "21.55", 0x680).is_err());
    }

    #[test]
    fn cooling_permission() {
        let config = include_str!("../tecalor.toml");
        let mut t = Tecalor::from_toml(config).unwrap();
        let i = t.parameters.iter().position(|p| p.name == "cooling_enabled").unwrap();
        assert_eq!(t.poll_spec(i), Some((0x180, 0x025f, 300)));
        for (name, raw) in [("off", 0x0000), ("on", 0x0100)] {
            t.poll_value(i, raw);
            assert_eq!(Tecalor::display_value(&t.parameters[i], value(&t, "cooling_enabled")), name);
            assert_eq!(t.write_spec("cooling_enabled", name, 0x680).unwrap(), (0x180, 0x025f, raw));
        }
        t.poll_value(i, 0x8000);
        assert!(t.values[i].is_none());
        for v in ["auto", "1", "0x0100", "256"] {
            assert!(t.write_spec("cooling_enabled", v, 0x680).is_err());
        }
        assert!(t.write_spec("cooling_enabled", "on", 0x180).is_err());
        assert!(Tecalor::from_toml(&config.replace("index = 0x025F", "index = 0x025B")).is_err());
        assert!(Tecalor::from_toml(&config.replace("on = 0x0100", "on = 0x0200")).is_err());
    }

    #[test]
    fn invalid_enum_config() {
        let config = r#"
[[parameter]]
name = "mode"
receiver = 0x301
index = 0x0112
format = "enum"
poll_interval = 60
write_enabled = true
[parameter.values]
auto = 0x0b00
off = 0x0100
"#;
        assert!(Tecalor::from_toml(config).is_ok());
        assert!(Tecalor::from_toml(&config.replace("0x0100", "0x0b00")).is_err());
        assert!(Tecalor::from_toml(&config.replace("0x0100", "0x8000")).is_err());
        assert!(Tecalor::from_toml(&config.replace("0x301", "0x180")).is_err());
        assert!(Tecalor::from_toml(&config.replace("0x0112", "0x0005")).is_err());
        let readonly = Tecalor::from_toml(&config.replace("write_enabled = true", "write_enabled = false")).unwrap();
        assert!(readonly.write_spec("mode", "auto", 0x680).is_err());
    }

    #[test]
    fn replay_timeout() {
        let mut t = Tecalor::from_toml(include_str!("../tecalor.toml")).unwrap();
        let i = t.parameters.iter().position(|p| p.name == "room_temperature").unwrap();
        assert_eq!(t.parameters[i].timeout, 120);
        t.advance_replay(1000.0);
        t.receive("$rf,301,7,c0011100ce0000");
        let stamp = t.values[i].unwrap().1;
        t.advance_replay(1120.0);
        assert!(!Tecalor::stale(t.now(), stamp, 120));
        t.advance_replay(1121.0);
        assert!(Tecalor::stale(t.now(), stamp, 120));
        t.advance_replay(1100.0);
        assert_eq!(t.now(), 1121.0);
        t.reset();
        assert!(t.replay_time.is_none());
        assert_eq!(default_timeout(), 600);
    }

    #[test]
    fn decode_status_and_mask() {
        let mut t = Tecalor::from_toml(include_str!("../tecalor.toml")).unwrap();
        t.receive("$rf,180,7,60795301000000");
        t.receive("$rf,180,7,60795e01000000");
        t.receive("$rf,601,7,60015201000000");
        t.receive("$rf,180,7,6079fa0a20015c");
        assert_eq!(value(&t, "charging_pump_running"), 0x0100 as f64);
        assert_eq!(value(&t, "compressor_running"), 0x0100 as f64);
        t.receive("$rf,180,7,6079fa0a20014c");
        t.receive("$rf,180,7,60795300000000");
        assert_eq!(value(&t, "charging_pump_running"), 0.0);
    }

    #[test]
    fn decode_and_ignore_other_frames() {
        let mut t = Tecalor::from_toml(include_str!("../tecalor.toml")).unwrap();
        t.receive("$rf,180,7,60790c00610000");
        assert!((value(&t, "outdoor_temperature") - 9.7).abs() < 1e-9);
        t.receive("$rf,301,7,c0011100ce0000");
        assert!((value(&t, "room_temperature") - 20.6).abs() < 1e-9);
        t.receive("$rf,301,7,c1011100ff0000");
        t.receive("$rf,301,87,c0011100ff0000");
        t.receive("$rf,301,7,c0011100xx0000");
        assert!((value(&t, "room_temperature") - 20.6).abs() < 1e-9);
        t.receive("$rf,180,7,60790cff9c0000");
        assert_eq!(value(&t, "outdoor_temperature"), -10.0);
        t.reset();
        assert!(t.values.iter().all(Option::is_none));
    }
}
