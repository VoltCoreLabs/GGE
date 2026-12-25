//! Opt-in persistent matched output from actual previously-current validated
//! native profile readback snapshots, never a new render or synthetic image.
use super::{Gpu, Matrix, Profile, R, capture_codec, sha256_hex};
use crate::visual_evidence::native::{NewFolder, executable_sha256};
use serde_json::{Value, json};
use std::{
    env,
    io::Write,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
const ENV: &str = "GGE_PROFILE_CAPTURE_PARENT";
pub(super) fn write(matrix: &Matrix, g: &Gpu, receipts: &[Value]) -> R<()> {
    let Some(parent) = env::var_os(ENV) else {
        return Ok(());
    };
    let parent = PathBuf::from(parent);
    if matrix.rows.len() != 4 || receipts.len() != 4 {
        return Err("cannot emit incomplete actual profile matrix".into());
    }
    let first = matrix.rows[0]
        .frames
        .last()
        .ok_or("missing native matrix source")?;
    let mut rows = Vec::new();
    for (r, expected) in matrix.rows.iter().zip(Profile::ALL) {
        let final_frame = r
            .frames
            .last()
            .ok_or("missing final native profile snapshot")?;
        if r.profile != expected
            || final_frame.input != first.input
            || final_frame.original != first.original
            || final_frame.changed == 0
        {
            return Err("persistent profile source/case/positive snapshot mismatch".into());
        }
        rows.push(final_frame);
    }
    let output = [
        rows[0].output.as_slice(),
        rows[1].output.as_slice(),
        rows[2].output.as_slice(),
        rows[3].output.as_slice(),
    ];
    let mut files = capture_codec::encode(&first.original, output, first.input.extent)?;
    if first.input.bytes.is_empty()
        || first.input.bytes.len() > 4 * 1024 * 1024
        || matrix.manifest.is_empty()
        || matrix.manifest.len() > 128 * 1024
    {
        return Err("profile source/manifest byte bound".into());
    }
    files.push(("source-inputs.bin", first.input.bytes.clone()));
    files.push(("shader-manifest.json", matrix.manifest.clone()));
    let file_rows = files
        .iter()
        .map(|(name, data)| json!({"file":name,"bytes":data.len(),"sha256":sha256_hex(data)}))
        .collect::<Vec<_>>();
    let name = format!("{}-profile-matrix", matrix.effect.name());
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
    let receipt = json!({
        "schema":1,"scope":"owned_native_warp_profile_matrix_visual_only","matrix":name,"effect":matrix.effect.name(),
        "capture_utc_unix_seconds":now.as_secs(),"capture_utc_subsec_nanos":now.subsec_nanos(),
        "source_semantics":"same verified actual native final-frame upstream source and four immutable current-frame readback snapshots; earlier active frames are hashes/metadata only; not a whole-engine off benchmark",
        "extent":first.input.extent,"generation":first.input.stamp[0],"frame":first.input.stamp[1],"submission":first.input.stamp[2],"clock_ns":first.input.clock,"camera_cut":first.input.cut,"origin_bits":first.input.origin,"projection_bits":first.input.projection,
        "actual_source_inputs_sha256":sha256_hex(&first.input.bytes),"actual_original_sha256":sha256_hex(&first.original),"active_frames_per_mode":matrix.frame_count,
        "raw_format":"top_left_RGBA32F_little_endian_exact_bits","preview_format":"top_down_BGRA8_BMP_V4_Reinhard_IEC_sRGB_once_straight_alpha",
        "adapter":matrix.adapter,"test_executable_sha256":executable_sha256()?,"shader_manifest_sha256":matrix.manifest_sha,"programs":matrix.programs,
        "profiles":receipts,"files":file_rows,"alpha_raw_equal":true,"physical_gpu":false,"game":false,"gpu_timing":null,"fps":null,"production_preset":false,"whole_test_or_release_acceptance":false,
    });
    let receipt = serde_json::to_vec_pretty(&receipt)?;
    if receipt.len() > 128 * 1024 {
        return Err("profile receipt bound".into());
    }
    g.device_ok()?;
    // Pre-encoded validated complete group; exact fixed new child, same no
    // replacement/path pin/readback behavior as the existing visual writer.
    let folder = NewFolder::begin_profile(&parent, &name)?;
    let mut guards = Vec::new();
    for (name, data) in files {
        guards.push(folder.write_new(name, &data)?);
    }
    g.device_ok()?;
    guards.push(folder.write_new("complete-profile.json", &receipt)?);
    let mut out = std::io::stdout().lock();
    writeln!(
        out,
        "PASS actual matched profile visual snapshots {} receipt_sha256={} WARP_only_timing_not_measured_game_unverified",
        name,
        sha256_hex(&receipt)
    )?;
    out.flush()?;
    Ok(())
}
