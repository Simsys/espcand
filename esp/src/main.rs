#![no_std]
#![no_main]
mod macros;

mod can;
mod config;
mod init;
mod wifi;

use corelib::ComItem;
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
        wifi_connection,
        sig_can_bit_rate,
        mut config,
    ) = init();

    config.load();
    let can = can.change_timing(config.timing());

    spawner.spawn(wifi::connection(controller).unwrap());
    spawner.spawn(wifi::net_task(runner).unwrap());
    spawner
        .spawn(wifi::comm(
            stack,
            wifi_rx_channel,
            wifi_tx_channel,
            wifi_connection,
        ).unwrap());
    spawner
        .spawn(can::comm(
            can,
            can_rx_channel,
            can_tx_channel,
            wifi_connection,
            sig_can_bit_rate,
        ).unwrap());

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
            Either::Second(com_item) => {
                match com_item {
                    ComItem::CanBitRate(can_bit_rate) => config.set_can_bit_rate(can_bit_rate).await,
                    ComItem::CanTiming(t) => {
                        config.set_timing(t).await;
                        wifi_tx_channel.send(ComItem::CanTimingStatus(config.timing())).await;
                    }
                    ComItem::CanTimingQuery => wifi_tx_channel.send(ComItem::CanTimingStatus(config.timing())).await,
                    ComItem::CanTimingRestore | ComItem::CanTimingDefault | ComItem::CanReset => {
                        let t = match com_item {
                            ComItem::CanTimingRestore => config.saved_timing(),
                            ComItem::CanTimingDefault => config.default_timing(),
                            _ => config.timing(),
                        };
                        config.set_timing(t).await;
                        wifi_tx_channel.send(ComItem::CanTimingStatus(config.timing())).await;
                    }
                    ComItem::CanTimingSave => {
                        let reply = match config.save_timing() { Ok(()) => ComItem::CanTimingSaved, Err(e) => ComItem::Error(e) };
                        wifi_tx_channel.send(reply).await;
                    }
                    ComItem::ClearFilters => {
                        config.pfilters().clear();
                        config.nfilters().clear();
                    }
                    ComItem::Echo | ComItem::Error(_) => wifi_tx_channel.send(com_item).await,
                    ComItem::FrameToSend(_) => can_tx_channel.send(com_item).await,
                    ComItem::NFilter(nfilter) => match config.nfilters().add(nfilter) {
                        Ok(()) => (),
                        Err(error) => wifi_tx_channel.send(ComItem::Error(error)).await,
                    },
                    ComItem::PFilter(pfilter) => match config.pfilters().add(pfilter) {
                        Ok(()) => (),
                        Err(error) => wifi_tx_channel.send(ComItem::Error(error)).await,
                    },
                    ComItem::Save => { if let Err(e) = config.save() { wifi_tx_channel.send(ComItem::Error(e)).await; } },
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
                    ComItem::CanTimingStatus(_) | ComItem::CanTimingSaved | ComItem::CanDiagnostic(_) | ComItem::End | ComItem::Magic(_) | ComItem::ReceivedFrame(_) => (),
                }
            }
        };
    }
}
