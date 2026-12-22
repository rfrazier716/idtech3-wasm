//! Arithmetic-coded scans (ITU T.81 annex D and F), as libjpeg decodes them.
//!
//! A marker inside the data is legal here: zeros follow it. A magnitude or a
//! position out of range stops the segment with a warning, and its remaining
//! blocks stay as they are until the next restart.
use alloc::boxed::Box;

use super::input::Input;
use super::message::Message;
use super::{Block, Kind, NATURAL, Scan, Setup};

/// Probability estimation (table D.2): Qe, then the next state after a less
/// and a more probable symbol, and whether the less probable one switches.
const STATES: [(u16, u8, u8, bool); 114] = [
    (0x5a1d, 1, 1, true),
    (0x2586, 14, 2, false),
    (0x1114, 16, 3, false),
    (0x080b, 18, 4, false),
    (0x03d8, 20, 5, false),
    (0x01da, 23, 6, false),
    (0x00e5, 25, 7, false),
    (0x006f, 28, 8, false),
    (0x0036, 30, 9, false),
    (0x001a, 33, 10, false),
    (0x000d, 35, 11, false),
    (0x0006, 9, 12, false),
    (0x0003, 10, 13, false),
    (0x0001, 12, 13, false),
    (0x5a7f, 15, 15, true),
    (0x3f25, 36, 16, false),
    (0x2cf2, 38, 17, false),
    (0x207c, 39, 18, false),
    (0x17b9, 40, 19, false),
    (0x1182, 42, 20, false),
    (0x0cef, 43, 21, false),
    (0x09a1, 45, 22, false),
    (0x072f, 46, 23, false),
    (0x055c, 48, 24, false),
    (0x0406, 49, 25, false),
    (0x0303, 51, 26, false),
    (0x0240, 52, 27, false),
    (0x01b1, 54, 28, false),
    (0x0144, 56, 29, false),
    (0x00f5, 57, 30, false),
    (0x00b7, 59, 31, false),
    (0x008a, 60, 32, false),
    (0x0068, 62, 33, false),
    (0x004e, 63, 34, false),
    (0x003b, 32, 35, false),
    (0x002c, 33, 9, false),
    (0x5ae1, 37, 37, true),
    (0x484c, 64, 38, false),
    (0x3a0d, 65, 39, false),
    (0x2ef1, 67, 40, false),
    (0x261f, 68, 41, false),
    (0x1f33, 69, 42, false),
    (0x19a8, 70, 43, false),
    (0x1518, 72, 44, false),
    (0x1177, 73, 45, false),
    (0x0e74, 74, 46, false),
    (0x0bfb, 75, 47, false),
    (0x09f8, 77, 48, false),
    (0x0861, 78, 49, false),
    (0x0706, 79, 50, false),
    (0x05cd, 48, 51, false),
    (0x04de, 50, 52, false),
    (0x040f, 50, 53, false),
    (0x0363, 51, 54, false),
    (0x02d4, 52, 55, false),
    (0x025c, 53, 56, false),
    (0x01f8, 54, 57, false),
    (0x01a4, 55, 58, false),
    (0x0160, 56, 59, false),
    (0x0125, 57, 60, false),
    (0x00f6, 58, 61, false),
    (0x00cb, 59, 62, false),
    (0x00ab, 61, 63, false),
    (0x008f, 61, 32, false),
    (0x5b12, 65, 65, true),
    (0x4d04, 80, 66, false),
    (0x412c, 81, 67, false),
    (0x37d8, 82, 68, false),
    (0x2fe8, 83, 69, false),
    (0x293c, 84, 70, false),
    (0x2379, 86, 71, false),
    (0x1edf, 87, 72, false),
    (0x1aa9, 87, 73, false),
    (0x174e, 72, 74, false),
    (0x1424, 72, 75, false),
    (0x119c, 74, 76, false),
    (0x0f6b, 74, 77, false),
    (0x0d51, 75, 78, false),
    (0x0bb6, 77, 79, false),
    (0x0a40, 77, 48, false),
    (0x5832, 80, 81, true),
    (0x4d1c, 88, 82, false),
    (0x438e, 89, 83, false),
    (0x3bdd, 90, 84, false),
    (0x34ee, 91, 85, false),
    (0x2eae, 92, 86, false),
    (0x299a, 93, 87, false),
    (0x2516, 86, 71, false),
    (0x5570, 88, 89, true),
    (0x4ca9, 95, 90, false),
    (0x44d9, 96, 91, false),
    (0x3e22, 97, 92, false),
    (0x3824, 99, 93, false),
    (0x32b4, 99, 94, false),
    (0x2e17, 93, 86, false),
    (0x56a8, 95, 96, true),
    (0x4f46, 101, 97, false),
    (0x47e5, 102, 98, false),
    (0x41cf, 103, 99, false),
    (0x3c3d, 104, 100, false),
    (0x375e, 99, 93, false),
    (0x5231, 105, 102, false),
    (0x4c0f, 106, 103, false),
    (0x4639, 107, 104, false),
    (0x415e, 103, 99, false),
    (0x5627, 105, 106, true),
    (0x50e7, 108, 107, false),
    (0x4b85, 109, 103, false),
    (0x5597, 110, 109, false),
    (0x504f, 111, 107, false),
    (0x5a10, 110, 111, true),
    (0x5522, 112, 109, false),
    (0x59eb, 112, 111, true),
    (0x5a1d, 113, 113, false),
];

