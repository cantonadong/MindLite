//! Read-only migration from Chromium local storage.
use std::{collections::BTreeMap, fs, io::{ErrorKind, Read}, path::Path};

const LIMIT: usize = 64 << 20;
const DAMAGE: &str = "无法读取旧版流程图：存储数据损坏或过大";

/// Compatibility lookup for the original parity reader.
pub fn flowchart(webview: &Path) -> Option<String> { read_flowchart(webview).ok().flatten() }

/// Read the newest live chart, distinguishing absence from damaged storage.
pub fn read_flowchart(webview: &Path) -> Result<Option<String>, String> {
    let dir = webview.join("EBWebView/Default/Local Storage/leveldb");
    let error = |e| format!("无法读取旧版流程图：{e}");
    let files = match fs::read_dir(&dir) {
        Ok(files) => files,
        Err(e) if e.kind() == ErrorKind::NotFound && !dir.is_symlink() => return Ok(None),
        Err(e) => return Err(error(e)),
    };
    let mut live = manifest(&dir);
    let mut newest = None;
    for entry in files {
        let path = entry.map_err(error)?.path();
        let log = match path.extension().and_then(|s| s.to_str()) {
            Some("log") => true, Some("ldb" | "sst") => false, _ => continue,
        };
        let mut expected = None;
        if let Some(m) = &mut live {
            let n = path.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse::<usize>().ok()).ok_or(DAMAGE)?;
            if log {
                if n < m.log && n != m.prev { continue; }
            } else {
                expected = m.tables.remove(&n);
                if expected.is_none() { continue; }
            }
        }
        let data = read(&path, LIMIT).map_err(error)?;
        if expected.is_some_and(|n| n != data.len()) { return Err(DAMAGE.into()); }
        if log { records(&data, |b| read_batch(b, &mut newest)).map(|_| ()) }
        else { read_table(&data, &mut newest) }.ok_or(DAMAGE)?;
    }
    if live.is_some_and(|m| !m.tables.is_empty()) { return Err(DAMAGE.into()); }
    match newest.and_then(|(_, value)| value) {
        None => Ok(None),
        Some(v) => decode(&v).map(Some).ok_or_else(|| DAMAGE.into()),
    }
}

fn read(path: &Path, limit: usize) -> std::io::Result<Vec<u8>> {
    let file = fs::File::open(path)?;
    let meta = file.metadata()?;
    let mut bytes = Vec::new();
    if meta.is_file() && meta.len() <= limit as u64 {
        file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() == meta.len() as usize { return Ok(bytes); }
    }
    Err(std::io::Error::other(DAMAGE))
}

#[derive(Default)]
struct Live { tables: BTreeMap<usize, usize>, log: usize, prev: usize }

fn manifest(dir: &Path) -> Option<Live> {
    let current = read(&dir.join("CURRENT"), 128).ok()?;
    let name = std::str::from_utf8(&current).ok()?.trim_end();
    let id = name.strip_prefix("MANIFEST-")?;
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) { return None; }
    let mut m = Live::default();
    let mut edits = false;
    let complete = records(&read(&dir.join(name), LIMIT).ok()?, |mut b| {
        while !b.is_empty() {
            edits = true;
            match number(&mut b)? {
                1 => { field(&mut b)?; }
                2 => m.log = number(&mut b)?,
                3 | 4 => { number(&mut b)?; }
                5 => { number(&mut b)?; field(&mut b)?; }
                6 => { number(&mut b)?; m.tables.remove(&number(&mut b)?); }
                7 => {
                    number(&mut b)?;
                    let n = number(&mut b)?;
                    m.tables.insert(n, number(&mut b)?);
                    if m.tables.len() > 100_000 { return None; }
                    field(&mut b)?;
                    field(&mut b)?;
                }
                9 => m.prev = number(&mut b)?,
                _ => return None,
            }
        }
        Some(())
    })?;
    (complete && edits).then_some(m)
}

type Latest = Option<(u64, Option<Vec<u8>>)>;
fn offer(latest: &mut Latest, key: &[u8], seq: u64, value: Option<&[u8]>) {
    let suffix = key.strip_prefix(b"_http://mindlite.localhost\0\x01")
        .or_else(|| key.strip_prefix(b"_https://mindlite.localhost\0\x01"));
    if matches!(suffix, Some(b"mindlite.flowchart.v1" | b"mindlite-flowchart"))
        && latest.as_ref().is_none_or(|(s, v)| seq > *s || seq == *s && v.is_some()) {
        *latest = Some((seq, value.map(<[u8]>::to_vec)));
    }
}

