//! Round trips and the limits of the format. Comparison with the C codec is
//! the job of `harness/checks/snapshot-codec`.
use abi::{EntityNum, UserCmd, Word};
use netcode::{DecodeError, Framing, Reader, TextEnd, Writer, command, entity, packet, player};

fn writer(data: &mut [u8]) -> Writer<'_> {
    Writer {
        data,
        framing: Framing::Compressed,
        bit: 0,
        size: 0,
        overflowed: false,
    }
}

fn reader(data: &[u8]) -> Reader<'_> {
    Reader {
        data,
        framing: Framing::Compressed,
        bit: 0,
        position: 0,
    }
}

/// The message that `write` produces.
fn message(write: impl FnOnce(&mut Writer)) -> Vec<u8> {
    let mut data = vec![0xaa; 4096];
    let mut out = writer(&mut data);
    write(&mut out);
    assert!(!out.overflowed);
    let size = out.size;
    data.truncate(size);
    data
}

#[test]
fn values_of_every_size() {
    let data = message(|out| (1..=32).for_each(|bits| out.put(0xdead_beef, bits)));
    let mut input = reader(&data);
    for bits in 1..=32 {
        assert_eq!(
            input.take(bits),
            0xdead_beef & (u32::MAX >> (32 - bits)),
            "{bits} bits"
        );
    }
    assert!(!input.exhausted());
}

#[test]
fn a_byte_aligned_message_sends_a_zero_trailing_byte() {
    // Eight raw bits fill one byte exactly; size still counts a second
    // byte, which no write touched. It goes out as zero, not as
    // whatever the buffer held (message() fills it with 0xaa).
    let data = message(|out| (0..8).for_each(|_| out.put(1, 1)));
    assert_eq!(data, [0xff, 0]);
}

#[test]
fn a_full_message_stays_as_it_is() {
    let mut data = [0; 8];
    let mut out = writer(&mut data);
    for _ in 0..40 {
        out.put(0x55, 8);
    }
    assert!(out.overflowed);
    let (size, bit) = (out.size, out.bit);
    out.put(1, 1);
    assert_eq!((out.size, out.bit), (size, bit));
}

#[test]
fn every_truncation_is_noticed() {
    let mut state = [Word::default(); 117];
    state
        .iter_mut()
        .enumerate()
        .for_each(|(n, word)| *word = Word::from_u32(n as u32 * 77));
    let data = message(|out| player::write(out, &[Word::default(); 117], &state));
    for len in 0..data.len() - 1 {
        let mut input = reader(&data[..len]);
        let result = player::read(&mut input, &mut [Word::default(); 117]);
        assert!(input.exhausted(), "{len} bytes");
        assert_eq!(
            result == Err(DecodeError::FieldCount),
            len == 0,
            "{len} bytes"
        );
    }
}

#[test]
fn too_many_fields_are_refused() {
    let data = message(|out| {
        out.put(0b10, 2);
        out.put(entity::FIELDS.len() as u32 + 1, 8);
    });
    let result = entity::read(
        &mut reader(&data),
        EntityNum::WORLD,
        &mut [Word::default(); 52],
    );
    assert_eq!(result, Err(DecodeError::FieldCount));
}

#[test]
fn negative_zero_arrives_as_zero() {
    let (from, mut to) = ([Word::from_f32(5.0); 52], [Word::from_f32(5.0); 52]);
    to[6] = Word::from_f32(-0.0);
    let number = EntityNum::new(3, 1024).unwrap();
    let data = message(|out| entity::write(out, number, &from, &to, false));
    let mut input = reader(&data);
    assert_eq!(input.take(entity::NUMBER_BITS), 3);
    let mut state = from;
    entity::read(&mut input, number, &mut state).unwrap();
    assert_eq!(state[6], Word::from_u32(0));
}

#[test]
fn commands() {
    let from = UserCmd {
        server_time: 1000,
        angles: [70_000, -1, 5],
        ..UserCmd::default()
    };
    let to = UserCmd {
        server_time: 1016,
        forward: -128,
        up: 127,
        weapon: 200,
        ..from
    };
    let data = message(|out| command::write(out, 12345, &from, &to));
    let got = command::read(&mut reader(&data), 12345, &from);
    assert_eq!(
        got,
        UserCmd {
            forward: -127,
            ..to
        }
    );

    // Going back in time takes the short form and arrives as a step forward.
    let back = UserCmd {
        server_time: 990,
        ..from
    };
    let data = message(|out| command::write(out, 0, &from, &back));
    assert_eq!(
        command::read(&mut reader(&data), 0, &from).server_time,
        1246
    );
}

#[test]
fn text() {
    let data = message(|out| out.text(b"100% \xe4\nrest"));
    let read = |end| reader(&data).text(end).collect::<Vec<_>>();
    assert_eq!(read(TextEnd::Terminator), b"100. .\nrest");
    assert_eq!(read(TextEnd::Newline), b"100. .");
}

#[test]
fn packets() {
    let data = b"connect \"\\name\\UnnamedPlayer\\rate\\25000\\snaps\\40\\model\\sarge\\headmodel\\sarge\"";
    let packed = packet::pack(data);
    assert!(packed.len() < data.len());
    assert_eq!(packet::unpack(&packed, 4096), data);
    assert_eq!(packet::unpack(&packed, 10), data[..10]);
    let part = packet::unpack(&packed[..20], 4096);
    assert!(!part.is_empty() && data.starts_with(&part));
    assert!(packet::pack(b"").is_empty());
}
