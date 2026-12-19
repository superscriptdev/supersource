//! SHA-256 (FIPS 180-4), in plain Rust and with the processor's own instructions where it has them.

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01,
    0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc,
    0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147,
    0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08,
    0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
    0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

const START: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];

/// A hash being made from bytes that arrive a run at a time.
#[derive(Clone)]
pub struct Sha256 {
    state: [u32; 8],
    waiting: [u8; 64],
    held: usize,
    length: u64,
}

impl Default for Sha256 {
    fn default() -> Self {
        Sha256 { state: START, waiting: [0; 64], held: 0, length: 0 }
    }
}

impl Sha256 {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, mut bytes: &[u8]) {
        self.length = self.length.wrapping_add(bytes.len() as u64);
        if self.held > 0 {
            let take = bytes.len().min(64 - self.held);
            self.waiting[self.held..self.held + take].copy_from_slice(&bytes[..take]);
            self.held += take;
            bytes = &bytes[take..];
            if self.held < 64 {
                return;
            }
            let whole = self.waiting;
            mix(&mut self.state, &whole);
            self.held = 0;
        }
        let whole = bytes.len() & !63;
        mix(&mut self.state, &bytes[..whole]);
        let rest = &bytes[whole..];
        self.waiting[..rest.len()].copy_from_slice(rest);
        self.held = rest.len();
    }

    pub fn done(mut self) -> [u8; 32] {
        let bits = self.length.wrapping_mul(8);
        let mut last = [0u8; 128];
        last[..self.held].copy_from_slice(&self.waiting[..self.held]);
        last[self.held] = 0x80;
        let size = if self.held < 56 { 64 } else { 128 };
        last[size - 8..size].copy_from_slice(&bits.to_be_bytes());
        mix(&mut self.state, &last[..size]);
        let mut digest = [0u8; 32];
        for (into, word) in digest.chunks_exact_mut(4).zip(self.state) {
            into.copy_from_slice(&word.to_be_bytes());
        }
        digest
    }
}

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.add(bytes);
    hash.done()
}

/// Mixes whole runs of 64 bytes into the state.
fn mix(state: &mut [u32; 8], bytes: &[u8]) {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("sha")
        && std::arch::is_x86_feature_detected!("sse4.1")
        && std::arch::is_x86_feature_detected!("ssse3")
    {
        // The instructions it uses are there, as was just asked.
        unsafe { x86::mix(state, bytes) };
        return;
    }
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("sha2") {
        // The instructions it uses are there, as was just asked.
        unsafe { arm::mix(state, bytes) };
        return;
    }
    plain(state, bytes);
}

