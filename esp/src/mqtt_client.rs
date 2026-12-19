//! Independent MQTT 3.1.1 publisher task. CAN IO remains in the CAN task.
use core::{cell::Cell, fmt::Write as FmtWrite};
use corelib::{mqtt_config::{DataPoint, Host, Line, Mode, MqttConfig, MAX_POINTS}, mqtt_wire as wire, mqtt_discovery as discovery};
use embassy_futures::select::{select, select3, Either, Either3};
use embassy_net::{dns::DnsQueryType, tcp::TcpSocket, IpEndpoint, Stack};
use embassy_sync::{
    blocking_mutex::{raw::CriticalSectionRawMutex, Mutex},
    signal::Signal,
};
use embassy_time::{with_timeout, Duration, Instant, Timer};
use embedded_io_async::{Read, Write};
use crate::telemetry::Telemetry;
use corelib::telemetry::{Name, Value};

const IO_TIMEOUT: Duration = Duration::from_secs(5);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const RETRY_DELAY: Duration = Duration::from_secs(5);
const PING_PERIOD: Duration = Duration::from_secs(10);

#[derive(Clone, PartialEq)]
pub struct Settings {
    mode: Mode,
    host: Host,
}
impl Settings {
    pub fn from_config(cfg: &MqttConfig) -> Self {
        Self { mode: cfg.mode, host: cfg.host.clone() }
    }
    fn inactive_reason(&self) -> Option<&'static str> {
        if self.mode == Mode::Analysis { Some("disabled") }
        else if self.host.host.is_empty() { Some("no_host") }
        else if self.host.user.is_empty() && !self.host.password.is_empty() { Some("no_user") }
        else { None }
    }
}
static SETTINGS: Signal<CriticalSectionRawMutex, Settings> = Signal::new();
static TEST: Signal<CriticalSectionRawMutex, ()> = Signal::new();
static DISCOVER: Mutex<CriticalSectionRawMutex, Cell<u32>> = Mutex::new(Cell::new(0));
fn discovery_epoch() -> u32 { DISCOVER.lock(|c| c.get()) }
pub fn request_discovery() -> bool {
    if !is_connected() { return false; }
    DISCOVER.lock(|c| c.set(c.get().wrapping_add(1)));
    true
}

#[derive(Clone, Copy)]
struct Status {
    state: &'static str,
    error: &'static str,
    attempts: u32,
    connections: u32,
    test_acks: u32,
    last_disconnect: &'static str,
}
static STATUS: Mutex<CriticalSectionRawMutex, Cell<Status>> = Mutex::new(Cell::new(Status {
    state: "disabled", error: "none", attempts: 0, connections: 0, test_acks: 0, last_disconnect: "none",
}));

