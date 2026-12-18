//! One-shot diagnostic sampler for ESP32-C3, GPIO3=TXD and GPIO2=RXD.
//!
//! Both inputs are read in ONE GPIO_IN_REG access. No GPIO matrix routing,
//! output-enable bits or TWAI registers are changed. Interrupts stay enabled.
use core::{future::{Future, poll_fn}, pin::pin, ptr::{read_volatile, write_volatile}, task::Poll};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_hal::twai::{EspTwaiFrame, EspTwaiError};
use crate::{can::Can, ComChannel};
use corelib::{CanDiagnostic, CanFrame, ComItem};

const GPIO_IN: *const u32 = 0x6000_403c as *const u32;
const IO_MUX_GPIO3: *mut u32 = 0x6000_9010 as *mut u32;
const FUN_IE: u32 = 1 << 9;
const MAX_WAIT_US: u32 = 15_000;
const AFTER_TRIGGER_US: u32 = 10_000;
const RX_WINDOW_US: u32 = 20_000;
const MAX_POINTS: usize = 512;
// Treat anything above one fifth of a 50 us CAN bit as a measurement gap.
const GAP_US: u32 = 10;

struct InputEnable(bool);

impl InputEnable {
    fn new() -> Self {
        // ESP32-C3 TRM, GPIO / IO MUX chapter: only enable the TX pad's
        // input path while TWAI retains ownership of its output path.
        let old = unsafe { read_volatile(IO_MUX_GPIO3) };
        let was_enabled = old & FUN_IE != 0;
        if !was_enabled {
            unsafe { write_volatile(IO_MUX_GPIO3, old | FUN_IE) };
        }
        Self(was_enabled)
    }
}

impl Drop for InputEnable {
    fn drop(&mut self) {
        if !self.0 {
            unsafe {
                write_volatile(IO_MUX_GPIO3, read_volatile(IO_MUX_GPIO3) & !FUN_IE);
            }
        }
    }
}

#[inline(always)]
fn read_levels() -> u8 {
    // bit 0 = RXD, bit 1 = TXD
    ((unsafe { read_volatile(GPIO_IN) } >> 2) & 3) as u8
}

#[derive(Clone, Copy)]
struct Point {
    time: u32,
    gap: u32,
    levels: u8,
}

pub struct Trace {
    points: [Point; MAX_POINTS],
    len: usize,
    trigger: Option<u32>,
    max_gap: u32,
    truncated: bool,
    initial_low: bool,
    short_window: bool,
}

impl Trace {
    pub const fn new() -> Self {
        Self {
            points: [Point { time: 0, gap: 0, levels: 3 }; MAX_POINTS],
            len: 0, trigger: None, max_gap: 0, truncated: false, initial_low: false, short_window: false,
        }
    }

    fn push(&mut self, time: u32, gap: u32, levels: u8) {
        if self.len == MAX_POINTS {
            self.truncated = true;
        } else {
            self.points[self.len] = Point { time, gap, levels };
            self.len += 1;
        }
    }

    fn sample<const RX: bool>(&mut self, mut poll_tx: impl FnMut()) {
        // Keep the tested TX sampler unchanged for RX=false.
        let trigger_mask = if RX { 1 } else { 2 };
        let window_us = if RX { RX_WINDOW_US } else { AFTER_TRIGGER_US };
        self.len = 0;
        self.trigger = None;
        self.max_gap = 0;
        self.truncated = false;
        self.short_window = false;
        let _input = InputEnable::new();
        let start = Instant::now().as_micros();
        let elapsed = || Instant::now().as_micros().saturating_sub(start).min(u32::MAX as u64) as u32;

        let mut previous = read_levels();
        let mut last_time = elapsed();
        let starts_low = previous & trigger_mask == 0;
        // A passive measurement may intentionally start inside a telegram.
        self.initial_low = !RX && starts_low;
        if starts_low { self.trigger = Some(last_time); }
        self.push(last_time, last_time, previous);
        self.max_gap = last_time;

        // Start the existing asynchronous send only AFTER the initial snapshot.
        // Re-poll while sampling; this also handles a temporarily busy TX buffer.
        if !RX { poll_tx(); }
        let mut next_poll = 50;
        loop {
            let before = elapsed();
            let levels = read_levels();
            let time = elapsed();
            // Includes time spent in IRQs or the TX driver's poll and brackets
            // the actual GPIO read. No interpolation through long gaps.
            let gap = time.saturating_sub(last_time);
            self.max_gap = self.max_gap.max(gap);
            if self.trigger.is_none() && levels & trigger_mask == 0 {
                self.trigger = Some(time);
            }
            let deadline = self.trigger
                .map(|trigger| trigger.saturating_add(window_us))
                .unwrap_or(MAX_WAIT_US)
                .min(MAX_WAIT_US + window_us);
            let stop = time >= deadline;
            if levels != previous || gap > GAP_US || time.saturating_sub(before) > GAP_US || stop {
                self.push(time, gap, levels);
            }
            previous = levels;
            last_time = before;
            if stop || self.truncated {
                self.short_window = self.trigger.is_some_and(|trigger| time.saturating_sub(trigger) < window_us);
                break;
            }
            if !RX && time >= next_poll {
                poll_tx();
                next_poll = time.saturating_add(50);
            }
        }
    }

