//! CRC32C (Castagnoli), eight bytes per step.

const POLY: u32 = 0x82F6_3B78;

static TABLES: [[u32; 256]; 8] = build_tables();

const fn build_tables() -> [[u32; 256]; 8] {
    let mut t = [[0u32; 256]; 8];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ POLY } else { crc >> 1 };
            bit += 1;
        }
        t[0][i] = crc;
        i += 1;
    }
    let mut k = 1;
    while k < 8 {
        let mut i = 0;
        while i < 256 {
            let prev = t[k - 1][i];
            t[k][i] = (prev >> 8) ^ t[0][(prev & 0xFF) as usize];
            i += 1;
        }
        k += 1;
    }
    t
}

/// Continues `crc` over `data`. Start with 0.
pub(crate) fn update(crc: u32, data: &[u8]) -> u32 {
    let mut crc = !crc;
    let (words, tail) = data.as_chunks::<8>();
    for w in words {
        let x = u64::from_le_bytes(*w) ^ u64::from(crc);
        crc = 0;
        for (i, b) in x.to_le_bytes().into_iter().enumerate() {
            crc ^= TABLES[7 - i][usize::from(b)];
        }
    }
    for &b in tail {
        crc = (crc >> 8) ^ TABLES[0][usize::from(crc as u8 ^ b)];
    }
    !crc
}

#[cfg(test)]
mod tests {
    #[test]
    fn matches_the_rfc_3720_vectors() {
        assert_eq!(super::update(0, b"123456789"), 0xE306_9283);
        assert_eq!(super::update(0, &[0; 32]), 0x8A91_36AA);
        assert_eq!(super::update(super::update(0, b"1234"), b"56789"), 0xE306_9283);
    }
}
