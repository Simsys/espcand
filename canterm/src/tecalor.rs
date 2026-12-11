use std::time::{Duration, Instant};
use ratatui::{Frame, layout::Rect, style::Stylize, widgets::{Block, List, ListItem}};

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Parameter {
    name: String,
    can_id: Option<u32>,
    prefix: Option<Vec<u8>>,
    #[serde(default = "default_offset")]
    offset: usize,
    #[serde(default)]
    unsigned: bool,
    scale: f64,
    unit: String,
    invalid: Option<u16>,
}
fn default_offset() -> usize { 3 }

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Parameters { parameter: Vec<Parameter> }

#[derive(Debug, Default)]
pub struct Tecalor {
    parameters: Vec<Parameter>,
    values: Vec<Option<(f64, Instant)>>,
}

impl Tecalor {
    pub fn from_toml(text: &str) -> color_eyre::Result<Self> {
        let Parameters { parameter: parameters } = toml::from_str(text)?;
        for p in &parameters {
            color_eyre::eyre::ensure!(p.offset <= 5 && p.scale.is_finite(), "Invalid offset/scale: {}", p.name);
            match (p.can_id, &p.prefix) {
                (Some(id), Some(prefix)) if id <= 0x7ff && !prefix.is_empty() && prefix.len() <= p.offset => {},
                (None, None) => {},
                _ => {
                    color_eyre::eyre::bail!("Invalid CAN ID/prefix: {}", p.name);
                }            
            }
        }
        let values = vec![None; parameters.len()];
        Ok(Self { parameters, values })
    }

    pub fn receive(&mut self, line: &str) {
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
            *value = if p.invalid == Some(raw) { None } else {
                let number = if p.unsigned { raw as f64 } else { raw as i16 as f64 };
                Some((number * p.scale, Instant::now()))
            };
        }
    }

    pub fn reset(&mut self) { self.values.fill(None); }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let mut rows: Vec<ListItem> = self.parameters.iter().zip(self.values.iter()).map(|(p, value)| {
            let name = &p.name;
            match value {
                Some((raw, time)) => {
                    let stale = time.elapsed() > Duration::from_secs(120);
                    let item = ListItem::new(format!("{name:<17} {:>6.1} {}{}", raw, p.unit, if stale { " !" } else { "" }));
                    if stale { item.yellow() } else { item.green() }
                }
                None => ListItem::new(format!("{name:<17}    ---")),
            }
        }).collect();
        rows.push(ListItem::new("* Zuordnung offen; ! >120 s"));
        frame.render_widget(List::new(rows).block(Block::bordered().title(" Tecalor Live Data ")), area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decode_and_ignore_other_frames() {
        let mut t = Tecalor::from_toml(include_str!("../tecalor.toml")).unwrap();
        t.receive("$rf,180,7,60790c00610000");
        assert!((t.values[0].unwrap().0 - 9.7).abs() < 1e-9);
        t.receive("$rf,301,7,c0011100ce0000");
        assert!((t.values[8].unwrap().0 - 20.6).abs() < 1e-9);
        t.receive("$rf,301,7,c1011100ff0000");
        t.receive("$rf,301,87,c0011100ff0000");
        t.receive("$rf,301,7,c0011100xx0000");
        assert!((t.values[8].unwrap().0 - 20.6).abs() < 1e-9);
        t.receive("$rf,180,7,60790cff9c0000");
        assert_eq!(t.values[0].unwrap().0, -10.0);
        t.reset();
        assert!(t.values.iter().all(Option::is_none));
    }
}
