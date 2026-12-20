use rand::RngExt;
use rand::rngs::StdRng;
use serde::{Deserialize, Serialize};
use std::fmt;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

pub const DIGITS: &[u8] = b"0123456789";
pub const SYMBOLS_CURATED: &[u8] = b"!@#$%^&*-_=+?";
pub const SYMBOLS_EXTENDED: &[u8] = b"!@#$%^&*()-_=+[]{}|;:,.<>?";
pub const SYMBOLS_FULL: &[u8] = b"!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~";

const SLOT_NUMERAL_PROB: f64 = 0.125;
const SLOT_SYMBOL_PROB: f64 = 0.125;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SymbolLevel {
    #[default]
    Curated = 0,
    Extended = 1,
    Full = 2,
}

impl SymbolLevel {
    pub const fn charset(self) -> &'static [u8] {
        match self {
            Self::Curated => SYMBOLS_CURATED,
            Self::Extended => SYMBOLS_EXTENDED,
            Self::Full => SYMBOLS_FULL,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GenerateOptions {
    pub numerals: bool,
    pub symbols: Option<SymbolLevel>,
}

impl GenerateOptions {
    const fn is_plain(self) -> bool {
        !self.numerals && self.symbols.is_none()
    }
}

// 14 basic single-keystroke onsets (ㄱ, ㄴ, ㄷ, ㄹ, ㅁ, ㅂ, ㅅ, ㅇ, ㅈ, ㅊ, ㅋ, ㅌ, ㅍ, ㅎ)
pub const ALLOWED_ONSETS: &[u8] = &[0, 2, 3, 5, 6, 7, 9, 11, 12, 14, 15, 16, 17, 18];
// 13 acoustically distinct single-keystroke vowels (ㅏ, ㅑ, ㅓ, ㅕ, ㅗ, ㅛ, ㅜ, ㅠ, ㅡ, ㅣ, ㅘ, ㅝ, ㅢ)
pub const ALLOWED_VOWELS: &[u8] = &[0, 2, 4, 6, 8, 9, 12, 13, 14, 17, 18, 19, 20];
// 7 neutralized single-keystroke codas(ㄱ, ㄴ, ㄷ, ㄹ, ㅁ, ㅂ, ㅇ)
pub const ALLOWED_CODAS: &[u8] = &[1, 4, 7, 8, 16, 17, 21];

pub const CHO_IEUNG: u8 = 11;
pub const CHO_NIEUN: u8 = 2;
pub const CHO_RIEUL: u8 = 5;
pub const CHO_MIEUM: u8 = 6;

pub const JONG_GIYEOK: u8 = 1;
pub const JONG_NIEUN: u8 = 4;
pub const JONG_DIGEUT: u8 = 7;
pub const JONG_RIEUL: u8 = 8;
pub const JONG_BIEUP: u8 = 17;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Token {
    L(u8), // Onset: 0..=18
    V(u8), // Nucleus: 0..=20
    T(u8), // Non-empty coda: 1..=27
}

impl Token {
    pub const fn to_u8(self) -> u8 {
        match self {
            Token::L(l) => l,
            Token::V(v) => 19 + v,
            Token::T(t) => 39 + t,
        }
    }

    pub const fn from_u8(b: u8) -> Option<Self> {
        match b {
            0..=18 => Some(Token::L(b)),
            19..=39 => Some(Token::V(b - 19)),
            40..=66 => Some(Token::T(b - 39)),
            _ => None,
        }
    }
}

pub fn decompose_hangul(c: char) -> Option<(u8, u8, u8)> {
    let cp = c as u32;
    if !(0xAC00..=0xD7A3).contains(&cp) {
        return None;
    }
    let idx = cp - 0xAC00;
    Some((
        (idx / 588) as u8,
        ((idx % 588) / 28) as u8,
        (idx % 28) as u8,
    ))
}

pub fn compose_hangul(l: u8, v: u8, t: u8) -> char {
    let cp = 0xAC00 + (u32::from(l) * 21 + u32::from(v)) * 28 + u32::from(t);
    char::from_u32(cp).expect("valid Hangul syllable")
}

pub fn is_allowed_transition(prev2: Token, prev1: Token, next: Token) -> bool {
    match (prev2, prev1, next) {
        (Token::L(l), _, _) | (_, Token::L(l), _) | (_, _, Token::L(l))
            if !ALLOWED_ONSETS.contains(&l) =>
        {
            false
        }
        (Token::V(v), _, _) | (_, Token::V(v), _) | (_, _, Token::V(v))
            if !ALLOWED_VOWELS.contains(&v) =>
        {
            false
        }
        (Token::T(t), _, _) | (_, Token::T(t), _) | (_, _, Token::T(t))
            if !ALLOWED_CODAS.contains(&t) =>
        {
            false
        }
        // Prevent resyllabification (연음) after any coda
        (Token::V(_), Token::T(_), Token::L(CHO_IEUNG)) => false,
        // Prevent same-vowel hiatus and coalescence (오아~와, 우어~워, 으이~의) across open-syllable ㅇ
        (Token::V(v1), Token::L(CHO_IEUNG), Token::V(v2))
            if v1 == v2 || matches!((v1, v2), (8, 0) | (13, 4) | (18, 20)) =>
        {
            false
        }
        // Prevent liquidization (유음화: ㄴ+ㄹ, ㄹ+ㄴ)
        (Token::V(_), Token::T(JONG_NIEUN), Token::L(CHO_RIEUL)) => false,
        (Token::V(_), Token::T(JONG_RIEUL), Token::L(CHO_NIEUN)) => false,
        // Prevent obstruent nasalization (비음화: {ㄱ,ㄷ,ㅂ} + {ㄴ,ㅁ})
        (
            Token::V(_),
            Token::T(JONG_GIYEOK | JONG_DIGEUT | JONG_BIEUP),
            Token::L(CHO_NIEUN | CHO_MIEUM),
        ) => false,
        _ => true,
    }
}

fn push_qwerty_2set(l: u8, v: u8, t: u8, out: &mut String) {
    const ONSETS: [&str; 19] = [
        "r", "R", "s", "e", "E", "f", "a", "q", "Q", "t", "T", "d", "w", "W", "c", "z", "x", "v",
        "g",
    ];
    const VOWELS: [&str; 21] = [
        "k", "o", "i", "O", "j", "p", "u", "P", "h", "hk", "ho", "hl", "y", "n", "nj", "np", "nl",
        "b", "m", "ml", "l",
    ];
    const CODAS: [&str; 28] = [
        "", "r", "R", "rt", "s", "sw", "sg", "e", "f", "fr", "fa", "fq", "ft", "fx", "fv", "fg",
        "a", "q", "qt", "t", "T", "d", "w", "c", "z", "x", "v", "g",
    ];

    out.push_str(ONSETS[usize::from(l)]);
    out.push_str(VOWELS[usize::from(v)]);
    out.push_str(CODAS[usize::from(t)]);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConvertError {
    UnsupportedChar(char),
}

impl fmt::Display for ConvertError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedChar(c) => {
                write!(
                    f,
                    "unsupported character {:?} (expected Hangul syllables, numerals, or ASCII symbols)",
                    c
                )
            }
        }
    }
}

