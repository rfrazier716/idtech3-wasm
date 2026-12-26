//! Rust arm for the vorbis check: decodes a fixture with
//! `formats::vorbis` and prints interleaved i16 samples,
//! one per line. `--flip` spoils the first sample for the
//! negative test. Errors print as `error <name>`.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let flip = args.iter().any(|a| a == "--flip");
    let Some(path) = args.iter().skip(1).find(|a| !a.starts_with("--")) else {
        return ExitCode::from(2);
    };
    let bytes = std::fs::read(path).expect("fixture readable");
    let mut decoder = match formats::vorbis::VorbisDecoder::new(&bytes) {
        Ok(decoder) => decoder,
        Err(error) => {
            println!("error {error:?}");
            return ExitCode::SUCCESS;
        }
    };
    let info = decoder.info();
    println!("info {} {}", info.channels, info.sample_rate);
    let mut first = true;
    loop {
        match decoder.read(4096) {
            Ok(chunk) if chunk.is_empty() => {
                println!("done");
                return ExitCode::SUCCESS;
            }
            Ok(chunk) => {
                for sample in chunk {
                    let sample = if flip && first {
                        sample.wrapping_add(1000)
                    } else {
                        sample
                    };
                    first = false;
                    println!("{sample}");
                }
            }
            Err(error) => {
                println!("error {error:?}");
                return ExitCode::SUCCESS;
            }
        }
    }
}