fn number(b: &mut &[u8]) -> Option<usize> {
    let mut value = 0;
    for shift in (0..usize::BITS).step_by(7) {
        let byte = *b.split_off_first()? as usize;
        if byte & 127 > usize::MAX >> shift { return None; }
        value |= (byte & 127) << shift;
        if byte < 128 { return Some(value); }
    }
    None
}
fn field<'a>(b: &mut &'a [u8]) -> Option<&'a [u8]> {
    let len = number(b)?;
    b.split_off(..len)
}

pub(crate) fn crc(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for &byte in data {
        c ^= byte as u32;
        for _ in 0..8 { c = (c >> 1) ^ (0x82f63b78 & (c & 1).wrapping_neg()); }
    }
    (!c).rotate_right(15).wrapping_add(0xa282ead8)
}

fn records(data: &[u8], mut visit: impl FnMut(&[u8]) -> Option<()>) -> Option<bool> {
    let mut fragments = None::<Vec<u8>>;
    for mut b in data.chunks(32768) {
        let partial = b.len() < 32768;
        while b.len() >= 7 {
            let len = int(b, 4, 2)? as usize;
            if len + 7 > b.len() {
                return (partial && len <= 32768 - 7).then_some(false);
            }
            let rec = b.split_off(..7 + len)?;
            if int(rec, 0, 4)? != crc(&rec[6..]) as u64 { return None; }
            let part = &rec[7..];
            match (rec[6], &mut fragments) {
                (1, None) => visit(part)?,
                (2, None) => fragments = Some(part.to_vec()),
                (3 | 4, Some(buf)) => {
                    buf.extend_from_slice(part);
                    if rec[6] == 4 { visit(buf)?; fragments = None; }
                }
                _ => return None,
            }
        }
        if partial && !b.is_empty() { return Some(false); }
    }
    Some(fragments.is_none())
}

fn read_batch(mut b: &[u8], latest: &mut Latest) -> Option<()> {
    let first = int(b, 0, 8)?;
    let count = int(b, 8, 4)?;
    if first >= 1 << 56 || count > (1 << 56) - first { return None; }
    b = &b[12..];
    for i in 0..count {
        let kind = *b.split_off_first()?;
        let key = field(&mut b)?;
        let value = match kind { 0 => None, 1 => Some(field(&mut b)?), _ => return None };
        offer(latest, key, first + i, value);
    }
    b.is_empty().then_some(())
}
/// Chromium stores a string as UTF-16 (0) or Latin-1 (1), named by the first byte.
fn decode(value: &[u8]) -> Option<String> {
    let (kind, text) = value.split_first()?;
    match kind {
        0 if text.len() % 2 == 0 => String::from_utf16(&text.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).ok(),
        1 => Some(text.iter().map(|&b| b as char).collect()),
        _ => None,
    }
}

fn take<'a>(data: &'a [u8], at: &mut usize, len: usize) -> Option<&'a [u8]> {
    let part = data.get(*at..at.checked_add(len)?)?;
    *at += len;
    Some(part)
}
fn int(data: &[u8], at: usize, len: usize) -> Option<u64> {
    Some(data.get(at..at.checked_add(len)?)?.iter().rev().fold(0, |v, &b| v << 8 | b as u64))
}


fn block(data: &[u8], offset: usize, len: usize) -> Option<Vec<u8>> {
    let end = offset.checked_add(len)?;
    let raw = data.get(offset..end)?;
    if int(data, end + 1, 4)? != crc(&data[offset..=end]) as u64 { return None; }
    match data[end] { 0 => Some(raw.to_vec()), 1 => unsnap(raw), _ => None }
}

fn entries(block: &[u8], mut f: impl FnMut(&[u8], &[u8]) -> Option<()>) -> Option<()> {
    let n = int(block, block.len().checked_sub(4)?, 4)? as usize;
    let end = block.len().checked_sub(4 + n * 4)?;
    if n == 0 || int(block, end, 4)? != 0 { return None; }
    let mut b = &block[..end];
    let mut key = Vec::new();
    let mut restart = 0;
    while !b.is_empty() {
        let pos = end - b.len();
        let shared = number(&mut b)?;
        let own = number(&mut b)?;
        let len = number(&mut b)?;
        if restart < n && int(block, end + restart * 4, 4)? as usize == pos {
            if shared != 0 { return None; }
            restart += 1;
        }
        if shared > key.len() { return None; }
        key.truncate(shared);
        key.extend_from_slice(b.split_off(..own)?);
        f(&key, b.split_off(..len)?)?;
    }
    (restart == n || end == 0 && n == 1).then_some(())
}

