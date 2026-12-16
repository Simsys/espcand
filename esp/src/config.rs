
use core::num::ParseIntError;

use corelib::RxBuffer;
use embassy_sync::{
    blocking_mutex::raw::CriticalSectionRawMutex,
    signal::Signal,
};
use esp_println::print;
use esp_storage::FlashStorage;

use corelib::*;
use log::info;


const FILTER_SIZE: usize = 10;
const CONF_BUFFER_SIZE: usize = 1024;
const NVS_BASE_ADDRESS: Result<u32, ParseIntError> = u32::from_str_radix(env!("NVS_BASE_ADDRESS"), 16);

pub struct Config {
    flash: FlashStorage<'static>,
    base_address: u32,
    pfilters: PFilters<FILTER_SIZE>, 
    nfilters: NFilters<FILTER_SIZE>,
    can_bit_rate: CanBitRate,
    default_timing: CanTiming,
    current_timing: CanTiming,
    saved_timing: CanTiming,
    legacy_rate_pending: bool,
    sig_can_bit_rate: &'static Signal<CriticalSectionRawMutex, CanTiming>,
}

impl Config {
    pub fn new(
        flash: FlashStorage<'static>,
        can_bit_rate: CanBitRate, 
        sig_can_bit_rate: &'static Signal<CriticalSectionRawMutex, CanTiming>
    ) -> Self {
        let base_address = NVS_BASE_ADDRESS.unwrap_or(0x9000);
        Self { 
            flash, 
            base_address, 
            pfilters: PFilters::<FILTER_SIZE>::default(),
            nfilters: NFilters::<FILTER_SIZE>::default(),
            can_bit_rate,
            default_timing: CanTiming::for_rate(can_bit_rate),
            current_timing: CanTiming::for_rate(can_bit_rate),
            saved_timing: CanTiming::for_rate(can_bit_rate),
            legacy_rate_pending: false,
            sig_can_bit_rate,
        }
    }

    pub fn pfilters(&mut self) -> &mut PFilters<FILTER_SIZE> {
        &mut self.pfilters
    }

    pub fn nfilters(&mut self) -> &mut NFilters<FILTER_SIZE> {
        &mut self.nfilters
    }

    pub fn timing(&self) -> CanTiming { self.current_timing }
    pub fn saved_timing(&self) -> CanTiming { self.saved_timing }
    pub fn default_timing(&self) -> CanTiming { self.default_timing }

    pub async fn set_timing(&mut self, timing: CanTiming) {
        self.sig_can_bit_rate.signal(timing);
        crate::can::TIMING_APPLIED.wait().await;
        self.current_timing = timing;
        self.legacy_rate_pending = false;
    }

    pub async fn set_can_bit_rate(&mut self, bit_rate: CanBitRate) {
        self.set_timing(CanTiming::for_rate(bit_rate)).await;
        self.can_bit_rate = bit_rate;
        self.legacy_rate_pending = true;
    }

    pub fn save_timing(&mut self) -> Result<(), Error> {
        let previous = self.saved_timing;
        self.saved_timing = self.current_timing;
        if let Err(e) = self.write_config() {
            self.saved_timing = previous;
            return Err(e);
        }
        self.legacy_rate_pending = false;
        Ok(())
    }

    pub fn save(&mut self) -> Result<(), Error> {
        if self.legacy_rate_pending { return self.save_timing(); }
        self.write_config()
    }

    fn write_config(&mut self) -> Result<(), Error> {
        let mut buf = RxBuffer::<CONF_BUFFER_SIZE>::default();
        buf.write(&ComItem::Magic(true).serialize())?;

        buf.write(&ComItem::CanBitRate(self.can_bit_rate).serialize())?;
        buf.write(&ComItem::CanTiming(self.saved_timing).serialize())?;

        for pfilter in self.pfilters.get_vec_ref() {
            buf.write(&ComItem::PFilter(pfilter.as_pre_pfilter()).serialize())?;
        }
        for nfilter in self.nfilters.get_vec_ref() {
            buf.write(&ComItem::NFilter(*nfilter).serialize())?;
        }

        buf.write(&ComItem::End.serialize())?;
        self.write(&mut buf)
    }

    pub fn load(&mut self) {
        let mut buf = RxBuffer::<CONF_BUFFER_SIZE>::default();
        if self.flash.read(self.base_address, buf.en_mut_block()).is_err() { return; }
        buf.set_head(CONF_BUFFER_SIZE);

        info!("Config read()", );
        let mut go_on = true;
        let mut magic_detected = false;
        while go_on {
            let mut de_ser = DeSer::<50>::default();
            match buf.read(&mut de_ser) {
                Ok(()) => (),
                Err(_) => break,
            }
            match de_ser.as_slice() {
                MAGIC_DATAGRAM => magic_detected = true,
                b"$end\n" => go_on = false,
                _ => (),
            }

            if magic_detected {
                match ComItem::deserialize(&mut de_ser) {
                    Ok(ComItem::CanBitRate(rate)) => { self.can_bit_rate = rate; self.saved_timing = CanTiming::for_rate(rate); }
                    Ok(ComItem::CanTiming(t)) => self.saved_timing = t,
                    Ok(ComItem::PFilter(f)) => { let _ = self.pfilters.add(f); }
                    Ok(ComItem::NFilter(f)) => { let _ = self.nfilters.add(f); }
                    _ => (),
                }
            }
        }
        if !go_on && magic_detected { self.current_timing = self.saved_timing; } else {
            self.saved_timing = self.default_timing;
            self.pfilters.clear(); self.nfilters.clear();
        }
    }

    fn write(&mut self, tx_buf: &mut RxBuffer<CONF_BUFFER_SIZE>) -> Result<(), Error> {
        info!("Config write");
        print!("{}", str::from_utf8(&tx_buf.en_mut_block()).unwrap());
        self.flash.write(self.base_address, &tx_buf.en_mut_block())
            .map_err(|_| Error::FlashStorageError)
    }
}
