use clap::Parser;
use pwgenkr_core::{ModelError, RuntimeModel};

static MODEL_BYTES: &[u8] = include_bytes!("../../../assets/ko_markov.bin");

#[derive(Parser)]
#[command(name = "pwgenkr", about = "Pronounceable Korean password generator")]
struct Args {
    /// Minimum guaranteed min-entropy H_inf in bits
    #[arg(short, long, default_value_t = 70.0)]
    bits: f64,

    /// Number of passwords to generate
    #[arg(short = 'n', long, default_value_t = 5)]
    count: usize,

    /// Output 2-set (두벌식) QWERTY ASCII transliteration only
    #[arg(short, long)]
    qwerty: bool,
}

fn main() -> Result<(), ModelError> {
    let args = Args::parse();
    let model = RuntimeModel::from_bytes(MODEL_BYTES)?;

    for _ in 0..args.count {
        let pw = model.generate(args.bits);
        if args.qwerty {
            println!("{}", pw.qwerty);
        } else {
            println!("{}", pw.hangul);
        }
    }

    Ok(())
}