/// The state a statistics bin starts in that never adapts: an even chance.
const EVEN: u8 = 113;

/// The interval and the code register.
#[derive(Default)]
struct Register {
    code: i32,
    interval: i32,
    /// Bits left in the code register; -1 after an error in this segment.
    count: i32,
}

impl Register {
    fn reset(&mut self) {
        // Two bytes are read before the first decision.
        *self = Self {
            code: 0,
            interval: 0,
            count: -16,
        };
    }

    /// Decodes one decision with the statistics bin `bin` and adapts it.
    fn decide(&mut self, input: &mut Input, bin: &mut u8) -> bool {
        while self.interval < 0x8000 {
            self.count -= 1;
            if self.count < 0 {
                let data = if input.cursor.unread_marker != 0 {
                    0
                } else {
                    match input.byte() {
                        0xFF => {
                            let mut byte = input.byte();
                            while byte == 0xFF {
                                byte = input.byte();
                            }
                            if byte == 0 {
                                0xFF
                            } else {
                                input.cursor.unread_marker = byte;
                                0
                            }
                        }
                        byte => byte,
                    }
                };
                self.code = self.code.wrapping_shl(8) | i32::from(data);
                self.count += 8;
                if self.count < 0 {
                    self.count += 1;
                    if self.count == 0 {
                        self.interval = 0x8000;
                    }
                }
            }
            self.interval = self.interval.wrapping_shl(1);
        }
        let state = *bin;
        let mut more_probable = state & 0x80;
        let (qe, next_less, next_more, switch) =
            STATES[usize::from(state & 0x7F).min(STATES.len() - 1)];
        let qe = i32::from(qe);
        let after_less = more_probable ^ (next_less | if switch { 0x80 } else { 0 });
        let after_more = more_probable ^ next_more;
        self.interval = self.interval.wrapping_sub(qe);
        let split = self.interval.wrapping_shl(self.count as u32);
        if self.code >= split {
            self.code = self.code.wrapping_sub(split);
            // Conditional exchange (D.2.4).
            if self.interval < qe {
                self.interval = qe;
                *bin = after_more;
            } else {
                self.interval = qe;
                *bin = after_less;
                more_probable ^= 0x80;
            }
        } else if self.interval < 0x8000 {
            if self.interval < qe {
                *bin = after_less;
                more_probable ^= 0x80;
            } else {
                *bin = after_more;
            }
        }
        more_probable != 0
    }
}

pub struct Arithmetic {
    register: Register,
    restarts_left: u32,
    last_dc: [i32; 4],
    /// Where a component's DC statistics start, from its previous difference.
    dc_context: [usize; 4],
    dc_stats: [Option<Box<[u8; 64]>>; 16],
    ac_stats: [Option<Box<[u8; 256]>>; 16],
    even: u8,
    /// Conditioning of each table: DC bounds L and U, AC bound Kx.
    lower: [u8; 16],
    upper: [u8; 16],
    band: [u8; 16],
    progressive: bool,
}

impl Arithmetic {
    pub fn new(progressive: bool) -> Self {
        Self {
            register: Register::default(),
            restarts_left: 0,
            last_dc: [0; 4],
            dc_context: [0; 4],
            dc_stats: Default::default(),
            ac_stats: Default::default(),
            even: EVEN,
            lower: [0; 16],
            upper: [1; 16],
            band: [5; 16],
            progressive,
        }
    }

    fn uses_dc(&self, scan: &Scan) -> bool {
        !self.progressive || scan.kind == Kind::DcFirst
    }

    fn uses_ac(&self, scan: &Scan) -> bool {
        !self.progressive || scan.ss != 0
    }

