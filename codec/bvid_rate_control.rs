module bvid_rate_control;

const DEFAULT_TARGET_BYTES: u64 = 52428800; // 50 * 1024 * 1024 bytes (50 MiB)
const BVID_HEADER_RESERVE: u64 = 24;

struct RateControlParams {
    skip_deadzone: u8,
    quant_step: u8,
    drift_threshold: u32,
}

struct GopRateController {
    target_total_bytes: u64,
    bytes_written: u64,
    total_frames: u64,
    frames_written: u64,
    gop_len: u32,
    gop_frame_pos: u32,
    gop_bytes_used: u64,
    gop_target_bytes: u64,
    max_deadzone: u8,
    max_quant: u8,
    current: RateControlParams,
}

fn compute_next_gop_target(
    target_total_bytes: u64,
    bytes_written: u64,
    frames_remaining: u64,
    gop_len: u32,
) -> u64 {
    if frames_remaining == 0 || bytes_written >= target_total_bytes {
        return 0;
    }
    let bytes_remaining: u64 = target_total_bytes - bytes_written;
    let gop_frames: u64 = if (gop_len as u64) < frames_remaining {
        gop_len as u64
    } else {
        frames_remaining
    };
    return (bytes_remaining * gop_frames) / frames_remaining;
}

/// Initializes the rate controller for a known `total_frames` count.
/// Accounts for the 24-byte `.bvid` file header immediately.
fn init_gop_controller(
    target_total_bytes: u64,
    total_frames: u64,
    gop_len: u32,
    max_deadzone: u8,
    max_quant: u8,
) -> GopRateController {
    let safe_gop: u32 = if gop_len == 0 { 30 } else { gop_len };
    let initial_used: u64 = if target_total_bytes > BVID_HEADER_RESERVE {
        BVID_HEADER_RESERVE
    } else {
        target_total_bytes
    };
    let first_gop_target: u64 =
        compute_next_gop_target(target_total_bytes, initial_used, total_frames, safe_gop);

    return GopRateController {
        target_total_bytes: target_total_bytes,
        bytes_written: initial_used,
        total_frames: total_frames,
        frames_written: 0,
        gop_len: safe_gop,
        gop_frame_pos: 0,
        gop_bytes_used: 0,
        gop_target_bytes: first_gop_target,
        max_deadzone: max_deadzone,
        max_quant: max_quant,
        current: RateControlParams {
            skip_deadzone: 0,
            quant_step: 0,
            drift_threshold: 12,
        },
    };
}

fn step_up_pressure(rc: &mut GopRateController, steps: u8) {
    let mut s: u8 = 0;
    while s < steps {
        if rc.current.skip_deadzone < rc.max_deadzone {
            rc.current.skip_deadzone += 1;
        } else if rc.current.quant_step < rc.max_quant {
            rc.current.quant_step += 1;
            if rc.current.drift_threshold < 28 {
                rc.current.drift_threshold += 2;
            }
        }
        s += 1;
    }
}

fn step_down_pressure(rc: &mut GopRateController, steps: u8) {
    let mut s: u8 = 0;
    while s < steps {
        if rc.current.quant_step > 0 {
            rc.current.quant_step -= 1;
            if rc.current.drift_threshold > 12 {
                rc.current.drift_threshold -= 1;
            }
        } else if rc.current.skip_deadzone > 0 {
            rc.current.skip_deadzone -= 1;
        }
        s += 1;
    }
}

/// Returns the `skip_deadzone`, `quant_step`, and LUT `drift_threshold`
/// to apply to the upcoming frame.
fn next_frame_params(rc: &GopRateController) -> RateControlParams {
    return rc.current;
}

/// Reports the exact byte size returned by `mux_frame_packet` after encoding
/// one frame and updates `rc.current` in place.
/// Returns `false` if the stream has hit or exceeded `target_total_bytes`.
fn record_muxed_frame(rc: &mut GopRateController, packet_bytes: u64) -> bool {
    rc.bytes_written += packet_bytes;
    rc.frames_written += 1;
    rc.gop_frame_pos += 1;
    rc.gop_bytes_used += packet_bytes;

    if rc.bytes_written >= rc.target_total_bytes {
        rc.current.skip_deadzone = rc.max_deadzone;
        rc.current.quant_step = rc.max_quant;
        rc.current.drift_threshold = 32;
        return false;
    }

    // Intra-GOP pacing guard against sudden motion spikes.
    let expected_so_far: u64 =
        (rc.gop_target_bytes * (rc.gop_frame_pos as u64)) / (rc.gop_len as u64);
    if expected_so_far > 0 && rc.gop_bytes_used > (expected_so_far + (expected_so_far >> 2)) {
        step_up_pressure(rc, 2);
    }

    // Full GOP boundary rebalance.
    if rc.gop_frame_pos >= rc.gop_len {
        if rc.gop_bytes_used > rc.gop_target_bytes {
            let over: u64 = rc.gop_bytes_used - rc.gop_target_bytes;
            let heavy: bool = rc.gop_target_bytes > 0 && (over * 4) > rc.gop_target_bytes;
            step_up_pressure(rc, if heavy { 2 } else { 1 });
        } else if rc.gop_target_bytes > 0 && (rc.gop_bytes_used * 10) < (rc.gop_target_bytes * 8) {
            // Under 80% of GOP budget: recover quality toward bit-exact mode.
            step_down_pressure(rc, 1);
        }

        let frames_remaining: u64 = if rc.total_frames > rc.frames_written {
            rc.total_frames - rc.frames_written
        } else {
            0
        };
        rc.gop_frame_pos = 0;
        rc.gop_bytes_used = 0;
        rc.gop_target_bytes = compute_next_gop_target(
            rc.target_total_bytes,
            rc.bytes_written,
            frames_remaining,
            rc.gop_len,
        );
    }

    return true;
}