fn read_table(data: &[u8], latest: &mut Latest) -> Option<()> {
    let (body, mut footer) = data.split_at(data.len().checked_sub(48)?);
    if int(footer, 40, 8)? != 0xdb4775248b80fb57 { return None; }
    footer = &footer[..40];
    let meta = number(&mut footer)?;
    let size = number(&mut footer)?;
    let index = number(&mut footer)?;
    let len = number(&mut footer)?;
    if index.checked_add(len)?.checked_add(5)? != body.len()
        || meta.checked_add(size)?.checked_add(5)? != index { return None; }
    block(body, meta, size)?;
    let mut next = 0;
    let mut budget = LIMIT * 4;
    entries(&block(body, index, len)?, |_, mut handle| {
        let offset = number(&mut handle)?;
        let size = number(&mut handle)?;
        if !handle.is_empty() || offset != next { return None; }
        let bytes = block(body.get(..meta)?, offset, size)?;
        next = offset + size + 5;
        budget = budget.checked_sub(bytes.len())?;
        entries(&bytes, |key, value| {
            let user = key.len().checked_sub(8)?;
            let tag = int(key, user, 8)?;
            let v = match tag & 255 { 0 if value.is_empty() => None, 1 => Some(value), _ => return None };
            offer(latest, &key[..user], tag >> 8, v);
            Some(())
        })
    })
}

/// Snappy decompression.
fn unsnap(data: &[u8]) -> Option<Vec<u8>> {
    let mut data = data;
    let size = number(&mut data)?;
    let mut at = 0;
    if size > 64 << 20 { return None; }
    let mut out = Vec::with_capacity(size);
    while at < data.len() {
        let tag = data[at] as usize;
        at += 1;
        let (len, back) = match tag & 3 {
            0 => {
                let mut len = tag >> 2;
                if len >= 60 { let n = len - 59; len = int(data, at, n)? as usize; at += n; }
                if len >= size - out.len() { return None; }
                out.extend_from_slice(take(data, &mut at, len + 1)?);
                continue;
            }
            1 => { let low = *data.get(at)? as usize; at += 1; ((tag >> 2 & 7) + 4, tag >> 5 << 8 | low) }
            2 => { let back = int(data, at, 2)? as usize; at += 2; ((tag >> 2) + 1, back) }
            _ => { let back = int(data, at, 4)? as usize; at += 4; ((tag >> 2) + 1, back) }
        };
        if len > size - out.len() { return None; }
        let from = out.len().checked_sub(back).filter(|_| back > 0)?;
        for i in 0..len { out.push(out[from + i]); }
    }
    (out.len() == size).then_some(out)
}


#[cfg(test)]
mod tests {
    use super::*;
    const KEY: &[u8] = b"_https://mindlite.localhost\0\x01mindlite-flowchart";

    fn record(kind: u8, data: &[u8]) -> Vec<u8> {
        let mut r = vec![0; 4];
        r.extend((data.len() as u16).to_le_bytes());
        r.push(kind);
        r.extend(data);
        let c = crc(&r[6..]);
        r[..4].copy_from_slice(&c.to_le_bytes());
        r
    }
    fn batch(seq: u64, key: &[u8], put: bool) -> Vec<u8> {
        let mut b = seq.to_le_bytes().to_vec();
        b.extend([1,0,0,0,put as u8,key.len() as u8]);
        b.extend(key);
        if put { b.extend(b"\x03\x01{}"); }
        b
    }
    fn entry(key: &[u8], value: &[u8]) -> Vec<u8> {
        let mut b = vec![0,key.len() as u8,value.len() as u8];
        b.extend(key);
        b.extend(value);
        b.extend([0,0,0,0,1,0,0,0]);
        b
    }
    fn append(t: &mut Vec<u8>, b: &[u8], kind: u8) -> [u8; 2] {
        let start = t.len();
        t.extend(b);
        t.push(kind);
        t.extend(crc(&t[start..]).to_le_bytes());
        [start as u8,b.len() as u8]
    }
    fn table(put: bool) -> Vec<u8> {
        let mut t = vec![];
        let mut key = KEY.to_vec();
        key.extend([put as u8,5,0,0,0,0,0,0]);
        let b = entry(&key, if put { b"\x01[]" } else { b"" });
        let mut packed = vec![b.len() as u8,240,b.len() as u8 - 1];
        packed.extend(b);
        let data = append(&mut t, &packed, 1);
        let meta = append(&mut t, &[0,0,0,0,1,0,0,0], 0);
        let index = append(&mut t, &entry(b"k", &data), 0);
        t.extend(meta);
        t.extend(index);
        t.extend([0;36]);
        t.extend(0xdb4775248b80fb57u64.to_le_bytes());
        t
    }

