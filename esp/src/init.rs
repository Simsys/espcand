use embassy_net::{Runner, Stack, StackResources};
use embassy_sync::{
    blocking_mutex::raw::{CriticalSectionRawMutex, NoopRawMutex},
    channel::Channel,
    signal::Signal,
};

use esp_alloc as _;
use esp_backtrace as _;
use esp_hal::{
    clock::CpuClock, rng::Rng, timer::timg::TimerGroup
};
use esp_radio::wifi::{WifiController, Interface, ControllerConfig};
use esp_storage::FlashStorage;

use corelib::*;
use crate::{can::Can, config::Config};

pub type ComChannel = Channel<NoopRawMutex, ComItem, 128>;
pub enum WifiRequest {
    Legacy(ComItem),
    Mqtt(corelib::mqtt_config::Line),
    Disconnected,
}
pub type WifiRequests = Channel<NoopRawMutex, WifiRequest, 4>;
pub type ConfigReplies = Channel<NoopRawMutex, corelib::mqtt_config::Line, 4>;
const CAN_BAUDRATE: &str = env!("CAN_BAUDRATE");

#[allow(clippy::type_complexity)]
pub fn init() -> (
    Runner<'static, Interface>,
    Stack<'static>,
    WifiController<'static>,
    Can,
    &'static ComChannel,
    &'static ComChannel,
    &'static WifiRequests,
    &'static ComChannel,
    &'static ConfigReplies,
    &'static Signal<CriticalSectionRawMutex, bool>,
    &'static Signal<CriticalSectionRawMutex, CanTiming>,
    Config,
) {
    esp_println::logger::init_logger_from_env();
    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::max());
    let peripherals = esp_hal::init(config);

    esp_alloc::heap_allocator!(size: 72 * 1024);

    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);

    let wifi_interface = Interface::station();
    let controller = WifiController::new(
        peripherals.WIFI,
        ControllerConfig::default().with_initial_config(crate::wifi::station_config()),
    ).unwrap();

    // Init network stack and runner
    let config = embassy_net::Config::dhcpv4(Default::default());
    let rng = Rng::new();
    let seed = (rng.random() as u64) << 32 | rng.random() as u64;

    let (stack, runner) = embassy_net::new(
        wifi_interface,
        config,
        mk_static!(StackResources<5>, StackResources::<5>::new()),
        seed,
    );

    let tx_pin = peripherals.GPIO3;
    let rx_pin = peripherals.GPIO2;
    let twai0 = peripherals.TWAI0;
    let bit_rate = CanBitRate::from_slice(CAN_BAUDRATE.as_bytes())
        .unwrap_or(CanBitRate::B1000k);

    let can = Can::new(twai0, rx_pin, tx_pin, bit_rate);

    let can_rx_channel = &*mk_static!(ComChannel, ComChannel::new());
    let can_tx_channel = &*mk_static!(ComChannel, ComChannel::new());
    let wifi_rx_channel = &*mk_static!(WifiRequests, WifiRequests::new());
    let config_replies = &*mk_static!(ConfigReplies, ConfigReplies::new());
    let wifi_tx_channel = &*mk_static!(ComChannel, ComChannel::new());

    static SIGNAL_CONN: Signal<CriticalSectionRawMutex, bool> = Signal::new();
    let wifi_connection = &SIGNAL_CONN;
    wifi_connection.signal(false);

    static SIGNAL_CAN_BIT_RATE: Signal<CriticalSectionRawMutex, CanTiming> = Signal::new();
    let sig_can_bit_rate = &SIGNAL_CAN_BIT_RATE;

    let flash = FlashStorage::new(peripherals.FLASH);
    let config = Config::new(flash, bit_rate, sig_can_bit_rate);


    (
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
        config,
    )
}
