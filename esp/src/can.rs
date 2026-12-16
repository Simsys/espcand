use embedded_can::Frame;

use embassy_futures::select::{select, select4, Either, Either4};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};

use esp_alloc as _;
use esp_backtrace as _;
use esp_hal::{
    peripherals::{GPIO2, GPIO3, TWAI0},
    twai::{EspTwaiError, EspTwaiFrame, TimingConfig, Twai, BaudRate, TwaiConfiguration, TwaiMode},
    Async,
};
use log::{error, info};

use crate::ComChannel;
use corelib::*;

type RxPin = GPIO2<'static>;
type TxPin = GPIO3<'static>;
type Twai0 = TWAI0<'static>;

pub struct Can {
    twai: Twai<'static, Async>,
}

impl Can {
    pub fn new(
        _twai: Twai0, 
        _rx_pin: RxPin, 
        _tx_pin: TxPin,
        bit_rate: CanBitRate,
    ) -> Self {
        Self::from_timing(CanTiming::for_rate(bit_rate))
    }

    pub fn change_timing(self, timing: CanTiming) -> Self {
        self.twai.stop();
        Self::from_timing(timing)
    }

    pub fn twai(&mut self) -> &mut Twai<'static, Async> {
        &mut self.twai
    }

    fn from_timing(t: CanTiming) -> Self {
        let timing = TimingConfig { baud_rate_prescaler: t.prescaler, sync_jump_width: t.sjw, tseg_1: t.tseg1, tseg_2: t.tseg2, triple_sample: t.triple };
        let baud_rate = BaudRate::Custom(timing);
        let (peripheral, rx_pin, tx_pin) = unsafe {(
            Twai0::steal(),
            RxPin::steal(),
            TxPin::steal(),
        )};
        let twai_config = TwaiConfiguration::new(
            peripheral,
            rx_pin,
            tx_pin,
            baud_rate,
            TwaiMode::Normal,
        ).into_async();
        let twai = twai_config.start();

        Self {
            twai,
        }
    }


}

fn reason(error: EspTwaiError) -> &'static str {
    use esp_hal::twai::ErrorKind;
    match error {
        EspTwaiError::BusOff => "busoff",
        EspTwaiError::TransmissionAborted => "aborted",
        EspTwaiError::NonCompliantDlc(_) => "dlc",
        EspTwaiError::InvalidDataLength(_) => "length",
        EspTwaiError::EmbeddedHAL(kind) => match kind {
            ErrorKind::Overrun => "overrun",
            ErrorKind::Bit => "bit",
            ErrorKind::Stuff => "stuff",
            ErrorKind::Crc => "crc",
            ErrorKind::Form => "form",
            ErrorKind::Acknowledge => "ack",
            _ => "other",
        },
    }
}

fn report(channel: &ComChannel, connected: bool, diagnostic: CanDiagnostic) -> bool {
    if !connected { return false; }
    channel.try_send(ComItem::CanDiagnostic(diagnostic)).is_ok()
}

pub static TIMING_APPLIED: Signal<CriticalSectionRawMutex, ()> = Signal::new();

