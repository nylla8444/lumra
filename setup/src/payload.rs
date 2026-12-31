use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};
use windows::{Win32::Storage::Compression::*, core::Result};

const MARK: &[u8; 8] = b"LUMRAPK1";
const TAIL: usize = 24;

fn squeeze(data: &[u8]) -> Result<Vec<u8>> {
    unsafe {
        let mut h = COMPRESSOR_HANDLE::default();
        CreateCompressor(COMPRESS_ALGORITHM_LZMS, None, &mut h)?;
        let mut out = vec![0u8; data.len() + data.len() / 8 + 65536];
        let mut n = 0;
        let r = Compress(h, Some(data.as_ptr().cast()), data.len(), Some(out.as_mut_ptr().cast()), out.len(), &mut n);
        let _ = CloseCompressor(h);
        r?;
        out.truncate(n);
        Ok(out)
    }
}

fn swell(data: &[u8], size: usize) -> Result<Vec<u8>> {
    unsafe {
        let mut h = DECOMPRESSOR_HANDLE::default();
        CreateDecompressor(COMPRESS_ALGORITHM_LZMS, None, &mut h)?;
        let mut out = vec![0u8; size];
        let mut n = 0;
        let r = Decompress(h, Some(data.as_ptr().cast()), data.len(), Some(out.as_mut_ptr().cast()), out.len(), Some(&mut n));
        let _ = CloseDecompressor(h);
        r?;
        out.truncate(n);
        Ok(out)
    }
}

fn sum(data: &[u8]) -> u32 {
    data.iter().fold(0x811c_9dc5, |h, b| (h ^ *b as u32).wrapping_mul(0x0100_0193))
}

fn list(dir: &Path, inside: &Path, all: &mut Vec<PathBuf>) -> io::Result<()> {
    for e in fs::read_dir(dir.join(inside))? {
        let e = e?;
        let name = inside.join(e.file_name());
        if e.file_type()?.is_dir() { list(dir, &name, all)? } else { all.push(name) }
    }
    Ok(())
}

fn bundle(dir: &Path) -> io::Result<Vec<u8>> {
    let mut all = vec![];
    list(dir, Path::new(""), &mut all)?;
    all.sort();
    let mut b = vec![];
    for f in all {
        let (name, data) = (f.to_string_lossy().replace('\\', "/"), fs::read(dir.join(&f))?);
        b.extend((name.len() as u32).to_le_bytes());
        b.extend(name.as_bytes());
        b.extend((data.len() as u32).to_le_bytes());
        b.extend(data);
    }
    Ok(b)
}

fn broken() -> io::Error {
    io::Error::other("This file is damaged. Please download it again.")
}

fn take<'a>(rest: &mut &'a [u8]) -> io::Result<&'a [u8]> {
    let (n, tail) = rest.split_first_chunk::<4>().ok_or_else(broken)?;
    let (one, tail) = tail.split_at_checked(u32::from_le_bytes(*n) as usize).ok_or_else(broken)?;
    *rest = tail;
    Ok(one)
}

pub struct Payload {
    from: usize,
    size: usize,
    sum: u32,
}

pub fn find(exe: &[u8]) -> Option<Payload> {
    let end = exe.len().checked_sub(TAIL)?;
    let tail = &exe[end..];
    let number = |i: usize| u32::from_le_bytes([tail[i], tail[i + 1], tail[i + 2], tail[i + 3]]);
    let from = end.checked_sub(number(0) as usize).filter(|_| &tail[16..] == MARK)?;
    Some(Payload { from, size: number(4) as usize, sum: number(8) })
}

pub fn bare(exe: &[u8]) -> &[u8] {
    find(exe).map_or(exe, |p| &exe[..p.from])
}

impl Payload {
    pub fn unpack(&self, exe: &[u8], to: &Path) -> io::Result<()> {
        let packed = &exe[self.from..exe.len() - TAIL];
        if sum(packed) != self.sum || self.size > 200_000_000 {
            return Err(broken());
        }
        let all = swell(packed, self.size).map_err(|_| broken())?;
        let mut rest = &all[..];
        while !rest.is_empty() {
            let name = String::from_utf8(take(&mut rest)?.to_vec()).map_err(|_| broken())?;
            let data = take(&mut rest)?;
            let name = Path::new(&name);
            if !name.components().all(|c| matches!(c, Component::Normal(_))) {
                return Err(broken());
            }
            let file = to.join(name);
            fs::create_dir_all(file.parent().ok_or_else(broken)?)?;
            fs::write(file, data)?;
        }
        Ok(())
    }
}

pub fn pack(exe: &[u8], dir: &Path) -> io::Result<Vec<u8>> {
    let all = bundle(dir)?;
    let packed = squeeze(&all).map_err(|e| io::Error::other(e.message()))?;
    let mut out = bare(exe).to_vec();
    out.extend(&packed);
    for n in [packed.len() as u32, all.len() as u32, sum(&packed), 0] {
        out.extend(n.to_le_bytes());
    }
    out.extend(MARK);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_packed_comes_out_again() {
        let dir = std::env::temp_dir().join(format!("lumra-pack-{}", std::process::id()));
        let (from, to) = (dir.join("from"), dir.join("to"));
        fs::create_dir_all(from.join("tools")).unwrap();
        fs::write(from.join("a.txt"), b"hello ".repeat(5000)).unwrap();
        fs::write(from.join("tools").join("empty.ps1"), b"").unwrap();
        let exe = pack(b"program", &from).unwrap();
        assert!(exe.len() < 2000 && bare(&exe) == b"program" && find(b"program").is_none());
        assert_eq!(bare(&pack(&exe, &from).unwrap()), b"program");
        find(&exe).unwrap().unpack(&exe, &to).unwrap();
        assert_eq!(fs::read(to.join("a.txt")).unwrap(), b"hello ".repeat(5000));
        assert!(to.join("tools").join("empty.ps1").is_file());
        let mut bad = exe.clone();
        bad[20] ^= 1;
        assert!(find(&bad).unwrap().unpack(&bad, &to).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn nothing_is_written_outside() {
        let one = |name: &str| [&(name.len() as u32).to_le_bytes()[..], name.as_bytes(), &1u32.to_le_bytes(), b"x"].concat();
        for name in ["../out.txt", "C:/out.txt", "/out.txt", "a/../../out.txt"] {
            let all = one(name);
            let packed = squeeze(&all).unwrap();
            let mut exe = packed.clone();
            for n in [packed.len() as u32, all.len() as u32, sum(&packed), 0] {
                exe.extend(n.to_le_bytes());
            }
            exe.extend(MARK);
            assert!(find(&exe).unwrap().unpack(&exe, &std::env::temp_dir().join("lumra-none")).is_err(), "{name}");
        }
    }
}
