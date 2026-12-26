# Vorbis check

Differential check for the Rust Ogg demux and Vorbis decoder
in `rust/formats` against in-tree libvorbis through
vorbisfile, on committed encoder-made fixtures under
`fixtures/`. PCM compares within 8 LSB; fault fixtures must
return named error values.

Run: `python3 harness/checks/vorbis/check.py --negative-test`

The negative test spoils the first Rust sample with
`drive.rs --flip` and fails unless the comparison catches
it. Expires 2027-06-30, or when a corpus scenario plays ogg
music or sounds.
