# CAP-1 vectors added in draft -01

The twenty conformance vectors that draft -01 of CAP-1 adds to the fifteen of -00 (`PV-06`
conforms, `NC-11` to `NC-29` refuse), copied byte-for-byte from
`Certisyn-Inc/certisyn-drafts@100419c2a896a0926a3fb74101bb9e6ac1ce39d1`
(`cap-1/src/vectors/`). Apache-2.0, copyright 2026 Certisyn, Inc. `SHA256SUMS` pins the bytes
and `tests/cap1_draft_01.rs` recomputes them.

The other fifteen vectors have the same bytes at both commits, so they stay in the sibling
`normative/` directory and the same test runs them under both drafts.

The expected first failure per vector is stated in that test from Assay's schema-first order. It
can name a different rule or stage than the upstream run record: draft -01 section 8 makes accept
or refuse the interoperable result.
