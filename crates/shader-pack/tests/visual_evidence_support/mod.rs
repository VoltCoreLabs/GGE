//! Optional actual native visual evidence. Persistent output opt-in; native weather uses private test scratch.
#[allow(
    dead_code,
    reason = "closed capture cases shared across independent native fixture binaries"
)]
pub(crate) mod codec;
pub(crate) mod native;
pub(super) use codec::{Case, Effect, Quality, Wire};
#[allow(
    unused_imports,
    reason = "weather fixture exercises the explicit private end-to-end capture instead"
)]
pub(super) use native::{Capture, capture, enabled};
