// Configuration protocol and MQTT client commands. CAN analysis stays active in both modes.
use core::fmt::Write;
use corelib::{Error, mqtt_config::{self as mqtt, DataPoint, Line, Mode, MqttConfig, Points, MAX_POINTS}};
use crate::ConfigReplies;

pub fn is_command(s: &str) -> bool {
    s.starts_with("$mqtt,") || s == "$mqtt?" || s.starts_with("$mqtt-data") || s.starts_with("$mode,") || s == "$mode?"
}
static STAGING: static_cell::StaticCell<Points> = static_cell::StaticCell::new();
pub struct Upload {
    expected: Option<usize>,
    own_id: Option<u16>,
    staged: &'static mut Points,
}
impl Upload {
    pub fn new() -> Self {
        Self { expected: None, own_id: None, staged: STAGING.init_with(Points::new) }
    }
    pub fn cancel(&mut self) { self.expected = None; self.own_id = None; self.staged.clear(); }
    pub fn active(&self) -> bool { self.expected.is_some() }
}

pub async fn send(channel: &ConfigReplies, text: &str) {
    if let Ok(row) = mqtt::line(text) { channel.send(row).await; }
}

async fn value(channel: &ConfigReplies, key: &str, value: &str) {
    let mut row = Line::new();
    if write!(&mut row,"$mqtt!,{key},{value}").is_ok() { channel.send(row).await; }
}

pub async fn describe(cfg: &MqttConfig, channel: &ConfigReplies, include_points: bool) {
    let mut row = Line::new();
    let _ = write!(&mut row,"$mode!,{}",cfg.mode.as_str()); channel.send(row).await;
    value(channel,"host",&cfg.host.host).await;
    let mut port = Line::new(); let _ = write!(&mut port,"{}",cfg.host.port);
    value(channel,"port",&port).await;
    value(channel,"user",&cfg.host.user).await;
    value(channel,"password_set",if cfg.host.password.is_empty() {"0"} else {"1"}).await;
    value(channel,"client_id",&cfg.host.client_id).await;
    value(channel,"topic",&cfg.host.topic).await;
    let mut own = Line::new(); let _ = write!(&mut own,"{:03X}",cfg.host.own_id);
    value(channel,"own_id",&own).await;
    count(cfg,channel).await;
    if include_points { list(cfg,channel).await; }
}
async fn count(cfg: &MqttConfig, channel: &ConfigReplies) {
    let mut row = Line::new();
    let _ = write!(&mut row,"$mqtt-data!,count,{},{}",cfg.points.len(),MAX_POINTS);
    channel.send(row).await;
}
async fn list(cfg: &MqttConfig, channel: &ConfigReplies) {
    for point in &cfg.points {
        // Point rows contain no credentials.
        channel.send(point.clone()).await;
    }
    send(channel,"$mqtt-data!,end").await;
}

