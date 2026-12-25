//! Read-only actual provided pair verification, shared exact native path reader.
use super::matched_verify::{
    self, BMP_LIMIT, Evidence, NAMES, RAW_LIMIT, RECEIPT_LIMIT, ResultPair,
};
use crate::evidence_input::{R, Root};
use gge_shader_pack::checked_programs;
use std::path::Path;
pub(crate) fn run(pair_dir: &Path, bundle_dir: &Path) -> R<ResultPair> {
    let pair = Root::open(pair_dir)?;
    let bundle = Root::open(bundle_dir)?;
    if pair.path() == bundle.path() {
        return Err("pair and exact development bundle must be distinct".into());
    }
    let names = NAMES.map(str::to_owned);
    pair.inventory(&names)?;
    let (_receipt_handle, receipt) = pair.file("complete.json", RECEIPT_LIMIT)?;
    let value = matched_verify::strict_json(&receipt)?;
    let case = matched_verify::case(&value)?;
    if pair.path().file_name().and_then(|v| v.to_str()) != Some(case.name().as_str()) {
        return Err("explicit directory name does not equal exact declared case".into());
    }
    let specs = case.effect.layout().specs();
    let mut bundle_names = vec!["manifest.json".into()];
    bundle_names.extend(specs.iter().map(|s| s.file.to_owned()));
    bundle.inventory(&bundle_names)?;
    let (_manifest_handle, trusted_manifest) = bundle.file("manifest.json", RECEIPT_LIMIT)?;
    let pinned_programs = specs
        .iter()
        .map(|s| bundle.file(s.file, 16 * 1024 * 1024))
        .collect::<R<Vec<_>>>()?;
    let programs = checked_programs(bundle.path(), case.effect.layout())?;
    if programs.len() != pinned_programs.len()
        || programs
            .iter()
            .zip(&pinned_programs)
            .any(|(a, (_, b))| a.as_ref() != b)
    {
        return Err("exact pinned development program bytes changed".into());
    }
    let (_pair_manifest_handle, manifest) = pair.file("shader-manifest.json", RECEIPT_LIMIT)?;
    if manifest != trusted_manifest {
        return Err("captured manifest differs from exact checked development bundle".into());
    }
    // Keep every original input handle live through complete verification.
    let (_original_handle, original) = pair.file("original.rgba32f", RAW_LIMIT)?;
    let (_after_handle, after) = pair.file("effect-on.rgba32f", RAW_LIMIT)?;
    let (_original_bmp_handle, original_bmp) = pair.file("original.bmp", BMP_LIMIT)?;
    let (_after_bmp_handle, after_bmp) = pair.file("effect-on.bmp", BMP_LIMIT)?;
    let program_refs = programs.iter().map(|b| b.as_ref()).collect::<Vec<_>>();
    let result = matched_verify::verify(Evidence {
        receipt: &receipt,
        manifest: &manifest,
        trusted_manifest: &trusted_manifest,
        programs: &program_refs,
        original: &original,
        after: &after,
        original_bmp: &original_bmp,
        after_bmp: &after_bmp,
    })?;
    pair.inventory(&names)?;
    bundle.inventory(&bundle_names)?;
    Ok(result)
}