fn plain(state: &mut [u32; 8], bytes: &[u8]) {
    for run in bytes.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (word, four) in w.iter_mut().zip(run.chunks_exact(4)) {
            *word = u32::from_be_bytes(four.try_into().unwrap());
        }
        for i in 16..64 {
            let a = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let b = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(a).wrapping_add(w[i - 7]).wrapping_add(b);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let pick = (e & f) ^ (!e & g);
            let one = h.wrapping_add(s1).wrapping_add(pick).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let most = (a & b) ^ (a & c) ^ (b & c);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(one);
            d = c;
            c = b;
            b = a;
            a = one.wrapping_add(s0.wrapping_add(most));
        }
        for (into, add) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *into = into.wrapping_add(add);
        }
    }
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::K;
    use std::arch::x86_64::*;

    /// The processor has `sha`, `sse4.1` and `ssse3`, which the caller asked it.
    #[target_feature(enable = "sha,sse2,ssse3,sse4.1")]
    pub unsafe fn mix(state: &mut [u32; 8], bytes: &[u8]) {
        // Every load is inside `state`, `K` or one run of 64 bytes.
        unsafe {
            let order = _mm_set_epi64x(0x0c0d0e0f08090a0b, 0x0405060700010203);
            let low = _mm_shuffle_epi32(_mm_loadu_si128(state.as_ptr().cast()), 0xB1);
            let high = _mm_shuffle_epi32(_mm_loadu_si128(state.as_ptr().add(4).cast()), 0x1B);
            let mut abef = _mm_alignr_epi8(low, high, 8);
            let mut cdgh = _mm_blend_epi16(high, low, 0xF0);
            for run in bytes.chunks_exact(64) {
                let (abef_before, cdgh_before) = (abef, cdgh);
                let mut w = [_mm_setzero_si128(); 4];
                for (i, word) in w.iter_mut().enumerate() {
                    *word = _mm_shuffle_epi8(_mm_loadu_si128(run.as_ptr().add(i * 16).cast()), order);
                }
                for i in 0..16 {
                    let now = w[i & 3];
                    let add = _mm_add_epi32(now, _mm_loadu_si128(K.as_ptr().add(i * 4).cast()));
                    cdgh = _mm_sha256rnds2_epu32(cdgh, abef, add);
                    abef = _mm_sha256rnds2_epu32(abef, cdgh, _mm_shuffle_epi32(add, 0x0E));
                    if i < 12 {
                        let (next, after, last) = (w[(i + 1) & 3], w[(i + 2) & 3], w[(i + 3) & 3]);
                        let sum = _mm_add_epi32(_mm_sha256msg1_epu32(now, next), _mm_alignr_epi8(last, after, 4));
                        w[i & 3] = _mm_sha256msg2_epu32(sum, last);
                    }
                }
                abef = _mm_add_epi32(abef, abef_before);
                cdgh = _mm_add_epi32(cdgh, cdgh_before);
            }
            let low = _mm_shuffle_epi32(abef, 0x1B);
            let high = _mm_shuffle_epi32(cdgh, 0xB1);
            _mm_storeu_si128(state.as_mut_ptr().cast(), _mm_blend_epi16(low, high, 0xF0));
            _mm_storeu_si128(state.as_mut_ptr().add(4).cast(), _mm_alignr_epi8(high, low, 8));
        }
    }
}

#[cfg(target_arch = "aarch64")]
mod arm {
    use super::K;
    use std::arch::aarch64::*;

    /// The processor has `sha2`, which the caller asked it.
    #[target_feature(enable = "neon,sha2")]
    pub unsafe fn mix(state: &mut [u32; 8], bytes: &[u8]) {
        // Every load is inside `state`, `K` or one run of 64 bytes.
        unsafe {
            let mut low = vld1q_u32(state.as_ptr());
            let mut high = vld1q_u32(state.as_ptr().add(4));
            for run in bytes.chunks_exact(64) {
                let (low_before, high_before) = (low, high);
                let mut w = [vdupq_n_u32(0); 4];
                for (i, word) in w.iter_mut().enumerate() {
                    *word = vreinterpretq_u32_u8(vrev32q_u8(vld1q_u8(run.as_ptr().add(i * 16))));
                }
                for i in 0..16 {
                    let now = w[i & 3];
                    let add = vaddq_u32(now, vld1q_u32(K.as_ptr().add(i * 4)));
                    let before = low;
                    low = vsha256hq_u32(low, high, add);
                    high = vsha256h2q_u32(high, before, add);
                    if i < 12 {
                        let (next, after, last) = (w[(i + 1) & 3], w[(i + 2) & 3], w[(i + 3) & 3]);
                        w[i & 3] = vsha256su1q_u32(vsha256su0q_u32(now, next), after, last);
                    }
                }
                low = vaddq_u32(low, low_before);
                high = vaddq_u32(high, high_before);
            }
            vst1q_u32(state.as_mut_ptr(), low);
            vst1q_u32(state.as_mut_ptr().add(4), high);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn the_standard_s_own_examples() {
        assert_eq!(hex(&sha256(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(
            hex(&sha256(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(hex(&sha256(&vec![b'a'; 1_000_000])), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
    }

    #[test]
    fn plain_rust_and_the_processor_agree_at_every_length() {
        let bytes: Vec<u8> = (0..1000u32).map(|i| (i * 7 + i / 3) as u8).collect();
        for length in 0..300 {
            let mut in_parts = Sha256::new();
            bytes[..length].chunks(37).for_each(|part| in_parts.add(part));
            assert_eq!(in_parts.done(), sha256(&bytes[..length]));
        }
        let (mut a, mut b) = (START, START);
        mix(&mut a, &bytes[..960]);
        plain(&mut b, &bytes[..960]);
        assert_eq!(a, b);
    }
}
