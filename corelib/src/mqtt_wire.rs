//! Bounded MQTT 3.1.1 wire codec for publish and command subscription.
//! CONNECT (clean session, LWT), CONNACK, QoS 1 PUBLISH/PUBACK and PING.
//! SUBSCRIBE one command filter, inbound QoS 0/1 PUBLISH; no session recovery.
//! Protocol reference: OASIS MQTT Version 3.1.1, sections 2 and 3.
use crate::{Error, mqtt_config::Host};
use heapless::{String, Vec};

pub const KEEP_ALIVE_SECONDS: u16 = 30;
pub const PINGREQ: [u8; 2] = [0xc0, 0];
pub const PINGRESP: [u8; 2] = [0xd0, 0];
pub const PACKET_CAPACITY: usize = 512;
pub type Packet = Vec<u8, PACKET_CAPACITY>;
pub type Topic = String<160>;

fn push(out: &mut Packet, b: u8) -> Result<(), Error> {
    out.push(b).map_err(|_| Error::BufIsFull)
}
fn append(out: &mut Packet, bytes: &[u8]) -> Result<(), Error> {
    out.extend_from_slice(bytes).map_err(|_| Error::BufIsFull)
}
fn field(out: &mut Packet, bytes: &[u8]) -> Result<(), Error> {
    let len = u16::try_from(bytes.len()).map_err(|_| Error::BufIsFull)?;
    append(out, &len.to_be_bytes())?;
    append(out, bytes)
}
fn header(kind: u8, mut remaining: usize) -> Result<Packet, Error> {
    if remaining > 268_435_455 { return Err(Error::BufIsFull); }
    let mut out = Packet::new();
    push(&mut out, kind)?;
    loop {
        let digit = (remaining % 128) as u8;
        remaining /= 128;
        push(&mut out, digit | if remaining != 0 { 0x80 } else { 0 })?;
        if remaining == 0 { return Ok(out); }
    }
}

fn valid_string(s: &str) -> bool {
    !s.chars().any(|c| {
        let n = c as u32;
        c.is_control() || (0xfdd0..=0xfdef).contains(&n) || (n & 0xffff) >= 0xfffe
    })
}
fn valid_topic(s: &str) -> bool {
    !s.is_empty() && valid_string(s) && !s.chars().any(|c| c == '+' || c == '#')
}
pub fn topic(prefix: &str, leaf: &str) -> Result<Topic, Error> {
    if !valid_topic(prefix) || !valid_topic(leaf) || leaf.contains('/') {
        return Err(Error::ParseError);
    }
    let mut topic = Topic::new();
    topic.push_str(prefix).map_err(|_| Error::BufIsFull)?;
    if !prefix.ends_with('/') { topic.push('/').map_err(|_| Error::BufIsFull)?; }
    topic.push_str(leaf).map_err(|_| Error::BufIsFull)?;
    Ok(topic)
}

