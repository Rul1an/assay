//! DSSE Pre-Authentication Encoding, for the crates that share this one.
//!
//! std-only, like [`crate::limits`]: it allocates.
//!
//! PAE is what a DSSE signature is actually taken over, so two implementations
//! of it are two definitions of what a signature covers. Byte-identical copies
//! are where a drift starts rather than a defence against one: nothing fails if
//! one gains a space, renders a length differently, or handles a non-ASCII
//! payload type another way, until a signature made by one side stops verifying
//! on the other.
//!
//! Scope: this is the workspace's one *production* construction. `assay-evidence`'s
//! mandate signing, `assay-core`'s MCP signing, and `assay-registry` all call it. Getting here took two counting errors worth recording, since both were
//! claims about how many copies existed made without opening every file: the
//! first said the workspace had two and it had six, the second said
//! `assay-registry` had four and it had three plus a test.
//!
//! Two constructions are deliberately left standing, in `assay-registry`'s
//! `sigstore_bundle` tests and in `assay-cli`'s supply-chain conformance tests.
//! Each builds a PAE, signs it, and asserts the production verifier accepts the
//! result, so they are independent constructions rather than copies: if this
//! module drifted, those signatures would stop verifying and the tests would
//! fail. Sharing them would leave the tests signing with the same code they
//! verify with, and a bug here would agree with itself and pass. That is why
//! "one production construction" and "two left standing" are consistent rather
//! than contradictory: the tests are the instrument, not a duplicate of it.

use std::string::ToString;
use std::vec::Vec;

/// Build the DSSE Pre-Authentication Encoding.
///
/// ```text
/// PAE(type, payload) = "DSSEv1" SP LEN(type) SP type SP LEN(payload) SP payload
/// ```
///
/// Lengths are the byte lengths of the UTF-8 `payload_type` and of the raw
/// `payload`, rendered in decimal ASCII. The payload is appended verbatim: it is
/// never re-canonicalized here, because a caller that signs re-serialized bytes
/// signs something the verifier does not hold.
///
/// ```
/// # use assay_common::dsse::build_pae;
/// assert_eq!(
///     build_pae("application/vnd.in-toto+json", b"{}"),
///     b"DSSEv1 28 application/vnd.in-toto+json 2 {}".to_vec()
/// );
/// ```
pub fn build_pae(payload_type: &str, payload: &[u8]) -> Vec<u8> {
    let type_len = payload_type.len().to_string();
    let payload_len = payload.len().to_string();

    // Preallocated: the exact size is known, and PAE is built for every signature
    // and every verification. `dsse::dsse_pae` carried this before the collapse
    // and the shared one dropped it, which is the kind of regression a
    // consolidation is otherwise free of.
    let mut pae = Vec::with_capacity(
        7 + type_len.len() + 1 + payload_type.len() + 1 + payload_len.len() + 1 + payload.len(),
    );
    pae.extend_from_slice(b"DSSEv1 ");
    pae.extend_from_slice(type_len.as_bytes());
    pae.push(b' ');
    pae.extend_from_slice(payload_type.as_bytes());
    pae.push(b' ');
    pae.extend_from_slice(payload_len.as_bytes());
    pae.push(b' ');
    pae.extend_from_slice(payload);
    pae
}

/// Decode a DSSE `payload` or `sig` field.
///
/// The DSSE protocol says "Either standard or URL-safe base64 encodings are allowed. Signers may
/// use either, and verifiers MUST accept either." Every verifier of a DSSE envelope in the
/// workspace reads these two fields through this function. Two verifiers that disagree about the encodings a signature
/// may arrive in would accept different envelopes, which is the same drift [`build_pae`] is shared
/// to prevent.
///
/// Standard base64 is tried first, then URL-safe, both with padding: the order and padding of
/// the Go reference implementation (`go-securesystemslib/dsse`). The alphabets differ only in
/// `+/` against `-_`, so no input decodes to different bytes under the two; at most one of them
/// accepts a string that holds any of those four characters.
///
/// Only the DSSE fields go through here. Containers that carry an envelope in a format of their
/// own, such as a header value or a cache file, keep their own encoding rule. So do tool and
/// mandate signatures: they sign a PAE but are not envelopes, because the signed bytes are the
/// canonical JSON of the object itself and the signature is a field of that object's own schema.
///
/// ```
/// # use assay_common::dsse::decode_base64;
/// assert_eq!(decode_base64("Pz8-").unwrap(), b"??>".to_vec());
/// assert_eq!(decode_base64("Pz8+").unwrap(), b"??>".to_vec());
/// assert!(decode_base64("not base64!").is_err());
/// ```
pub fn decode_base64(encoded: impl AsRef<[u8]>) -> Result<Vec<u8>, DecodeBase64Error> {
    use base64::engine::general_purpose::{STANDARD, URL_SAFE};
    use base64::Engine as _;

    let encoded = encoded.as_ref();
    match STANDARD.decode(encoded) {
        Ok(bytes) => Ok(bytes),
        Err(standard) => URL_SAFE.decode(encoded).map_err(|_| DecodeBase64Error {
            reason: standard.to_string(),
        }),
    }
}

