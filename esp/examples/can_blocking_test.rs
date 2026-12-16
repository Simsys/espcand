#![no_std]
#![no_main]

use esp_backtrace as _;
use esp_hal::{
    delay::Delay,
    main,
    twai::{BaudRate, EspTwaiFrame, StandardId, TimingConfig, TwaiConfiguration, TwaiMode},
};
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

#[main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default());
    let delay = Delay::new();
    let timing = TimingConfig {
    baud_rate_prescaler: 400,
    sync_jump_width: 3,
    tseg_1: 15,
    tseg_2: 4,
    triple_sample: false,
};
    let mut config = TwaiConfiguration::new(
        p.TWAI0, p.GPIO2, p.GPIO3, BaudRate::Custom(timing), TwaiMode::Normal,
    );
    let data = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77];
    println!("Blocking TWAI test: 20 kbit/s");
    delay.delay_millis(2000);
    loop {
        for id in [0x680, 0x123, 0x124, 0x3ff, 0x400, 0x523] {
            // Start with cleared error counters for every identifier.
            let mut twai = config.start();
            delay.delay_millis(20);
            let frame = EspTwaiFrame::new(StandardId::new(id).unwrap(), &data).unwrap();
            println!("TX {:03X}", id);
            // Ok means queued, not necessarily acknowledged on the bus.
            println!("Queue: {:?}", twai.transmit(&frame));
            delay.delay_millis(100);
            println!("ID {:03X}: TEC={} REC={} bus_off={}", id,
                twai.transmit_error_count(), twai.receive_error_count(), twai.is_bus_off());
            // Stop any pending automatic retries before testing the next ID.
            config = twai.stop();
            delay.delay_millis(1500);
        }
        delay.delay_millis(3000);
    }
}