fn change_status(f: impl FnOnce(&mut Status)) {
    STATUS.lock(|cell| {
        let mut status = cell.get();
        f(&mut status);
        cell.set(status);
    });
}
fn status() -> Status { STATUS.lock(|cell| cell.get()) }
fn set_state(state: &'static str) { change_status(|s| s.state = state); }

pub fn configure(settings: Settings) {
    // The configuration task does not wait on the network.
    change_status(|s| {
        s.state = settings.inactive_reason().unwrap_or("starting");
        s.error = "none";
    });
    TEST.reset();
    SETTINGS.signal(settings);
}
pub fn is_connected() -> bool { status().state == "connected" }
pub fn request_test() -> bool {
    if status().state != "connected" { return false; }
    TEST.signal(());
    true
}
pub fn status_line() -> Line {
    let s = status();
    let mut row = Line::new();
    let _ = write!(&mut row, "$mqtt!,status,{},{},{},{},{}", s.state, s.error,
        s.attempts, s.connections, s.test_acks);
    row
}

async fn send(socket: &mut TcpSocket<'_>, packet: &[u8]) -> Result<(), &'static str> {
    with_timeout(IO_TIMEOUT, socket.write_all(packet)).await
        .map_err(|_| "send_timeout")?.map_err(|_| "send_error")
}
async fn receive(socket: &mut TcpSocket<'_>, bytes: &mut [u8]) -> Result<(), &'static str> {
    with_timeout(IO_TIMEOUT, socket.read_exact(bytes)).await
        .map_err(|_| "receive_timeout")?.map_err(|_| "receive_error")
}

async fn handshake(socket: &mut TcpSocket<'_>, host: &Host, availability: &str) -> Result<(), &'static str> {
    {
        let packet = wire::connect(host, availability).map_err(|_| "invalid_settings")?;
        send(socket, packet.as_slice()).await?;
        // Never log a CONNECT packet or any authentication field.
    }
    let mut response = [0; 4];
    receive(socket, &mut response).await?;
    use wire::ConnAck::*;
    match wire::connack(&response) {
        Accepted => Ok(()), ProtocolVersion => Err("protocol_version"),
        ClientId => Err("client_id"), Unavailable => Err("broker_unavailable"),
        Credentials => Err("credentials"), Unauthorized => Err("unauthorized"),
        Invalid => Err("invalid_connack"),
    }
}

// MQTT commands can arrive between any two acknowledgements once subscribed.
// Read exactly one bounded packet at a time; when idle, only the first byte
// is selected against a timer (no cancellation in the middle of a packet).
struct Inbound<'a> { set: &'a str, telemetry: &'static Telemetry }
impl Inbound<'_> {
    async fn dispatch(&self, socket: &mut TcpSocket<'_>, first: u8, body: &[u8]) -> Result<(), &'static str> {
        let p = wire::incoming(first,body).map_err(|_| "invalid_command_packet")?;
        if let Some(name) = p.topic.strip_prefix(self.set).and_then(|s|s.strip_prefix('/')) {
            if !name.contains('/') {
                self.telemetry.with(|e| {
                    if p.retained { e.reject_write(name,"retained_replay"); }
                    else if p.duplicate { e.reject_write(name,"duplicate"); }
                    else if let Ok(value)=core::str::from_utf8(p.payload) {
                        e.request_write(Instant::now().as_millis(),name,value);
                    } else { e.reject_write(name,"invalid_payload"); }
                });
            }
        }
        // Transport acknowledgment only; it is NOT CAN write confirmation.
        if let Some(id) = p.id { send(socket,&wire::acknowledge(id)).await?; }
        Ok(())
    }
}
async fn packet_body(socket: &mut TcpSocket<'_>, body: &mut [u8]) -> Result<usize,&'static str> {
    let mut len = 0usize;
    for shift in [0,7,14,21] {
        let mut b=[0;1];
        receive(socket,&mut b).await?;
        len |= usize::from(b[0]&127)<<shift;
        if len>body.len() { return Err("incoming_packet_too_large"); }
        if b[0]&128==0 {
            if len!=0 { receive(socket,&mut body[..len]).await?; }
            return Ok(len);
        }
    }
    Err("invalid_remaining_length")
}
#[derive(Clone,Copy)]
enum Expected { PubAck(u16), SubAck(u16), Ping }
async fn await_control(socket: &mut TcpSocket<'_>, inbound: &Inbound<'_>, expected: Expected) -> Result<(), &'static str> {
    // Bound the *whole* wait, even if the broker continuously interleaves PUBLISH.
    with_timeout(IO_TIMEOUT,async {
        let mut body=[0;wire::PACKET_CAPACITY];
        loop {
            let mut first=[0;1];
            receive(socket,&mut first).await?;
            let n=packet_body(socket,&mut body).await?;
            if first[0]>>4==3 {
                inbound.dispatch(socket,first[0],&body[..n]).await?;
                continue;
            }
            if let Expected::SubAck(id) = expected {
                if first[0]==0x90 && n==3 && body[..2]==id.to_be_bytes() && body[2]==0x80 {
                    return Err("subscription_denied");
                }
            }
            let valid=match expected {
                Expected::PubAck(id) => first[0]==0x40 && n==2 && body[..n]==id.to_be_bytes(),
                Expected::SubAck(id) => first[0]==0x90 && wire::suback(&body[..n],id),
                Expected::Ping => first[0]==0xd0 && n==0,
            };
            return if valid { Ok(()) } else { Err("invalid_control_reply") };
        }
    }).await.map_err(|_|"control_timeout")?
}

async fn publish(socket: &mut TcpSocket<'_>, inbound: &Inbound<'_>, topic: &str, payload: &[u8],
                 retain: bool, packet_id: &mut u16) -> Result<(), &'static str> {
    *packet_id = wire::next_id(*packet_id);
    let packet = wire::publish_prefix(topic, payload.len(), *packet_id, retain).map_err(|_| "invalid_publish")?;
    send(socket, packet.as_slice()).await?;
    if !payload.is_empty() { send(socket,payload).await?; }
    await_control(socket,inbound,Expected::PubAck(*packet_id)).await
}
async fn subscribe(socket: &mut TcpSocket<'_>, inbound: &Inbound<'_>, packet_id: &mut u16) -> Result<(), &'static str> {
    *packet_id=wire::next_id(*packet_id);
    let packet=wire::subscribe(inbound.set,*packet_id).map_err(|_|"invalid_subscription")?;
    send(socket,packet.as_slice()).await?;
    await_control(socket,inbound,Expected::SubAck(*packet_id)).await
}
async fn ping(socket: &mut TcpSocket<'_>, inbound: &Inbound<'_>) -> Result<(), &'static str> {
    send(socket, &wire::PINGREQ).await?;
    await_control(socket,inbound,Expected::Ping).await
}

// Store only last acknowledged values, bounded by the data-point capacity.
// Reannounce on reconnect. A value is never marked online before PUBACK.
struct Published { name: Name, value: Option<Value> }
struct Cache {
    generation: u32,
    slots: [Option<Published>; MAX_POINTS],
    discovery: discovery::Registry,
}
impl Cache {
    fn new() -> Self { Self { generation: 0, slots: core::array::from_fn(|_| None), discovery: discovery::Registry::default() } }
}
async fn publish_point(socket: &mut TcpSocket<'_>, inbound: &Inbound<'_>, data: &str, validity: &str,
    name: &str, value: Option<&str>, publish_validity: bool, packet_id: &mut u16) -> Result<(), &'static str> {
    let vtopic = wire::topic(validity,name).map_err(|_| "invalid_topic")?;
    let topic = wire::topic(data,name).map_err(|_| "invalid_topic")?;
    if let Some(value) = value {
        publish(socket,inbound,&topic,value.as_bytes(),true,packet_id).await?;
        if publish_validity { publish(socket,inbound,&vtopic,b"online",true,packet_id).await?; }
    } else {
        if publish_validity { publish(socket,inbound,&vtopic,b"offline",true,packet_id).await?; }
        publish(socket,inbound,&topic,b"",true,packet_id).await?;
    }
    Ok(())
}