    pub fn start(&mut self, setup: &mut Setup) -> Result<(), Message> {
        let scan = setup.scan;
        for (slot, &index) in scan.components[..scan.count].iter().enumerate() {
            let component = &setup.components[index];
            if self.uses_dc(scan) {
                let table = usize::from(component.dc_table);
                let stats = self
                    .dc_stats
                    .get_mut(table)
                    .ok_or(Message::NoArithmeticTable(table as i32))?;
                **stats.get_or_insert_with(|| Box::new([0; 64])) = [0; 64];
                self.last_dc[slot] = 0;
                self.dc_context[slot] = 0;
            }
            if self.uses_ac(scan) {
                let table = usize::from(component.ac_table);
                let stats = self
                    .ac_stats
                    .get_mut(table)
                    .ok_or(Message::NoArithmeticTable(table as i32))?;
                **stats.get_or_insert_with(|| Box::new([0; 256])) = [0; 256];
            }
        }
        self.lower = setup.tables.dc_lower;
        self.upper = setup.tables.dc_upper;
        self.band = setup.tables.ac_band;
        self.register.reset();
        self.restarts_left = setup.restart_interval;
        Ok(())
    }

    fn restart(
        &mut self,
        input: &mut Input,
        scan: &Scan,
        components: &[super::Component],
        interval: u32,
    ) {
        input.restart();
        for (slot, &index) in scan.components[..scan.count].iter().enumerate() {
            let component = &components[index];
            if self.uses_dc(scan) {
                if let Some(stats) = &mut self.dc_stats[usize::from(component.dc_table)] {
                    **stats = [0; 64];
                }
                self.last_dc[slot] = 0;
                self.dc_context[slot] = 0;
            }
            if self.uses_ac(scan)
                && let Some(stats) = &mut self.ac_stats[usize::from(component.ac_table)]
            {
                **stats = [0; 256];
            }
        }
        self.register.reset();
        self.restarts_left = interval;
    }

    pub fn decode(
        &mut self,
        input: &mut Input,
        scan: &Scan,
        components: &[super::Component],
        interval: u32,
        blocks: &mut [Block],
        owners: &[u8],
    ) {
        if interval != 0 {
            if self.restarts_left == 0 {
                self.restart(input, scan, components, interval);
            }
            self.restarts_left = self.restarts_left.wrapping_sub(1);
        }
        let failed = self.register.count == -1;
        match scan.kind {
            Kind::Sequential if !failed => {
                for (block, &owner) in blocks.iter_mut().zip(owners) {
                    let component = &components[scan.components[usize::from(owner)]];
                    let Some(dc) =
                        self.dc_difference(input, owner.into(), component.dc_table.into())
                    else {
                        return;
                    };
                    block[0] = dc as i16;
                    if !self.ac_band(input, component.ac_table.into(), 1, 63, 0, block) {
                        return;
                    }
                }
            }
            Kind::DcFirst if !failed => {
                for (block, &owner) in blocks.iter_mut().zip(owners) {
                    let component = &components[scan.components[usize::from(owner)]];
                    let Some(dc) =
                        self.dc_difference(input, owner.into(), component.dc_table.into())
                    else {
                        return;
                    };
                    block[0] = dc.wrapping_shl(scan.al.into()) as i16;
                }
            }
            Kind::AcFirst if !failed => {
                let table = components[scan.components[0]].ac_table.into();
                self.ac_band(
                    input,
                    table,
                    scan.ss.into(),
                    scan.se.into(),
                    scan.al,
                    &mut blocks[0],
                );
            }
            Kind::DcRefine => {
                let bit = 1i16.wrapping_shl(scan.al.into());
                for block in blocks.iter_mut() {
                    if self.register.decide(input, &mut self.even) {
                        block[0] |= bit;
                    }
                }
            }
            Kind::AcRefine if !failed => {
                let table = components[scan.components[0]].ac_table.into();
                self.refine(input, table, scan, &mut blocks[0]);
            }
            _ => {}
        }
    }

    fn fail(&mut self, input: &mut Input) {
        input.log.warn(Message::BadArithmeticCode);
        self.register.count = -1;
    }

    /// The magnitude category and bits of a difference (F.1.4.4.1.2), from
    /// statistics `bins` starting at `first` with the width bins at `wide`.
    fn magnitude(
        register: &mut Register,
        input: &mut Input,
        bins: &mut [u8],
        mut at: usize,
        wide: usize,
    ) -> Option<i32> {
        let mut magnitude = i32::from(register.decide(input, &mut bins[at]));
        if magnitude != 0 && wide != 0 {
            at = wide;
            while register.decide(input, &mut bins[at]) {
                magnitude <<= 1;
                if magnitude == 0x8000 {
                    return None;
                }
                at += 1;
            }
        }
        let mut value = magnitude;
        at += 14;
        while magnitude > 1 {
            magnitude >>= 1;
            if register.decide(input, &mut bins[at]) {
                value |= magnitude;
            }
        }
        Some(value)
    }

