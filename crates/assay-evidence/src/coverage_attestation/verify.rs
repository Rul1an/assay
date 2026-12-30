//! CAP-1 normative verification: bounded admission, the pinned JSON Schema, then R0–R8.
//!
//! This is the stage the relying-party gate in the parent module assumes has already run.
//! Order is fixed by SPEC-Incident-Package-v1 §6 and §10 phase 8: strict syntax and resource
//! admission, JSON Schema 2020-12 validation against the embedded schema bytes of the draft
//! in use ([`Cap1Draft`]), the typed shape, then the rules of [`super::rules`] in numeric order,
//! stopping at the first failure. Refusal is the only response to a non-conforming document;
//! nothing is coerced.
//!
//! Diagnostics are structural: a stage, a JSON pointer, a rule id and a static grounds string.
//! No instance value (a key name, a disposition string, a stratum id) is echoed, so a refusal
//! can be logged without disclosing producer text (SPEC §8, diagnostic output).
//!
//! Conformance establishes internal consistency of the document and nothing else (CAP-1 §1.3,
//! §9). It is not producer truth, capture completeness, or a statement about any agent.

use std::fmt;
use std::sync::OnceLock;

use serde_json::Value;

use super::rules::{check_cap1_rules, Cap1NormativeRule};
use super::Cap1Document;
use crate::json_strict::{validate_json_strict, StrictJsonError};

/// The draft -00 JSON Schema, byte-identical to the pinned upstream file.
pub const CAP1_SCHEMA_JSON: &str = include_str!("../../schemas/cap-1/CAP-1.schema.json");

/// SHA-256 of [`CAP1_SCHEMA_JSON`], the `schema_pin` of SPEC-Incident-Package-v1 §6.
pub const CAP1_SCHEMA_SHA256: &str =
    "4453f216089543780bfecc4295cc4a61462fdc585b88d1e35b7d1aba79716b4a";

/// Where the embedded schema bytes come from. An Internet-Draft pin, not an adopted standard.
pub const CAP1_SCHEMA_SOURCE: &str =
    "Certisyn-Inc/certisyn-drafts@0980d3201aa2caab3cbad5c6e9bc99b422370b43 cap-1/src/CAP-1.schema.json";

/// SHA-256 of the embedded draft -01 schema.
const DRAFT_01_SCHEMA_SHA256: &str =
    "dee8c8b2d302cd1e535affde64f3b276f840d7d8211e3349c417457d25c71aa2";

/// Where the embedded draft -01 schema bytes come from.
const DRAFT_01_SCHEMA_SOURCE: &str =
    "Certisyn-Inc/certisyn-drafts@100419c2a896a0926a3fb74101bb9e6ac1ce39d1 cap-1/src/CAP-1.schema.json";

const DRAFT_01_SCHEMA_JSON: &str = include_str!("../../schemas/cap-1/draft-01/CAP-1.schema.json");

/// Which revision of `draft-hillier-coverage-attestation` a document is checked against.
///
/// A document cannot say this itself: both revisions use the profile string `cap/1`, and each
/// accepts documents the other refuses. The caller chooses, and a result is only meaningful
/// together with the draft it was checked against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Cap1Draft {
    /// 2026-08-20. The revision SPEC-Incident-Package-v1 pins.
    Draft00,
    /// 2026-12-28.
    Draft01,
}

impl Cap1Draft {
    /// The Internet-Draft name with its revision.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Draft00 => "draft-hillier-coverage-attestation-00",
            Self::Draft01 => "draft-hillier-coverage-attestation-01",
        }
    }

    /// The embedded upstream schema bytes.
    #[must_use]
    pub fn schema_json(self) -> &'static str {
        match self {
            Self::Draft00 => CAP1_SCHEMA_JSON,
            Self::Draft01 => DRAFT_01_SCHEMA_JSON,
        }
    }

    /// SHA-256 of [`Self::schema_json`].
    #[must_use]
    pub fn schema_sha256(self) -> &'static str {
        match self {
            Self::Draft00 => CAP1_SCHEMA_SHA256,
            Self::Draft01 => DRAFT_01_SCHEMA_SHA256,
        }
    }

    /// Repository, commit and path of the schema bytes.
    #[must_use]
    pub fn schema_source(self) -> &'static str {
        match self {
            Self::Draft00 => CAP1_SCHEMA_SOURCE,
            Self::Draft01 => DRAFT_01_SCHEMA_SOURCE,
        }
    }
}

/// What a conforming document says about itself, and the draft it conforms to.
///
/// This is not a [`Cap1Document`], so it cannot be handed to the relying-party gate. That gate
/// reads a document under -00; draft -01 defines a withheld digest over a secret value followed by the bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Cap1Conformance {
    pub draft: Cap1Draft,
    pub profile: String,
    pub strata: usize,
    pub integrity_complete: bool,
    pub absence_assertions: usize,
}

/// Byte budget charged before any parsing. The selected value can lower the ceiling and never
/// raise it: the effective limit is `min(max_bytes, HARD_MAX_BYTES)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cap1AdmissionLimits {
    pub max_bytes: usize,
}

