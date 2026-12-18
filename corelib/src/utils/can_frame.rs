#![allow(dead_code)]

use core::fmt::{Display, Formatter};

use embedded_can::{ExtendedId, Frame, Id, StandardId};
use heapless::Vec;
use modular_bitfield::{
    bitfield,
    specifiers::{B2, B4},
};

use crate::{DeSerialize, Error, Serialize};

pub type Vec8 = Vec<u8, 8>;
pub type Vec30 = Vec<u8, 30>;

#[bitfield]
#[derive(Debug, Clone, Copy, PartialEq)]
struct Info {
    dlc: B4,
    #[allow(non_snake_case)]
    _empty: B2,
    remote: bool,
    extended: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanFrame {
    id: u32,
    info: Info,
    data: [u8; 8],
}

impl embedded_can::Frame for CanFrame {
    fn new(id: impl Into<Id>, data: &[u8]) -> Option<Self> {
        let id: Id = id.into();
        let (id, extended) = match id {
            Id::Standard(id) => (id.as_raw() as u32, false),
            Id::Extended(id) => (id.as_raw(), true),
        };
        let l = data.len();
        if l > 8 {
            None
        } else {
            let info = Info::new()
                .with_extended(extended)
                .with_remote(false)
                .with_dlc(l as u8);
            let mut mydata = [0_u8; 8];
            mydata[..l].copy_from_slice(data);

            Some(CanFrame {
                id,
                info,
                data: mydata,
            })
        }
    }

    fn new_remote(id: impl Into<Id>, dlc: usize) -> Option<Self> {
        let id: Id = id.into();
        let (id, extended) = match id {
            Id::Standard(id) => (id.as_raw() as u32, false),
            Id::Extended(id) => (id.as_raw(), true),
        };
        if dlc > 8 {
            None
        } else {
            let info = Info::new()
                .with_extended(extended)
                .with_remote(true)
                .with_dlc(dlc as u8);
            let data = [0_u8; 8];
            Some(CanFrame { id, info, data })
        }
    }

    fn is_extended(&self) -> bool {
        self.info.extended()
    }

    fn is_remote_frame(&self) -> bool {
        self.info.remote()
    }

    fn id(&self) -> Id {
        if self.info.extended() {
            Id::Extended(ExtendedId::new(self.id).unwrap())
        } else {
            Id::Standard(StandardId::new(self.id as u16).unwrap())
        }
    }

    fn dlc(&self) -> usize {
        self.info.dlc() as usize
    }

    fn data(&self) -> &[u8] {
        &self.data[..self.info.dlc() as usize]
    }
}

impl CanFrame {
    pub fn from_frame(frame: impl Frame) -> Self {
        let (id, extended) = match frame.id() {
            Id::Standard(id) => (id.as_raw() as u32, false),
            Id::Extended(id) => (id.as_raw(), true),
        };
        let mut info = Info::new().with_extended(extended);
        let mut data = [0_u8; 8];

        if frame.is_remote_frame() {
            info.set_remote(true);
            info.set_dlc(frame.dlc() as u8);
        } else {
            info.set_remote(false);
            let l = frame.data().len();
            info.set_dlc(l as u8);
            data[..l].copy_from_slice(frame.data());
        }
        CanFrame { id, info, data }
    }

    /// Capture accepts only standard data frames with a checked ID and DLC.
    pub fn deserialize_capture(deser: &mut impl DeSerialize) -> Result<Self, Error> {
        fn hex(s: &[u8], max_len: usize) -> Result<u16, Error> {
            let s = s.strip_prefix(b",").ok_or(Error::ParseError)?;
            if s.is_empty() || s.len() > max_len { return Err(Error::ParseError); }
            let s = core::str::from_utf8(s).map_err(|_| Error::ParseError)?;
            if !s.bytes().all(|b| b.is_ascii_hexdigit()) { return Err(Error::ParseError); }
            u16::from_str_radix(s, 16).map_err(|_| Error::ParseError)
        }
        let id = StandardId::new(hex(deser.get_slice()?, 3)?).ok_or(Error::ParseError)?;
        let dlc = hex(deser.get_slice()?, 2)? as usize;
        if dlc > 8 { return Err(Error::ParseError); }
        // Check the separator as well as the data (including empty DLC 0).
        if deser.is_end() { return Err(Error::ParseError); }
        let bytes = deser.get_slice()?;
        let digits = bytes.strip_prefix(b",").ok_or(Error::ParseError)?;
        if digits.len() != 2 * dlc { return Err(Error::ParseError); }
        let mut data = [0; 8];
        for (i, pair) in digits.chunks_exact(2).enumerate() {
            if !pair.iter().all(u8::is_ascii_hexdigit) { return Err(Error::ParseError); }
            let pair = core::str::from_utf8(pair).map_err(|_| Error::ParseError)?;
            data[i] = u8::from_str_radix(pair, 16).map_err(|_| Error::ParseError)?;
        }
        Self::new(id, &data[..dlc]).ok_or(Error::ParseError)
    }

