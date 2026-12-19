//! Strict MQTT value conversion for the validated Elster write whitelist.
//! No CAN access here. Only DataPoint::parse can authorize an rw definition.
use crate::{mqtt_config::{DataPoint,Format,Source}, elster::{self, Encoded}, telemetry::Name};

pub fn target(p: &DataPoint<'_>, value: &str) -> Option<(u16,u16,u16)> {
    if !p.writable || value.is_empty() || value.len() > 48 || value.trim() != value { return None; }
    let Source::Poll { receiver,index,.. } = p.source else { return None; };
    let raw = match p.format {
        Format::Enum => p.values.split(';').find_map(|s| {
            let (name,raw) = s.split_once('=')?;
            if name != value { return None; }
            u16::from_str_radix(raw,16).ok()
        })?,
        Format::I16 | Format::U16 => {
            let (lo,hi) = p.write_range?;
            let v: f64 = value.parse().ok()?;
            if !v.is_finite() || v < lo || v > hi || p.scale != 0.1 { return None; }
            let scaled = v * 10.0;
            let n = (scaled+0.5) as u16;
            // Do not silently round. All allowed temperature writes are positive.
            let delta = scaled - f64::from(n);
            if delta < -0.000001 || delta > 0.000001 { return None; }
            n
        }
        _ => return None,
    };
    if raw == 0x8000 || p.invalid == Some(raw) { return None; }
    // Defense in depth: validate write authorization independently of caller.
    let allowed = match (receiver,index) {
        (0x180,0x0013) => (450..=500).contains(&raw),
        (0x301,0x0005) => (150..=240).contains(&raw),
        (0x301,0x0008) => (120..=220).contains(&raw),
        (0x301,0x0112) => matches!(raw,0x0100|0x0b00|0x0300|0x0400),
        (0x180,0x025f) => matches!(raw,0|0x0100),
        _ => false,
    };
    allowed.then_some((receiver,index,raw))
}

#[derive(Clone)]
pub(crate) struct Job {
    pub name: Name,
    pub source: u16,
    pub receiver: u16,
    pub index: u16,
    pub target: u16,
    pub until: u64,
    pub in_flight: bool,
}
impl Job {
    pub fn frame(&self) -> Option<Encoded> {
        elster::encode_write(self.source,self.receiver,self.index,self.target,elster::Format::Long)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_temperature_and_bounds() {
        let p = DataPoint::parse("$mqtt-data,poll,room_day_target_temperature,301,0005,300,i16,0.1,°C,900,8000,-,-,rw,15,24").unwrap();
        assert_eq!(target(&p,"21.5"),Some((0x301,5,215)));
        assert_eq!(target(&p,"21.0"),Some((0x301,5,210)));
        for v in ["21.55","14.9","24.1","NaN","inf"," 21","21 ","","0x00D7"] {
            assert_eq!(target(&p,v),None,"{v}");
        }
        let p = DataPoint::parse("$mqtt-data,poll,room_temperature,301,0011,300,i16,0.1,°C,900,8000,-,-,r,-,-").unwrap();
        assert_eq!(target(&p,"21.5"),None);
    }
    #[test]
    fn enum_whitelist() {
        let mode = DataPoint::parse("$mqtt-data,poll,operating_mode,301,0112,300,enum,1,,900,8000,-,off=0100;auto=0b00;day=0300;night=0400,rw,-,-").unwrap();
        let cool = DataPoint::parse("$mqtt-data,poll,cooling_enabled,180,025f,300,enum,1,,900,8000,-,off=0000;on=0100,rw,-,-").unwrap();
        assert_eq!(target(&mode,"auto"),Some((0x301,0x112,0xb00)));
        assert_eq!(target(&cool,"on"),Some((0x180,0x25f,0x100)));
        assert_eq!(target(&cool,"off"),Some((0x180,0x25f,0)));
        assert!(target(&mode,"on").is_none());
        assert!(target(&mode,"2816").is_none());
    }
}
