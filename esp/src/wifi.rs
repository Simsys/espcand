use embassy_futures::select::{select, Either};
use embassy_net::{tcp::TcpSocket, Runner, Stack};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use embassy_time::{Duration, Timer};

use esp_alloc as _;
use esp_backtrace as _;
use esp_radio::wifi::{
    AuthenticationMethodConfig, Config, Interface, WifiController, sta::StationConfig,
};

use embedded_io_async::Write;
use log::{error, info, warn};

use crate::{ComChannel, ConfigReplies, WifiRequests, WifiRequest};
use corelib::{ComItem, DeSer, Error, Serialize};
use corelib::mqtt_config::Framer;

pub static DISCONNECTED: Signal<CriticalSectionRawMutex, ()> = Signal::new();

const SSID: &str = env!("SSID");
const PASSWORD: &str = env!("PASSWORD");

#[embassy_executor::task]
pub async fn comm(
    stack: Stack<'static>,
    wifi_rx_channel: &'static WifiRequests,
    wifi_tx_channel: &'static ComChannel,
    config_replies: &'static ConfigReplies,
    wifi_connection: &'static Signal<CriticalSectionRawMutex, bool>,
) {
    let rx_buffer = mk_static!([u8; 4096], [0; 4096]);
    let tx_buffer = mk_static!([u8; 4096], [0; 4096]);
    wifi_connection.signal(false);

    loop {
        if stack.is_link_up() {
            break;
        }
        Timer::after(Duration::from_millis(500)).await;
    }

    info!("Waiting to get IP address...");
    loop {
        if let Some(config) = stack.config_v4() {
            info!("Got IP: {}", config.address);
            break;
        }
        Timer::after(Duration::from_millis(500)).await;
    }

    let mut socket = TcpSocket::new(stack, rx_buffer, tx_buffer);

    loop {
        info!("Listening on TCP:1234...");
        if let Err(e) = socket.accept(1234).await {
            warn!("accept error: {e:?}");
            continue;
        }
        wifi_connection.signal(true);
        info!("Received connection from {:?}", socket.remote_endpoint());

        let mut framer = Framer::default();
        let mut read_buf = [0u8; 512];
        {
            // Independent TCP reader/writer: a batch of commands cannot deadlock
            // against a full reply channel. Both are cancelled on disconnect.
            let (mut reader, mut writer) = socket.split();
            let receive = async {
                loop {
                    let n = match reader.read(&mut read_buf).await {
                        Ok(n) if n != 0 => n,
                        _ => break,
                    };
                    for &byte in &read_buf[..n] {
                        if let Some(result) = framer.push(byte) {
                            let request = match result {
                                Ok(line) if crate::mqtt::is_command(&line) => WifiRequest::Mqtt(line),
                                Ok(line) => {
                                    let mut bytes = corelib::mqtt_config::Line::new();
                                    let item = if bytes.push_str(&line).is_ok() && bytes.push('\n').is_ok() {
                                        DeSer::<50>::from_slice(bytes.as_bytes())
                                            .and_then(|mut d| ComItem::deserialize(&mut d))
                                    } else { Err(Error::BufIsFull) };
                                    WifiRequest::Legacy(item.unwrap_or_else(ComItem::Error))
                                }
                                Err(e) => WifiRequest::Legacy(ComItem::Error(e)),
                            };
                            wifi_rx_channel.send(request).await;
                        }
                    }
                }
            };
            let transmit = async {
                loop {
                    let result = match select(config_replies.receive(), wifi_tx_channel.receive()).await {
                        Either::First(line) => {
                            if writer.write_all(line.as_bytes()).await.is_err() { break; }
                            writer.write_all(b"\n").await
                        }
                        Either::Second(item) => writer.write_all(item.serialize().as_slice()).await,
                    };
                    if result.is_err() { break; }
                }
            };
            select(receive, transmit).await;
        }
        wifi_connection.signal(false);
        socket.abort();
        warn!("Connection closed");

        // Let main process all queued requests and discard an incomplete upload
        // before accepting another client. Drain replies so main cannot block.
        let disconnect = async {
            wifi_rx_channel.send(WifiRequest::Disconnected).await;
            DISCONNECTED.wait().await;
        };
        let drain = async {
            loop { select(config_replies.receive(), wifi_tx_channel.receive()).await; }
        };
        select(disconnect, drain).await;
        while config_replies.try_receive().is_ok() {}
        while wifi_tx_channel.try_receive().is_ok() {}
    }
}

pub fn station_config() -> Config {
    Config::Station(StationConfig::default()
        .with_ssid(SSID.try_into().unwrap())
        .with_authentication(AuthenticationMethodConfig::Wpa2Personal(
            PASSWORD.try_into().unwrap(),
        )))
}

#[embassy_executor::task]
pub async fn connection(mut controller: WifiController<'static>) {
    loop {
        match controller.connect_async().await {
            Ok(_) => {
                info!("Wifi connected!");
                if let Err(e) = controller.wait_for_disconnect_async().await {
                    warn!("Wifi disconnect wait failed: {e:?}");
                }
            }
            Err(e) => error!("Failed to connect to wifi: {e:?}"),
        }
        Timer::after(Duration::from_millis(5000)).await;
    }
}

#[embassy_executor::task]
pub async fn net_task(mut runner: Runner<'static, Interface>) {
    runner.run().await
}
