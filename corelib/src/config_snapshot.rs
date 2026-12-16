use crate::*;
use heapless::Vec;

pub const FILTER_SIZE: usize = 10;
pub const CONF_BUFFER_SIZE: usize = 1024;

#[derive(Debug, PartialEq)]
pub struct Snapshot {
    pub timing: CanTiming,
    pub positive: Vec<PrePFilter, FILTER_SIZE>,
    pub negative: Vec<NFilter, FILTER_SIZE>,
}

impl Snapshot {
    pub fn new(timing: CanTiming) -> Self {
        Self { timing, positive: Vec::new(), negative: Vec::new() }
    }

    pub fn decode(bytes: &[u8], default: CanTiming) -> Result<Self, Error> {
        let mut lines = bytes.split_inclusive(|b| *b == b'\n');
        if lines.next() != Some(MAGIC_DATAGRAM) { return Err(Error::MagicNotFound); }
        let mut result = Self::new(default);
        let mut explicit_timing = false;
        for line in lines {
            if !line.ends_with(b"\n") { return Err(Error::EndNotFound); }
            let mut d = DeSer::<50>::from_slice(line)?;
            match ComItem::deserialize(&mut d)? {
                ComItem::CanBitRate(rate) => if !explicit_timing { result.timing = CanTiming::for_rate(rate); },
                ComItem::CanTiming(t) => { result.timing = t; explicit_timing = true; },
                ComItem::PFilter(f) => result.positive.push(f).map_err(|_| Error::BufIsFull)?,
                ComItem::NFilter(f) => result.negative.push(f).map_err(|_| Error::BufIsFull)?,
                ComItem::End => return Ok(result),
                _ => return Err(Error::ParseError),
            }
        }
        Err(Error::EndNotFound)
    }

    pub fn encode(&self) -> Result<RxBuffer<CONF_BUFFER_SIZE>, Error> {
        let mut buf = RxBuffer::default();
        buf.write(&ComItem::Magic(true).serialize())?;
        buf.write(&ComItem::CanTiming(self.timing).serialize())?;
        for f in &self.positive { buf.write(&ComItem::PFilter(*f).serialize())?; }
        for f in &self.negative { buf.write(&ComItem::NFilter(*f).serialize())?; }
        buf.write(&ComItem::End.serialize())?;
        Ok(buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn config_snapshot_roundtrip() {
        let mut s = Snapshot::new(CanTiming::for_rate(CanBitRate::B20k));
        s.timing.prescaler = 250;
        s.timing.tseg1 = 13;
        s.timing.tseg2 = 2;
        s.timing.sjw = 2;
        s.negative.push(NFilter::new(b"111_1111_0000").unwrap()).unwrap();
        s.positive.push(PrePFilter::new(17, b"111_1111_0000").unwrap()).unwrap();
        let buf = s.encode().unwrap();
        assert_eq!(Snapshot::decode(buf.as_slice(), CanTiming::for_rate(CanBitRate::B125k)).unwrap(), s);
    }
    #[test]
    fn config_snapshot_legacy_and_invalid() {
        let default = CanTiming::for_rate(CanBitRate::B125k);
        let legacy = b"$magic,67a35284e62a4b25\n$canrate,B20K\n$end\n";
        assert_eq!(Snapshot::decode(legacy, default).unwrap().timing, CanTiming::for_rate(CanBitRate::B20k));
        let mixed = b"$magic,67a35284e62a4b25\n$canrate,B20K\n$cantiming,250,13,2,2,0\n$end\n";
        assert_eq!(Snapshot::decode(mixed, default).unwrap().timing.prescaler, 250);
        assert!(Snapshot::decode(&legacy[..legacy.len()-5], default).is_err());
        assert!(Snapshot::decode(b"", default).is_err());
    }
}