    #[test]
    fn log_integrity() {
        assert_eq!(crc(b"123456789"), 0xe3069283u32.rotate_right(15).wrapping_add(0xa282ead8));
        let b = batch(2, KEY, true);
        let log = record(1, &b);
        let mut latest = None;
        for n in 0..log.len() {
            assert!(records(&log[..n], |r| read_batch(r, &mut latest)).is_some());
            assert!(latest.is_none());
        }
        for i in (0..4).chain(6..log.len()) {
            let mut bad = log.clone();
            bad[i] ^= 1;
            assert!(records(&bad, |_| Some(())).is_none());
        }
        for k in [3,4,5] { assert!(records(&record(k,&b), |_| Some(())).is_none()); }
        let parts = [record(2,&b[..5]), record(3,&b[5..9]), record(4,&b[9..])].concat();
        records(&parts, |r| read_batch(r,&mut latest)).unwrap();
        read_batch(&batch(9,b"_http://evil.mindlite.localhost\0\x01mindlite-flowchart",true),&mut latest).unwrap();
        assert_eq!(latest, Some((2,Some(b"\x01{}".to_vec()))));
        assert!(read_batch(&batch(u64::MAX,KEY,true),&mut latest).is_none());
        assert!(decode(&[0,1]).is_none());
    }

    #[test]
    fn table_integrity() {
        let t = table(true);
        for n in 0..t.len() { assert!(read_table(&t[..n], &mut None).is_none()); }
        for i in 0..t.len()-48 {
            let mut bad = t.clone();
            bad[i] ^= 1;
            assert!(read_table(&bad, &mut None).is_none());
        }
        let mut latest = None;
        read_table(&t, &mut latest).unwrap();
        assert_eq!(latest, Some((5,Some(b"\x01[]".to_vec()))));
        read_batch(&batch(6,KEY,false),&mut latest).unwrap();
        read_table(&t,&mut latest).unwrap();
        assert_eq!(latest,Some((6,None)));
        assert!(unsnap(&[1,4,65,66]).is_none());
        assert!(unsnap(&[2,0,65,1,1]).is_none());
        assert_eq!(unsnap(&[5,0,65,1,1]).unwrap(),b"AAAAA");
    }

    #[test]
    fn live_files() {
        let root = std::env::temp_dir().join(format!("mindlite-live-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let db = root.join("EBWebView/Default/Local Storage/leveldb");
        fs::create_dir_all(&db).unwrap();
        let t = table(false);
        let mut edit = vec![2,4,9,2,7,0,3];
        edit.extend([t.len() as u8 | 128,1,0,0]);
        fs::write(db.join("CURRENT"), b"MANIFEST-000001\n").unwrap();
        fs::write(db.join("MANIFEST-000001"),record(1,&edit)).unwrap();
        fs::write(db.join("000001.log"),record(1,&batch(9,KEY,true))).unwrap();
        fs::write(db.join("000002.log"),record(1,&batch(4,KEY,true))).unwrap();
        assert!(read_flowchart(&root).is_err());
        fs::write(db.join("000003.sst"),t).unwrap();
        assert_eq!(read_flowchart(&root),Ok(None));
        fs::write(db.join("000004.log"),record(1,&batch(6,KEY,true))).unwrap();
        assert_eq!(read_flowchart(&root),Ok(Some("{}".into())));
        fs::write(db.join("000004.log"),record(1,&batch(6,KEY,false))).unwrap();
        fs::write(db.join("MANIFEST-000001"),[1]).unwrap();
        assert_eq!(read_flowchart(&root),Ok(Some("{}".into())));
        fs::remove_dir_all(root).unwrap();
    }
}