    pub fn deserialize(deser: &mut impl DeSerialize) -> Result<Self, Error> {
        let id = deser.get_u32_hex()?;
        let info = Info::from_bytes([deser.get_u32_hex()? as u8]);

        let vec = deser.get_slice_hex()?;
        if !info.remote() && vec.len() != info.dlc() as usize {
            return Err(Error::ParseError);
        }
        let mut data = [0_u8; 8];
        data[..vec.len()].copy_from_slice(&vec);
        Ok(Self { id, info, data })
    }

    pub fn serialize(&self, ser: &mut impl Serialize) -> Result<(), Error> {
        let info = self.info.bytes[0];
        let l = self.info.dlc() as usize;
        ser.add_byte(b',')?;
        ser.add_uint_hex(self.id, 0)?;
        ser.add_byte(b',')?;
        ser.add_uint_hex(info, 0)?;
        ser.add_byte(b',')?;
        if !self.info.remote() {
            ser.add_slice_hex(&self.data[..l])?;
        }
        Ok(())
    }
}

impl Display for CanFrame {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        let mut ser = crate::Ser::<30>::default();
        let _ = self.serialize(&mut ser);
        let _ = write!(f, "CanFrame{}", str::from_utf8(ser.as_slice()).unwrap());
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum CanBitRate {
    B10k,
    B20k,
    B50k,
    B100k,
    B125k,
    B250k,
    B500k,
    B1000k,
}

impl CanBitRate {
    pub fn from_slice(slice: &[u8]) -> Result<Self, Error> {
        let r = match slice {
            b"B10K" => CanBitRate::B10k,
            b"B20K" => CanBitRate::B20k,
            b"B50K" => CanBitRate::B50k,
            b"B100K" => CanBitRate::B100k,
            b"B125K" => CanBitRate::B125k,
            b"B250K" => CanBitRate::B250k,
            b"B500K" => CanBitRate::B500k,
            b"B1000K" => CanBitRate::B1000k,
            _ => return Err(Error::BitrateNotSupported),
        };
        Ok(r)
    }

    pub fn to_slice(&self) -> &'static [u8] {
        match self {
            CanBitRate::B10k => b"B10K",
            CanBitRate::B20k => b"B20K",
            CanBitRate::B50k => b"B50K",
            CanBitRate::B100k => b"B100K",
            CanBitRate::B125k => b"B125K",
            CanBitRate::B250k => b"B250K",
            CanBitRate::B500k => b"B500K",
            CanBitRate::B1000k => b"B1000K",
        }
    }

    pub fn deserialize(deser: &mut impl DeSerialize) -> Result<Self, Error> {
        let slice = &deser.get_slice()?[1..];
        Self::from_slice(slice)
    }

    pub fn serialize(&self, ser: &mut impl Serialize) -> Result<(), Error> {
        ser.add_byte(b',')?;
        ser.add_slice(self.to_slice())
    }
}

#[cfg(test)]
mod tests {
    use crate::{DeSer, Ser};

    use super::*;

    extern crate std;
    use std::println;

    #[test]
    fn ok_can_frames() {
        let slice = b",12a,3,1a2b3c,";
        let mut deser = DeSer::<40>::from_slice(slice).unwrap();
        let frame = CanFrame::deserialize(&mut deser).unwrap();
        let mut ser = Ser::<40>::default();
        frame.serialize(&mut ser).unwrap();
        println!("frame {}", str::from_utf8(ser.as_slice()).unwrap());
        assert_eq!(ser.as_slice(), &slice[..slice.len() - 1]);

        let slice = b",12a4,88,1a2b3c4d5e6f7081,";
        let mut deser = DeSer::<40>::from_slice(slice).unwrap();
        let frame = CanFrame::deserialize(&mut deser).unwrap();
        let mut ser = Ser::<40>::default();
        frame.serialize(&mut ser).unwrap();
        println!("frame {}", str::from_utf8(ser.as_slice()).unwrap());
        assert_eq!(ser.as_slice(), &slice[..slice.len() - 1]);

        let slice = b",12a,2,1a2b3c,";
        let mut deser = DeSer::<40>::from_slice(slice).unwrap();
        assert_eq!(CanFrame::deserialize(&mut deser), Err(Error::ParseError));
    }

    #[test]
    fn ok_can_bit_rate() {
        let slice = b",B125K,";
        let mut deser = DeSer::<40>::from_slice(slice).unwrap();
        let bitrate = CanBitRate::deserialize(&mut deser).unwrap();
        let mut ser = Ser::<40>::default();
        bitrate.serialize(&mut ser).unwrap();
        println!("Can bit rate {}", str::from_utf8(ser.as_slice()).unwrap());
        assert_eq!(ser.as_slice(), &slice[..slice.len() - 1]);
    }
}
