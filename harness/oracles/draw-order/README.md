# Draw order

Checks `render::draw_order` (the order surfaces are drawn in, behind
`R_RadixSort` in `engine/code/renderergl2/tr_main.c`) against the C radix sort.
`check.py` cuts `R_Radix`/`R_RadixSort` out of `tr_main.c`, builds them natively,
and compares, for seeded lists (0 to 5,000 surfaces, many equal keys), the order
of the records after sorting. Equal keys must keep their order.

`python3 check.py --negative-test` also runs six faults on the Rust side (unstable
order, truncated key, shifted key, reversed, no sort, wrong key); all must be caught.
