use clap::Parser;
use pwgenkr_core::{GenerateOptions, RuntimeModel, SymbolLevel};
use std::io::{self, BufRead};
use std::process::ExitCode;
use zeroize::Zeroizing;

static MODEL_BYTES: &[u8] = include_bytes!("../../../assets/ko_markov.bin");

#[derive(Parser, Debug)]
#[command(name = "pwgenkr", about = "Pronounceable Korean password generator")]
struct Args {
    /// Minimum guaranteed min-entropy H_inf in bits
    #[arg(short, long, default_value_t = 70.0)]
    bits: f64,

    /// Output 2-set (두벌식) QWERTY ASCII transliteration only
    #[arg(short, long)]
    qwerty: bool,

    /// Include at least one numeral (0-9)
    #[arg(short = 'n', long)]
    numerals: bool,

    /// Include at least one special character
    #[arg(short = 'y', long)]
    symbols: bool,

    /// Symbol character set level (0: curated, 1: extended, 2: full ASCII punctuation)
    #[arg(
        long,
        value_parser = clap::value_parser!(u8).range(0..=2),
        requires = "symbols"
    )]
    symbols_level: Option<u8>,

    /// Convert the first line of stdin (Hangul syllables, numerals, symbols) to 2-set QWERTY
    #[arg(long, exclusive = true)]
    convert_to_qwerty: bool,

    /// Number of passwords to generate
    #[arg(default_value_t = 1)]
    count: usize,
}

impl Args {
    fn to_options(&self) -> GenerateOptions {
        let symbols = self.symbols.then(|| match self.symbols_level.unwrap_or(0) {
            0 => SymbolLevel::Curated,
            1 => SymbolLevel::Extended,
            2 => SymbolLevel::Full,
            _ => unreachable!("clap validates range 0..=2"),
        });
        GenerateOptions {
            numerals: self.numerals,
            symbols,
        }
    }
}

fn convert_first_line(
    mut reader: impl BufRead,
) -> Result<Option<Zeroizing<String>>, Box<dyn std::error::Error>> {
    let mut line = Zeroizing::new(String::new());
    if reader.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    let stripped = line.strip_suffix('\n').unwrap_or(&line);
    let stripped = stripped.strip_suffix('\r').unwrap_or(stripped);
    Ok(Some(pwgenkr_core::convert_to_qwerty(stripped)?))
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();

    if args.convert_to_qwerty {
        if let Some(converted) = convert_first_line(io::stdin().lock())? {
            println!("{}", *converted);
        }
        return Ok(());
    }

    let model = RuntimeModel::from_bytes(MODEL_BYTES)?;
    let options = args.to_options();

    for _ in 0..args.count {
        let pw = model.generate_with_options(args.bits, options);
        if args.qwerty {
            println!("{}", pw.qwerty);
        } else {
            println!("{}", pw.hangul);
        }
    }

    Ok(())
}

fn main() -> ExitCode {
    if let Err(err) = run() {
        eprintln!("error: {err}");
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_defaults() {
        let args = Args::try_parse_from(["pwgenkr"]).unwrap();
        assert_eq!(args.bits, 70.0);
        assert_eq!(args.count, 1);
        assert!(!args.qwerty);
        assert!(!args.numerals);
        assert!(!args.symbols);
        assert!(!args.convert_to_qwerty);
        assert_eq!(args.symbols_level, None);
        assert_eq!(args.to_options(), GenerateOptions::default());
    }

    #[test]
    fn parses_positional_count_and_short_flags() {
        let args = Args::try_parse_from(["pwgenkr", "-b", "80", "-nyq", "3"]).unwrap();
        assert_eq!(args.bits, 80.0);
        assert_eq!(args.count, 3);
        assert!(args.qwerty);
        assert!(args.numerals);
        assert!(args.symbols);
        assert_eq!(
            args.to_options(),
            GenerateOptions {
                numerals: true,
                symbols: Some(SymbolLevel::Curated),
            }
        );
    }

    #[test]
    fn parses_symbol_levels_0_1_2() {
        for (raw, expected) in [
            ("0", SymbolLevel::Curated),
            ("1", SymbolLevel::Extended),
            ("2", SymbolLevel::Full),
        ] {
            let args =
                Args::try_parse_from(["pwgenkr", "-y", "--symbols-level", raw, "1"]).unwrap();
            assert_eq!(args.count, 1);
            assert_eq!(
                args.to_options(),
                GenerateOptions {
                    numerals: false,
                    symbols: Some(expected),
                }
            );
        }
    }

    #[test]
    fn rejects_symbols_level_without_symbols_flag() {
        assert!(Args::try_parse_from(["pwgenkr", "--symbols-level", "1"]).is_err());
    }

    #[test]
    fn rejects_out_of_range_symbols_level() {
        assert!(Args::try_parse_from(["pwgenkr", "-y", "--symbols-level", "3"]).is_err());
    }

    #[test]
    fn parses_convert_to_qwerty_alone_and_rejects_any_other_option() {
        let args = Args::try_parse_from(["pwgenkr", "--convert-to-qwerty"]).unwrap();
        assert!(args.convert_to_qwerty);

        let conflicting: &[&[&str]] = &[
            &["pwgenkr", "--convert-to-qwerty", "-b", "70"],
            &["pwgenkr", "--convert-to-qwerty", "-b", "80"],
            &["pwgenkr", "--convert-to-qwerty", "-q"],
            &["pwgenkr", "--convert-to-qwerty", "-n"],
            &["pwgenkr", "--convert-to-qwerty", "-y"],
            &["pwgenkr", "--convert-to-qwerty", "--symbols-level", "0"],
            &["pwgenkr", "--convert-to-qwerty", "1"],
            &["pwgenkr", "--convert-to-qwerty", "3"],
        ];
        for argv in conflicting {
            assert!(
                Args::try_parse_from(*argv).is_err(),
                "expected conflict error for {argv:?}"
            );
        }
    }

    #[test]
    fn convert_first_line_reads_only_first_line_and_validates() {
        assert_eq!(
            convert_first_line("가나다1!\n라마바2@\n".as_bytes())
                .unwrap()
                .unwrap()
                .as_str(),
            "rkskek1!"
        );
        assert_eq!(
            convert_first_line("가나다1!\r\n".as_bytes())
                .unwrap()
                .unwrap()
                .as_str(),
            "rkskek1!"
        );
        assert_eq!(
            convert_first_line("가7!".as_bytes())
                .unwrap()
                .unwrap()
                .as_str(),
            "rk7!"
        );
        assert!(convert_first_line("".as_bytes()).unwrap().is_none());
        assert!(convert_first_line("가 나\n".as_bytes()).is_err());
    }
}
