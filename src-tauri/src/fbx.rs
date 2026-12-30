//! Read only the filenames declared by FBX media nodes. Neither neighboring
//! images nor arbitrary path-like strings inside embedded data establish ownership.
use crate::Af;
use std::{
    collections::BTreeSet,
    fs::File,
    io::{BufReader, Read, Seek, SeekFrom},
    path::Path,
};

const MAGIC: &[u8] = b"Kaydara FBX Binary  \0\x1a\0";
const MAX_FILES: usize = 256;

pub fn texture_paths(source: &Path) -> Af<BTreeSet<String>> {
    let file = File::open(source)?;
    let len = file.metadata()?.len();
    let mut input = BufReader::new(file);
    let mut header = [0u8; 27];
    let mut paths = BTreeSet::new();
    if len >= 27 {
        input.read_exact(&mut header)?;
    }
    if header.starts_with(MAGIC) {
        let version = u32::from_le_bytes(header[23..].try_into()?);
        binary(
            &mut input,
            version >= 7500,
            len,
            0,
            &mut 100_000,
            &mut paths,
        )?;
    } else {
        // Many ASCII exports put the media records after a large vertex array.
        // Bound the read even if the model is several gigabytes.
        const WINDOW: u64 = 2 * 1024 * 1024;
        let mut chunk = Vec::new();
        for offset in [0, len.saturating_sub(WINDOW)] {
            input.seek(SeekFrom::Start(offset))?;
            chunk.clear();
            (&mut input).take(WINDOW).read_to_end(&mut chunk)?;
            for line in chunk.split(|b| *b == b'\n').filter(|l| l.len() <= 2048) {
                let Ok(line) = std::str::from_utf8(line) else {
                    continue;
                };
                let Some((key, value)) = line.trim().split_once(':') else {
                    continue;
                };
                if is_path(key.trim()) {
                    if let Some(path) = value
                        .trim()
                        .strip_prefix('"')
                        .and_then(|v| v.strip_suffix('"'))
                    {
                        insert(&mut paths, path);
                    }
                }
            }
            if len <= WINDOW || paths.len() >= MAX_FILES {
                break;
            }
        }
    }
    Ok(paths)
}

fn is_path(key: &str) -> bool {
    key.eq_ignore_ascii_case("RelativeFilename") || key.eq_ignore_ascii_case("FileName")
}

fn insert(paths: &mut BTreeSet<String>, path: &str) {
    if paths.len() < MAX_FILES
        && !path.is_empty()
        && path.len() <= 1024
        && !path.contains([':', '\0'])
        && !path.starts_with(['/', '\\'])
    {
        paths.insert(path.replace('\\', "/"));
    }
}

fn number(input: &mut impl Read, wide: bool) -> Af<u64> {
    let mut bytes = [0u8; 8];
    input.read_exact(&mut bytes[..if wide { 8 } else { 4 }])?;
    Ok(u64::from_le_bytes(bytes))
}

// A binary node includes an absolute end offset and a property byte length.
// Jump over geometry, animation and embedded media without decoding any arrays.
fn binary(
    input: &mut BufReader<File>,
    wide: bool,
    end: u64,
    depth: u8,
    remaining: &mut usize,
    paths: &mut BTreeSet<String>,
) -> Af<()> {
    while *remaining > 0 && paths.len() < MAX_FILES && input.stream_position()? < end {
        *remaining -= 1;
        let next = number(input, wide)?;
        if next == 0 {
            break;
        }
        let properties = number(input, wide)?;
        let bytes = number(input, wide)?;
        let mut length = [0u8; 1];
        input.read_exact(&mut length)?;
        let mut key = [0u8; 255];
        let key = &mut key[..length[0] as usize];
        input.read_exact(key)?;
        let key = std::str::from_utf8(key).unwrap_or("");
        let start = input.stream_position()?;
        if next > end || next < start || bytes > next - start {
            return Err("FBX 节点越界".into());
        }
        if (depth == 0 && key == "Objects") || (depth == 1 && matches!(key, "Texture" | "Video")) {
            input.seek(SeekFrom::Start(start + bytes))?;
            binary(input, wide, next, depth + 1, remaining, paths)?;
        } else if depth == 2 && is_path(key) && properties == 1 && (5..=1029).contains(&bytes) {
            let mut data = vec![0u8; bytes as usize];
            input.read_exact(&mut data)?;
            if data[0] == b'S'
                && u32::from_le_bytes(data[1..5].try_into()?) as usize == data.len() - 5
            {
                if let Ok(value) = std::str::from_utf8(&data[5..]) {
                    insert(paths, value);
                }
            }
        }
        input.seek(SeekFrom::Start(next))?;
    }
    Ok(())
}
