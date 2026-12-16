use core::num::ParseIntError;
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use esp_storage::FlashStorage;
use corelib::*;
use corelib::config_snapshot::{Snapshot, FILTER_SIZE, CONF_BUFFER_SIZE};

const NVS_BASE_ADDRESS: Result<u32, ParseIntError> = u32::from_str_radix(env!("NVS_BASE_ADDRESS"), 16);

pub struct Config {
    flash: FlashStorage<'static>,
    base_address: u32,
    pfilters: PFilters<FILTER_SIZE>,
    nfilters: NFilters<FILTER_SIZE>,
    default_timing: CanTiming,
    current_timing: CanTiming,
    sig_can_bit_rate: &'static Signal<CriticalSectionRawMutex, CanTiming>,
}

impl Config {
    pub fn new(flash: FlashStorage<'static>, can_bit_rate: CanBitRate,
        sig_can_bit_rate: &'static Signal<CriticalSectionRawMutex, CanTiming>) -> Self {
        Self { flash, base_address: NVS_BASE_ADDRESS.unwrap_or(0x9000),
            pfilters: PFilters::default(), nfilters: NFilters::default(),
            default_timing: CanTiming::for_rate(can_bit_rate),
            current_timing: CanTiming::for_rate(can_bit_rate), sig_can_bit_rate }
    }
    pub fn pfilters(&mut self) -> &mut PFilters<FILTER_SIZE> { &mut self.pfilters }
    pub fn nfilters(&mut self) -> &mut NFilters<FILTER_SIZE> { &mut self.nfilters }
    pub fn timing(&self) -> CanTiming { self.current_timing }
    pub fn default_timing(&self) -> CanTiming { self.default_timing }
    pub async fn set_timing(&mut self, timing: CanTiming) {
        self.sig_can_bit_rate.signal(timing);
        crate::can::TIMING_APPLIED.wait().await;
        self.current_timing = timing;
    }
    pub async fn set_can_bit_rate(&mut self, rate: CanBitRate) {
        self.set_timing(CanTiming::for_rate(rate)).await;
    }
    pub fn snapshot(&self) -> Snapshot {
        let mut s = Snapshot::new(self.current_timing);
        for f in self.pfilters.get_vec_ref() { let _ = s.positive.push(f.as_pre_pfilter()); }
        for f in self.nfilters.get_vec_ref() { let _ = s.negative.push(*f); }
        s
    }
    pub fn read_saved(&mut self) -> Result<Snapshot, Error> {
        let mut bytes = [0u8; CONF_BUFFER_SIZE];
        self.flash.read(self.base_address, &mut bytes).map_err(|_| Error::FlashStorageError)?;
        Snapshot::decode(&bytes, self.default_timing)
    }
    pub fn save(&mut self) -> Result<(), Error> {
        let current = self.snapshot();
        let mut buf = current.encode()?;
        self.flash.write(self.base_address, buf.en_mut_block()).map_err(|_| Error::FlashStorageError)?;
        if self.read_saved()? != current { return Err(Error::FlashStorageError); }
        Ok(())
    }
    pub fn load(&mut self) {
        if let Ok(saved) = self.read_saved() {
            self.current_timing = saved.timing;
            self.pfilters.clear(); self.nfilters.clear();
            for f in saved.positive { let _ = self.pfilters.add(f); }
            for f in saved.negative { let _ = self.nfilters.add(f); }
        }
    }
}
