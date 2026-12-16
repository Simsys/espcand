#![no_std]
#![no_main]

use esp_backtrace as _;
use esp_hal::{
    delay::Delay,
    gpio::{Level, Output, OutputConfig},
    main,
};
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

#[main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default());
    let delay = Delay::new();
    // GPIO3 drives TXD; GPIO2 (RXD) remains undriven.
    let mut tx = Output::new(p.GPIO3, Level::High, OutputConfig::default());
    println!("CAN GPIO test: 1 ms dominant, 10 ms recessive");
    loop {
        tx.set_low();
        delay.delay_millis(1);
        tx.set_high();
        delay.delay_millis(10);
    }
}
