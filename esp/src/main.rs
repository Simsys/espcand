#![no_std]
#![no_main]
mod macros;

mod can;
mod capture;
mod config;
mod init;
mod mqtt;
mod mqtt_client;
mod telemetry;
mod wifi;

use corelib::{ComItem, Serialize};
use embassy_executor::Spawner;
use embassy_futures::select::{select, Either};
use embassy_time::Instant;
use embedded_can::Frame;

use esp_alloc as _;
use esp_backtrace as _;

use init::*;

esp_bootloader_esp_idf::esp_app_desc!();

#[esp_hal::main]
async fn main(spawner: Spawner) -> ! {
    let (
        runner,
        stack,
        controller,
        can,
        can_rx_channel,
        can_tx_channel,
        wifi_rx_channel,
        wifi_tx_channel,
        config_replies,
        wifi_connection,
        sig_can_bit_rate,
        mut config,
    ) = init();

    config.load();
    static TELEMETRY: static_cell::StaticCell<telemetry::Telemetry> = static_cell::StaticCell::new();
    let telemetry = &*TELEMETRY.init_with(telemetry::Telemetry::new);
    telemetry.configure(config.mqtt);
    mqtt_client::configure(mqtt_client::Settings::from_config(config.mqtt));
    let can = can.change_timing(config.timing());

    spawner.spawn(wifi::connection(controller).unwrap());
    spawner.spawn(wifi::net_task(runner).unwrap());
    spawner.spawn(mqtt_client::run(stack, telemetry).unwrap());
    spawner
        .spawn(wifi::comm(
            stack,
            wifi_rx_channel,
            wifi_tx_channel,
            config_replies,
            wifi_connection,
        ).unwrap());
    spawner
        .spawn(can::comm(
            can,
            can_rx_channel,
            can_tx_channel,
            wifi_connection,
            sig_can_bit_rate,
            wifi_tx_channel,
            telemetry,
        ).unwrap());

    let mut upload = mqtt::Upload::new();
    loop {
        let can_receive = async { can_rx_channel.receive().await };
        let wifi_receive = async { wifi_rx_channel.receive().await };

        // Wait for both and handle first event
        match select(can_receive, wifi_receive).await {
            Either::First(com_item) => {
                if let ComItem::ReceivedFrame(frame) = &com_item {
                    if !config.nfilters().check(frame.id()) && config.pfilters().check(frame.id(), Instant::now()) {
                        wifi_tx_channel.send(com_item).await;
                    }
                } else if matches!(&com_item, ComItem::CanDiagnostic(_)) {
                    wifi_tx_channel.send(com_item).await;
                }
            }
            Either::Second(request) => {
                let com_item = match request {
                    WifiRequest::Disconnected => {
                        upload.cancel();
                        wifi::DISCONNECTED.signal(());
                        continue;
                    }
                    WifiRequest::Mqtt(line) => {
                        mqtt::handle(&mut *config.mqtt, &mut upload, &line, config_replies, telemetry).await;
                        continue;
                    }
                    WifiRequest::Legacy(item) => item,
                };
                if upload.active() {
                    upload.cancel();
                    mqtt::send(config_replies, "$mqtt!,error").await;
                    continue;
                }
                match com_item {
                    ComItem::CanBitRate(can_bit_rate) => config.set_can_bit_rate(can_bit_rate).await,
                    ComItem::CanTiming(t) => {
                        config.set_timing(t).await;
                        wifi_tx_channel.send(ComItem::CanTimingStatus(config.timing())).await;
                    }
                    ComItem::CanTimingQuery => wifi_tx_channel.send(ComItem::CanTimingStatus(config.timing())).await,
                    ComItem::CanTimingDefault | ComItem::CanReset => {
                        let t = match com_item {
                            ComItem::CanTimingDefault => config.default_timing(),
                            _ => config.timing(),
                        };
                        config.set_timing(t).await;
                        wifi_tx_channel.send(ComItem::CanTimingStatus(config.timing())).await;
                    }
                    ComItem::ConfigQuery | ComItem::SavedConfigQuery => {
                        let current = config.snapshot();
                        let saved = config.read_saved();
                        let query_current = matches!(com_item, ComItem::ConfigQuery);
                        let status = match &saved {
                            Ok(s) if *s == current && *config.saved_mqtt == *config.mqtt => "unchanged",
                            Ok(_) => "unsaved",
                            Err(corelib::Error::FlashStorageError) => "flash_read_error",
                            Err(_) => "no_valid_saved_config",
                        };
                        let snapshot = if query_current { Some(&current) } else { saved.as_ref().ok() };
                        config_reply(config_replies, ComItem::ConfigStatus(if query_current { "current" } else { "saved" })).await;
                        if let Some(s) = snapshot {
                            config_reply(config_replies, ComItem::CanTimingStatus(s.timing)).await;
                            for f in &s.positive { config_reply(config_replies, ComItem::PFilter(*f)).await; }
                            for f in &s.negative { config_reply(config_replies, ComItem::NFilter(*f)).await; }
                            mqtt::describe(if query_current { &*config.mqtt } else { &*config.saved_mqtt }, config_replies, true).await;
                        }
                        config_reply(config_replies, ComItem::ConfigStatus(status)).await;
                        config_reply(config_replies, ComItem::ConfigStatus("end")).await;
                    }
                    ComItem::ClearFilters => {
                        config.pfilters().clear();
                        config.nfilters().clear();
                    }
                    ComItem::Echo | ComItem::Error(_) => wifi_tx_channel.send(com_item).await,
                    ComItem::CaptureRx | ComItem::CaptureCancel | ComItem::CaptureFrame(_) | ComItem::FrameToSend(_) => can_tx_channel.send(com_item).await,
                    ComItem::NFilter(nfilter) => match config.nfilters().add(nfilter) {
                        Ok(()) => (),
                        Err(error) => wifi_tx_channel.send(ComItem::Error(error)).await,
                    },
                    ComItem::PFilter(pfilter) => match config.pfilters().add(pfilter) {
                        Ok(()) => (),
                        Err(error) => wifi_tx_channel.send(ComItem::Error(error)).await,
                    },
                    ComItem::Save => {
                        let reply = match config.save() { Ok(()) => ComItem::ConfigStatus("save_ok"), Err(e) => ComItem::Error(e) };
                        wifi_tx_channel.send(reply).await;
                    },
                    ComItem::ShowFilters => {
                        for nfilter in config.nfilters().get_vec_ref() {
                            wifi_tx_channel.send(ComItem::NFilter(*nfilter)).await;
                        }
                        for pfilter in config.pfilters().get_vec_ref() {
                            wifi_tx_channel
                                .send(ComItem::PFilter(pfilter.as_pre_pfilter()))
                                .await;
                        }
                    }
                    // these ComItems are not accepted from wifi
                    ComItem::CanTimingStatus(_) | ComItem::ConfigStatus(_) | ComItem::CanDiagnostic(_) | ComItem::End | ComItem::Magic(_) | ComItem::ReceivedFrame(_) => (),
                }
            }
        };
    }
}

async fn config_reply(channel: &ConfigReplies, item: ComItem) {
    let serialized = item.serialize();
    if let Ok(text) = core::str::from_utf8(serialized.as_slice()) {
        mqtt::send(channel, text.trim_end_matches('\n')).await;
    }
}