#[embassy_executor::task]
pub async fn comm(
    mut can: Can,
    wifi_tx_channel: &'static ComChannel,
    can_tx_channel: &'static ComChannel,
    wifi_connection: &'static Signal<CriticalSectionRawMutex, bool>,
    new_can_bit_rate: &'static Signal<CriticalSectionRawMutex, CanTiming>,
) {
    info!("start can receive");
    let mut is_connected = false;
    let mut next = Instant::now();
    let mut last_state = None;
    let mut last_counts = [0; 8];
    let mut last_ecc = 0;
    let mut bus_off_since = None;
    let mut recovering = false;
    loop {
        if Instant::now() >= next {
            next = Instant::now() + Duration::from_millis(100);
            let twai = can.twai();
            let tec = twai.transmit_error_count();
            let rec = twai.receive_error_count();
            let state = if twai.is_bus_off() {
                let since = *bus_off_since.get_or_insert_with(Instant::now);
                if recovering { "recovering" } else if Instant::now() - since >= Duration::from_secs(1) {
                    twai.initiate_recovery();
                    recovering = true;
                    "recovering"
                } else { "busoff" }
            } else {
                bus_off_since = None;
                recovering = false;
                if tec >= 128 || rec >= 128 { "passive" } else { "active" }
            };
            if last_state != Some((state, tec, rec)) && report(wifi_tx_channel, is_connected, CanDiagnostic::State(state, tec, rec)) {
                last_state = Some((state, tec, rec));
            }
            let c = twai.error_counts();
            if c.ecc_capture != last_ecc && report(wifi_tx_channel, is_connected, CanDiagnostic::Ecc(c.ecc_capture)) {
                last_ecc = c.ecc_capture;
            }
            for (i, (name, count)) in [("bit", c.bit), ("form", c.form), ("stuff", c.stuff), ("ack", c.acknowledge), ("other", c.other), ("arbitration", c.arbitration_lost), ("overrun", c.overrun), ("queue_full", c.queue_full)].into_iter().enumerate() {
                if count != last_counts[i] && report(wifi_tx_channel, is_connected, CanDiagnostic::Counter(name, count)) {
                    last_counts[i] = count;
                }
            }
        }
        let wifi_conn = async { wifi_connection.wait().await };
        let can_bit_rate = async { new_can_bit_rate.wait().await };
        let bus_off = can.twai().is_bus_off();
        let rx_frame = async {
            if bus_off {
                Timer::at(next).await;
                Either::Second(())
            } else {
                select(can.twai().receive_async(), Timer::at(next)).await
            }
        };
        let tx_frame = async { can_tx_channel.receive().await };

        match select4(wifi_conn, can_bit_rate, rx_frame, tx_frame).await {
            Either4::First(connected) => {
                is_connected = connected;
                last_state = None;
                last_counts = [0; 8];
                last_ecc = 0;
                next = Instant::now();
            }
            Either4::Second(bit_rate) => {
                can = can.change_timing(bit_rate);
                TIMING_APPLIED.signal(());
                bus_off_since = None;
                recovering = false;
                last_state = None;
                last_counts = [0; 8];
                last_ecc = 0;
                next = Instant::now();
            }
            Either4::Third(rx_frame) => {
                let Either::First(rx_frame) = rx_frame else { continue; };
                let frame = match rx_frame {
                    Ok(esp_frame) => CanFrame::from_frame(esp_frame),
                    Err(e) => {
                        error!("Can Bus Error: {e:?}");
                        report(wifi_tx_channel, is_connected, CanDiagnostic::RxError(reason(e)));
                        continue;
                    }
                };
                if is_connected {
                    match wifi_tx_channel.try_send(ComItem::ReceivedFrame(frame)) {
                        Ok(()) => (),
                        Err(_) => {
                            error!("Can Queue Error");
                            esp_hal::system::software_reset();
                        }
                    }
                }
            }
            Either4::Fourth(tx_frame) => {
                if let ComItem::FrameToSend(can_frame) = tx_frame {
                    let id = match can_frame.id() {
                        embedded_can::Id::Standard(id) => u32::from(id.as_raw()),
                        embedded_can::Id::Extended(id) => id.as_raw(),
                    };
                    let frame = if can_frame.is_remote_frame() {
                        EspTwaiFrame::new_remote(can_frame.id(), can_frame.dlc())
                    } else {
                        EspTwaiFrame::new(can_frame.id(), can_frame.data())
                    };
                    let diagnostic = match frame {
                        None => CanDiagnostic::TxError(id, "invalid_frame"),
                        Some(_) if can.twai().is_bus_off() => CanDiagnostic::TxError(id, "busoff"),
                        Some(frame) => match with_timeout(Duration::from_secs(1), can.twai().transmit_async(&frame)).await {
                            Ok(Ok(())) => CanDiagnostic::TxOk(id),
                            Ok(Err(e)) => CanDiagnostic::TxError(id, reason(e)),
                            Err(_) => CanDiagnostic::TxError(id, "timeout"),
                        },
                    };
                    if matches!(&diagnostic, CanDiagnostic::TxError(..)) {
                        error!("{diagnostic:?}");
                    }
                    report(wifi_tx_channel, is_connected, diagnostic);
                }
            }
        };
    }
}
