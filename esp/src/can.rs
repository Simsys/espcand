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
    timing: CanTiming,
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

    fn change_mode(self, mode: TwaiMode) -> Self {
        let timing = self.timing;
        self.twai.stop();
        Self::from_timing_mode(timing, mode)
    }

    fn from_timing(t: CanTiming) -> Self {
        Self::from_timing_mode(t, TwaiMode::Normal)
    }

    fn from_timing_mode(t: CanTiming, mode: TwaiMode) -> Self {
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
            mode,
        ).into_async();
        let twai = twai_config.start();

        Self {
            twai,
            timing: t,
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
    capture_channel: &'static ComChannel,
    telemetry: &'static crate::telemetry::Telemetry,
) {
    info!("start can receive");
    let trace = mk_static!(crate::capture::Trace, crate::capture::Trace::new());
    let mut is_connected = false;
    let mut next = Instant::now();
    let mut last_state = None;
    let mut last_counts = [0; 8];
    let mut last_ecc = 0;
    let mut bus_off_since = None;
    let mut recovering = false;
    let mut next_poll = Instant::now();
    let mut auto_retry_after = 0u64;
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
        // Separate the 100 ms diagnostics tick from the CAN protocol scheduler.
        // Hardware arbitration manages bus access; only an outstanding reply
        // blocks the next request. No artificial bus-load or 2 s pacing gate.
        if Instant::now() >= next_poll {
            next_poll = Instant::now() + Duration::from_millis(5);
            let now = Instant::now().as_millis();
            telemetry.with(|e| e.expire(now));
            let t = can.timing;
            let clocks = u32::from(t.prescaler) * (1 + u32::from(t.tseg1) + u32::from(t.tseg2));
            let twai = can.twai();
            let can_ready = !is_connected && !wifi_connection.signaled() && !new_can_bit_rate.signaled()
                && !twai.is_bus_off() && twai.transmit_error_count() < 128
                && twai.receive_error_count() < 128 && (3800..=4200).contains(&clocks);
            telemetry.with(|e| e.set_can_ready(can_ready));
            if can_ready && crate::mqtt_client::is_connected() && now >= auto_retry_after {
                if let Some(f) = telemetry.with(|e| e.candidate(now)) {
                    let id = embedded_can::StandardId::new(f.sender).unwrap();
                    let frame = <EspTwaiFrame as embedded_can::Frame>::new(id,f.data()).unwrap();
                    telemetry.with(|e| e.will_transmit(f));
                    let result = with_timeout(Duration::from_secs(1), can.twai().transmit_async(&frame)).await;
                    let now = Instant::now().as_millis();
                    let ok = matches!(result, Ok(Ok(())));
                    telemetry.with(|e| e.attempted(now,f,ok));
                    // Leave RX a chance to drain and avoid a tight loop on faults.
                    next_poll = Instant::now() + Duration::from_millis(5);
                    if !ok { auto_retry_after = now+100; }
                }
            }
        }
        let wake = core::cmp::min(next, next_poll);
        let wifi_conn = async { wifi_connection.wait().await };
        let can_bit_rate = async { new_can_bit_rate.wait().await };
        let bus_off = can.twai().is_bus_off();
        let rx_frame = async {
            if bus_off {
                Timer::at(wake).await;
                Either::Second(())
            } else {
                select(can.twai().receive_async(), Timer::at(wake)).await
            }
        };
        let tx_frame = async { can_tx_channel.receive().await };

        match select4(wifi_conn, can_bit_rate, rx_frame, tx_frame).await {
            Either4::First(connected) => {
                is_connected = connected;
                if connected { telemetry.with(|e| e.set_can_ready(false)); }
                last_state = None;
                last_counts = [0; 8];
                last_ecc = 0;
                next = Instant::now();
            }
            Either4::Second(bit_rate) => {
                telemetry.with(|e| { e.set_can_ready(false); e.cancel_pending(); });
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
                let now = Instant::now().as_millis();
                if !frame.is_remote_frame() {
                    if let embedded_can::Id::Standard(id) = frame.id() {
                        telemetry.with(|e| e.receive(now,id.as_raw(),frame.data()));
                    }
                }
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
                if matches!(&tx_frame, ComItem::CaptureRx) {
                    if !is_connected { continue; }
                    // No request, ACK or error flag is sent by this controller
                    // during the measurement. Other bus nodes remain active.
                    telemetry.with(|e| e.cancel_pending());
                    can = can.change_mode(TwaiMode::ListenOnly);
                    report(capture_channel, is_connected, CanDiagnostic::CaptureArmed);
                    // While armed, a disconnect, timing change or another CAN
                    // command must wake this task. Reject the frame that cancels
                    // the measurement instead of executing it after a long wait.
                    let outcome = select4(
                        trace.receive_only(),
                        wifi_connection.wait(),
                        new_can_bit_rate.wait(),
                        can_tx_channel.receive(),
                    ).await;
                    // Restore before exporting or reporting cancellation.
                    match outcome {
                        Either4::Third(timing) => {
                            can = can.change_timing(timing);
                            TIMING_APPLIED.signal(());
                            report(capture_channel, is_connected, CanDiagnostic::CaptureRejected("timing_changed"));
                        }
                        other => {
                            can = can.change_mode(TwaiMode::Normal);
                            match other {
                                Either4::First(Ok(())) => trace.export(None, capture_channel).await,
                                Either4::First(Err(reason)) => {
                                    report(capture_channel, is_connected, CanDiagnostic::CaptureRejected(reason));
                                }
                                Either4::Second(connected) => {
                                    is_connected = connected;
                                    report(capture_channel, is_connected, CanDiagnostic::CaptureRejected("connection_changed"));
                                }
                                Either4::Fourth(command) => {
                                    report(capture_channel, is_connected, CanDiagnostic::CaptureRejected("cancelled"));
                                    if let ComItem::FrameToSend(frame) | ComItem::CaptureFrame(frame) = command {
                                        let id = match frame.id() {
                                            embedded_can::Id::Standard(id) => u32::from(id.as_raw()),
                                            embedded_can::Id::Extended(id) => id.as_raw(),
                                        };
                                        report(capture_channel, is_connected, CanDiagnostic::TxError(id, "capture_cancelled"));
                                    }
                                }
                                Either4::Third(_) => unreachable!(),
                            }
                        }
                    }
                    bus_off_since = None;
                    recovering = false;
                    last_state = None;
                    last_counts = [0; 8];
                    last_ecc = 0;
                    next = Instant::now();
                    continue;
                }
                if matches!(&tx_frame, ComItem::CaptureCancel) {
                    report(capture_channel, is_connected, CanDiagnostic::CaptureRejected("not_armed"));
                    continue;
                }
                let capture = matches!(&tx_frame, ComItem::CaptureFrame(_));
                if let ComItem::FrameToSend(can_frame) | ComItem::CaptureFrame(can_frame) = tx_frame {
                    if capture {
                        // Allow the measured Elster bitrate near 20 kbit/s, not just exactly 20 k.
                        let t = can.timing;
                        let clocks = u32::from(t.prescaler) * (1 + u32::from(t.tseg1) + u32::from(t.tseg2));
                        let twai = can.twai();
                        let reason = if !is_connected { Some("disconnected") }
                            else if !(3800..=4200).contains(&clocks) { Some("requires_near_20k") }
                            else if twai.is_bus_off() || twai.transmit_error_count() >= 128 || twai.receive_error_count() >= 128 {
                                Some("controller_not_active")
                            } else { None };
                        if let Some(reason) = reason {
                            report(capture_channel, is_connected, CanDiagnostic::CaptureRejected(reason));
                            continue;
                        }
                    }
                    let id = match can_frame.id() {
                        embedded_can::Id::Standard(id) => u32::from(id.as_raw()),
                        embedded_can::Id::Extended(id) => id.as_raw(),
                    };
                    if !is_connected { continue; }
                    if telemetry.with(|e| e.autonomous_pending(Instant::now().as_millis())) {
                        report(capture_channel,is_connected,CanDiagnostic::TxError(id,"mqtt_poll_pending"));
                        continue;
                    }
                    let frame = if can_frame.is_remote_frame() {
                        EspTwaiFrame::new_remote(can_frame.id(), can_frame.dlc())
                    } else {
                        EspTwaiFrame::new(can_frame.id(), can_frame.data())
                    };
                    let mut captured = false;
                    let diagnostic = match frame {
                        None => CanDiagnostic::TxError(id, "invalid_frame"),
                        Some(_) if can.twai().is_bus_off() => CanDiagnostic::TxError(id, "busoff"),
                        Some(frame) => {
                            let result = if capture {
                                captured = true;
                                trace.transmit(&mut can, &frame).await
                            } else {
                                with_timeout(Duration::from_secs(1), can.twai().transmit_async(&frame)).await
                            };
                            match result {
                                Ok(Ok(())) => CanDiagnostic::TxOk(id),
                                Ok(Err(e)) => CanDiagnostic::TxError(id, reason(e)),
                                Err(_) => CanDiagnostic::TxError(id, "timeout"),
                            }
                        }
                    };
                    if matches!(&diagnostic, CanDiagnostic::TxOk(..)) {
                        let now = Instant::now().as_millis();
                        if !can_frame.is_remote_frame() {
                            if let embedded_can::Id::Standard(id) = can_frame.id() {
                                telemetry.with(|e| e.sent(now,id.as_raw(),can_frame.data()));
                            }
                        }
                    }
                    if matches!(&diagnostic, CanDiagnostic::TxError(..)) {
                        error!("{diagnostic:?}");
                    }
                    if captured {
                        // Send the normal TX result before the CSV trace begins.
                        report(capture_channel, is_connected, diagnostic);
                        trace.export(Some(can_frame), capture_channel).await;
                    } else {
                        report(wifi_tx_channel, is_connected, diagnostic);
                    }
                }
            }
        };
    }
}
