//! Exact read-only pinned local file evidence; no output creation or repair.
use super::{
    matched_verify::strict_json,
    verify::{
        self, BMP_LIMIT, Evidence, NAMES, RAW_LIMIT, RECEIPT_LIMIT, ResultMatrix, SOURCE_LIMIT,
    },
};
use crate::evidence_input::{R, Root};
use gge_shader_pack::checked_programs;
use std::path::Path;
pub(crate) fn run(matrix_dir: &Path, bundle_dir: &Path) -> R<ResultMatrix> {
    let matrix = Root::open(matrix_dir)?;
    let bundle = Root::open(bundle_dir)?;
    if matrix.path() == bundle.path() {
        return Err("matrix and trusted bundle must be distinct".into());
    }
    let names = NAMES.map(str::to_owned);
    matrix.inventory(&names)?;
    let (_receipt_handle, receipt) = matrix.file("complete-profile.json", RECEIPT_LIMIT)?;
    let effect = verify::effect(&strict_json(&receipt)?)?;
    if matrix.path().file_name().and_then(|v| v.to_str()) != Some(verify::name(effect).as_str()) {
        return Err("matrix directory name differs from declared closed group".into());
    }
    let layout = verify::layout(effect)?;
    let specs = layout.specs();
    let mut bundle_names = vec!["manifest.json".into()];
    bundle_names.extend(specs.iter().map(|s| s.file.to_owned()));
    bundle.inventory(&bundle_names)?;
    let (_manifest_handle, trusted_manifest) = bundle.file("manifest.json", RECEIPT_LIMIT)?;
    let pinned_programs = specs
        .iter()
        .map(|s| bundle.file(s.file, 16 * 1024 * 1024))
        .collect::<R<Vec<_>>>()?;
    let programs = checked_programs(bundle.path(), layout)?;
    if programs.len() != pinned_programs.len()
        || programs
            .iter()
            .zip(&pinned_programs)
            .any(|(a, (_, b))| a.as_ref() != b)
    {
        return Err("exact pinned development program bytes changed".into());
    }
    let (_captured_manifest_handle, manifest) =
        matrix.file("shader-manifest.json", RECEIPT_LIMIT)?;
    let data = NAMES[..11]
        .iter()
        .enumerate()
        .map(|(i, name)| {
            matrix.file(
                name,
                if i == 10 {
                    SOURCE_LIMIT
                } else if i % 2 == 0 {
                    RAW_LIMIT
                } else {
                    BMP_LIMIT
                },
            )
        })
        .collect::<R<Vec<_>>>()?;
    let data_refs = std::array::from_fn(|i| data[i].1.as_slice());
    let program_refs = programs.iter().map(|a| a.as_ref()).collect::<Vec<_>>();
    let result = verify::verify(Evidence {
        receipt: &receipt,
        manifest: &manifest,
        trusted_manifest: &trusted_manifest,
        programs: &program_refs,
        data: data_refs,
    })?;
    // Keep every input handle pinned through final exact inventory checks.
    matrix.inventory(&names)?;
    bundle.inventory(&bundle_names)?;
    Ok(result)
}
