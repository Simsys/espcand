//! Calendar and clock encoding for the WPM (0x180), independent of transport.
pub const WPM: u16 = 0x180;
pub const TIME: u16 = 0x0009;
pub const DAY: u16 = 0x0122;
pub const MONTH: u16 = 0x0123;
pub const YEAR: u16 = 0x0124;
pub const SECOND: u16 = 0x0127;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Date {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

impl Date {
    pub fn new(year: u16, month: u8, day: u8) -> Option<Self> {
        ( (2000..=2099).contains(&year) && day > 0 && day <= days_in_month(year, month) )
            .then_some(Self { year, month, day })
    }

    /// Safe sequence of at most four writes. Avoid invalid intermediate dates
    /// (e.g. 31 February or 29 February in a non-leap year).
    pub fn writes_to(self, target: Self) -> [Option<(u16, u16)>; 4] {
        let mut writes = [None; 4];
        let mut n = 0;
        let mut day = self.day;
        if (self.year != target.year || self.month != target.month) && day > 28 {
            writes[n] = Some((DAY, high(1)));
            n += 1;
            day = 1;
        }
        if self.year != target.year {
            writes[n] = Some((YEAR, high((target.year - 2000) as u8)));
            n += 1;
        }
        if self.month != target.month {
            writes[n] = Some((MONTH, high(target.month)));
            n += 1;
        }
        if day != target.day {
            writes[n] = Some((DAY, high(target.day)));
        }
        writes
    }

    fn day_number(self) -> i64 {
        let mut days = 0;
        for year in 2000..self.year {
            days += if days_in_month(year, 2) == 29 { 366 } else { 365 };
        }
        for month in 1..self.month {
            days += i64::from(days_in_month(self.year, month));
        }
        days + i64::from(self.day) - 1
    }
}

pub const fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 0,
    }
}

pub const fn high(value: u8) -> u16 { (value as u16) << 8 }

pub fn decode_high(raw: u16) -> Option<u8> {
    (raw != 0x8000 && raw & 0xff == 0).then_some((raw >> 8) as u8)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateTime {
    pub date: Date,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl DateTime {
    pub fn new(date: Date, hour: u8, minute: u8, second: u8) -> Option<Self> {
        (Date::new(date.year, date.month, date.day).is_some()
            && hour < 24 && minute < 60 && second < 60)
            .then_some(Self { date, hour, minute, second })
    }

    pub fn from_raw(year: u16, month: u16, day: u16, time: u16, second: u16) -> Option<Self> {
        let date = Date::new(2000 + u16::from(decode_high(year)?), decode_high(month)?, decode_high(day)?)?;
        Self::new(date, time as u8, (time >> 8) as u8, decode_high(second)?)
    }

    pub const fn time_raw(self) -> u16 { high(self.minute) | self.hour as u16 }

    pub fn seconds(self) -> i64 {
        self.date.day_number() * 86400 + i64::from(self.hour) * 3600
            + i64::from(self.minute) * 60 + i64::from(self.second)
    }
}

impl core::fmt::Display for DateTime {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            self.date.year, self.date.month, self.date.day, self.hour, self.minute, self.second)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raw_and_calendar() {
        let d = DateTime::from_raw(0x1a00, 0x0c00, 0x1200, 0x230c, 0x0600).unwrap();
        assert_eq!(d, DateTime::new(Date::new(2026, 12, 18).unwrap(), 12, 35, 6).unwrap());
        assert_eq!(d.time_raw(), 0x230c);
        assert!(Date::new(2025, 2, 29).is_none());
        assert!(Date::new(2024, 2, 29).is_some());
        assert!(DateTime::from_raw(0x8000, 0x0c00, 0x1200, 0x230c, 0).is_none());
        assert!(DateTime::from_raw(0x1a00, 0x0c01, 0x1200, 0x230c, 0).is_none());
    }
    #[test]
    fn date_transitions() {
        let old = Date::new(2024, 2, 29).unwrap();
        let new = Date::new(2025, 4, 30).unwrap();
        assert_eq!(old.writes_to(new), [Some((DAY, 0x0100)), Some((YEAR, 0x1900)),
            Some((MONTH, 0x0400)), Some((DAY, 0x1e00))]);
        assert_eq!(new.writes_to(new), [None; 4]);
        let a = DateTime::new(Date::new(2024, 2, 29).unwrap(), 23, 59, 59).unwrap();
        let b = DateTime::new(Date::new(2024, 3, 1).unwrap(), 0, 0, 0).unwrap();
        assert_eq!(b.seconds() - a.seconds(), 1);
    }
}