impl std::error::Error for ConvertError {}

pub fn convert_to_qwerty(input: &str) -> Result<Zeroizing<String>, ConvertError> {
    let mut out = Zeroizing::new(String::with_capacity(input.len() * 2));
    for c in input.chars() {
        if let Some((l, v, t)) = decompose_hangul(c) {
            push_qwerty_2set(l, v, t, &mut out);
        } else if c.is_ascii_digit() || (c.is_ascii() && SYMBOLS_FULL.contains(&(c as u8))) {
            out.push(c);
        } else {
            return Err(ConvertError::UnsupportedChar(c));
        }
    }
    Ok(out)
}

#[derive(Serialize, Deserialize)]
pub struct PackedModel {
    pub starts: Vec<[u8; 2]>,
    pub start_weights: Vec<u16>,
    pub keys: Vec<[u8; 2]>,
    pub lens: Vec<u8>,
    pub values: Vec<u8>,
    pub weights: Vec<u16>,
}

impl PackedModel {
    pub fn to_bytes(&self) -> Result<Vec<u8>, postcard::Error> {
        postcard::to_allocvec(self)
    }
}

#[derive(Debug)]
pub enum ModelError {
    Postcard(postcard::Error),
    Corrupt,
}

impl From<postcard::Error> for ModelError {
    fn from(err: postcard::Error) -> Self {
        Self::Postcard(err)
    }
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Postcard(e) => write!(f, "postcard decode error: {e}"),
            Self::Corrupt => write!(f, "corrupt or inconsistent transition table"),
        }
    }
}

impl std::error::Error for ModelError {}

#[derive(Zeroize, ZeroizeOnDrop)]
pub struct GeneratedPassword {
    pub hangul: String,
    pub qwerty: String,
    #[zeroize(skip)]
    pub entropy_bits: f64,
}

pub struct RuntimeModel {
    starts: Vec<[u8; 2]>,
    start_cdf: Vec<u32>,
    keys: Vec<[u8; 2]>,
    offsets: Vec<u32>,
    values: Vec<u8>,
    cdf: Vec<u32>,
}

impl RuntimeModel {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ModelError> {
        let packed: PackedModel = postcard::from_bytes(bytes)?;

        if packed.starts.is_empty()
            || packed.starts.len() != packed.start_weights.len()
            || !packed.starts.windows(2).all(|w| w[0] < w[1])
            || packed.keys.len() != packed.lens.len()
            || !packed.keys.windows(2).all(|w| w[0] < w[1])
            || packed.values.len() != packed.weights.len()
        {
            return Err(ModelError::Corrupt);
        }