pub async fn handle(cfg: &mut MqttConfig, upload: &mut Upload, cmd: &str, channel: &ConfigReplies, telemetry: &crate::telemetry::Telemetry) {
    let before = crate::mqtt_client::Settings::from_config(cfg);
    let result = command(cfg,upload,cmd,channel).await;
    let after = crate::mqtt_client::Settings::from_config(cfg);
    if result.is_ok() { telemetry.configure(cfg); }
    if before != after { crate::mqtt_client::configure(after); }
    if result.is_err() {
        // All errors during upload abort staging, never mutate live points.
        upload.cancel();
        send(channel,"$mqtt!,error").await;
    }
}
async fn command(cfg: &mut MqttConfig, upload: &mut Upload, cmd: &str, channel: &ConfigReplies) -> Result<(), Error> {
    let bad = || Error::ParseError;
    match cmd {
        "$mqtt-data,abort" => { upload.cancel(); send(channel,"$mqtt-data!,aborted").await; }
        "$mqtt-data,commit" => {
            if upload.expected != Some(upload.staged.len()) { return Err(bad()); }
            // Same fixed capacity, checked count, no await during replacement.
            let own_id = upload.own_id.unwrap_or(cfg.host.own_id);
            if upload.staged.iter().any(|row| matches!(DataPoint::parse(row).map(|p| p.source),
                Ok(mqtt::Source::Poll { receiver,.. }) if receiver == own_id)) { return Err(bad()); }
            cfg.host.own_id = own_id;
            cfg.points.clear();
            for point in upload.staged.iter() {
                let _ = cfg.points.push(point.clone());
            }
            upload.cancel();
            send(channel,"$mqtt-data!,committed").await;
        }
        _ if upload.active() => {
            if !cmd.starts_with("$mqtt-data,passive,") && !cmd.starts_with("$mqtt-data,poll,") { return Err(bad()); }
            if upload.staged.len() >= upload.expected.unwrap() { return Err(bad()); }
            mqtt::add_point(&mut *upload.staged,cmd,false)?;
            let mut row = Line::new();
            write!(&mut row,"$mqtt-data!,staged,{}",upload.staged.len()).map_err(|_| bad())?;
            channel.send(row).await;
        }
        "$mqtt-data?" => { count(cfg,channel).await; list(cfg,channel).await; }
        "$mqtt-data,count?" => count(cfg,channel).await,
        "$mqtt-data,clear" => { cfg.points.clear(); send(channel,"$mqtt-data!,cleared").await; }
        "$mqtt?" => { describe(cfg,channel,false).await; send(channel,"$mqtt!,end").await; }
        "$mqtt,status?" => channel.send(crate::mqtt_client::status_line()).await,
        "$mqtt,discovery" => {
            if crate::mqtt_client::request_discovery() {
                send(channel,"$mqtt!,discovery,queued").await;
            } else {
                send(channel,"$mqtt!,discovery,not_connected").await;
            }
        }
        "$mqtt,test" => {
            if crate::mqtt_client::request_test() {
                send(channel,"$mqtt!,test,queued").await;
            } else {
                send(channel,"$mqtt!,test,not_connected").await;
            }
        }
        "$mqtt,clear" => {
            let own_id = cfg.host.own_id;
            cfg.host = mqtt::Host::default();
            cfg.host.own_id = own_id;
            send(channel,"$mqtt!,cleared").await;
        }
        "$mode?" => {
            let mut row = Line::new();
            write!(&mut row,"$mode!,{}",cfg.mode.as_str()).map_err(|_| bad())?;
            channel.send(row).await;
        }
        _ if cmd.starts_with("$mode,") => {
            cfg.mode = Mode::parse(&cmd[6..])?;
            let mut row = Line::new();
            write!(&mut row,"$mode!,{}",cfg.mode.as_str()).map_err(|_| bad())?;
            channel.send(row).await;
        }
        _ if cmd.starts_with("$mqtt-data,begin,") => {
            let args = cmd.strip_prefix("$mqtt-data,begin,").unwrap();
            let (n,id) = args.split_once(',').map_or((args,None), |(n,id)| (n,Some(id)));
            let n: usize = n.parse().map_err(|_| bad())?;
            if let Some(id) = id {
                let mut host = cfg.host.clone();
                host.set("own_id",id)?;
                upload.own_id = Some(host.own_id);
            }
            if n > MAX_POINTS { return Err(bad()); }
            upload.expected = Some(n);
            upload.staged.clear();
            send(channel,"$mqtt-data!,ready").await;
        }
        _ if cmd.starts_with("$mqtt-data,delete,") => {
            let name = cmd.strip_prefix("$mqtt-data,delete,").unwrap();
            let i = cfg.points.iter().position(|p| DataPoint::parse(p).is_ok_and(|d| d.name == name)).ok_or_else(bad)?;
            cfg.points.remove(i);
            send(channel,"$mqtt-data!,deleted").await;
        }
        _ if cmd.starts_with("$mqtt-data,") => {
            if matches!(DataPoint::parse(cmd)?.source, mqtt::Source::Poll { receiver,.. } if receiver == cfg.host.own_id) {
                return Err(bad());
            }
            mqtt::add_point(&mut cfg.points,cmd,true)?;
            send(channel,"$mqtt-data!,ok").await;
        }
        _ if cmd.starts_with("$mqtt,") => {
            let (k,v) = cmd[6..].split_once(',').ok_or_else(bad)?;
            let mut host = cfg.host.clone();
            host.set(k,v)?;
            if cfg.points.iter().any(|row| matches!(DataPoint::parse(row).map(|p|p.source),
                Ok(mqtt::Source::Poll { receiver,.. }) if receiver == host.own_id)) { return Err(bad()); }
            cfg.host = host;
            send(channel,"$mqtt!,ok").await;
        }
        _ => return Err(bad()),
    }
    Ok(())
}