impl Cap1AdmissionLimits {
    /// SPEC §8 `health_bytes`: a coverage document standing alone is a sidecar of that class.
    pub const HARD_MAX_BYTES: usize = 1_048_576;

    fn effective_max_bytes(self) -> usize {
        self.max_bytes.min(Self::HARD_MAX_BYTES)
    }
}

impl Default for Cap1AdmissionLimits {
    fn default() -> Self {
        Self {
            max_bytes: Self::HARD_MAX_BYTES,
        }
    }
}

/// Which stage refused. Later stages never run after an earlier refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cap1Stage {
    /// Byte ceiling, UTF-8, strict JSON (duplicate keys, depth, string cap).
    Admission,
    /// The pinned JSON Schema, or the typed shape it is read into.
    Schema,
    /// R0–R8.
    Rules,
}

/// A strict-syntax fault, as a static token. The offending key or position is not carried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cap1SyntaxFault {
    NotUtf8,
    DuplicateKey,
    InvalidEscape,
    NestingTooDeep,
    TooManyKeys,
    StringTooLong,
    Malformed,
}

impl From<&StrictJsonError> for Cap1SyntaxFault {
    fn from(e: &StrictJsonError) -> Self {
        match e {
            StrictJsonError::DuplicateKey { .. } => Self::DuplicateKey,
            StrictJsonError::InvalidUnicodeEscape { .. }
            | StrictJsonError::LoneSurrogate { .. } => Self::InvalidEscape,
            StrictJsonError::NestingTooDeep { .. } => Self::NestingTooDeep,
            StrictJsonError::TooManyKeys { .. } => Self::TooManyKeys,
            StrictJsonError::StringTooLong { .. } => Self::StringTooLong,
            _ => Self::Malformed,
        }
    }
}

/// Why a document was refused, at the first stage and check that refused it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cap1Refusal {
    /// The byte ceiling was crossed; nothing was parsed.
    Oversized { max_bytes: usize },
    /// Not UTF-8 or not strict JSON.
    Syntax(Cap1SyntaxFault),
    /// The pinned schema rejected the instance at `instance_path` under `schema_path`, or the
    /// typed shape rejected an instance the schema accepted (the typed count domain is exact
    /// integers; JSON Schema's `integer` also admits `6.0`). Both are shape.
    Schema {
        instance_path: String,
        schema_path: String,
    },
    /// The first normative rule that failed, in numeric order, with a static grounds string
    /// and the JSON pointer of the stratum, unit or assertion it failed at.
    Rule {
        rule: Cap1NormativeRule,
        grounds: &'static str,
        at: Option<String>,
    },
}

impl Cap1Refusal {
    #[must_use]
    pub fn stage(&self) -> Cap1Stage {
        match self {
            Self::Oversized { .. } | Self::Syntax(_) => Cap1Stage::Admission,
            Self::Schema { .. } => Cap1Stage::Schema,
            Self::Rule { .. } => Cap1Stage::Rules,
        }
    }

    /// The rule that refused, when the rules stage was reached.
    #[must_use]
    pub fn rule(&self) -> Option<Cap1NormativeRule> {
        match self {
            Self::Rule { rule, .. } => Some(*rule),
            _ => None,
        }
    }
}

impl fmt::Display for Cap1Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Oversized { max_bytes } => {
                write!(f, "cap-1 admission: document exceeds {max_bytes} bytes")
            }
            Self::Syntax(fault) => write!(f, "cap-1 admission: strict JSON {fault:?}"),
            Self::Schema {
                instance_path,
                schema_path,
            } => write!(
                f,
                "cap-1 schema: instance {instance_path:?} rejected by {schema_path:?}"
            ),
            Self::Rule { rule, grounds, at } => match at {
                Some(at) => write!(f, "cap-1 {}: {grounds} at {at}", rule.as_str()),
                None => write!(f, "cap-1 {}: {grounds}", rule.as_str()),
            },
        }
    }
}

impl std::error::Error for Cap1Refusal {}

fn schema_validator(draft: Cap1Draft) -> &'static jsonschema::Validator {
    static DRAFT_00: OnceLock<jsonschema::Validator> = OnceLock::new();
    static DRAFT_01: OnceLock<jsonschema::Validator> = OnceLock::new();
    let validator = match draft {
        Cap1Draft::Draft00 => &DRAFT_00,
        Cap1Draft::Draft01 => &DRAFT_01,
    };
    validator.get_or_init(|| {
        let schema: Value =
            serde_json::from_str(draft.schema_json()).expect("embedded CAP-1 schema is JSON");
        // The pinned schemas carry no `$ref`, and the workspace `jsonschema` build has no
        // retrieval feature, so nothing can be fetched during validation.
        jsonschema::options()
            .with_draft(jsonschema::Draft::Draft202012)
            .build(&schema)
            .expect("embedded CAP-1 schema compiles")
    })
}

/// Admit, schema-validate and rule-check one CAP-1 document against draft -00.
///
/// Returns the typed document the relying-party gate consumes, or the first refusal. Use
/// [`verify_cap1_conformance`] to choose the draft.
pub fn verify_cap1_document(
    bytes: &[u8],
    limits: &Cap1AdmissionLimits,
) -> Result<Cap1Document, Cap1Refusal> {
    check_document(bytes, limits, Cap1Draft::Draft00)
}