    /// Decodes the next DC value of the component in slot `slot`, or fails.
    fn dc_difference(&mut self, input: &mut Input, slot: usize, table: usize) -> Option<i32> {
        let Some(stats) = self.dc_stats[table].as_deref_mut() else {
            return Some(self.last_dc[slot]);
        };
        let at = self.dc_context[slot];
        if !self.register.decide(input, &mut stats[at]) {
            self.dc_context[slot] = 0;
        } else {
            let negative = self.register.decide(input, &mut stats[at + 1]);
            let start = at + 2 + usize::from(negative);
            let Some(value) = Self::magnitude(&mut self.register, input, &mut stats[..], start, 20)
            else {
                self.fail(input);
                return None;
            };
            // value is 2^n plus the bits below; the category is 2^n.
            let category = if value == 0 {
                0
            } else {
                1 << (31 - value.leading_zeros())
            };
            let sign_context = if negative { 4 } else { 0 };
            self.dc_context[slot] = if category < (1 << self.lower[table]) >> 1 {
                0
            } else if category > (1 << self.upper[table]) >> 1 {
                12 + sign_context
            } else {
                4 + sign_context
            };
            let difference = if negative { -(value + 1) } else { value + 1 };
            self.last_dc[slot] = self.last_dc[slot].wrapping_add(difference);
        }
        Some(self.last_dc[slot])
    }

    /// Decodes coefficients `first..=last` of one band; false after an error.
    fn ac_band(
        &mut self,
        input: &mut Input,
        table: usize,
        first: usize,
        last: usize,
        shift: u8,
        block: &mut Block,
    ) -> bool {
        let Some(stats) = self.ac_stats[table].as_deref_mut() else {
            return true;
        };
        let mut k = first - 1;
        loop {
            let mut at = 3 * k;
            if self.register.decide(input, &mut stats[at]) {
                return true; // end of band
            }
            loop {
                k += 1;
                if self.register.decide(input, &mut stats[at + 1]) {
                    break;
                }
                at += 3;
                if k >= last {
                    self.fail(input);
                    return false;
                }
            }
            let negative = self.register.decide(input, &mut self.even);
            at += 2;
            // Magnitude: the first decision uses this position's bin, the
            // second as well, then the shared bins for low or high positions.
            let mut magnitude = i32::from(self.register.decide(input, &mut stats[at]));
            if magnitude != 0 && self.register.decide(input, &mut stats[at]) {
                magnitude <<= 1;
                at = if k <= usize::from(self.band[table]) {
                    189
                } else {
                    217
                };
                while self.register.decide(input, &mut stats[at]) {
                    magnitude <<= 1;
                    if magnitude == 0x8000 {
                        self.fail(input);
                        return false;
                    }
                    at += 1;
                }
            }
            let mut value = magnitude;
            at += 14;
            while magnitude > 1 {
                magnitude >>= 1;
                if self.register.decide(input, &mut stats[at]) {
                    value |= magnitude;
                }
            }
            let value = if negative { -(value + 1) } else { value + 1 };
            block[NATURAL[k]] = value.wrapping_shl(shift.into()) as i16;
            if k >= last {
                return true;
            }
        }
    }

    fn refine(&mut self, input: &mut Input, table: usize, scan: &Scan, block: &mut Block) {
        let Some(stats) = self.ac_stats[table].as_deref_mut() else {
            return;
        };
        let one = 1i16.wrapping_shl(scan.al.into());
        let minus_one = one.wrapping_neg();
        let last = usize::from(scan.se);
        // The last position that was nonzero before this scan.
        let mut known = last;
        while known > 0 && block[NATURAL[known]] == 0 {
            known -= 1;
        }
        let mut k = usize::from(scan.ss) - 1;
        loop {
            let mut at = 3 * k;
            if k >= known && self.register.decide(input, &mut stats[at]) {
                return; // end of band
            }
            loop {
                k += 1;
                let coefficient = &mut block[NATURAL[k]];
                if *coefficient != 0 {
                    if self.register.decide(input, &mut stats[at + 2]) {
                        *coefficient = coefficient.wrapping_add(if *coefficient < 0 {
                            minus_one
                        } else {
                            one
                        });
                    }
                    break;
                }
                if self.register.decide(input, &mut stats[at + 1]) {
                    *coefficient = if self.register.decide(input, &mut self.even) {
                        minus_one
                    } else {
                        one
                    };
                    break;
                }
                at += 3;
                if k >= last {
                    self.fail(input);
                    return;
                }
            }
            if k >= last {
                return;
            }
        }
    }
}