        let mut offsets = Vec::with_capacity(packed.lens.len() + 1);
        let mut acc: u32 = 0;
        offsets.push(0);
        for &len in &packed.lens {
            // Out-degree >= 2 guarantees strictly positive surprisal at every step
            if len < 2 {
                return Err(ModelError::Corrupt);
            }
            acc = acc.checked_add(u32::from(len)).ok_or(ModelError::Corrupt)?;
            offsets.push(acc);
        }
        if acc as usize != packed.values.len() {
            return Err(ModelError::Corrupt);
        }

        let mut start_cdf = Vec::with_capacity(packed.starts.len());
        let mut start_acc: u32 = 0;
        for (&[l, v], &w) in packed.starts.iter().zip(&packed.start_weights) {
            if w == 0 || !ALLOWED_ONSETS.contains(&l) || !ALLOWED_VOWELS.contains(&v) {
                return Err(ModelError::Corrupt);
            }
            let key = [Token::L(l).to_u8(), Token::V(v).to_u8()];
            if packed.keys.binary_search(&key).is_err() {
                return Err(ModelError::Corrupt);
            }
            start_acc = start_acc
                .checked_add(u32::from(w))
                .ok_or(ModelError::Corrupt)?;
            start_cdf.push(start_acc);
        }

        let mut cdf = Vec::with_capacity(packed.weights.len());
        for (i, &[a, b]) in packed.keys.iter().enumerate() {
            let (Some(prev2), Some(prev1)) = (Token::from_u8(a), Token::from_u8(b)) else {
                return Err(ModelError::Corrupt);
            };
            let start = offsets[i] as usize;
            let end = offsets[i + 1] as usize;
            let val_slice = &packed.values[start..end];
            let weight_slice = &packed.weights[start..end];

            // Strictly ascending tokens prevent duplicate edges from overstating surprisal
            if !val_slice.windows(2).all(|w| w[0] < w[1]) {
                return Err(ModelError::Corrupt);
            }

            let mut row_acc: u32 = 0;
            for (&c, &w) in val_slice.iter().zip(weight_slice) {
                if w == 0 {
                    return Err(ModelError::Corrupt);
                }
                let Some(next) = Token::from_u8(c) else {
                    return Err(ModelError::Corrupt);
                };
                let valid_edge = matches!(
                    (prev2, prev1, next),
                    (Token::L(_), Token::V(_), Token::T(_) | Token::L(_))
                        | (Token::V(_), Token::T(_), Token::L(_))
                        | (Token::T(_) | Token::V(_), Token::L(_), Token::V(_))
                );
                if !valid_edge
                    || !is_allowed_transition(prev2, prev1, next)
                    || packed.keys.binary_search(&[b, c]).is_err()
                {
                    return Err(ModelError::Corrupt);
                }
                row_acc = row_acc
                    .checked_add(u32::from(w))
                    .ok_or(ModelError::Corrupt)?;
                cdf.push(row_acc);
            }
        }

        Ok(Self {
            starts: packed.starts,
            start_cdf,
            keys: packed.keys,
            offsets,
            values: packed.values,
            cdf,
        })
    }

    fn next_transitions(&self, prev2: Token, prev1: Token) -> (&[u8], &[u32]) {
        let key = [prev2.to_u8(), prev1.to_u8()];
        let idx = self.keys.binary_search(&key).expect("validated key");
        let start = self.offsets[idx] as usize;
        let end = self.offsets[idx + 1] as usize;
        (&self.values[start..end], &self.cdf[start..end])
    }

    fn sample_cdf(cdf: &[u32], rng: &mut impl RngExt) -> (usize, f64) {
        let total = *cdf.last().expect("validated non-empty cdf");
        let r = rng.random_range(0..total);
        let idx = cdf.partition_point(|&c| c <= r);
        let prev = if idx == 0 { 0 } else { cdf[idx - 1] };
        let weight = cdf[idx] - prev;
        let surprisal = (f64::from(total) / f64::from(weight)).log2();
        (idx, surprisal)
    }

    fn sample_next(&self, prev2: Token, prev1: Token, rng: &mut impl RngExt) -> (Token, f64) {
        let (vals, cdf) = self.next_transitions(prev2, prev1);
        let (idx, surprisal) = Self::sample_cdf(cdf, rng);
        let tok = Token::from_u8(vals[idx]).expect("validated token");
        (tok, surprisal)
    }

    pub fn generate(&self, target_bits: f64) -> GeneratedPassword {
        self.generate_with_options(target_bits, GenerateOptions::default())
    }

    pub fn generate_with_rng(&self, target_bits: f64, rng: &mut impl RngExt) -> GeneratedPassword {
        self.generate_with_options_and_rng(target_bits, GenerateOptions::default(), rng)
    }

    pub fn generate_with_options(
        &self,
        target_bits: f64,
        options: GenerateOptions,
    ) -> GeneratedPassword {
        let mut rng: StdRng = rand::make_rng();
        self.generate_with_options_and_rng(target_bits, options, &mut rng)
    }

