//! Monotonic millisecond based pacing for automatic Elster requests.
#[derive(Debug)]
pub struct TxControl {
    // 10 ms buckets, enough for the maximum supported 2500 ms window.
    buckets: [u32; 250],
    epoch: Option<u64>,
    last_tx: Option<u64>,
    waiting: Option<u64>,
}
impl Default for TxControl {
    fn default() -> Self { Self { buckets: [0;250], epoch: None, last_tx: None, waiting: None } }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision { Ready, Interval, Busy, BusyLimit }
impl TxControl {
    fn advance(&mut self, now: u64) {
        let slot = now / 10;
        if let Some(old) = self.epoch {
            if slot < old || slot-old >= 250 { self.buckets.fill(0); }
            else { for s in old+1..=slot { self.buckets[(s%250) as usize]=0; } }
        }
        self.epoch=Some(slot);
    }
    pub fn observe(&mut self, now:u64, dlc:u8, extended:bool) {
        self.advance(now);
        let bits = (if extended {67} else {47}) + 8*u32::from(dlc.min(8));
        let i=(now/10%250) as usize;
        self.buckets[i]=self.buckets[i].saturating_add(bits + bits/4);
    }
    pub fn load_percent(&mut self, now:u64, window:u64, bitrate:u32)->u64 {
        self.advance(now);
        let slots=window.div_ceil(10).clamp(1,250);
        let slot=now/10;
        let bits:u64=(0..slots.min(slot+1)).map(|i|u64::from(self.buckets[((slot-i)%250) as usize])).sum();
        bits.saturating_mul(100_000)/(window.max(1)*u64::from(bitrate.max(1)))
    }
    pub fn decision(&mut self, now:u64, min_interval:u64, window:u64, bitrate:u32, limit:u64, max_wait:u64)->Decision {
        if self.last_tx.is_some_and(|t|now.saturating_sub(t)<min_interval) {return Decision::Interval;}
        if self.load_percent(now,window,bitrate)<limit {self.waiting=None; return Decision::Ready;}
        let start=*self.waiting.get_or_insert(now);
        if now.saturating_sub(start)>=max_wait {Decision::BusyLimit} else {Decision::Busy}
    }
    pub fn sent(&mut self, now:u64) {self.last_tx=Some(now); self.waiting=None;}
    pub fn cancel_wait(&mut self) {self.waiting=None;}
}
#[cfg(test)]
mod tests {
 use super::*;
 #[test] fn pacing_and_load(){let mut c=TxControl::default(); assert_eq!(c.decision(0,600,250,20000,11,2000),Decision::Ready); c.sent(0); assert_eq!(c.decision(599,600,250,20000,11,2000),Decision::Interval); for _ in 0..10 {c.observe(600,7,false);} assert_eq!(c.decision(600,600,250,20000,11,2000),Decision::Busy); assert_eq!(c.decision(850,600,250,20000,11,2000),Decision::Ready);}
 #[test] fn sustained_load(){let mut c=TxControl::default(); for t in (0..=2000).step_by(100) {for _ in 0..10 {c.observe(t,7,false);} let d=c.decision(t,600,250,20000,11,2000); assert_eq!(d,if t==2000 {Decision::BusyLimit}else{Decision::Busy});}}
}
