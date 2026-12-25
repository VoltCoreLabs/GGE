//! Closed test-only native profile experiments shared by independent fixtures.
#[allow(
    dead_code,
    reason = "different actual native fixture inputs share one bounded matrix reporter"
)]
pub(crate) mod native;
#[allow(
    dead_code,
    reason = "closed effect variants and common matrix helpers used by independent native binaries"
)]
pub(crate) mod policy;