/// Admit, schema-validate and rule-check one CAP-1 document against the named draft.
///
/// Same stages and refusals as [`verify_cap1_document`], which is this check for
/// [`Cap1Draft::Draft00`].
pub fn verify_cap1_conformance(
    bytes: &[u8],
    limits: &Cap1AdmissionLimits,
    draft: Cap1Draft,
) -> Result<Cap1Conformance, Cap1Refusal> {
    let doc = check_document(bytes, limits, draft)?;
    Ok(Cap1Conformance {
        draft,
        strata: doc.strata.len(),
        integrity_complete: doc.integrity.complete,
        absence_assertions: doc.absence_assertions.as_ref().map_or(0, Vec::len),
        profile: doc.profile,
    })
}

fn check_document(
    bytes: &[u8],
    limits: &Cap1AdmissionLimits,
    draft: Cap1Draft,
) -> Result<Cap1Document, Cap1Refusal> {
    let max_bytes = limits.effective_max_bytes();
    if bytes.len() > max_bytes {
        return Err(Cap1Refusal::Oversized { max_bytes });
    }
    let text =
        std::str::from_utf8(bytes).map_err(|_| Cap1Refusal::Syntax(Cap1SyntaxFault::NotUtf8))?;
    validate_json_strict(text).map_err(|e| Cap1Refusal::Syntax((&e).into()))?;
    let mut instance: Value =
        serde_json::from_str(text).map_err(|_| Cap1Refusal::Syntax(Cap1SyntaxFault::Malformed))?;

    if let Err(e) = schema_validator(draft).validate(&instance) {
        return Err(Cap1Refusal::Schema {
            instance_path: e.instance_path().to_string(),
            schema_path: e.schema_path().to_string(),
        });
    }
    if draft == Cap1Draft::Draft01 {
        into_draft_00_shape(&mut instance, text)?;
    }
    let doc: Cap1Document = serde_json::from_value(instance).map_err(|_| Cap1Refusal::Schema {
        instance_path: String::new(),
        schema_path: "typed-shape".to_string(),
    })?;

    check_cap1_rules(&doc, draft, &[])?;
    Ok(doc)
}

/// Parse an already syntax-checked JSON number without rounding. A negative decimal
/// shift must remove only trailing zeroes. Never expand an attacker-supplied exponent.
fn exact_count(token: &str) -> Option<u64> {
    let (mantissa, exponent) = token.split_once(['e', 'E']).unwrap_or((token, "0"));
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = format!("{}{}", whole.trim_start_matches('-'), fraction);
    let significant = digits.trim_start_matches('0');
    if significant.is_empty() {
        return Some(0);
    }
    if token.starts_with('-') {
        return None;
    }
    let coefficient = significant.trim_end_matches('0');
    let zeros = significant.len() - coefficient.len();
    let shift = exponent
        .parse::<i64>()
        .ok()?
        .checked_sub(fraction.len() as i64)?
        .checked_add(zeros as i64)?;
    let scale = 10_u64.checked_pow(shift.try_into().ok()?)?;
    coefficient.parse::<u64>().ok()?.checked_mul(scale)
}

/// Project the schema-valid -01 document onto the internal -00 shape. Only the summary
/// leaves this module, so no digest leaves without its algorithm. Read counts from the
/// original tokens, since binary64 can turn a fraction into a schema-valid integer.
fn into_draft_00_shape(instance: &mut Value, text: &str) -> Result<(), Cap1Refusal> {
    use serde_json::value::RawValue;

    #[derive(serde::Deserialize)]
    struct Counts<'a> {
        #[serde(borrow)]
        eligible: &'a RawValue,
        #[serde(borrow)]
        examined: &'a RawValue,
    }
    #[derive(serde::Deserialize)]
    struct Document<'a> {
        #[serde(borrow)]
        strata: Vec<Counts<'a>>,
    }

    let raw: Document<'_> =
        serde_json::from_str(text).map_err(|_| Cap1Refusal::Syntax(Cap1SyntaxFault::Malformed))?;
    for (index, counts) in raw.strata.into_iter().enumerate() {
        let stratum = &mut instance["strata"][index];
        for (name, token) in [("eligible", counts.eligible), ("examined", counts.examined)] {
            let count = exact_count(token.get()).ok_or_else(|| Cap1Refusal::Schema {
                instance_path: format!("/strata/{index}/{name}"),
                schema_path: format!("/properties/strata/items/properties/{name}/type"),
            })?;
            stratum[name] = Value::from(count);
        }
        if let Some(basis) = stratum.get_mut("basis").and_then(Value::as_object_mut) {
            basis.remove("catalogue_digest_algorithm");
        }
        let units = stratum.get_mut("unexamined").and_then(Value::as_array_mut);
        for unit in units.into_iter().flatten().filter_map(Value::as_object_mut) {
            unit.remove("withheld_digest_algorithm");
        }
    }
    Ok(())
}