    pub fn generate_with_options_and_rng(
        &self,
        target_bits: f64,
        options: GenerateOptions,
        rng: &mut impl RngExt,
    ) -> GeneratedPassword {
        let (start_idx, mut bits) = Self::sample_cdf(&self.start_cdf, rng);
        let [mut l, mut v] = self.starts[start_idx];
        let mut syllables = Zeroizing::new(Vec::<[u8; 3]>::new());

        loop {
            let syllable_count = syllables.len() + 1;
            if !target_bits.is_finite()
                || bits + min_slot_surprisal(syllable_count, options) >= target_bits
            {
                syllables.push([l, v, 0]);
                break;
            }

            let (next_tok, s1) = self.sample_next(Token::L(l), Token::V(v), rng);
            bits += s1;

            match next_tok {
                Token::T(t) => {
                    syllables.push([l, v, t]);

                    let (Token::L(next_l), s2) = self.sample_next(Token::V(v), Token::T(t), rng)
                    else {
                        unreachable!("validated transition")
                    };
                    bits += s2;

                    let (Token::V(next_v), s3) =
                        self.sample_next(Token::T(t), Token::L(next_l), rng)
                    else {
                        unreachable!("validated transition")
                    };
                    bits += s3;

                    l = next_l;
                    v = next_v;
                }
                Token::L(next_l) => {
                    syllables.push([l, v, 0]);

                    let (Token::V(next_v), s2) =
                        self.sample_next(Token::V(v), Token::L(next_l), rng)
                    else {
                        unreachable!("validated transition")
                    };
                    bits += s2;

                    l = next_l;
                    v = next_v;
                }
                Token::V(_) => unreachable!("validated transition"),
            }
        }

        let (boundary_chars, slot_bits) = sample_boundary_slots(syllables.len(), options, rng);
        bits += slot_bits;

        let mut hangul = String::new();
        let mut qwerty = String::new();
        for (i, &ch) in boundary_chars.iter().enumerate() {
            if ch != 0 {
                hangul.push(char::from(ch));
                qwerty.push(char::from(ch));
            }
            if let Some(&[sl, sv, st]) = syllables.get(i) {
                hangul.push(compose_hangul(sl, sv, st));
                push_qwerty_2set(sl, sv, st, &mut qwerty);
            }
        }

        GeneratedPassword {
            hangul,
            qwerty,
            entropy_bits: bits,
        }
    }
}

fn slot_probs(options: GenerateOptions) -> (f64, f64, f64) {
    let p_n = if options.numerals {
        SLOT_NUMERAL_PROB
    } else {
        0.0
    };
    let p_y = if options.symbols.is_some() {
        SLOT_SYMBOL_PROB
    } else {
        0.0
    };
    let p_0 = 1.0 - p_n - p_y;
    (p_n, p_y, p_0)
}

fn slot_partition(r: usize, need_n: bool, need_y: bool, p_n: f64, p_y: f64) -> f64 {
    let rf = r as f64;
    match (need_n, need_y) {
        (false, false) => 1.0,
        (true, false) => {
            if r == 0 {
                0.0
            } else {
                -(rf * (1.0 - p_n).ln()).exp_m1()
            }
        }
        (false, true) => {
            if r == 0 {
                0.0
            } else {
                -(rf * (1.0 - p_y).ln()).exp_m1()
            }
        }
        (true, true) => {
            if r < 2 {
                0.0
            } else {
                let p_0 = 1.0 - p_n - p_y;
                1.0 - (1.0 - p_n).powf(rf) - (1.0 - p_y).powf(rf) + p_0.powf(rf)
            }
        }
    }
}

fn slot_surprisal(slots: usize, count_n: usize, count_y: usize, options: GenerateOptions) -> f64 {
    if options.is_plain() {
        return 0.0;
    }
    let (p_n, p_y, p_0) = slot_probs(options);
    let z = slot_partition(slots, options.numerals, options.symbols.is_some(), p_n, p_y);
    let empty = slots - count_n - count_y;

    let mut surprisal = z.log2() - (empty as f64) * p_0.log2();
    if count_n > 0 {
        surprisal += (count_n as f64) * (DIGITS.len() as f64 / p_n).log2();
    }
    if let Some(level) = options.symbols
        && count_y > 0
    {
        surprisal += (count_y as f64) * (level.charset().len() as f64 / p_y).log2();
    }
    surprisal
}

fn min_slot_surprisal(syllables: usize, options: GenerateOptions) -> f64 {
    if options.is_plain() {
        return 0.0;
    }
    debug_assert!(syllables >= 1);
    slot_surprisal(
        syllables + 1,
        usize::from(options.numerals),
        usize::from(options.symbols.is_some()),
        options,
    )
}

