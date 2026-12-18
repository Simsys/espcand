mod can_frame;
mod error;
mod rx_buffer;
mod ser_deser;

pub use crate::filter::{NFilter, PrePFilter};
pub use can_frame::*;
pub use error::*;
pub use rx_buffer::*;
pub use ser_deser::*;

#[derive(Debug)]
pub enum ComItem {
    CanBitRate(CanBitRate),     // Host  => Bridge <=> Flash    Adjust Can bit rate
    CanDiagnostic(CanDiagnostic),
    CanTiming(CanTiming),
    CanTimingQuery,
    ConfigQuery,
    SavedConfigQuery,
    CanTimingDefault,
    CanReset,
    CanTimingStatus(CanTiming),
    ConfigStatus(&'static str),
    ClearFilters,               // Host  => Bridge              Clear all Filters
    Echo,                       // Host <=> Bridge              Test TCP communicatiion
    End,                        //          Bridge <=> Flash    End of Data
    Error(Error),               // Host <=  Bridge              Show errors
    CaptureRx,                 // Host => Bridge: passive signal capture
    CaptureCancel,             // Host => Bridge: disarm a passive capture
    CaptureFrame(CanFrame),     // Host => Bridge: one diagnostic transmission
    FrameToSend(CanFrame),      // Host  => Bridge              Send Can Frame
    Magic(bool),                //          Bridge <=> Flash    Start sign
    NFilter(NFilter),           // Host <=> Bridge <=> Flash    Define NFilter 
    PFilter(PrePFilter),        // Host <=> Bridge <=> Flash    Define PFilter 
    ReceivedFrame(CanFrame),    // Host <=  Bridge              Can Frame received
    Save,                       // Host  => Bridge              Save Config to flash
    ShowFilters,                // Host  => Bridge              Show Filters 
}

/// Physical timing values (not register encodings), ESP32-C3.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CanTiming {
    pub prescaler: u16,
    pub tseg1: u8,
    pub tseg2: u8,
    pub sjw: u8,
    pub triple: bool,
}

impl CanTiming {
    pub fn for_rate(rate: CanBitRate) -> Self {
        let prescaler = match rate {
            CanBitRate::B10k => 400, CanBitRate::B20k => 200,
            CanBitRate::B50k => 80, CanBitRate::B100k => 40,
            CanBitRate::B125k => 32, CanBitRate::B250k => 16,
            CanBitRate::B500k => 8, CanBitRate::B1000k => 4,
        };
        Self { prescaler, tseg1: 15, tseg2: 4, sjw: 3, triple: false }
    }

    pub fn valid(self) -> bool {
        // Conservative subset: even divisors up to 256, or multiples of 4
        // up to 512 (extended prescaler on ESP32-C3).
        self.prescaler >= 2 && self.prescaler <= 512
            && (if self.prescaler <= 256 { self.prescaler % 2 == 0 } else { self.prescaler % 4 == 0 })
            && (1..=16).contains(&self.tseg1)
            && (1..=8).contains(&self.tseg2)
            && (1..=4).contains(&self.sjw) && self.sjw <= self.tseg2
            && (!self.triple || self.tseg1 >= 2)
    }

    fn parse(first: &[u8], deser: &mut impl DeSerialize) -> Result<Self, Error> {
        fn number(s: &[u8]) -> Result<u16, Error> {
            if s.is_empty() || !s.iter().all(u8::is_ascii_digit) { return Err(Error::ParseError); }
            core::str::from_utf8(s).map_err(|_| Error::ParseError)?.parse().map_err(|_| Error::ParseError)
        }
        fn next(deser: &mut impl DeSerialize) -> Result<u8, Error> {
            if deser.is_end() { return Err(Error::ParseError); }
            let s = deser.get_slice()?;
            u8::try_from(number(s.strip_prefix(b",").ok_or(Error::ParseError)?)?).map_err(|_| Error::ParseError)
        }
        let prescaler = number(first)?;
        let tseg1 = next(deser)?;
        let tseg2 = next(deser)?;
        let sjw = next(deser)?;
        let triple = match next(deser)? { 0 => false, 1 => true, _ => return Err(Error::ParseError) };
        let timing = Self { prescaler, tseg1, tseg2, sjw, triple };
        if timing.valid() { Ok(timing) } else { Err(Error::ParseError) }
    }

