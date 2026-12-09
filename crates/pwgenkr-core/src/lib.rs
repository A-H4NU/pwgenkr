use rand::RngExt;
use rand::rngs::StdRng;
use serde::{Deserialize, Serialize};
use std::fmt;
use zeroize::{Zeroize, ZeroizeOnDrop};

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
    let cho = match l {
        0 => 'r',
        2 => 's',
        3 => 'e',
        5 => 'f',
        6 => 'a',
        7 => 'q',
        9 => 't',
        11 => 'd',
        12 => 'w',
        14 => 'c',
        15 => 'z',
        16 => 'x',
        17 => 'v',
        18 => 'g',
        _ => unreachable!("validated onset"),
    };
    let jung = match v {
        0 => "k",
        2 => "i",
        4 => "j",
        6 => "u",
        8 => "h",
        9 => "hk",
        12 => "y",
        13 => "n",
        14 => "nj",
        17 => "b",
        18 => "m",
        19 => "ml",
        20 => "l",
        _ => unreachable!("validated vowel"),
    };
    out.push(cho);
    out.push_str(jung);
    match t {
        0 => {}
        1 => out.push('r'),
        4 => out.push('s'),
        7 => out.push('e'),
        8 => out.push('f'),
        16 => out.push('a'),
        17 => out.push('q'),
        21 => out.push('d'),
        _ => unreachable!("validated coda"),
    }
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
        let mut rng: StdRng = rand::make_rng();
        self.generate_with_rng(target_bits, &mut rng)
    }

    pub fn generate_with_rng(&self, target_bits: f64, rng: &mut impl RngExt) -> GeneratedPassword {
        let (start_idx, mut bits) = Self::sample_cdf(&self.start_cdf, rng);
        let [mut l, mut v] = self.starts[start_idx];
        let mut hangul = String::new();
        let mut qwerty = String::new();

        loop {
            if !target_bits.is_finite() || bits >= target_bits {
                hangul.push(compose_hangul(l, v, 0));
                push_qwerty_2set(l, v, 0, &mut qwerty);
                break;
            }

            let (next_tok, s1) = self.sample_next(Token::L(l), Token::V(v), rng);
            bits += s1;

            match next_tok {
                Token::T(t) => {
                    hangul.push(compose_hangul(l, v, t));
                    push_qwerty_2set(l, v, t, &mut qwerty);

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
                    hangul.push(compose_hangul(l, v, 0));
                    push_qwerty_2set(l, v, 0, &mut qwerty);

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

        GeneratedPassword {
            hangul,
            qwerty,
            entropy_bits: bits,
        }
    }
}
