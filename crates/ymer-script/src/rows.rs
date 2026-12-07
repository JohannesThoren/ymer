//! Rows-blobben (runtime till modul): `u32 entity_count`, sedan per entitet
//! `u32 entity_id` följt av komponentbytes i systemets kolumnordning.

use anyhow::{Result, bail};

/// Bygger en rows-blob. Varje rad har samma bytestorlek (`row_size` utan id).
#[derive(Debug, Default)]
pub struct RowsBuilder {
    buf: Vec<u8>,
    count: u32,
    payload_len: Option<usize>,
}

impl RowsBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Lägger till en entitet. `payload` är kolumnernas bytes konkatenerade;
    /// alla rader måste ha lika lång payload.
    pub fn push(&mut self, entity_id: u32, payload: &[u8]) -> Result<()> {
        match self.payload_len {
            None => self.payload_len = Some(payload.len()),
            Some(n) if n != payload.len() => {
                bail!("rad med {} bytes, tidigare rader hade {n}", payload.len())
            }
            _ => {}
        }
        self.buf.extend_from_slice(&entity_id.to_le_bytes());
        self.buf.extend_from_slice(payload);
        self.count += 1;
        Ok(())
    }

    pub fn len(&self) -> u32 {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn finish(self) -> Vec<u8> {
        let mut out = Vec::with_capacity(4 + self.buf.len());
        out.extend_from_slice(&self.count.to_le_bytes());
        out.extend_from_slice(&self.buf);
        out
    }
}

/// Tolkar en rows-blob med känd payload-storlek per rad (utan entitets-id).
/// Returnerar `(entity_id, payload)` per rad. Felaktig längd ger fel, aldrig panik.
pub fn parse_rows(blob: &[u8], payload_size: usize) -> Result<Vec<(u32, &[u8])>> {
    let Some(head) = blob.get(..4) else {
        bail!("rows-blob kortare än 4 byte");
    };
    let count = u32::from_le_bytes(head.try_into().unwrap()) as usize;
    let row = 4usize.saturating_add(payload_size);
    let expected = count.checked_mul(row).and_then(|n| n.checked_add(4));
    if expected != Some(blob.len()) {
        bail!(
            "rows-blob har {} bytes men {count} rader à {row} bytes förväntas",
            blob.len()
        );
    }
    Ok(blob[4..]
        .chunks_exact(row)
        .map(|r| (u32::from_le_bytes(r[..4].try_into().unwrap()), &r[4..]))
        .collect())
}