    pub async fn transmit(
        &mut self, can: &mut Can, frame: &EspTwaiFrame,
    ) -> Result<Result<(), EspTwaiError>, embassy_time::TimeoutError> {
        let mut tx = pin!(can.twai().transmit_async(frame));
        let mut sampled = false;
        let mut result = None;
        with_timeout(Duration::from_secs(1), poll_fn(|cx| {
            if !sampled {
                self.sample::<false>(|| {
                    if result.is_none() {
                        if let Poll::Ready(value) = tx.as_mut().poll(cx) {
                            result = Some(value);
                        }
                    }
                });
                sampled = true;
            }
            if let Some(value) = result.take() { Poll::Ready(value) }
            else { tx.as_mut().poll(cx) }
        })).await
    }

    /// Count useful complete RXD pulses, ignoring the partial first/last
    /// pulse, interruptions, and long idle periods. No assumption of an
    /// exact 20 kbit/s clock; this only decides if a capture is worth keeping.
    fn useful_rx_pulses(&self) -> usize {
        let Some(first) = self.points[..self.len].first() else { return 0; };
        let mut last_level = first.levels & 1;
        let mut edge_time = None;
        let mut gap_since_edge = false;
        let mut count = 0;
        for point in &self.points[1..self.len] {
            gap_since_edge |= point.gap > GAP_US;
            let level = point.levels & 1;
            if level != last_level {
                if let Some(time) = edge_time {
                    let width = point.time.saturating_sub(time);
                    if !gap_since_edge && (20..=350).contains(&width) {
                        count += 1;
                    }
                }
                edge_time = Some(point.time);
                gap_since_edge = point.gap > GAP_US;
                last_level = level;
            }
        }
        count
    }

    /// Called only while TWAI is in listen-only mode. Wait asynchronously
    /// for activity, so minutes of bus idle do not keep the CPU spinning.
    /// Once RXD goes low, use the same fast sampler and quality check.
    pub async fn receive_only(&mut self) -> Result<(), &'static str> {
        // Ignore reset/mode-switch transients before arming.
        Timer::after(Duration::from_millis(2)).await;
        let deadline = Instant::now() + Duration::from_secs(180);
        let mut saw_edge = false;
        let mut last = read_levels() & 1;
        while Instant::now() < deadline {
            // A 7-byte CAN frame at 20 kbit/s occupies about 5 ms.
            // Wake periodically to detect activity; a capture may start
            // inside a frame. Only complete pulses count as useful data.
            Timer::after(Duration::from_micros(200)).await;
            let level = read_levels() & 1;
            if last == 1 && level == 0 {
                saw_edge = true;
                self.sample::<true>(|| {});
                if self.useful_rx_pulses() >= 8 {
                    return Ok(());
                }
                // A lone pulse or a frame tail is not a baud-rate
                // measurement. Resume looking for real bus activity.
                last = read_levels() & 1;
            } else {
                last = level;
            }
        }
        Err(if saw_edge { "no_usable_rx" } else { "no_rx_activity" })
    }

    pub async fn export(&self, frame: Option<CanFrame>, channel: &ComChannel) {
        let status = if self.truncated { "truncated" }
            else if self.initial_low { "initial_low" }
            else if self.trigger.is_none() { "no_trigger" }
            else if self.short_window { "short" }
            else { "ok" };

        // The capture itself is finished. Transfer outside the sampling loop,
        // with bounded backpressure; the normal CAN task must not hang if
        // the TCP client disconnects. Sequence/count detect a lost tail.
        let _ = with_timeout(Duration::from_millis(500), async {
            let begin = match frame {
                Some(frame) => CanDiagnostic::CaptureBegin(frame),
                None => CanDiagnostic::CaptureRxBegin,
            };
            channel.send(ComItem::CanDiagnostic(begin)).await;
            for (i, p) in self.points[..self.len].iter().enumerate() {
                channel.send(ComItem::CanDiagnostic(CanDiagnostic::CapturePoint(
                    i as u16, p.time, p.levels & 2 != 0, p.levels & 1 != 0, p.gap,
                ))).await;
            }
            channel.send(ComItem::CanDiagnostic(CanDiagnostic::CaptureEnd(
                self.len as u16, self.trigger.unwrap_or(u32::MAX), self.max_gap.min(999_999), status,
            ))).await;
        }).await;
    }
}
