//! Programs compiled before Ligma was built, so that none of them is when it
//! starts or where something's first drawn. `npm run programs` makes the packs
//! anew, see docs/DEVELOPMENT.md. What isn't in one is compiled when it's asked
//! for, as where a graphics card has another text for it

use std::sync::atomic::AtomicU32;

/// How many of Vello's programs were in a pack, kept on disk and compiled
/// since the start, and how many of Skia's
pub static FROM: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];
pub static SKIAS: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];

/// Vello's and those of blurs and glass
const VELLO: &[u8] = include_bytes!("programs/vello.pack");
const SKIA: &[u8] = include_bytes!("programs/skia.pack");

/// Program `key` of Vello's
pub fn vello(key: u128) -> Option<Vec<u8>> {
    find(VELLO, key).filter(|program| super::shader_cache::whole(program))
}

/// Program `key` of Skia's, in well under a millisecond
pub fn skia(key: u128) -> Option<Vec<u8>> {
    find(SKIA, key).filter(|program| super::shader_cache::whole(program))
}

// A pack is how many programs it has, then the key of each, the block it's in,
// where in it and its size, by key. Then how many blocks, where each ends in
// what follows and its size unpacked, and the blocks
const ENTRY: usize = 28;

/// None where it isn't in `pack`, or that can't be read
pub(super) fn find(pack: &[u8], key: u128) -> Option<Vec<u8>> {
    let read = |at: usize| Some(u32::from_le_bytes(pack.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize);
    let count = read(0)?;
    let entries = pack.get(4..4 + count.checked_mul(ENTRY)?)?;
    let key_of = |nth: usize| u128::from_le_bytes(entries[nth * ENTRY..nth * ENTRY + 16].try_into().unwrap());
    let (mut low, mut high) = (0, count);
    while low < high {
        let middle = (low + high) / 2;
        if key_of(middle) < key {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    if low == count || key_of(low) != key {
        return None;
    }
    let entry = 4 + low * ENTRY + 16;
    let (block, at, size) = (read(entry)?, read(entry + 4)?, read(entry + 8)?);
    let blocks = 4 + entries.len();
    let data = blocks + 4 + read(blocks)?.checked_mul(8)?;
    let table = blocks + 4 + block * 8;
    let start = if block == 0 { 0 } else { read(table - 8)? };
    let packed = pack.get(data + start..data + read(table)?)?;
    let mut unpacked = Vec::with_capacity(read(table + 4)?.min(1 << 24));
    brotli::BrotliDecompress(&mut &packed[..], &mut unpacked).ok()?;
    if at == 0 && size == unpacked.len() {
        return Some(unpacked);
    }
    Some(unpacked.get(at..at.checked_add(size)?)?.to_vec())
}

/// The keys of all in `pack`
#[cfg(test)]
pub fn keys(pack: &[u8]) -> Vec<u128> {
    let count = u32::from_le_bytes(pack[..4].try_into().unwrap()) as usize;
    pack[4..4 + count * ENTRY].chunks(ENTRY).map(|entry| u128::from_le_bytes(entry[..16].try_into().unwrap())).collect()
}

/// A pack of `programs` in blocks of at least `block` bytes, the same each time
#[cfg(test)]
pub fn pack(programs: &std::collections::BTreeMap<u128, Vec<u8>>, block: usize) -> Vec<u8> {
    // Those about as big are the most alike
    let mut order: Vec<_> = programs.iter().collect();
    order.sort_by_key(|(key, program)| (program.len(), **key));
    let (mut entries, mut table, mut data, mut open) = (std::collections::BTreeMap::new(), Vec::new(), Vec::new(), Vec::new());
    let mut close = |open: &mut Vec<u8>, table: &mut Vec<u8>| {
        let params = brotli::enc::BrotliEncoderParams { quality: 11, lgwin: 22, size_hint: open.len(), ..Default::default() };
        brotli::BrotliCompress(&mut &open[..], &mut data, &params).unwrap();
        table.extend((data.len() as u32).to_le_bytes());
        table.extend((open.len() as u32).to_le_bytes());
        open.clear();
    };
    for (key, program) in order {
        entries.insert(*key, [table.len() / 8, open.len(), program.len()]);
        open.extend(program);
        if open.len() >= block {
            close(&mut open, &mut table);
        }
    }
    if !open.is_empty() {
        close(&mut open, &mut table);
    }
    let mut pack = (entries.len() as u32).to_le_bytes().to_vec();
    for (key, at) in entries {
        pack.extend(key.to_le_bytes());
        pack.extend(at.iter().flat_map(|value| (*value as u32).to_le_bytes()));
    }
    pack.extend((table.len() as u32 / 8).to_le_bytes());
    pack.extend(table);
    pack.extend(data);
    pack
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_each_of_a_pack() {
        let programs: std::collections::BTreeMap<u128, Vec<u8>> = (1..40u32).map(|nth| ((nth as u128 * 0x9e37_79b9_7f4a_7c15_1234_5678) << 7, (0..nth * 37).map(|at| (at * nth % 251) as u8).collect())).collect();
        for block in [0, 1000, 1 << 20] {
            let made = pack(&programs, block);
            assert_eq!(made, pack(&programs, block), "not the same twice");
            for (key, program) in &programs {
                assert_eq!(find(&made, *key).as_ref(), Some(program));
            }
            assert_eq!(find(&made, 5), None);
            // One cut short or broken has nothing, and stops nothing
            for (nth, key) in programs.keys().enumerate() {
                find(&made[..made.len() * nth / 40], *key);
                let mut broken = made.clone();
                broken[nth * 7] ^= 0xff;
                find(&broken, *key);
            }
        }
    }
}