async fn session(stack: Stack<'static>, socket: &mut TcpSocket<'_>, host: &Host, telemetry: &'static Telemetry, cache: &mut Cache, device: &discovery::DeviceId) -> Result<(), &'static str> {
    let availability = wire::topic(&host.topic, "availability").map_err(|_| "invalid_topic")?;
    let test = wire::topic(&host.topic, "test").map_err(|_| "invalid_topic")?;
    let data = wire::topic(&host.topic, "data").map_err(|_| "invalid_topic")?;
    let validity = wire::topic(&host.topic, "valid").map_err(|_| "invalid_topic")?;
    let set = wire::topic(&host.topic,"set").map_err(|_|"invalid_topic")?;
    let write_available = wire::topic(&host.topic,"write_available").map_err(|_|"invalid_topic")?;
    let write_result = wire::topic(&host.topic,"write_result").map_err(|_|"invalid_topic")?;
    let inbound = Inbound { set:&set, telemetry };
    let mut last_write_available = false;
    let mut last_result = None;
    telemetry.with(|e| e.set_broker_ready(false));
    // Force reannouncement without forgetting names, so same-prefix deletions
    // are also cleared after a reconnect while the ESP remains powered.
    let mut refresh = [true; MAX_POINTS];
    let mut cursor = 0usize;
    let mut discover_generation = None;
    let mut discover_epoch = discovery_epoch();
    let mut discover_cursor = 0usize;
    let mut discovered = false;
    let mut pruning = true;
    let mut legacy_cleanup = false;
    // Validate credentials and MQTT strings before opening the network socket.
    wire::connect(host, &availability).map_err(|_| "invalid_settings")?;

    set_state("waiting_network");
    while !stack.is_link_up() || stack.config_v4().is_none() {
        Timer::after(Duration::from_millis(500)).await;
    }
    change_status(|s| {
        s.state = "resolving";
        s.attempts = s.attempts.saturating_add(1);
    });
    // Embassy handles both numeric IPv4 addresses and DNS A queries here.
    let addresses = with_timeout(IO_TIMEOUT, stack.dns_query(&host.host, DnsQueryType::A))
        .await.map_err(|_| "dns_timeout")?.map_err(|_| "dns_error")?;
    // Try each returned address, with a bound on each connection attempt.
    let mut connected = false;
    for ip in addresses {
        set_state("connecting");
        if matches!(with_timeout(CONNECT_TIMEOUT, socket.connect(IpEndpoint::new(ip, host.port))).await, Ok(Ok(()))) {
            connected = true;
            break;
        }
        socket.abort();
        let _ = with_timeout(IO_TIMEOUT, socket.flush()).await;
    }
    if !connected { return Err("tcp_connect"); }
    set_state("handshake");
    handshake(socket, host, &availability).await?;
    change_status(|s| {
        s.connections = s.connections.saturating_add(1);
        s.error = "none";
    });

    let mut packet_id = 0u16;
    // Previous retained data/valid topics may still exist after reboot.
    // Hold HA offline until every current point has a freshly published
    // value/validity (even if it is not yet known or has expired).
    publish(socket,&inbound, &availability, b"offline", true, &mut packet_id).await?;
    publish(socket,&inbound,&write_available,b"offline",true,&mut packet_id).await?;
    if telemetry.with(|e|e.write_result().is_none()) {
        publish(socket,&inbound,&write_result,b"",true,&mut packet_id).await?;
    }
    let subscribed = match subscribe(socket,&inbound,&mut packet_id).await {
        Ok(()) => true,
        Err("subscription_denied") => { change_status(|s|s.error="subscription_denied"); false },
        Err(e) => return Err(e),
    };
    let mut available = false;
    set_state("connected");

    // Only on connection, not periodic telemetry. Keep the last disconnect
    // reason so a simultaneous HA state recovery can be correlated with MQTT.
    let connection = wire::topic(&host.topic,"connection").map_err(|_|"invalid_topic")?;
    let st = status();
    let mut payload = Line::new();
    write!(&mut payload,"connections={},attempts={},last_disconnect={}",st.connections,st.attempts,st.last_disconnect)
        .map_err(|_|"invalid_publish")?;
    publish(socket,&inbound,&connection,payload.as_bytes(),true,&mut packet_id).await?;
    let mut send_test = false;
    let mut next_ping = Instant::now() + PING_PERIOD;
    loop {
        if !stack.is_link_up() || stack.config_v4().is_none() { return Err("network_down"); }
        if Instant::now() >= next_ping {
            ping(socket,&inbound).await?;
            next_ping = Instant::now() + PING_PERIOD;
        }
        if send_test {
            let count = status().test_acks.saturating_add(1);
            let mut payload = Line::new();
            write!(&mut payload,"{count}").map_err(|_| "invalid_publish")?;
            publish(socket,&inbound, &test, payload.as_bytes(), false, &mut packet_id).await?;
            change_status(|s| s.test_acks = count);
            send_test = false;
        }
        let generation = telemetry.with(|e| e.generation());
        if cache.generation != generation {
            if available {
                telemetry.with(|e| e.set_broker_ready(false));
                publish(socket,&inbound,&availability,b"offline",true,&mut packet_id).await?;
                available = false;
            }
            // Clear previous names before reannouncing the new list (including
            // reordered definitions). Bound work to one point per iteration.
            if let Some(i) = cache.slots.iter().position(|p| p.is_some()) {
                let name = cache.slots[i].as_ref().unwrap().name.clone();
                publish_point(socket,&inbound,&data,&validity,&name,None,true,&mut packet_id).await?;
                cache.slots[i] = None;
                continue;
            }
            cache.generation = generation;
            refresh.fill(true);
        }
        let ready = telemetry.with(|e| e.write_available());
        if ready != last_write_available {
            publish(socket,&inbound,&write_available,if ready {b"online"} else {b"offline"},true,&mut packet_id).await?;
            last_write_available=ready;
        }
        if let Some((epoch,result)) = telemetry.with(|e|e.write_result()) {
            if last_result != Some(epoch) {
                publish(socket,&inbound,&write_result,result.as_bytes(),true,&mut packet_id).await?;
                last_result=Some(epoch);
            }
        }
        let epoch = discovery_epoch();
        if discover_generation != Some(generation) || discover_epoch != epoch {
            discover_generation = Some(generation);
            discover_epoch = epoch;
            discover_cursor = 0;
            discovered = false;
            pruning = true;
            legacy_cleanup = false;
        }
        if !discovered {
            // Remove only definitions that vanished or changed domain;
            // reordering and ordinary config edits never remove HA entities.
            if pruning {
                let removed = telemetry.with(|e| cache.discovery.removed(|old| {
                    (0..MAX_POINTS).any(|i| e.definition(i)
                        .and_then(|row| DataPoint::parse(row).ok())
                        .and_then(|p| discovery::Key::from_point(&p).ok())
                        .is_some_and(|k| &k == old))
                }));
                if let Some(key) = removed {
                    let topic = key.topic(device).map_err(|_| "discovery_topic")?;
                    publish(socket,&inbound,&topic,b"",true,&mut packet_id).await?;
                    cache.discovery.forget(&key);
                    continue;
                }
                pruning = false;
            }
            if !legacy_cleanup {
                legacy_cleanup = true;
                let exists = telemetry.with(|e| (0..MAX_POINTS).any(|i| e.definition(i)
                    .and_then(|row|DataPoint::parse(row).ok())
                    .is_some_and(|p|p.name=="buffer_target_temperature")));
                if !exists {
                    let name = Name::try_from("buffer_target_temperature").map_err(|_|"invalid_topic")?;
                    let key = discovery::Key {domain:discovery::Domain::Sensor,name:name.clone()};
                    let topic = key.topic(device).map_err(|_|"discovery_topic")?;
                    publish(socket,&inbound,&topic,b"",true,&mut packet_id).await?;
                    cache.discovery.forget(&key);
                    for topic in [wire::topic(&data,&name),wire::topic(&validity,&name)] {
                        let topic = topic.map_err(|_|"invalid_topic")?;
                        publish(socket,&inbound,&topic,b"",true,&mut packet_id).await?;
                    }
                }
            }
            // Clone only one row, and never hold the telemetry borrow over IO.
            let row = telemetry.with(|e| e.definition(discover_cursor)
                .and_then(|r| Line::try_from(r).ok()));
            if let Some(row) = row {
                let p = DataPoint::parse(&row).map_err(|_| "discovery_definition")?;
                let key = discovery::Key::from_point(&p).map_err(|_| "discovery_definition")?;
                let topic = key.topic(device).map_err(|_| "discovery_topic")?;
                let payload = discovery::config(&host.topic,device,&p).map_err(|_| "discovery_payload")?;
                if key.domain.writable() {
                    // Previous firmware announced rw points as sensors. The RAM
                    // registry cannot know about retained configs across reboot.
                    let old = discovery::Key {domain:discovery::Domain::Sensor,name:key.name.clone()};
                    let old_topic=old.topic(device).map_err(|_|"discovery_topic")?;
                    publish(socket,&inbound,&old_topic,b"",true,&mut packet_id).await?;
                    cache.discovery.forget(&old);
                }
                cache.discovery.remember(key).map_err(|_| "discovery_capacity")?;
                publish(socket,&inbound,&topic,payload.as_bytes(),true,&mut packet_id).await?;
                discover_cursor += 1;
                // Keep ping/test handling between each discovery message.
                continue;
            }
            discovered = true;
        }
        let now = Instant::now().as_millis();
        let mut sent = false;
        for _ in 0..MAX_POINTS {
            let i = cursor;
            cursor = (cursor+1)%MAX_POINTS;
            let sample = telemetry.with(|e| e.snapshot(i,now));
            let Some((name,value)) = sample else { continue; };
            if !refresh[i] && cache.slots[i].as_ref().is_some_and(|p| p.name == name && p.value == value) {
                continue;
            }
            let publish_validity = refresh[i] || !cache.slots[i].as_ref().is_some_and(|p|
                p.name == name && p.value.is_some() == value.is_some());
            // Remember the topic before sending, so even a lost PUBACK can
            // be followed by cleanup if the configuration changes.
            cache.slots[i] = Some(Published { name: name.clone(),value: None });
            publish_point(socket,&inbound,&data,&validity,&name,value.as_ref().map(|v| v.as_str()),publish_validity,&mut packet_id).await?;
            cache.slots[i] = Some(Published { name,value });
            refresh[i] = false;
            sent = true;
            break;
        }
        if !available && telemetry.with(|e| e.generation() == generation
            && (0..MAX_POINTS).all(|i| e.definition(i).is_none() || !refresh[i])) {
            publish(socket,&inbound,&availability,b"online",true,&mut packet_id).await?;
            available = true;
            telemetry.with(|e|e.set_broker_ready(subscribed));
        }
        if sent { continue; }
        let mut first = [0u8; 1];
        match select3(TEST.wait(), Timer::at(core::cmp::min(next_ping, Instant::now()+Duration::from_millis(250))),
                      socket.read(&mut first)).await {
            Either3::First(()) => send_test = true,
            Either3::Second(()) => {},
            Either3::Third(Ok(0) | Err(_)) => return Err("connection_lost"),
            Either3::Third(Ok(_)) => {
                let mut body=[0;wire::PACKET_CAPACITY];
                let n=packet_body(socket,&mut body).await?;
                if first[0]>>4!=3 { return Err("unexpected_packet"); }
                inbound.dispatch(socket,first[0],&body[..n]).await?;
            }
        }
    }
}

#[embassy_executor::task]
pub async fn run(stack: Stack<'static>, telemetry: &'static Telemetry) {
    // Separate socket/buffers from the CANterm listener; small fixed allocation.
    let rx = mk_static!([u8; 1024], [0; 1024]);
    let tx = mk_static!([u8; 1024], [0; 1024]);
    let mut socket = TcpSocket::new(stack, rx, tx);
    let mac = esp_hal::efuse::base_mac_address();
    let device = discovery::device_id(mac.as_bytes().try_into().unwrap());
    let mut settings = SETTINGS.wait().await;
    static CACHE: static_cell::StaticCell<Cache> = static_cell::StaticCell::new();
    let cache = CACHE.init_with(Cache::new);
    loop {
        if let Some(reason) = settings.inactive_reason() {
            set_state(reason);
            let new_settings = SETTINGS.wait().await;
            if settings.host.host != new_settings.host.host || settings.host.port != new_settings.host.port {
                cache.discovery.clear();
            }
            if settings.host.topic != new_settings.host.topic || settings.host.host != new_settings.host.host
                || settings.host.port != new_settings.host.port {
                cache.slots.fill_with(|| None);
            }
            settings = new_settings;
            continue;
        }
        // Cancel any DNS/TCP/MQTT operation on configuration change.
        // On cancellation a packet may be partially written/read; never reuse
        // that stream. Abort + bounded flush triggers the broker's Last Will.
        TEST.reset();
        let result = select(SETTINGS.wait(), session(stack, &mut socket, &settings.host, telemetry, cache, &device)).await;
        telemetry.with(|e| e.set_broker_ready(false));
        match result {
            Either::First(new_settings) => {
                if settings.host.host != new_settings.host.host || settings.host.port != new_settings.host.port {
                    cache.discovery.clear();
                }
                if settings.host.topic != new_settings.host.topic || settings.host.host != new_settings.host.host
                    || settings.host.port != new_settings.host.port {
                    // Names from another broker/prefix must not be deleted on the new broker.
                    cache.slots.fill_with(|| None);
                }
                settings = new_settings;
                socket.abort();
                let _ = with_timeout(IO_TIMEOUT, socket.flush()).await;
            }
            Either::Second(result) => {
                let error = result.err().unwrap_or("connection_lost");
                change_status(|s| { s.state = "retry"; s.error = error; s.last_disconnect = error; });
                socket.abort();
                let _ = with_timeout(IO_TIMEOUT, socket.flush()).await;
                // Do not block CANterm or the CAN task, even if broker is down.
                if let Either::First(new_settings) = select(SETTINGS.wait(), Timer::after(RETRY_DELAY)).await {
                    if settings.host.host != new_settings.host.host || settings.host.port != new_settings.host.port {
                        cache.discovery.clear();
                    }
                    if settings.host.topic != new_settings.host.topic || settings.host.host != new_settings.host.host
                        || settings.host.port != new_settings.host.port {
                        cache.slots.fill_with(|| None);
                    }
                    settings = new_settings;
                }
            }
        }
    }
}
