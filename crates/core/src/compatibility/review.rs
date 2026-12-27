//! Structural first-LDR Legacy review record, never an adapter, detector,
//! permission check, or authenticity verifier. A declared evidence scope
//! and an exact digest are references for independent human review only.
use super::{INPUTS, Input, Inputs, Observations, Refusal, assess_environment};

pub const REVIEW_RECORD_VERSION: u16 = 1;

/// An opaque nonzero SHA-256 reference to an actual separately retained
/// review artifact. Constructing it proves neither existence nor authorship.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReviewDigest([u8; 32]);
impl ReviewDigest {
    pub const fn new(bytes: [u8; 32]) -> Option<Self> {
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] != 0 {
                return Some(Self(bytes));
            }
            i += 1;
        }
        None
    }
    pub const fn bytes(self) -> [u8; 32] {
        self.0
    }
}

/// Declared review provenance. Neither a hardware stand nor WARP can
/// qualify any actual Legacy observation, even if its digest is nonzero.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EvidenceScope {
    DocumentaryReview,
    ActualLegacyStory,
    OwnedSyntheticHardware,
    OwnedSyntheticWarp,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EvidenceRef {
    pub scope: EvidenceScope,
    pub digest: ReviewDigest,
}

/// Explicit source-stage claim for the first LDR route. Actual proof of a
/// separate authored HUD is required before claiming PreUI; neither format
/// nor a post-UI observation establishes it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LdrStage {
    PreUiWorldEncodedSrgb,
    PostUiFinalEncodedSrgb,
}

/// Each R03 class needs its own actual current-source native evidence
/// and reviewed input contract. Absence is explicit, never a fake texture
/// or a capability inferred from another row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputEvidence {
    Unavailable,
    Proposed {
        source_contract: ReviewDigest,
        native_witness: EvidenceRef,
    },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InputReview {
    pub input: Input,
    pub evidence: InputEvidence,
}

/// Bounded, closed, versioned candidate record. No executable paths,
/// external provider instruction, loader, import or runtime handle.
/// The environment digest names the exact separately retained Windows,
/// driver, GPU/device and configuration evidence for this tested case.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReviewRecordV1 {
    pub schema_version: u16,
    pub observations: Observations,
    pub adapter_source_contract: Option<EvidenceRef>,
    pub artifact_digest: Option<ReviewDigest>,
    pub permission_scope: Option<EvidenceRef>,
    pub environment: Option<EvidenceRef>,
    pub story_mode: Option<EvidenceRef>,
    pub current_frame: Option<EvidenceRef>,
    pub lifecycle: Option<EvidenceRef>,
    pub teardown: Option<EvidenceRef>,
    pub ldr_stage: Option<LdrStage>,
    /// Exactly the fixed canonical R03 roster, including unavailable rows.
    pub inputs: [InputReview; INPUTS.len()],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EvidenceRole {
    AdapterSourceContract,
    Artifact,
    PermissionScope,
    Environment,
    StoryMode,
    CurrentFrame,
    Lifecycle,
    Teardown,
    Input(Input),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReviewIssue {
    UnsupportedSchema,
    Environment(Refusal),
    EmptyBuild,
    Missing(EvidenceRole),
    WrongScope(EvidenceRole),
    InputOrder {
        index: usize,
        expected: Input,
        observed: Input,
    },
    FirstLdrUnavailable,
    MissingLdrStage,
    PreUiProofRequired,
    PostUiCannotClaimPreUi,
    HudProofNotDistinct,
}

fn require_evidence(
    value: Option<EvidenceRef>,
    role: EvidenceRole,
    expected: EvidenceScope,
) -> Result<EvidenceRef, ReviewIssue> {
    let value = value.ok_or(ReviewIssue::Missing(role))?;
    if value.scope != expected {
        return Err(ReviewIssue::WrongScope(role));
    }
    Ok(value)
}

/// Check only a bounded candidate's structural completeness and consistency.
/// Ok(()) means suitable for *independent review*, not that evidence was
/// read, authenticated, permitted or actually produced by Legacy.
/// This function cannot produce a reviewed lookup key or InputCeiling.
pub fn check_review_record_structure(record: &ReviewRecordV1) -> Result<(), ReviewIssue> {
    if record.schema_version != REVIEW_RECORD_VERSION {
        return Err(ReviewIssue::UnsupportedSchema);
    }
    let (build, _) = assess_environment(record.observations).map_err(ReviewIssue::Environment)?;
    if build.0 == [0; 4] {
        return Err(ReviewIssue::EmptyBuild);
    }
    let actual = EvidenceScope::ActualLegacyStory;
    let documentary = EvidenceScope::DocumentaryReview;
    require_evidence(
        record.adapter_source_contract,
        EvidenceRole::AdapterSourceContract,
        documentary,
    )?;
    record
        .artifact_digest
        .ok_or(ReviewIssue::Missing(EvidenceRole::Artifact))?;
    require_evidence(
        record.permission_scope,
        EvidenceRole::PermissionScope,
        documentary,
    )?;
    require_evidence(record.environment, EvidenceRole::Environment, actual)?;
    require_evidence(record.story_mode, EvidenceRole::StoryMode, actual)?;
    let frame = require_evidence(record.current_frame, EvidenceRole::CurrentFrame, actual)?;
    require_evidence(record.lifecycle, EvidenceRole::Lifecycle, actual)?;
    require_evidence(record.teardown, EvidenceRole::Teardown, actual)?;

    let (mut ldr, mut pre_ui) = (None, None);
    for (index, (expected, row)) in INPUTS.into_iter().zip(&record.inputs).enumerate() {
        if row.input != expected {
            return Err(ReviewIssue::InputOrder {
                index,
                expected,
                observed: row.input,
            });
        }
        if let InputEvidence::Proposed { native_witness, .. } = row.evidence {
            if native_witness.scope != actual {
                return Err(ReviewIssue::WrongScope(EvidenceRole::Input(row.input)));
            }
            match row.input {
                Input::ColorLdr => ldr = Some(native_witness.digest),
                Input::PreUi => pre_ui = Some(native_witness.digest),
                _ => {}
            }
        }
    }

    let ldr = ldr.ok_or(ReviewIssue::FirstLdrUnavailable)?;
    match record.ldr_stage.ok_or(ReviewIssue::MissingLdrStage)? {
        LdrStage::PostUiFinalEncodedSrgb => {
            if pre_ui.is_some() {
                return Err(ReviewIssue::PostUiCannotClaimPreUi);
            }
        }
        LdrStage::PreUiWorldEncodedSrgb => {
            let hud = pre_ui.ok_or(ReviewIssue::PreUiProofRequired)?;
            // A mere relabel of the color or generic current-frame witness
            // cannot be the separate PreUI/HUD isolation review reference.
            if hud == ldr || hud == frame.digest {
                return Err(ReviewIssue::HudProofNotDistinct);
            }
        }
    }
    Ok(())
}

impl ReviewRecordV1 {
    // Internal structural consistency check for the private reviewed
    // catalogue only. Never return an authority from public candidate data.
    pub(super) fn proposed_inputs(&self) -> Inputs {
        self.inputs
            .iter()
            .filter_map(|row| {
                matches!(row.evidence, InputEvidence::Proposed { .. }).then_some(row.input)
            })
            .fold(Inputs::NONE, Inputs::with)
    }
}
