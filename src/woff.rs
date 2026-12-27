//! WOFF 1 files: a TrueType or OpenType font whose tables are compressed one by one.
//! Odoo ships the icons that reports use in this format only.

use std::io::Read;

use flate2::read::ZlibDecoder;

/// The font inside a WOFF file.
pub fn unpack(data: &[u8]) -> Option<Vec<u8>> {
    if data.get(..4)? != b"wOFF" {
        return None;
    }
    let number = |at: usize| Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?));
    let count = u16::from_be_bytes(data.get(12..14)?.try_into().ok()?);
    let power = count.checked_ilog2()? as u16;
    let range = 16u16.checked_shl(power.into())?;

    let mut out = data.get(4..8)?.to_vec();
    for value in [count, range, power, count.checked_mul(16)?.checked_sub(range)?] {
        out.extend(value.to_be_bytes());
    }
    let mut tables = Vec::new();
    let start = out.len() + 16 * count as usize;
    for entry in (0..count as usize).map(|n| 44 + 20 * n) {
        let (offset, packed, size) =
            (number(entry + 4)? as usize, number(entry + 8)? as usize, number(entry + 12)?);
        let packed = data.get(offset..offset.checked_add(packed)?)?;
        out.extend(data.get(entry..entry + 4)?);
        out.extend(data.get(entry + 16..entry + 20)?);
        out.extend(((start + tables.len()) as u32).to_be_bytes());
        out.extend(size.to_be_bytes());
        let from = tables.len();
        if packed.len() < size as usize {
            ZlibDecoder::new(packed).take(size.into()).read_to_end(&mut tables).ok()?;
        } else {
            tables.extend(packed);
        }
        if tables.len() - from != size as usize {
            return None;
        }
        tables.resize(tables.len().next_multiple_of(4), 0);
    }
    out.extend(tables);
    Some(out)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::{write::ZlibEncoder, Compression};
    use rustybuzz::ttf_parser::Face;
    use typst::foundations::Bytes;
    use typst::text::Font;

    use super::*;

    fn pack(font: &[u8]) -> Vec<u8> {
        let count = u16::from_be_bytes([font[4], font[5]]) as usize;
        let mut out: Vec<u8> = [&b"wOFF"[..], &font[..4], &[0; 4], &font[4..6], &[0; 30]].concat();
        let mut tables: Vec<u8> = Vec::new();
        for entry in font[12..12 + 16 * count].chunks(16) {
            let number = |at: usize| u32::from_be_bytes(entry[at..at + 4].try_into().unwrap());
            let (offset, size) = (number(8) as usize, number(12) as usize);
            let table = &font[offset..offset + size];
            let mut packer = ZlibEncoder::new(Vec::new(), Compression::fast());
            packer.write_all(table).unwrap();
            let packed = packer.finish().unwrap();
            let packed = if packed.len() < size { &packed[..] } else { table };
            out.extend(&entry[..4]);
            for value in [44 + 20 * count + tables.len(), packed.len(), size] {
                out.extend((value as u32).to_be_bytes());
            }
            out.extend(&entry[4..8]);
            tables.extend(packed);
        }
        out.extend(tables);
        out
    }

    #[test]
    fn the_font_inside_is_readable() {
        let data = typst_kit::fonts::embedded().next().unwrap().0.data().to_vec();
        let woff = pack(&data);
        let unpacked = unpack(&woff).unwrap();
        let glyphs = |font: &[u8]| Face::parse(font, 0).unwrap().number_of_glyphs();
        assert_eq!(glyphs(&unpacked), glyphs(&data));
        let info = |font: Vec<u8>| Font::new(Bytes::new(font), 0).unwrap().info().clone();
        assert_eq!(info(unpacked), info(data.clone()));
        assert_eq!(unpack(&woff[..woff.len() / 2]), None);
        assert_eq!(unpack(&data), None);
    }
}