    fn serialize(&self, ser: &mut impl Serialize) -> Result<(), Error> {
        for value in [self.prescaler, self.tseg1.into(), self.tseg2.into(), self.sjw.into(), self.triple as u16] {
            ser.add_byte(b',')?;
            ser.add_uint(value)?;
        }
        Ok(())
    }
}

/// Bridge-to-host diagnostics; never accepted as commands.
#[derive(Debug)]
pub enum CanDiagnostic {
    TxOk(u32),
    TxError(u32, &'static str),
    RxError(&'static str),
    State(&'static str, u8, u8),
    Counter(&'static str, u32),
    Ecc(u32),
    CaptureBegin(CanFrame),
    CaptureRxBegin,
    CaptureArmed,
    CapturePoint(u16, u32, bool, bool, u32), // sequence, time_us, TXD, RXD, gap_us
    CaptureEnd(u16, u32, u32, &'static str), // count, trigger_us (or u32::MAX), max_gap_us, status
    CaptureRejected(&'static str),
}

impl CanDiagnostic {
    fn serialize(&self, ser: &mut impl Serialize) -> Result<(), Error> {
        match *self {
            Self::TxOk(id) => { ser.add_slice(b"$txok,")?; ser.add_uint_hex(id, 1)?; }
            Self::TxError(id, reason) => { ser.add_slice(b"$txerr,")?; ser.add_uint_hex(id, 1)?; ser.add_byte(b',')?; ser.add_slice(reason.as_bytes())?; }
            Self::RxError(reason) => { ser.add_slice(b"$rxerr,")?; ser.add_slice(reason.as_bytes())?; }
            Self::State(state, tec, rec) => { ser.add_slice(b"$canstate,")?; ser.add_slice(state.as_bytes())?; ser.add_byte(b',')?; ser.add_uint(tec)?; ser.add_byte(b',')?; ser.add_uint(rec)?; }
            Self::Ecc(capture) => { ser.add_slice(b"$canecc,")?; ser.add_uint(capture >> 16)?; ser.add_byte(b',')?; ser.add_uint_hex((capture >> 8) & 0xff, 2)?; ser.add_byte(b',')?; ser.add_uint_hex(capture & 0xff, 2)?; }
            Self::CaptureRxBegin => ser.add_slice(b"$capture!,begin,rx")?,
            Self::CaptureArmed => ser.add_slice(b"$capture!,armed,180")?,
            Self::CaptureBegin(frame) => {
                ser.add_slice(b"$capture!,begin")?;
                frame.serialize(ser)?;
            }
            Self::CapturePoint(seq, time, tx, rx, gap) => {
                ser.add_slice(b"$cp,")?;
                ser.add_uint(seq)?;
                ser.add_byte(b',')?;
                ser.add_uint(time)?;
                ser.add_byte(b',')?;
                ser.add_bool(tx)?;
                ser.add_byte(b',')?;
                ser.add_bool(rx)?;
                ser.add_byte(b',')?;
                ser.add_uint(gap)?;
            }
            Self::CaptureEnd(count, trigger, gap, status) => {
                ser.add_slice(b"$capture!,end,")?;
                ser.add_uint(count)?;
                ser.add_byte(b',')?;
                ser.add_uint(trigger)?;
                ser.add_byte(b',')?;
                ser.add_uint(gap)?;
                ser.add_byte(b',')?;
                ser.add_slice(status.as_bytes())?;
            }
            Self::CaptureRejected(reason) => {
                ser.add_slice(b"$capture!,reject,")?;
                ser.add_slice(reason.as_bytes())?;
            }
            Self::Counter(name, count) => { ser.add_slice(b"$canerr,")?; ser.add_slice(name.as_bytes())?; ser.add_byte(b',')?; ser.add_uint(count)?; }
        }
        Ok(())
    }
}

impl ComItem {
    pub fn deserialize(deser: &mut impl DeSerialize) -> Result<Self, Error> {
        let slice = deser.get_slice()?;
        let r = match slice {
            b"$cantiming?" => ComItem::CanTimingQuery,
            b"$canreset" => ComItem::CanReset,
            b"$cantiming" => {
                let mut first = [0u8; 8];
                let field = deser.get_slice()?.strip_prefix(b",").ok_or(Error::ParseError)?;
                if field.len() > first.len() { return Err(Error::ParseError); }
                let len = field.len();
                first[..len].copy_from_slice(field);
                match &first[..len] {
                    b"default" => ComItem::CanTimingDefault,
                    value => ComItem::CanTiming(CanTiming::parse(value, deser)?),
                }
            }
            b"$canrate" => ComItem::CanBitRate(CanBitRate::deserialize(deser)?),
            b"$clearfilt" => ComItem::ClearFilters,
            b"$echo" => ComItem::Echo,
            b"$end" => ComItem::End,
            b"$err" => ComItem::Error(Error::deserialize(deser)?),
            b"$capture" => {
                if deser.as_slice() == b"$capture,rx\n" {
                    if deser.get_slice()? != b",rx" { return Err(Error::ParseError); }
                    ComItem::CaptureRx
                } else if deser.as_slice() == b"$capture,cancel\n" {
                    if deser.get_slice()? != b",cancel" { return Err(Error::ParseError); }
                    ComItem::CaptureCancel
                } else {
                    ComItem::CaptureFrame(CanFrame::deserialize_capture(deser)?)
                }
            }
            b"$fts" => ComItem::FrameToSend(CanFrame::deserialize(deser)?),
            b"$magic" => ComItem::Magic(Magic::deserialize(deser)?),
            b"$nfilt" => ComItem::NFilter(NFilter::deserialize(deser)?),
            b"$pfilt" => ComItem::PFilter(PrePFilter::deserialize(deser)?),
            b"$rf" => ComItem::ReceivedFrame(CanFrame::deserialize(deser)?),
            b"$save" => ComItem::Save,
            b"$config?" => ComItem::ConfigQuery,
            b"$config" => {
                if deser.get_slice()? != b",saved?" { return Err(Error::ParseError); }
                ComItem::SavedConfigQuery
            },
            b"$filt?" => ComItem::ShowFilters,
            _ => return Err(Error::ParseError),
        };
        if deser.is_end() {
            Ok(r)
        } else {
            Err(Error::ParseError)
        }
    }

    pub fn serialize(&self) -> Ser<50> {
        let mut ser = Ser::<50>::default();
        match self {
            Self::CanBitRate(can_bit_rate) => {
                ser.add_slice(b"$canrate").unwrap();
                can_bit_rate.serialize(&mut ser).unwrap();
            }
            Self::CanTiming(t) | Self::CanTimingStatus(t) => {
                ser.add_slice(if matches!(self, Self::CanTiming(_)) { b"$cantiming" } else { b"$cantiming!" }).unwrap();
                t.serialize(&mut ser).unwrap();
            }
            Self::CanTimingQuery => ser.add_slice(b"$cantiming?").unwrap(),
            Self::ConfigQuery => ser.add_slice(b"$config?").unwrap(),
            Self::SavedConfigQuery => ser.add_slice(b"$config,saved?").unwrap(),
            Self::CanTimingDefault => ser.add_slice(b"$cantiming,default").unwrap(),
            Self::CanReset => ser.add_slice(b"$canreset").unwrap(),
            Self::ConfigStatus(status) => {
                ser.add_slice(b"$config!,").unwrap();
                ser.add_slice(status.as_bytes()).unwrap();
            },
            Self::CanDiagnostic(diagnostic) => diagnostic.serialize(&mut ser).unwrap(),
            Self::ClearFilters => ser.add_slice(b"$clearfilt").unwrap(),
            Self::Echo => ser.add_slice(b"$echo").unwrap(),
            Self::End => ser.add_slice(b"$end").unwrap(),
            Self::Error(error) => {
                ser.add_slice(b"$err").unwrap();
                error.serialize(&mut ser).unwrap();
            }
            Self::CaptureRx => ser.add_slice(b"$capture,rx").unwrap(),
            Self::CaptureCancel => ser.add_slice(b"$capture,cancel").unwrap(),
            Self::CaptureFrame(frame) | Self::FrameToSend(frame) => {
                ser.add_slice(if matches!(self, Self::CaptureFrame(_)) { b"$capture" } else { b"$fts" }).unwrap();
                frame.serialize(&mut ser).unwrap();
            }
            Self::Magic(_) => {
                ser.add_slice(b"$magic").unwrap();
                Magic::serialize(&mut ser).unwrap();
            }
            Self::NFilter(nfilter) => {
                ser.add_slice(b"$nfilt").unwrap();
                nfilter.serialize(&mut ser).unwrap();
            }
            Self::PFilter(pre_pfilter) => {
                ser.add_slice(b"$pfilt").unwrap();
                pre_pfilter.serialize(&mut ser).unwrap();
            }
            Self::ReceivedFrame(frame) => {
                ser.add_slice(b"$rf").unwrap();
                frame.serialize(&mut ser).unwrap();
            }
            Self::Save => ser.add_slice(b"$save").unwrap(),
            Self::ShowFilters => ser.add_slice(b"$filt?").unwrap(),
        }
        ser.add_byte(b'\n').unwrap();
        ser
    }
}


const MAGIC: &[u8; 8] = &[0x67, 0xa3, 0x52, 0x84, 0xe6, 0x2a, 0x4b, 0x25];
pub const MAGIC_DATAGRAM: &[u8] = b"$magic,67a35284e62a4b25\n";

struct Magic {}

impl Magic {
    pub fn deserialize(deser: &mut impl DeSerialize) -> Result<bool, Error> {
        let vec = deser.get_slice_hex()?;
        if vec.as_slice() == MAGIC {
            Ok(true)
        } else {
            Err(Error::MagicNotFound)
        }
    }

    pub fn serialize(ser: &mut impl Serialize) -> Result<(), Error> {
        ser.add_byte(b',')?;
        ser.add_slice_hex(MAGIC)?;
        Ok(())
    }
}


#[cfg(test)]
mod tests {
    use crate::DeSer;

    use super::*;

    extern crate std;
    use std::println;

    #[test]
    fn capture_commands() {
        let passive = b"$capture,rx\n";
        let mut d = DeSer::<50>::from_slice(passive).unwrap();
        let item = ComItem::deserialize(&mut d).unwrap();
        assert!(matches!(&item, ComItem::CaptureRx));
        assert_eq!(item.serialize().as_slice(), passive);
        assert_eq!(ComItem::CanDiagnostic(CanDiagnostic::CaptureRxBegin).serialize().as_slice(),
                   b"$capture!,begin,rx\n");
        let cancel = b"$capture,cancel\n";
        let mut d = DeSer::<50>::from_slice(cancel).unwrap();
        let item = ComItem::deserialize(&mut d).unwrap();
        assert!(matches!(&item, ComItem::CaptureCancel));
        assert_eq!(item.serialize().as_slice(), cancel);
        assert_eq!(ComItem::CanDiagnostic(CanDiagnostic::CaptureArmed).serialize().as_slice(),
                   b"$capture!,armed,180\n");
        let input = b"$capture,680,7,6101fa000b0000\n";
        let mut d = DeSer::<50>::from_slice(input).unwrap();
        assert_eq!(ComItem::deserialize(&mut d).unwrap().serialize().as_slice(), input);
        for input in [
            b"$capture,800,1,00\n".as_slice(),
            b"$capture,680,81,00\n",
            b"$capture,rx,1\n",
            b"$capture,cancel,1\n",
            b"$capture,680,9,00\n",
            b"$capture,680,2,00\n",
            b"$capture,680,1,00,00\n",
            b"$capture,,1,00\n",
            b"$capture,680,,\n",
            b"$capture,ffffffffffff,1,00\n",
        ] {
            let mut d = DeSer::<50>::from_slice(input).unwrap();
            assert!(ComItem::deserialize(&mut d).is_err());
        }
        let point = ComItem::CanDiagnostic(CanDiagnostic::CapturePoint(511, 25000, true, false, 20));
        assert_eq!(point.serialize().as_slice(), b"$cp,511,25000,1,0,20\n");
        let end = ComItem::CanDiagnostic(CanDiagnostic::CaptureEnd(512, u32::MAX, 25000, "truncated"));
        assert_eq!(end.serialize().as_slice(), b"$capture!,end,512,4294967295,25000,truncated\n");
    }

    #[test]
    fn timing_commands() {
        for input in [b"$cantiming,250,13,2,2,0\n".as_slice(), b"$cantiming?\n", b"$config?\n", b"$config,saved?\n", b"$save\n", b"$cantiming,default\n", b"$canreset\n"] {
            let mut d = DeSer::<50>::from_slice(input).unwrap();
            assert_eq!(ComItem::deserialize(&mut d).unwrap().serialize().as_slice(), input);
        }
        for input in [b"$cantiming,0,13,2,2,0\n".as_slice(), b"$cantiming,250,13,2,3,0\n", b"$cantiming,250,13,2,2,2\n", b"$cantiming,250,13,2,2\n", b"$cantiming,250,13,2,2,0,1\n", b"$cantiming,99999999,13,2,2,0\n", b"$cantiming,save\n", b"$cantiming,restore\n", b"$config,other?\n"] {
            let mut d = DeSer::<50>::from_slice(input).unwrap();
            assert!(ComItem::deserialize(&mut d).is_err());
        }
    }

    #[test]
    fn ok_com_item() {
        let slice = b"$canrate,B500K\n";
        let mut deser = DeSer::<40>::from_slice(slice).unwrap();
        let item = ComItem::deserialize(&mut deser).unwrap();
        let ser = item.serialize();
        println!("ComItem {}", str::from_utf8(ser.as_slice()).unwrap());
        assert_eq!(ser.as_slice(), slice);

        let slice = b"$rf,12a,3,1a2b3c\n";
        let mut deser = DeSer::<40>::from_slice(slice).unwrap();
        let item = ComItem::deserialize(&mut deser).unwrap();
        let ser = item.serialize();
        println!("ComItem {}", str::from_utf8(ser.as_slice()).unwrap());
        assert_eq!(ser.as_slice(), slice);

        let slice = b"$fts,12a,c3,\n";
        let mut deser = DeSer::<40>::from_slice(slice).unwrap();
        let item = ComItem::deserialize(&mut deser).unwrap();
        let ser = item.serialize();
        println!("ComItem {}", str::from_utf8(ser.as_slice()).unwrap());
        assert_eq!(ser.as_slice(), slice);

        let slice = b"$err,EndNotFound\n";
        let mut deser = DeSer::<40>::from_slice(slice).unwrap();
        let item = ComItem::deserialize(&mut deser).unwrap();
        let ser = item.serialize();
        println!("ComItem {}", str::from_utf8(ser.as_slice()).unwrap());
        assert_eq!(ser.as_slice(), slice);

        let slice = b"$echo\n";
        let mut deser = DeSer::<40>::from_slice(slice).unwrap();
        let item = ComItem::deserialize(&mut deser).unwrap();
        let ser = item.serialize();
        println!("ComItem {}", str::from_utf8(ser.as_slice()).unwrap());
        assert_eq!(ser.as_slice(), slice);

        let slice = b"$end\n";
        let mut deser = DeSer::<40>::from_slice(slice).unwrap();
        let item = ComItem::deserialize(&mut deser).unwrap();
        let ser = item.serialize();
        println!("ComItem {}", str::from_utf8(ser.as_slice()).unwrap());
        assert_eq!(ser.as_slice(), slice);

        let slice = b"$clearfilt\n";
        let mut deser = DeSer::<40>::from_slice(slice).unwrap();
        let item = ComItem::deserialize(&mut deser).unwrap();
        let ser = item.serialize();
        println!("ComItem {}", str::from_utf8(ser.as_slice()).unwrap());
        assert_eq!(ser.as_slice(), slice);

        let slice = b"$save\n";
        let mut deser = DeSer::<40>::from_slice(slice).unwrap();
        let item = ComItem::deserialize(&mut deser).unwrap();
        let ser = item.serialize();
        println!("ComItem {}", str::from_utf8(ser.as_slice()).unwrap());
        assert_eq!(ser.as_slice(), slice);

        let slice = b"$magic,67a35284e62a4b25\n";
        let mut deser = DeSer::<40>::from_slice(slice).unwrap();
        let item = ComItem::deserialize(&mut deser).unwrap();
        let ser = item.serialize();
        println!("ComItem {}", str::from_utf8(ser.as_slice()).unwrap());
        assert_eq!(ser.as_slice(), slice);

        let slice = b"$nfilt,111_1111_0000\n";
        let mut deser = DeSer::<40>::from_slice(slice).unwrap();
        let item = ComItem::deserialize(&mut deser).unwrap();
        let ser = item.serialize();
        println!("ComItem {}", str::from_utf8(ser.as_slice()).unwrap());
        assert_eq!(ser.as_slice(), slice);

        let slice = b"$pfilt,17,1_1111_0000_1111_0000_11*1_000*_1111\n";
        let mut deser = DeSer::<50>::from_slice(slice).unwrap();
        let item = ComItem::deserialize(&mut deser).unwrap();
        let ser = item.serialize();
        println!("ComItem {}", str::from_utf8(ser.as_slice()).unwrap());
        assert_eq!(ser.as_slice(), slice);
    }
}