fn sample_boundary_slots(
    syllables: usize,
    options: GenerateOptions,
    rng: &mut impl RngExt,
) -> (Zeroizing<Vec<u8>>, f64) {
    let slots = syllables + 1;
    let mut boundary_chars = Zeroizing::new(vec![0u8; slots]);
    if options.is_plain() {
        return (boundary_chars, 0.0);
    }

    let (p_n, p_y, p_0) = slot_probs(options);
    let sym_charset = options.symbols.map(SymbolLevel::charset);
    let mut need_n = options.numerals;
    let mut need_y = options.symbols.is_some();
    let mut count_n = 0usize;
    let mut count_y = 0usize;

    for (i, slot) in boundary_chars.iter_mut().enumerate() {
        let rem_after = slots - i - 1;
        let w_digit = if options.numerals {
            p_n * slot_partition(rem_after, false, need_y, p_n, p_y)
        } else {
            0.0
        };
        let w_symbol = if options.symbols.is_some() {
            p_y * slot_partition(rem_after, need_n, false, p_n, p_y)
        } else {
            0.0
        };
        let w_empty = p_0 * slot_partition(rem_after, need_n, need_y, p_n, p_y);
        let total = w_digit + w_symbol + w_empty;
        debug_assert!(total > 0.0);

        let draw = rng.random::<f64>() * total;
        if w_digit > 0.0 && (draw < w_digit || (w_symbol == 0.0 && w_empty == 0.0)) {
            let idx = rng.random_range(0..DIGITS.len());
            *slot = DIGITS[idx];
            need_n = false;
            count_n += 1;
        } else if w_symbol > 0.0 && (draw < w_digit + w_symbol || w_empty == 0.0) {
            let charset = sym_charset.expect("symbols enabled");
            let idx = rng.random_range(0..charset.len());
            *slot = charset[idx];
            need_y = false;
            count_y += 1;
        }
    }

    debug_assert!(!need_n && !need_y);
    let surprisal = slot_surprisal(slots, count_n, count_y, options);
    (boundary_chars, surprisal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use std::collections::HashSet;

    fn synthetic_model() -> RuntimeModel {
        // Minimal valid closed Order-2 model with 2 onsets (ㄱ=0, ㄷ=3), 2 vowels (ㅏ=0, ㅓ=4), 2 codas (ㄱ=1, ㅂ=17)
        let onsets = [0u8, 3u8];
        let vowels = [0u8, 4u8];
        let codas = [1u8, 17u8];

        let mut starts = Vec::new();
        for &l in &onsets {
            for &v in &vowels {
                starts.push([l, v]);
            }
        }
        starts.sort_unstable();
        let start_weights = vec![100u16; starts.len()];

        let mut rows = Vec::new();
        // (L, V) -> T | L
        for &l in &onsets {
            for &v in &vowels {
                let mut nexts = Vec::new();
                for &nl in &onsets {
                    nexts.push((Token::L(nl).to_u8(), 100u16));
                }
                for &t in &codas {
                    nexts.push((Token::T(t).to_u8(), 60u16));
                }
                nexts.sort_unstable_by_key(|&(tok, _)| tok);
                rows.push(([Token::L(l).to_u8(), Token::V(v).to_u8()], nexts));
            }
        }
        // (V, T) -> L
        for &v in &vowels {
            for &t in &codas {
                let mut nexts: Vec<(u8, u16)> = onsets
                    .iter()
                    .map(|&nl| (Token::L(nl).to_u8(), 100u16))
                    .collect();
                nexts.sort_unstable_by_key(|&(tok, _)| tok);
                rows.push(([Token::V(v).to_u8(), Token::T(t).to_u8()], nexts));
            }
        }
        // (V, L) -> V and (T, L) -> V
        for &l in &onsets {
            let mut nexts: Vec<(u8, u16)> = vowels
                .iter()
                .map(|&nv| (Token::V(nv).to_u8(), 100u16))
                .collect();
            nexts.sort_unstable_by_key(|&(tok, _)| tok);
            for &v in &vowels {
                rows.push(([Token::V(v).to_u8(), Token::L(l).to_u8()], nexts.clone()));
            }
            for &t in &codas {
                rows.push(([Token::T(t).to_u8(), Token::L(l).to_u8()], nexts.clone()));
            }
        }
        rows.sort_unstable_by_key(|&(k, _)| k);

        let mut keys = Vec::new();
        let mut lens = Vec::new();
        let mut values = Vec::new();
        let mut weights = Vec::new();
        for (k, nexts) in rows {
            keys.push(k);
            lens.push(u8::try_from(nexts.len()).unwrap());
            for (val, w) in nexts {
                values.push(val);
                weights.push(w);
            }
        }

        let packed = PackedModel {
            starts,
            start_weights,
            keys,
            lens,
            values,
            weights,
        };
        let bytes = packed.to_bytes().unwrap();
        RuntimeModel::from_bytes(&bytes).unwrap()
    }

    fn exact_hangul_surprisal(model: &RuntimeModel, hangul: &str) -> f64 {
        let mut stream = Vec::new();
        let mut first = None;
        for c in hangul.chars() {
            if let Some((l, v, t)) = decompose_hangul(c) {
                if first.is_none() {
                    first = Some([l, v]);
                }
                stream.push(Token::L(l));
                stream.push(Token::V(v));
                if t != 0 {
                    stream.push(Token::T(t));
                }
            }
        }
        let start_pair = first.expect("at least one Hangul syllable");
        let start_idx = model.starts.binary_search(&start_pair).unwrap();
        let start_total = *model.start_cdf.last().unwrap();
        let start_prev = if start_idx == 0 {
            0
        } else {
            model.start_cdf[start_idx - 1]
        };
        let mut bits =
            (f64::from(start_total) / f64::from(model.start_cdf[start_idx] - start_prev)).log2();

        for w in stream.windows(3) {
            let (vals, cdf) = model.next_transitions(w[0], w[1]);
            let pos = vals.binary_search(&w[2].to_u8()).unwrap();
            let total = *cdf.last().unwrap();
            let prev = if pos == 0 { 0 } else { cdf[pos - 1] };
            bits += (f64::from(total) / f64::from(cdf[pos] - prev)).log2();
        }
        bits
    }

    #[test]
    fn charsets_are_unique_sized_and_disjoint() {
        assert_eq!(DIGITS.len(), 10);
        assert_eq!(SYMBOLS_CURATED.len(), 13);
        assert_eq!(SYMBOLS_EXTENDED.len(), 26);
        assert_eq!(SYMBOLS_FULL.len(), 32);

        let digit_set: HashSet<u8> = DIGITS.iter().copied().collect();
        assert_eq!(digit_set.len(), DIGITS.len());
        assert!(DIGITS.iter().all(u8::is_ascii_digit));

        for level in [
            SymbolLevel::Curated,
            SymbolLevel::Extended,
            SymbolLevel::Full,
        ] {
            let cs = level.charset();
            let sym_set: HashSet<u8> = cs.iter().copied().collect();
            assert_eq!(sym_set.len(), cs.len());
            for &b in cs {
                assert!(b.is_ascii_graphic());
                assert!(!b.is_ascii_alphanumeric());
                assert!(!digit_set.contains(&b));
            }
        }

        // Curated is a subset of Extended, which is a subset of Full
        let ext: HashSet<u8> = SYMBOLS_EXTENDED.iter().copied().collect();
        let full: HashSet<u8> = SYMBOLS_FULL.iter().copied().collect();
        assert!(SYMBOLS_CURATED.iter().all(|b| ext.contains(b)));
        assert!(SYMBOLS_EXTENDED.iter().all(|b| full.contains(b)));
    }

    #[test]
    fn dp_transitions_match_exact_closed_form_distribution() {
        let all_options = [
            GenerateOptions {
                numerals: true,
                symbols: None,
            },
            GenerateOptions {
                numerals: false,
                symbols: Some(SymbolLevel::Curated),
            },
            GenerateOptions {
                numerals: true,
                symbols: Some(SymbolLevel::Curated),
            },
            GenerateOptions {
                numerals: true,
                symbols: Some(SymbolLevel::Full),
            },
        ];

        for options in all_options {
            let (p_n, p_y, p_0) = slot_probs(options);
            let sym_len = options.symbols.map_or(1, |lvl| lvl.charset().len());
            for syllables in 1..=4 {
                let slots = syllables + 1;
                let mut total_prob = 0.0_f64;
                let mut min_observed_surprisal = f64::INFINITY;

                // Enumerate all 3^slots patterns: 0 = empty, 1 = digit, 2 = symbol
                let mut state_count = 1usize;
                for _ in 0..slots {
                    state_count *= 3;
                }

                for mut code in 0..state_count {
                    let mut pattern = Vec::with_capacity(slots);
                    for _ in 0..slots {
                        pattern.push(code % 3);
                        code /= 3;
                    }
                    let count_n = pattern.iter().filter(|&&x| x == 1).count();
                    let count_y = pattern.iter().filter(|&&x| x == 2).count();
                    if (!options.numerals && count_n > 0)
                        || (options.symbols.is_none() && count_y > 0)
                        || (options.numerals && count_n == 0)
                        || (options.symbols.is_some() && count_y == 0)
                    {
                        continue;
                    }

                    // Product of DP transition probabilities for this pattern
                    let mut dp_prob = 1.0_f64;
                    let mut need_n = options.numerals;
                    let mut need_y = options.symbols.is_some();
                    for (i, &kind) in pattern.iter().enumerate() {
                        let rem_after = slots - i - 1;
                        let w_d = if options.numerals {
                            p_n * slot_partition(rem_after, false, need_y, p_n, p_y)
                        } else {
                            0.0
                        };
                        let w_s = if options.symbols.is_some() {
                            p_y * slot_partition(rem_after, need_n, false, p_n, p_y)
                        } else {
                            0.0
                        };
                        let w_e = p_0 * slot_partition(rem_after, need_n, need_y, p_n, p_y);
                        let tot = w_d + w_s + w_e;
                        let step_w = match kind {
                            0 => w_e,
                            1 => {
                                need_n = false;
                                w_d
                            }
                            2 => {
                                need_y = false;
                                w_s
                            }
                            _ => unreachable!(),
                        };
                        dp_prob *= step_w / tot;
                    }

                    // Specific character-instantiated probability & surprisal
                    let char_combinations = (DIGITS.len() as f64).powi(count_n as i32)
                        * (sym_len as f64).powi(count_y as i32);
                    let closed_surprisal = slot_surprisal(slots, count_n, count_y, options);
                    let closed_pattern_prob = 2.0_f64.powf(-closed_surprisal) * char_combinations;

                    assert!(
                        (dp_prob - closed_pattern_prob).abs() < 1e-12,
                        "mismatch for slots={slots}, pattern={pattern:?}: dp={dp_prob}, closed={closed_pattern_prob}"
                    );

                    total_prob += dp_prob;
                    min_observed_surprisal = min_observed_surprisal.min(closed_surprisal);
                }

                assert!(
                    (total_prob - 1.0).abs() < 1e-12,
                    "probabilities should sum to 1, got {total_prob}"
                );
                let analytical_min = min_slot_surprisal(syllables, options);
                assert!(
                    (min_observed_surprisal - analytical_min).abs() < 1e-12,
                    "min surprisal mismatch: observed={min_observed_surprisal}, analytical={analytical_min}"
                );
            }
        }
    }

    #[test]
    fn min_slot_surprisal_is_strictly_increasing_and_finite() {
        let configs = [
            GenerateOptions {
                numerals: true,
                symbols: None,
            },
            GenerateOptions {
                numerals: false,
                symbols: Some(SymbolLevel::Curated),
            },
            GenerateOptions {
                numerals: true,
                symbols: Some(SymbolLevel::Curated),
            },
            GenerateOptions {
                numerals: true,
                symbols: Some(SymbolLevel::Extended),
            },
            GenerateOptions {
                numerals: true,
                symbols: Some(SymbolLevel::Full),
            },
        ];

        for options in configs {
            let mut prev = 0.0_f64;
            for m in 1..=200 {
                let s = min_slot_surprisal(m, options);
                assert!(s.is_finite());
                assert!(s > prev, "not strictly increasing at m={m}: {s} <= {prev}");
                prev = s;
            }
            // Large m must stay finite without f64 underflow
            let large = min_slot_surprisal(10_000, options);
            assert!(large.is_finite() && large > prev);
        }
    }

    #[test]
    fn plain_options_match_legacy_generate_identically() {
        let model = synthetic_model();
        let mut rng1 = StdRng::seed_from_u64(0x1234_5678);
        let mut rng2 = StdRng::seed_from_u64(0x1234_5678);

        for _ in 0..50 {
            let a = model.generate_with_rng(70.0, &mut rng1);
            let b =
                model.generate_with_options_and_rng(70.0, GenerateOptions::default(), &mut rng2);
            assert_eq!(a.hangul, b.hangul);
            assert_eq!(a.qwerty, b.qwerty);
            assert_eq!(a.entropy_bits, b.entropy_bits);
        }
    }

    #[test]
    fn generated_passwords_satisfy_constraints_entropy_and_injectivity() {
        let model = synthetic_model();
        let mut rng = StdRng::seed_from_u64(0xdead_beef);

        let option_matrix = [
            GenerateOptions {
                numerals: false,
                symbols: None,
            },
            GenerateOptions {
                numerals: true,
                symbols: None,
            },
            GenerateOptions {
                numerals: false,
                symbols: Some(SymbolLevel::Curated),
            },
            GenerateOptions {
                numerals: false,
                symbols: Some(SymbolLevel::Extended),
            },
            GenerateOptions {
                numerals: false,
                symbols: Some(SymbolLevel::Full),
            },
            GenerateOptions {
                numerals: true,
                symbols: Some(SymbolLevel::Curated),
            },
            GenerateOptions {
                numerals: true,
                symbols: Some(SymbolLevel::Extended),
            },
            GenerateOptions {
                numerals: true,
                symbols: Some(SymbolLevel::Full),
            },
        ];
        let budgets = [0.0, 5.0, 40.0, 70.0, 150.0, f64::NAN, f64::INFINITY];

        for &options in &option_matrix {
            for &target in &budgets {
                for _ in 0..20 {
                    let pw = model.generate_with_options_and_rng(target, options, &mut rng);

                    let mut syllables = 0usize;
                    let mut hangul_digits = 0usize;
                    let mut hangul_symbols = 0usize;
                    let mut prev_was_non_hangul = false;
                    let mut rebuilt_qwerty = String::new();

                    for c in pw.hangul.chars() {
                        if let Some((l, v, t)) = decompose_hangul(c) {
                            syllables += 1;
                            prev_was_non_hangul = false;
                            push_qwerty_2set(l, v, t, &mut rebuilt_qwerty);
                        } else if c.is_ascii_digit() {
                            assert!(
                                !prev_was_non_hangul,
                                "two non-Hangul chars at same boundary"
                            );
                            prev_was_non_hangul = true;
                            hangul_digits += 1;
                            rebuilt_qwerty.push(c);
                        } else {
                            assert!(
                                !prev_was_non_hangul,
                                "two non-Hangul chars at same boundary"
                            );
                            prev_was_non_hangul = true;
                            let cs = options.symbols.expect("unexpected symbol").charset();
                            assert!(c.is_ascii() && cs.contains(&(c as u8)));
                            hangul_symbols += 1;
                            rebuilt_qwerty.push(c);
                        }
                    }

                    assert!(syllables >= 1);
                    assert_eq!(pw.qwerty, rebuilt_qwerty);

                    if options.numerals {
                        assert!(hangul_digits >= 1);
                    } else {
                        assert_eq!(hangul_digits, 0);
                    }
                    if options.symbols.is_some() {
                        assert!(hangul_symbols >= 1);
                    } else {
                        assert_eq!(hangul_symbols, 0);
                    }

                    if target.is_finite() {
                        assert!(
                            pw.entropy_bits + 1e-9 >= target,
                            "entropy {} < target {}",
                            pw.entropy_bits,
                            target
                        );
                    }

                    let recomputed = exact_hangul_surprisal(&model, &pw.hangul)
                        + slot_surprisal(syllables + 1, hangul_digits, hangul_symbols, options);
                    assert!(
                        (pw.entropy_bits - recomputed).abs() < 1e-9,
                        "reported {} != recomputed {}",
                        pw.entropy_bits,
                        recomputed
                    );
                }
            }
        }
    }

    #[test]
    fn empirical_slot_counts_match_theoretical_expectation() {
        let mut rng = StdRng::seed_from_u64(0xcafe_babe);
        let options = GenerateOptions {
            numerals: true,
            symbols: Some(SymbolLevel::Curated),
        };
        let syllables = 6;
        let slots = syllables + 1;
        let samples = 20_000usize;
        let mut sum_n = 0usize;
        let mut sum_y = 0usize;

        for _ in 0..samples {
            let (chars, _) = sample_boundary_slots(syllables, options, &mut rng);
            for &ch in chars.iter() {
                if ch == 0 {
                    continue;
                }
                if ch.is_ascii_digit() {
                    sum_n += 1;
                } else {
                    sum_y += 1;
                }
            }
        }

        // Exact theoretical E[k_n | k_n >= 1, k_y >= 1] = S * p_n * (1 - (1 - p_y)^(S-1)) / Z(S)
        let (p_n, p_y, _) = slot_probs(options);
        let z = slot_partition(slots, true, true, p_n, p_y);
        let expected_n = (slots as f64) * p_n * (1.0 - (1.0 - p_y).powi((slots - 1) as i32)) / z;
        let expected_y = (slots as f64) * p_y * (1.0 - (1.0 - p_n).powi((slots - 1) as i32)) / z;

        let mean_n = sum_n as f64 / samples as f64;
        let mean_y = sum_y as f64 / samples as f64;
        assert!(
            (mean_n - expected_n).abs() < 0.03,
            "mean_n={mean_n} vs expected={expected_n}"
        );
        assert!(
            (mean_y - expected_y).abs() < 0.03,
            "mean_y={mean_y} vs expected={expected_y}"
        );
    }

    #[test]
    fn convert_to_qwerty_handles_all_hangul_numerals_and_symbols() {
        assert_eq!(convert_to_qwerty("").unwrap().as_str(), "");
        assert_eq!(convert_to_qwerty("가나다1!").unwrap().as_str(), "rkskek1!");
        assert_eq!(
            convert_to_qwerty("쌍둥이닭값삶괜없앉많짧9~")
                .unwrap()
                .as_str(),
            "TkdenddlekfrrkqttkfarhosdjqtdkswaksgWkfq9~"
        );
        for cp in 0xAC00u32..=0xD7A3 {
            let s = char::from_u32(cp).unwrap().to_string();
            let converted = convert_to_qwerty(&s).unwrap();
            assert!(!converted.is_empty());
            assert!(converted.chars().all(|c| c.is_ascii_alphabetic()));
        }
        // All digits and full ASCII symbols pass through verbatim
        let passthrough = format!(
            "{}{}",
            std::str::from_utf8(DIGITS).unwrap(),
            std::str::from_utf8(SYMBOLS_FULL).unwrap()
        );
        assert_eq!(
            convert_to_qwerty(&passthrough).unwrap().as_str(),
            passthrough
        );
    }

    #[test]
    fn convert_to_qwerty_rejects_unsupported_chars() {
        for bad in ["가 나", "abc", "가ㄱ나", "가😀나", "\t"] {
            assert!(
                convert_to_qwerty(bad).is_err(),
                "expected error for {bad:?}"
            );
        }
    }

    #[test]
    fn convert_to_qwerty_matches_generated_qwerty() {
        let model = synthetic_model();
        let mut rng = StdRng::seed_from_u64(0xfeed_face);
        for options in [
            GenerateOptions::default(),
            GenerateOptions {
                numerals: true,
                symbols: None,
            },
            GenerateOptions {
                numerals: true,
                symbols: Some(SymbolLevel::Full),
            },
        ] {
            for _ in 0..30 {
                let pw = model.generate_with_options_and_rng(70.0, options, &mut rng);
                assert_eq!(convert_to_qwerty(&pw.hangul).unwrap().as_str(), pw.qwerty);
            }
        }
    }
}
