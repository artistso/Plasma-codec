module plane_bitexact;



/// Packs the 9th bit (bit 8) of each ZigZag symbol `zz` (0..510) into `high_bitmask`.

/// `high_bitmask` must be zero-initialized with length >= (n + 7) / 8.

fn split_residual_9bit(

    zz_vals: &[u16],

    low_bytes: &mut [u8],

    high_bitmask: &mut [u8],

) {

    let mut i: usize = 0;

    while i < zz_vals.len() {

        let z: u16 = zz_vals[i];

        low_bytes[i] = (z & 0xFF) as u8;

        if (z & 0x100) != 0 {

            let byte_idx: usize = i >> 3;

            let bit_idx: u8 = (i & 7) as u8;

            high_bitmask[byte_idx] = high_bitmask[byte_idx] | (1 << bit_idx);

        }

        i += 1;

    }

}



/// Reconstructs exact 9-bit ZigZag values `0..510` from `low_bytes` + `high_bitmask`.

fn join_residual_9bit(

    low_bytes: &[u8],

    high_bitmask: &[u8],

    out_zz: &mut [u16],

) {

    let mut i: usize = 0;

    while i < out_zz.len() {

        let byte_idx: usize = i >> 3;

        let bit_idx: u8 = (i & 7) as u8;

        let hi: u16 = (((high_bitmask[byte_idx] >> bit_idx) & 1) as u16) << 8;

        out_zz[i] = hi | (low_bytes[i] as u16);

        i += 1;

    }

}
