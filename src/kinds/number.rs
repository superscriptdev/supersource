//! A number as text, and two of them compared.

use super::shape::Number;
use std::cmp::Ordering;

impl Number {
    /// What its bytes say, as `read` takes it back to the same bytes. A value that is not a number is `nan` when it has the usual
    /// bits, and its bits otherwise, as `0x7fc00001`.
    pub fn text(self, bytes: &[u8]) -> String {
        if self == Number::Bool && bytes[0] < 2 {
            return (bytes[0] == 1).to_string();
        }
        if let Some(whole) = self.whole(bytes) {
            return whole.to_string();
        }
        let real = self.real(bytes);
        if real.is_nan() {
            let reversed: Vec<u8> = bytes.iter().rev().copied().collect();
            return if bytes == self.of_real(real) { "nan".into() } else { format!("0x{}", crate::hex(&reversed)) };
        }
        let text = if self == Number::F64 { format!("{real:?}") } else { format!("{:?}", real as f32) };
        text.strip_suffix(".0").map_or(text.clone(), str::to_string)
    }

    /// The bytes of the number some text says, or `None` when it says none or one with no place here.
    pub fn read(self, text: &str) -> Option<Vec<u8>> {
        match self {
            Number::Bool => match text {
                "true" | "1" => Some(vec![1]),
                "false" | "0" => Some(vec![0]),
                _ => None,
            },
            Number::F16 | Number::F32 | Number::F64 => {
                let size = self.size() as usize;
                if let Some(digits) = text.strip_prefix("0x").filter(|digits| digits.len() == 2 * size) {
                    return Some(u64::from_str_radix(digits, 16).ok()?.to_le_bytes()[..size].to_vec());
                }
                // A number that is rounded twice may end one off, so each size reads the text itself.
                let single: f32 = if self == Number::F32 { text.parse().ok()? } else { 0.0 };
                Some(match self {
                    Number::F32 if !single.is_nan() => single.to_le_bytes().to_vec(),
                    Number::F32 => self.of_real(f64::NAN),
                    _ => self.of_real(text.parse().ok()?),
                })
            }
            _ => self.of_whole(text.parse().ok()?),
        }
    }

    /// What it is as a number with a fraction. One with more than 53 bits is the nearest there is.
    pub fn real(self, bytes: &[u8]) -> f64 {
        match self {
            Number::F16 => from_half(u16::from_le_bytes([bytes[0], bytes[1]])),
            Number::F32 => f32::from_le_bytes(bytes[..4].try_into().unwrap()) as f64,
            Number::F64 => f64::from_le_bytes(bytes[..8].try_into().unwrap()),
            _ => self.whole(bytes).unwrap() as f64,
        }
    }

    fn of_real(self, real: f64) -> Vec<u8> {
        match self {
            Number::F16 if real.is_nan() => 0x7e00u16.to_le_bytes().to_vec(),
            Number::F32 if real.is_nan() => 0x7fc0_0000u32.to_le_bytes().to_vec(),
            Number::F64 if real.is_nan() => 0x7ff8_0000_0000_0000u64.to_le_bytes().to_vec(),
            Number::F16 => to_half(real).to_le_bytes().to_vec(),
            Number::F32 => (real as f32).to_le_bytes().to_vec(),
            _ => real.to_le_bytes().to_vec(),
        }
    }

    /// How two of them compare by what they say.
    pub fn compare(self, one: &[u8], two: &[u8]) -> Option<Ordering> {
        match (self.whole(one), self.whole(two)) {
            (Some(one), Some(two)) => Some(one.cmp(&two)),
            _ => self.real(one).partial_cmp(&self.real(two)),
        }
    }
}

fn from_half(bits: u16) -> f64 {
    let sign = if bits >> 15 == 1 { -1.0 } else { 1.0 };
    let (power, part) = ((bits >> 10 & 31) as i32, (bits & 1023) as f64);
    match power {
        0 => sign * part * 2f64.powi(-24),
        31 if part == 0.0 => sign * f64::INFINITY,
        31 => f64::NAN,
        _ => sign * (1024.0 + part) * 2f64.powi(power - 25),
    }
}

/// The nearest half, and the even one of two that are as near.
fn to_half(real: f64) -> u16 {
    let sign = (real.is_sign_negative() as u16) << 15;
    let size = real.abs();
    if size >= 65520.0 {
        return sign | 31 << 10;
    }
    // Halves of one power of two lie 1024 steps apart, and one that is rounded up past the last is the first of the next.
    let power = if size < 2f64.powi(-14) { -14 } else { (size.to_bits() >> 52) as i32 - 1023 };
    let steps = (size * 2f64.powi(10 - power)).round_ties_even() as u16;
    sign | ((power + 14) as u16 * 1024 + steps)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chance::Chance;

    #[test]
    fn every_number_comes_back_from_its_text() {
        for bits in 0..=u16::MAX {
            let bytes = bits.to_le_bytes();
            for number in [Number::F16, Number::I16, Number::U16] {
                let text = number.text(&bytes);
                assert_eq!(number.read(&text).as_deref(), Some(&bytes[..]), "{} {text}", number.word());
            }
        }
        let mut chance = Chance::new(61);
        for _ in 0..100_000 {
            let all = chance.next().to_le_bytes();
            for number in Number::ALL {
                let mut bytes = all[..number.size() as usize].to_vec();
                if number == Number::Bool {
                    bytes[0] &= 1;
                }
                let text = number.text(&bytes);
                assert_eq!(number.read(&text), Some(bytes), "{} {text}", number.word());
            }
        }
    }

    #[test]
    fn a_number_reads_as_the_nearest_there_is() {
        let half = |text: &str| u16::from_le_bytes(Number::F16.read(text).unwrap().try_into().unwrap());
        assert_eq!(["1", "-2", "65504", "65520", "0.1"].map(half), [0x3c00, 0xc000, 0x7bff, 0x7c00, 0x2e66]);
        // Halfway between two goes to the even one, and the smallest are evenly apart.
        assert_eq!(["2049", "2051", "5.960464477539063e-8", "-0"].map(half), [0x6800, 0x6802, 1, 0x8000]);
        assert_eq!(Number::F32.text(&0.1f32.to_le_bytes()), "0.1");
        assert_eq!(Number::F64.text(&5f64.to_le_bytes()), "5");
        let refused = [(Number::U8, "256"), (Number::I8, "-129"), (Number::Bool, "2"), (Number::F32, "x"), (Number::U8, "")];
        assert!(refused.iter().all(|(number, text)| number.read(text).is_none()));
        assert_eq!(Number::U64.compare(&u64::MAX.to_le_bytes(), &1u64.to_le_bytes()), Some(Ordering::Greater));
    }
}
