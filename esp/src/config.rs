use core::num::ParseIntError;
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use esp_storage::FlashStorage;
use corelib::*;
use corelib::config_snapshot::{Snapshot, FILTER_SIZE, CONF_BUFFER_SIZE};
use corelib::mqtt_config::{self as mqtt, MqttConfig, IMAGE_SIZE};

static CURRENT_MQTT: static_cell::StaticCell<MqttConfig> = static_cell::StaticCell::new();
static SAVED_MQTT: static_cell::StaticCell<MqttConfig> = static_cell::StaticCell::new();
static FLASH_IMAGE: static_cell::StaticCell<[u8; IMAGE_SIZE]> = static_cell::StaticCell::new();

const SLOT_BASE: u32 = 0x310000;
const SLOT_SIZE: u32 = IMAGE_SIZE as u32;

const NVS_BASE_ADDRESS: Result<u32, ParseIntError> = u32::from_str_radix(env!("NVS_BASE_ADDRESS"), 16);

pub struct Config {
    pub mqtt: &'static mut MqttConfig,
    pub saved_mqtt: &'static mut MqttConfig,
    image: &'static mut [u8; IMAGE_SIZE],
    slot: Option<(u8, u32)>,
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
        Self {
            mqtt: CURRENT_MQTT.init_with(MqttConfig::default),
            saved_mqtt: SAVED_MQTT.init_with(MqttConfig::default),
            image: FLASH_IMAGE.init_with(|| [0; IMAGE_SIZE]),
            slot: None,
            flash, base_address: NVS_BASE_ADDRESS.unwrap_or(0x9000),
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
    fn read_slot(&mut self, slot: u8) -> Result<(u32, Snapshot), Error> {
        self.flash.read(SLOT_BASE + slot as u32 * SLOT_SIZE, self.image)
            .map_err(|_| Error::FlashStorageError)?;
        let (generation, can) = mqtt::decode_image(&*self.image, &mut *self.saved_mqtt)?;
        Ok((generation, Snapshot::decode(can, self.default_timing)?))
    }

    pub fn read_saved(&mut self) -> Result<Snapshot, Error> {
        if let Some((slot, _)) = self.slot {
            return self.read_slot(slot).map(|(_, snapshot)| snapshot);
        }
        // Versions before MQTT stored only the CAN snapshot at NVS_BASE_ADDRESS.
        self.saved_mqtt.mode = mqtt::Mode::Analysis;
        self.saved_mqtt.host = mqtt::Host::default();
        self.saved_mqtt.points.clear();
        let mut bytes = [0u8; CONF_BUFFER_SIZE];
        self.flash.read(self.base_address, &mut bytes).map_err(|_| Error::FlashStorageError)?;
        Snapshot::decode(&bytes, self.default_timing)
    }

    pub fn save(&mut self) -> Result<(), Error> {
        let current = self.snapshot();
        let buf = current.encode()?;
        let (slot, generation) = self.slot.map_or((0, 0), |(s,g)| (1-s, g.wrapping_add(1)));
        mqtt::encode_image(&mut *self.image, generation, buf.as_slice(), &*self.mqtt)?;
        self.flash.write(SLOT_BASE + slot as u32 * SLOT_SIZE, self.image)
            .map_err(|_| Error::FlashStorageError)?;
        let (actual, saved) = self.read_slot(slot)?;
        if actual != generation || saved != current || *self.saved_mqtt != *self.mqtt {
            return Err(Error::FlashStorageError);
        }
        self.slot = Some((slot, generation));
        Ok(())
    }

    pub fn load(&mut self) {
        let a = self.read_slot(0).ok().map(|(g,_)| g);
        let b = self.read_slot(1).ok().map(|(g,_)| g);
        self.slot = match (a,b) {
            (Some(a), Some(b)) if mqtt::newer(b,a) => Some((1,b)),
            (Some(a), _) => Some((0,a)),
            (None, Some(b)) => Some((1,b)),
            _ => None,
        };
        if let Ok(saved) = self.read_saved() {
            self.current_timing = saved.timing;
            self.pfilters.clear(); self.nfilters.clear();
            for f in saved.positive { let _ = self.pfilters.add(f); }
            for f in saved.negative { let _ = self.nfilters.add(f); }
            if self.slot.is_some() {
                core::mem::swap(&mut self.mqtt, &mut self.saved_mqtt);
            }
        }
    }
}