/// CONNECT with a retained QoS 1 Last Will, payload "offline".
/// Never log or display the returned packet: it contains the credentials.
pub fn connect(host: &Host, availability: &str) -> Result<Packet, Error> {
    if host.client_id.is_empty() || !valid_string(&host.client_id)
        || !valid_string(&host.user) || !valid_topic(availability)
        || (host.user.is_empty() && !host.password.is_empty()) {
        return Err(Error::ParseError);
    }
    let has_user = !host.user.is_empty();
    let has_password = !host.password.is_empty();
    // An explicitly empty password is represented by an empty binary string
    // when a username is configured. No credentials in anonymous mode.
    let flags = 0x2e | if has_user { 0xc0 } else { 0 };
    let will_payload = b"offline";
    let remaining = 10 + 2 + host.client_id.len() + 2 + availability.len()
        + 2 + will_payload.len()
        + if has_user { 2 + host.user.len() + 2 + host.password.len() } else { 0 };
    debug_assert!(!has_password || has_user);
    let mut out = header(0x10, remaining)?;
    append(&mut out, b"\x00\x04MQTT\x04")?;
    push(&mut out, flags)?;
    append(&mut out, &KEEP_ALIVE_SECONDS.to_be_bytes())?;
    field(&mut out, host.client_id.as_bytes())?;
    field(&mut out, availability.as_bytes())?;
    field(&mut out, will_payload)?;
    if has_user {
        field(&mut out, host.user.as_bytes())?;
        field(&mut out, host.password.as_bytes())?;
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnAck {
    Accepted, ProtocolVersion, ClientId, Unavailable, Credentials, Unauthorized, Invalid,
}
pub fn connack(bytes: &[u8; 4]) -> ConnAck {
    // Clean Session -> Session Present must be zero.
    if bytes[..3] != [0x20, 2, 0] { return ConnAck::Invalid; }
    match bytes[3] {
        0 => ConnAck::Accepted, 1 => ConnAck::ProtocolVersion, 2 => ConnAck::ClientId,
        3 => ConnAck::Unavailable, 4 => ConnAck::Credentials, 5 => ConnAck::Unauthorized,
        _ => ConnAck::Invalid,
    }
}

/// QoS 1 prefix, containing the complete MQTT fixed/variable headers.
/// The caller must send exactly payload_len bytes immediately afterwards,
/// then await the PUBACK. This permits bounded streaming of larger payloads.
pub fn publish_prefix(topic: &str, payload_len: usize, id: u16, retain: bool) -> Result<Packet, Error> {
    if id == 0 || !valid_topic(topic) { return Err(Error::ParseError); }
    let remaining = 4usize.checked_add(topic.len()).and_then(|n| n.checked_add(payload_len))
        .ok_or(Error::BufIsFull)?;
    let mut out = header(if retain { 0x33 } else { 0x32 }, remaining)?;
    field(&mut out, topic.as_bytes())?;
    append(&mut out, &id.to_be_bytes())?;
    Ok(out)
}

/// A fresh QoS 1 publication (one in flight) for small payloads.
pub fn publish(topic: &str, payload: &[u8], id: u16, retain: bool) -> Result<Packet, Error> {
    let mut out = publish_prefix(topic,payload.len(),id,retain)?;
    append(&mut out, payload)?;
    Ok(out)
}
pub fn puback(bytes: &[u8; 4], id: u16) -> bool {
    id != 0 && bytes[..2] == [0x40, 2] && bytes[2..] == id.to_be_bytes()
}
pub fn next_id(id: u16) -> u16 { if id == u16::MAX { 1 } else { id + 1 } }

/// One bounded subscription; only one leaf below the configured command base.
pub fn subscribe(base: &str, id: u16) -> Result<Packet, Error> {
    if id == 0 || !valid_topic(base) { return Err(Error::ParseError); }
    let mut filter = Topic::new();
    filter.push_str(base).map_err(|_| Error::BufIsFull)?;
    filter.push_str("/+").map_err(|_| Error::BufIsFull)?;
    let mut out = header(0x82,2+2+filter.len()+1)?;
    append(&mut out,&id.to_be_bytes())?;
    field(&mut out,filter.as_bytes())?;
    push(&mut out,1)?;
    Ok(out)
}
pub fn suback(body: &[u8], id: u16) -> bool {
    id != 0 && body.len()==3 && body[..2]==id.to_be_bytes() && matches!(body[2],0|1)
}
pub struct Incoming<'a> {
    pub topic: &'a str,
    pub payload: &'a [u8],
    pub id: Option<u16>,
    pub retained: bool,
    pub duplicate: bool,
}
/// Parse complete PUBLISH body (without fixed header or remaining-length bytes).
/// Only QoS 0/1 are allowed by the subscription.
pub fn incoming(first: u8, body: &[u8]) -> Result<Incoming<'_>, Error> {
    if first >> 4 != 3 || body.len() < 2 { return Err(Error::ParseError); }
    let qos = (first >> 1)&3;
    if qos>1 { return Err(Error::ParseError); }
    let len = usize::from(u16::from_be_bytes([body[0],body[1]]));
    let end = 2+len;
    let topic = core::str::from_utf8(body.get(2..end).ok_or(Error::ParseError)?).map_err(|_| Error::ParseError)?;
    if !valid_topic(topic) { return Err(Error::ParseError); }
    let (id,offset) = if qos==1 {
        let bytes = body.get(end..end+2).ok_or(Error::ParseError)?;
        let id = u16::from_be_bytes([bytes[0],bytes[1]]);
        if id==0 { return Err(Error::ParseError); }
        (Some(id),end+2)
    } else { (None,end) };
    Ok(Incoming { topic, payload:&body[offset..], id, retained:first&1!=0, duplicate:first&8!=0 })
}
pub fn acknowledge(id: u16) -> [u8;4] {
    let [a,b] = id.to_be_bytes();
    [0x40,2,a,b]
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn anonymous_connect() {
        let host = Host::default();
        let topic = topic(&host.topic, "availability").unwrap();
        let packet = connect(&host, &topic).unwrap();
        assert_eq!(packet.as_slice(), b"\x10\x32\x00\x04MQTT\x04\x2e\x00\x1e\x00\x07espcand\x00\x14tecalor/availability\x00\x07offline");
    }
    #[test]
    fn authenticated_connect_and_length() {
        let mut host = Host::default();
        host.set("user", "u").unwrap();
        host.set("password", "test").unwrap();
        let packet = connect(&host, "tecalor/availability").unwrap();
        assert_eq!(packet[1], 59);
        assert_eq!(packet[9], 0xee);
        assert!(packet.ends_with(b"\x00\x01u\x00\x04test"));
        host.set("password", core::str::from_utf8(&[b'x'; 96]).unwrap()).unwrap();
        let packet = connect(&host, "tecalor/availability").unwrap();
        assert_eq!(packet[1], 0x80 | (151 % 128));
        assert_eq!(packet[2], 151 / 128);
        assert_eq!(packet.len(), 154);
        host.set("user", "").unwrap();
        assert!(connect(&host, "tecalor/availability").is_err());
    }
    #[test]
    fn publisher_and_ack() {
        let p = publish("tecalor/test", b"42", 0x1234, false).unwrap();
        assert_eq!(p.as_slice(), b"\x32\x12\x00\x0ctecalor/test\x12\x3442");
        assert_eq!(publish("tecalor/availability", b"online", 1, true).unwrap()[0], 0x33);
        assert!(puback(&[0x40,2,0x12,0x34],0x1234));
        assert!(!puback(&[0x40,2,0x12,0x35],0x1234));
        assert!(publish("tecalor/#", b"x", 1, false).is_err());
        assert!(publish("tecalor/test", b"x", 0, false).is_err());
        assert_eq!(next_id(65535), 1);
    }
    #[test]
    fn subscribe_and_parse_commands() {
        let sub = subscribe("tecalor/set",0x1234).unwrap();
        assert_eq!(sub.as_slice(),b"\x82\x12\x12\x34\x00\x0dtecalor/set/+\x01");
        assert!(suback(&[0x12,0x34,1],0x1234));
        assert!(!suback(&[0x12,0x34,0x80],0x1234));
        let p = incoming(0x33,b"\x00\x0ftecalor/set/foo\x12\x34on").unwrap();
        assert_eq!(p.topic,"tecalor/set/foo");
        assert_eq!(p.payload,b"on");
        assert_eq!(p.id,Some(0x1234));
        assert!(p.retained);
        assert!(incoming(0x36,b"\x00\x0ftecalor/set/foo").is_err());
        assert!(incoming(0x32,b"\x00\x0ftecalor/set/foo\x00\x00").is_err());
        let p = incoming(0x3a,b"\x00\x0ftecalor/set/foo\x12\x34off").unwrap();
        assert!(p.duplicate);
        assert_eq!(acknowledge(p.id.unwrap()),[0x40,2,0x12,0x34]);
        let p = incoming(0x30,b"\x00\x0ftecalor/set/foo21.5").unwrap();
        assert_eq!(p.id,None);
        assert_eq!(p.payload,b"21.5");
    }
    #[test]
    fn streaming_publish_prefix() {
        let payload = [b'x'; 800];
        let h = publish_prefix("homeassistant/sensor/test/config",payload.len(),0x1234,true).unwrap();
        assert_eq!(h[0],0x33);
        let remaining = 4+"homeassistant/sensor/test/config".len()+payload.len();
        assert_eq!(h[1],0x80 | (remaining % 128) as u8);
        assert_eq!(h[2],(remaining / 128) as u8);
        assert!(h.ends_with(b"homeassistant/sensor/test/config\x12\x34"));
        assert_eq!(h.len()+payload.len(),remaining+3);
        assert!(publish("homeassistant/sensor/test/config",&payload,0x1234,true).is_err());
    }
    #[test]
    fn connack_and_topics() {
        assert_eq!(connack(&[0x20,2,0,0]), ConnAck::Accepted);
        assert_eq!(connack(&[0x20,2,0,4]), ConnAck::Credentials);
        assert_eq!(connack(&[0x20,2,0,5]), ConnAck::Unauthorized);
        assert_eq!(connack(&[0x20,2,1,0]), ConnAck::Invalid);
        assert_eq!(connack(&[0x20,2,0,6]), ConnAck::Invalid);
        assert_eq!(topic("tecalor/", "test").unwrap().as_str(), "tecalor/test");
        assert!(topic("tecalor/+", "test").is_err());
    }
}
