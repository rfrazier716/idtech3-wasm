//! Rust arm for the cinematics check: decodes a fixture
//! with `formats::roq` and prints frames and PCM in the
//! reference driver's format. `--flip` spoils the first
//! pixel of the first frame for the negative test.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let flip = args.iter().any(|a| a == "--flip");
    let Some(path) = args.iter().skip(1).find(|a| !a.starts_with("--")) else {
        return ExitCode::from(2);
    };
    let bytes = std::fs::read(path).expect("fixture readable");
    let mut decoder = match formats::roq::RoqDecoder::new(&bytes) {
        Ok(decoder) => decoder,
        Err(error) => {
            println!("error {error:?}");
            return ExitCode::SUCCESS;
        }
    };
    let mut first = true;
    loop {
        match decoder.next_frame() {
            Ok(Some(mut frame)) => {
                if flip && first && !frame.rgba.is_empty() {
                    frame.rgba[0] ^= 0xff;
                }
                first = false;
                println!("frame {} {}", frame.width, frame.height);
                let mut hex = String::with_capacity(frame.rgba.len() * 2);
                for byte in &frame.rgba {
                    hex.push_str(&format!("{byte:02x}"));
                }
                println!("{hex}");
                print!("pcm {}", frame.pcm.len());
                for sample in &frame.pcm {
                    print!(" {sample}");
                }
                println!();
            }
            Ok(None) => {
                println!("done");
                return ExitCode::SUCCESS;
            }
            Err(error) => {
                println!("error {error:?}");
                return ExitCode::SUCCESS;
            }
        }
    }
}