/// A DSSE field that is neither standard nor URL-safe base64.
///
/// It displays the standard decoder's reason, as the verifiers reported before URL-safe input
/// was accepted. It does not expose the `base64` crate's error type, so that crate's version is
/// not part of this crate's API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeBase64Error {
    reason: std::string::String,
}

impl core::fmt::Display for DecodeBase64Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for DecodeBase64Error {}

#[cfg(test)]
mod base64_tests {
    use super::decode_base64;
    use std::string::ToString;

    #[test]
    fn standard_and_url_safe_decode_to_the_same_bytes() {
        // 0xfb 0xff 0xbf encodes to "+/+/" in standard base64 and "-_-_" in URL-safe.
        let bytes = [0xfbu8, 0xff, 0xbf, 0xfb, 0xff, 0xbf];
        assert_eq!(decode_base64("+/+/+/+/").unwrap(), bytes);
        assert_eq!(decode_base64("-_-_-_-_").unwrap(), bytes);
    }

    #[test]
    fn a_string_mixing_the_two_alphabets_is_refused() {
        assert!(decode_base64("+/-_+/-_").is_err());
    }

    /// Padding is required, as in the Go reference implementation's padded encodings; the
    /// verifiers refused unpadded input before URL-safe was accepted, and still do.
    #[test]
    fn unpadded_input_is_refused() {
        assert_eq!(decode_base64("Pz8=").unwrap(), b"??".to_vec());
        assert!(decode_base64("Pz8").is_err());
        assert!(
            decode_base64("Pz8_").is_ok(),
            "a full URL-safe quantum needs no padding"
        );
    }

    #[test]
    fn the_error_names_the_standard_decoder_reason() {
        let err = decode_base64("!!!!").unwrap_err();
        assert!(err.to_string().contains("Invalid"), "got: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::build_pae;

    #[test]
    fn empty_payload_and_type_still_carry_their_separators() {
        assert_eq!(build_pae("", b""), b"DSSEv1 0  0 ".to_vec());
    }

    /// The lengths are byte lengths, not character counts. A multi-byte payload
    /// type is where the two diverge, and a verifier reading character counts
    /// would accept a different framing for the same bytes.
    #[test]
    fn lengths_count_bytes_rather_than_characters() {
        let ty = "café/json"; // 9 chars, 10 bytes
        assert_eq!(ty.chars().count(), 9);
        let pae = build_pae(ty, b"x");
        // The diagnostic must not decode: a fixed-width slice of a PAE carrying a
        // multi-byte payload type can land mid-codepoint, and a panicking failure
        // message hides the assertion it was written to explain.
        assert!(
            pae.starts_with(b"DSSEv1 10 "),
            "type length must be the byte length, got prefix {:?}",
            &pae[..pae.len().min(14)]
        );
    }

    /// A payload carrying the separator byte must not be able to restructure the
    /// encoding, which is the property the length prefixes exist for.
    #[test]
    fn payload_containing_spaces_does_not_reframe_the_encoding() {
        let pae = build_pae("t", b"a b c");
        assert_eq!(pae, b"DSSEv1 1 t 5 a b c".to_vec());
    }

    /// Raw bytes are appended verbatim, including bytes that are not valid UTF-8.
    #[test]
    fn payload_is_not_required_to_be_utf8() {
        let pae = build_pae("t", &[0xff, 0xfe]);
        assert_eq!(pae, b"DSSEv1 1 t 2 \xff\xfe".to_vec());
    }
}
