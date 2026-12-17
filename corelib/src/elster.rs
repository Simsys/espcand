//! Elster CAN framing, independent of transport. All identifiers are 11-bit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format { Short, Long }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TelegramType { Write, Read, Respond, Acknowledge, WriteAcknowledge, WriteRespond, System, RespondSystem, Unknown(u8) }
impl TelegramType {
    pub fn from_code(code: u8) -> Self { match code { 0=>Self::Write, 1=>Self::Read, 2=>Self::Respond, 3=>Self::Acknowledge, 4=>Self::WriteAcknowledge, 5=>Self::WriteRespond, 6=>Self::System, 7=>Self::RespondSystem, n=>Self::Unknown(n) } }
    pub fn code(self) -> u8 { match self { Self::Write=>0, Self::Read=>1, Self::Respond=>2, Self::Acknowledge=>3, Self::WriteAcknowledge=>4, Self::WriteRespond=>5, Self::System=>6, Self::RespondSystem=>7, Self::Unknown(n)=>n } }
}
pub fn device_name(id: u16, own_id: u16) -> &'static str {
    if id == own_id { return "ESP"; }
    match id { 0x180=>"WPM", 0x301=>"FEK", 0x601=>"IWS", _=>"???" }
}
pub fn valid_unicast(id: u16) -> bool { id <= 0x7ff && id & 0x7f != 0x79 }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Telegram {
    pub sender: u16,
    pub receiver: Option<u16>,
    pub command: TelegramType,
    pub broadcast: Option<u16>,
    pub index: u16,
    pub value: Option<u16>,
    pub format: Format,
}

impl Telegram {
    pub fn decode(sender: u16, data: &[u8]) -> Option<Self> {
        if sender > 0x7ff || !(3..=7).contains(&data.len()) { return None; }
        let (index, offset, format) = if data[2] == 0xfa {
            (u16::from_be_bytes([*data.get(3)?, *data.get(4)?]), 5, Format::Long)
        } else { (data[2] as u16, 3, Format::Short) };
        let command = TelegramType::from_code(data[0] & 15);
        let address = ((data[0] as u16 & 0xf0) << 3) | (data[1] as u16 & 0x7f);
        let broadcast = (data[1] == 0x79).then_some(address);
        let value = if command == TelegramType::Read { None } else {
            data.get(offset..offset+2).map(|v| u16::from_be_bytes([v[0],v[1]]))
        };
        Some(Self { sender, receiver: if data[1] == 0x79 { None } else {
            Some(((data[0] as u16 & 0xf0) << 3) | (data[1] as u16 & 0x7f))
        }, broadcast, command, index, value, format })
    }
    pub fn is_answer_to(&self, request: &Self) -> bool {
        request.command == TelegramType::Read && self.command == TelegramType::Respond && self.value.is_some()
            && request.receiver == Some(self.sender) && self.receiver == Some(request.sender)
            && self.index == request.index
    }
    pub fn is_supported(&self) -> bool { matches!(self.value, Some(v) if v != 0x8000) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Encoded { pub sender: u16, data: [u8; 7], len: usize }
impl Encoded { pub fn data(&self) -> &[u8] { &self.data[..self.len] } }

fn encode(sender: u16, receiver: u16, index: u16, command: u8, value: u16, format: Format) -> Option<Encoded> {
    if sender > 0x7ff || receiver > 0x7ff || receiver & 0x7f == 0x79 || index == 0xfa { return None; }
    let mut data = [0; 7];
    data[0] = ((receiver >> 3) as u8 & 0xf0) | command;
    data[1] = (receiver & 0x7f) as u8;
    let len = match format {
        Format::Short if index < 0x100 => { data[2] = index as u8; data[3..5].copy_from_slice(&value.to_be_bytes()); 5 }
        Format::Short => return None,
        Format::Long => { data[2] = 0xfa; data[3..5].copy_from_slice(&index.to_be_bytes()); data[5..7].copy_from_slice(&value.to_be_bytes()); 7 }
    };
    Some(Encoded { sender, data, len })
}
pub fn encode_read(sender: u16, receiver: u16, index: u16, format: Format) -> Option<Encoded> {
    encode(sender, receiver, index, 1, 0, format)
}
pub fn encode_write(sender: u16, receiver: u16, index: u16, value: u16, format: Format) -> Option<Encoded> {
    encode(sender, receiver, index, 0, value, format)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn read_and_answer() {
        let f = encode_read(0x680,0x301,5,Format::Long).unwrap();
        assert_eq!(f.data(), &[0x61,1,0xfa,0,5,0,0]);
        let q = Telegram::decode(f.sender,f.data()).unwrap();
        let a = Telegram::decode(0x301,&[0xd2,0,0xfa,0,5,0,210]).unwrap();
        assert!(a.is_answer_to(&q));
        assert!(!Telegram::decode(0x301,&[0xd0,0,5,0,210]).unwrap().is_answer_to(&q)); assert!(a.is_supported());
        assert!(!Telegram::decode(0x601,&[0xd2,0,5,0,210]).unwrap().is_answer_to(&q));
    }
    #[test] fn observed_frames() {
        let t = Telegram::decode(0x180,&[0x60,0x79,0x16,1,5,0,0]).unwrap();
        assert_eq!((t.receiver,t.index,t.value),(None,0x16,Some(261)));
        assert_eq!(t.broadcast, Some(0x379));
        let t = Telegram::decode(0x601,&[0x60,1,0x52,1,0,0,0]).unwrap();
        assert_eq!((t.receiver,t.index,t.value),(Some(0x301),0x52,Some(256)));
        assert!(!Telegram::decode(0x301,&[0xc0,1,0x0f,0x80,0]).unwrap().is_supported());
    }
    #[test] fn invalid_and_short() {
        assert!(Telegram::decode(0x180,&[0x60,0x79,0xfa]).is_none());
        assert!(encode_read(0x680,0x301,0xfa,Format::Short).is_none());
        assert!(encode_read(0x680,0x301,0x100,Format::Short).is_none());
        assert_eq!(encode_write(0x680,0x180,5,210,Format::Short).unwrap().data(), &[0x30,0,5,0,210]);
    }
}
