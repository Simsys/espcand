//! Home Assistant single-component MQTT discovery for validated data points.
//! Separate retained messages keep the bounded ESP MQTT transport small.
//! https://www.home-assistant.io/integrations/mqtt/#mqtt-discovery
use core::fmt::Write;
use heapless::{String, Vec};
use crate::{Error, mqtt_config::{DataPoint, Format, MAX_POINTS}, mqtt_wire as wire, telemetry::Name};

pub type DeviceId = String<20>;
pub type Payload = String<1536>;

/// Factory MAC is independent of broker, topic prefix and client ID.
pub fn device_id(mac: &[u8; 6]) -> DeviceId {
    let mut id = DeviceId::new();
    id.push_str("espcand_").unwrap();
    for b in mac { write!(&mut id,"{b:02x}").unwrap(); }
    id
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Domain { Sensor, BinarySensor, Number, Select, Switch }
impl Domain {
    fn as_str(self) -> &'static str {
        match self {
            Self::Sensor => "sensor", Self::BinarySensor => "binary_sensor",
            Self::Number => "number", Self::Select => "select", Self::Switch => "switch",
        }
    }
    pub fn writable(self) -> bool { matches!(self,Self::Number|Self::Select|Self::Switch) }
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Key { pub domain: Domain, pub name: Name }
impl Key {
    pub fn from_point(p: &DataPoint<'_>) -> Result<Self, Error> {
        Ok(Self {
            domain: if p.writable {
                match (p.format,p.source) {
                    (Format::Enum,crate::mqtt_config::Source::Poll {receiver:0x180,index:0x025f,..})
                        if p.values.split(';').any(|v|v.starts_with("on="))
                            && p.values.split(';').any(|v|v.starts_with("off=")) => Domain::Switch,
                    (Format::Enum,_) => Domain::Select,
                    (Format::I16|Format::U16,_) => Domain::Number,
                    _ => return Err(Error::ParseError),
                }
            } else if p.format == Format::Bool { Domain::BinarySensor } else { Domain::Sensor },
            name: Name::try_from(p.name).map_err(|_| Error::BufIsFull)?,
        })
    }
    pub fn topic(&self, device: &DeviceId) -> Result<wire::Topic, Error> {
        let mut topic = wire::Topic::new();
        write!(&mut topic,"homeassistant/{}/{}_{}/config",self.domain.as_str(),device,self.name)
            .map_err(|_| Error::BufIsFull)?;
        Ok(topic)
    }
}

/// Remember every topic attempted, including a publication with a lost ACK.
/// Removal is acknowledged before forgetting. Bounded by MAX_POINTS.
pub struct Registry { known: Vec<Key, MAX_POINTS> }
impl Default for Registry {
    fn default() -> Self { Self { known: Vec::new() } }
}
impl Registry {
    pub fn remember(&mut self, key: Key) -> Result<(), Error> {
        if !self.known.contains(&key) { self.known.push(key).map_err(|_| Error::BufIsFull)?; }
        Ok(())
    }
    pub fn forget(&mut self, key: &Key) {
        if let Some(i) = self.known.iter().position(|k| k == key) { self.known.swap_remove(i); }
    }
    pub fn removed(&self, mut exists: impl FnMut(&Key) -> bool) -> Option<Key> {
        self.known.iter().find(|k| !exists(k)).cloned()
    }
    pub fn clear(&mut self) { self.known.clear(); }
}

// JSON string quoting is required: broker/topic/unit fields can contain quotes
// or backslashes. Unicode (e.g. °C) is emitted as UTF-8.
fn quoted(out: &mut Payload, text: &str) -> Result<(), Error> {
    out.push('"').map_err(|_| Error::BufIsFull)?;
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\"").map_err(|_| Error::BufIsFull)?,
            '\\' => out.push_str("\\\\").map_err(|_| Error::BufIsFull)?,
            c if u32::from(c) < 0x20 => write!(out,"\\u{:04x}",u32::from(c)).map_err(|_| Error::BufIsFull)?,
            c => out.push(c).map_err(|_| Error::BufIsFull)?,
        }
    }
    out.push('"').map_err(|_| Error::BufIsFull)
}
fn field(out: &mut Payload, key: &str, value: &str) -> Result<(), Error> {
    out.push(',').map_err(|_| Error::BufIsFull)?;
    quoted(out,key)?;
    out.push(':').map_err(|_| Error::BufIsFull)?;
    quoted(out,value)
}
fn options(out: &mut Payload, values: &str) -> Result<(),Error> {
    out.push_str(",\"options\":[").map_err(|_| Error::BufIsFull)?;
    for (i,pair) in values.split(';').enumerate() {
        let (name,_) = pair.split_once('=').ok_or(Error::ParseError)?;
        if i != 0 { out.push(',').map_err(|_| Error::BufIsFull)?; }
        quoted(out,name)?;
    }
    out.push(']').map_err(|_| Error::BufIsFull)
}
/// The MQTT state topics remain exactly the ones used by the telemetry task.
/// Only validated rw metadata creates a command_topic and a writable platform.
/// Each command must still pass the independent CAN write whitelist.
pub fn config(prefix: &str, device: &DeviceId, p: &DataPoint<'_>) -> Result<Payload, Error> {
    let key = Key::from_point(p)?;
    let global = wire::topic(prefix,"availability")?;
    let state = wire::topic(&wire::topic(prefix,"data")?,p.name)?;
    let valid = wire::topic(&wire::topic(prefix,"valid")?,p.name)?;
    let mut out = Payload::new();
    out.push_str("{\"name\":").map_err(|_| Error::BufIsFull)?;
    quoted(&mut out,p.name)?;
    let mut unique = String::<61>::new();
    write!(&mut unique,"{device}_{}",p.name).map_err(|_| Error::BufIsFull)?;
    field(&mut out,"unique_id",&unique)?;
    let mut entity = String::<70>::new();
    write!(&mut entity,"{}.tecalor_",key.domain.as_str()).map_err(|_| Error::BufIsFull)?;
    for b in p.name.bytes() {
        entity.push(b.to_ascii_lowercase() as char).map_err(|_| Error::BufIsFull)?;
    }
    // Home Assistant retains the user's entity ID on subsequent discovery.
    field(&mut out,"default_entity_id",&entity)?;
    field(&mut out,"state_topic",&state)?;
    out.push_str(",\"qos\":1,\"availability\":[{\"topic\":").map_err(|_| Error::BufIsFull)?;
    quoted(&mut out,&global)?;
    out.push_str("},{\"topic\":").map_err(|_| Error::BufIsFull)?;
    quoted(&mut out,&valid)?;
    if key.domain.writable() {
        out.push_str("},{\"topic\":").map_err(|_| Error::BufIsFull)?;
        quoted(&mut out,&wire::topic(prefix,"write_available")?)?;
    }
    out.push_str("}],\"availability_mode\":\"all\",\"device\":{\"identifiers\":[").map_err(|_| Error::BufIsFull)?;
    quoted(&mut out,device)?;
    out.push_str("],\"name\":\"Tecalor TTF10\",\"manufacturer\":\"Tecalor\",\"model\":\"TTF 10 cool\"}").map_err(|_| Error::BufIsFull)?;

    if key.domain.writable() {
        let command = wire::topic(&wire::topic(prefix,"set")?,p.name)?;
        field(&mut out,"command_topic",&command)?;
        out.push_str(",\"optimistic\":false,\"retain\":false").map_err(|_| Error::BufIsFull)?;
        match key.domain {
            Domain::Number => {
                let (lo,hi) = p.write_range.ok_or(Error::ParseError)?;
                write!(&mut out,",\"min\":{lo},\"max\":{hi},\"step\":0.1,\"mode\":\"box\"")
                    .map_err(|_| Error::BufIsFull)?;
                field(&mut out,"unit_of_measurement",p.unit)?;
                if p.unit == "°C" { field(&mut out,"device_class","temperature")?; }
            }
            Domain::Select => options(&mut out,p.values)?,
            Domain::Switch => {
                field(&mut out,"payload_on","on")?;
                field(&mut out,"payload_off","off")?;
                field(&mut out,"state_on","on")?;
                field(&mut out,"state_off","off")?;
            }
            _ => return Err(Error::ParseError),
        }
        out.push('}').map_err(|_| Error::BufIsFull)?;
        return Ok(out);
    }
    match p.format {
        Format::Bool => {
            field(&mut out,"payload_on","on")?;
            field(&mut out,"payload_off","off")?;
            // These are actual running states, not controllable switches.
            if matches!(p.name,"compressor_running" | "charging_pump_running") {
                field(&mut out,"device_class","running")?;
            }
        }
        Format::Enum => {
            field(&mut out,"device_class","enum")?;
            options(&mut out,p.values)?;
        }
        Format::I16 | Format::U16 => {
            if !p.unit.is_empty() { field(&mut out,"unit_of_measurement",p.unit)?; }
            let measured = !p.writable && !p.name.contains("_target_") && !p.name.ends_with("_setting");
            match p.unit {
                "°C" => {
                    field(&mut out,"device_class","temperature")?;
                    if measured { field(&mut out,"state_class","measurement")?; }
                }
                "%" if p.name == "room_humidity" => {
                    field(&mut out,"device_class","humidity")?;
                    if measured { field(&mut out,"state_class","measurement")?; }
                }
                "h" => { field(&mut out,"device_class","duration")?; }
                _ => {}
            }
            // Runtime is a 16-bit counter with not-yet-established rollover
            // semantics; deliberately do not assign total_increasing.
            if p.name == "error_code" { field(&mut out,"entity_category","diagnostic")?; }
        }
        Format::Hex => {}
    }
    out.push('}').map_err(|_| Error::BufIsFull)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    const TEMP: &str = "$mqtt-data,passive,outdoor_temperature,180,60790c,3,i16,0.1,°C,400,8000,-,-,r,-,-";
    const RUN: &str = "$mqtt-data,passive,compressor_running,601,600152,3,bool,1,,540,-,0100,-,r,-,-";
    const MODE: &str = "$mqtt-data,poll,operating_mode,301,0112,300,enum,1,,900,8000,-,off=0100;auto=0b00;day=0300;night=0400,rw,-,-";
    #[test]
    fn temperature_config_and_topics() {
        let id = device_id(&[0xdc,6,0x75,0x66,0x87,0xac]);
        assert_eq!(id.as_str(),"espcand_dc06756687ac");
        let p = DataPoint::parse(TEMP).unwrap();
        let k = Key::from_point(&p).unwrap();
        assert_eq!(k.topic(&id).unwrap().as_str(),"homeassistant/sensor/espcand_dc06756687ac_outdoor_temperature/config");
        let payload = config("tecalor/",&id,&p).unwrap();
        assert!(payload.contains("\"state_topic\":\"tecalor/data/outdoor_temperature\""));
        assert!(payload.contains("\"availability_mode\":\"all\""));
        assert!(payload.contains("\"topic\":\"tecalor/valid/outdoor_temperature\""));
        assert!(payload.contains("\"unit_of_measurement\":\"°C\""));
        assert!(payload.contains("\"state_class\":\"measurement\""));
        assert!(!payload.contains("command_topic"));
    }
    #[test]
    fn running_read_only_and_mode_select() {
        let id = device_id(&[0,1,2,3,4,5]);
        let run = DataPoint::parse(RUN).unwrap();
        let mode = DataPoint::parse(MODE).unwrap();
        assert_eq!(Key::from_point(&run).unwrap().domain,Domain::BinarySensor);
        assert!(config("tecalor",&id,&run).unwrap().contains("\"payload_on\":\"on\""));
        assert_eq!(Key::from_point(&mode).unwrap().domain,Domain::Select);
        let payload = config("tecalor",&id,&mode).unwrap();
        assert!(payload.contains("\"options\":[\"off\",\"auto\",\"day\",\"night\"]"));
        assert!(payload.contains("\"command_topic\":\"tecalor/set/operating_mode\""));
        assert!(payload.contains("\"optimistic\":false"));
        assert!(payload.contains("\"retain\":false"));
        assert!(payload.contains("\"topic\":\"tecalor/write_available\""));
    }
    #[test]
    fn number_and_switch() {
        let id = device_id(&[0,1,2,3,4,5]);
        let p = DataPoint::parse("$mqtt-data,poll,dhw_temperature_setting,180,0013,300,i16,0.1,°C,900,8000,-,-,rw,45,50").unwrap();
        assert_eq!(Key::from_point(&p).unwrap().domain,Domain::Number);
        let payload = config("tecalor",&id,&p).unwrap();
        assert!(payload.contains("\"min\":45,\"max\":50,\"step\":0.1"));
        assert!(payload.contains("\"command_topic\":\"tecalor/set/dhw_temperature_setting\""));
        let p = DataPoint::parse("$mqtt-data,poll,cooling_enabled,180,025f,300,enum,1,,900,8000,-,off=0000;on=0100,rw,-,-").unwrap();
        assert_eq!(Key::from_point(&p).unwrap().domain,Domain::Switch);
        let payload = config("tecalor",&id,&p).unwrap();
        assert!(payload.contains("\"payload_on\":\"on\""));
        assert!(payload.contains("\"state_off\":\"off\""));
    }
    #[test]
    fn escaped_json_and_capacity() {
        let id = device_id(&[0,1,2,3,4,5]);
        let p = DataPoint::parse(TEMP).unwrap();
        let payload = config("some\"\\prefix",&id,&p).unwrap();
        assert!(payload.contains(r#"some\"\\prefix/data/outdoor_temperature"#));
        let prefix = core::str::from_utf8(&[b'\\';80]).unwrap();
        let row = "$mqtt-data,poll,abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMN,180,0100,300,enum,1,,900,8000,-,abcdefghijklmnop=0000;bcdefghijklmnopq=0001;repeat=0002;r3=0003;r4=0004;r5=0005;r6=0006;r7=0007,r,-,-";
        let p = DataPoint::parse(row).unwrap();
        let payload = config(&prefix,&id,&p).unwrap();
        assert!(payload.len() > 512);
        let topic = Key::from_point(&p).unwrap().topic(&id).unwrap();
        let h = wire::publish_prefix(&topic,payload.len(),1,true).unwrap();
        assert_eq!(h[0],0x33);
    }
    #[test]
    fn registry_forgets_only_removed_or_changed_domain() {
        let p = DataPoint::parse(TEMP).unwrap();
        let mut r = Registry::default();
        let k = Key::from_point(&p).unwrap();
        r.remember(k.clone()).unwrap();
        r.remember(k.clone()).unwrap();
        assert!(r.removed(|x| x == &k).is_none());
        let tombstone = r.removed(|_| false).unwrap();
        assert_eq!(tombstone,k);
        r.forget(&tombstone);
        assert!(r.removed(|_| false).is_none());
    }
}
