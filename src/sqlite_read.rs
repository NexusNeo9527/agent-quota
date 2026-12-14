use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
};

#[derive(Clone, Debug, PartialEq)]
pub enum SqlValue {
    Null,
    Int(i64),
    Float(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl SqlValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Text(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            Self::Float(f) => Some(*f as i64),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Float(f) => Some(*f),
            Self::Int(n) => Some(*n as f64),
            _ => None,
        }
    }
}

struct DbImage<'a> {
    base: &'a [u8],
    wal_pages: HashMap<u32, &'a [u8]>,
    page_size: usize,
    usable_size: usize,
}

impl<'a> DbImage<'a> {
    fn open(base: &'a [u8], wal: Option<&'a [u8]>) -> Result<Self, String> {
        if base.len() < 100 || &base[0..16] != b"SQLite format 3\0" {
            return Err("无效的 SQLite 数据库头".into());
        }
        let raw_ps = u16::from_be_bytes([base[16], base[17]]) as usize;
        let page_size = if raw_ps == 1 { 65_536 } else { raw_ps };
        if page_size < 512 || !page_size.is_power_of_two() {
            return Err("无效的 SQLite 页大小".into());
        }
        let reserved = base[20] as usize;
        if reserved >= page_size {
            return Err("无效的 SQLite 保留字节数".into());
        }
        let usable_size = page_size - reserved;

        let wal_pages = match wal {
            Some(wal_bytes) => parse_wal_pages(wal_bytes, page_size),
            None => HashMap::new(),
        };

        Ok(Self {
            base,
            wal_pages,
            page_size,
            usable_size,
        })
    }

    fn page(&self, page_no: u32) -> Option<&'a [u8]> {
        if page_no == 0 {
            return None;
        }
        if let Some(p) = self.wal_pages.get(&page_no) {
            return Some(p);
        }
        let start = (page_no as usize).checked_sub(1)?.checked_mul(self.page_size)?;
        let end = start.checked_add(self.page_size)?;
        self.base.get(start..end)
    }

    fn collect_table_rows(&self, root_page: u32) -> Result<Vec<Vec<SqlValue>>, String> {
        let mut rows = Vec::new();
        let mut visited = HashSet::new();
        self.walk_table_btree(root_page, &mut visited, &mut rows)?;
        Ok(rows)
    }

    fn walk_table_btree(
        &self,
        page_no: u32,
        visited: &mut HashSet<u32>,
        out: &mut Vec<Vec<SqlValue>>,
    ) -> Result<(), String> {
        if !visited.insert(page_no) {
            return Err("检测到 B-tree 循环引用".into());
        }
        let Some(page) = self.page(page_no) else {
            return Err(format!("缺少 SQLite 页 {page_no}"));
        };
        let hdr = if page_no == 1 { 100 } else { 0 };
        if page.len() < hdr + 8 {
            return Err("SQLite 页过短".into());
        }
        let page_type = page[hdr];
        let cell_count = u16::from_be_bytes([page[hdr + 3], page[hdr + 4]]) as usize;

        match page_type {
            0x05 => {
                if page.len() < hdr + 12 + cell_count * 2 {
                    return Err("内部页指针数组越界".into());
                }
                for idx in 0..cell_count {
                    let ptr_off = hdr + 12 + idx * 2;
                    let cell_off = u16::from_be_bytes([page[ptr_off], page[ptr_off + 1]]) as usize;
                    if cell_off + 4 > page.len() {
                        continue;
                    }
                    let child = u32::from_be_bytes([
                        page[cell_off],
                        page[cell_off + 1],
                        page[cell_off + 2],
                        page[cell_off + 3],
                    ]);
                    self.walk_table_btree(child, visited, out)?;
                }
                let right_child = u32::from_be_bytes([
                    page[hdr + 8],
                    page[hdr + 9],
                    page[hdr + 10],
                    page[hdr + 11],
                ]);
                self.walk_table_btree(right_child, visited, out)?;
            }
            0x0d => {
                if page.len() < hdr + 8 + cell_count * 2 {
                    return Err("叶页指针数组越界".into());
                }
                for idx in 0..cell_count {
                    let ptr_off = hdr + 8 + idx * 2;
                    let cell_off = u16::from_be_bytes([page[ptr_off], page[ptr_off + 1]]) as usize;
                    if cell_off >= page.len() {
                        continue;
                    }
                    if let Some(payload) = self.read_leaf_payload(page, cell_off) {
                        if let Some(record) = decode_record(&payload) {
                            out.push(record);
                        }
                    }
                }
            }
            _ => {}
        }

        Ok(())
    }

    fn read_leaf_payload(&self, page: &[u8], cell_off: usize) -> Option<Vec<u8>> {
        let (payload_len_u64, n1) = read_varint(page.get(cell_off..)?)?;
        let (_rowid, n2) = read_varint(page.get(cell_off + n1..)?)?;
        let payload_len = usize::try_from(payload_len_u64).ok()?;
        let data_off = cell_off + n1 + n2;

        let u = self.usable_size;
        if u < 40 {
            return None;
        }
        let x = u - 35;
        let m = ((u - 12) * 32 / 255) - 23;
        let local_len = if payload_len <= x {
            payload_len
        } else {
            let k = m + ((payload_len - m) % (u - 4));
            if k <= x { k } else { m }
        };

        let local_slice = page.get(data_off..data_off + local_len)?;
        if local_len == payload_len {
            return Some(local_slice.to_vec());
        }

        let mut payload = Vec::with_capacity(payload_len);
        payload.extend_from_slice(local_slice);
        let ovf_ptr_bytes = page.get(data_off + local_len..data_off + local_len + 4)?;
        let mut next_ovf = u32::from_be_bytes([
            ovf_ptr_bytes[0],
            ovf_ptr_bytes[1],
            ovf_ptr_bytes[2],
            ovf_ptr_bytes[3],
        ]);
        let mut seen = HashSet::new();
        while next_ovf != 0 && payload.len() < payload_len {
            if !seen.insert(next_ovf) {
                return None;
            }
            let ovf_page = self.page(next_ovf)?;
            let next = u32::from_be_bytes([ovf_page[0], ovf_page[1], ovf_page[2], ovf_page[3]]);
            let chunk_cap = (u - 4).min(payload_len - payload.len());
            payload.extend_from_slice(ovf_page.get(4..4 + chunk_cap)?);
            next_ovf = next;
        }

        (payload.len() == payload_len).then_some(payload)
    }
}

pub fn read_table_rows(db_path: &Path, table_name: &str) -> Result<Vec<Vec<SqlValue>>, String> {
    let base = fs::read(db_path).map_err(|_| "无法读取 SQLite 文件".to_string())?;
    let wal_path = db_path.with_file_name(format!(
        "{}-wal",
        db_path.file_name().and_then(|n| n.to_str()).unwrap_or_default()
    ));
    let wal = fs::read(&wal_path).ok();

    let image = DbImage::open(&base, wal.as_deref())?;
    let master_rows = image.collect_table_rows(1)?;

    let root_page = master_rows
        .into_iter()
        .find_map(|row| {
            let kind = row.first()?.as_str()?;
            let name = row.get(1)?.as_str()?;
            let root = row.get(3)?.as_i64()?;
            (kind == "table" && name == table_name && root > 0).then_some(root as u32)
        })
        .ok_or_else(|| format!("未找到表 {table_name}"))?;

    image.collect_table_rows(root_page)
}

fn wal_checksum(bytes: &[u8], little_endian: bool, mut s0: u32, mut s1: u32) -> (u32, u32) {
    for chunk in bytes.chunks_exact(8) {
        let (x0, x1) = if little_endian {
            (
                u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]),
                u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]),
            )
        } else {
            (
                u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]),
                u32::from_be_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]),
            )
        };
        s0 = s0.wrapping_add(x0).wrapping_add(s1);
        s1 = s1.wrapping_add(x1).wrapping_add(s0);
    }
    (s0, s1)
}

fn parse_wal_pages(wal: &[u8], page_size: usize) -> HashMap<u32, &[u8]> {
    let mut committed = HashMap::new();
    if wal.len() < 32 {
        return committed;
    }

    let magic = u32::from_be_bytes([wal[0], wal[1], wal[2], wal[3]]);
    let little_endian = match magic {
        0x377f_0682 => true,
        0x377f_0683 => false,
        _ => return committed,
    };

    let wal_page_size = u32::from_be_bytes([wal[8], wal[9], wal[10], wal[11]]) as usize;
    if wal_page_size != page_size {
        return committed;
    }

    let salt1 = &wal[16..20];
    let salt2 = &wal[20..24];
    let hdr_cksum = (
        u32::from_be_bytes([wal[24], wal[25], wal[26], wal[27]]),
        u32::from_be_bytes([wal[28], wal[29], wal[30], wal[31]]),
    );
    let (mut s0, mut s1) = wal_checksum(&wal[0..24], little_endian, 0, 0);
    if (s0, s1) != hdr_cksum {
        return committed;
    }

    let frame_len = 24 + page_size;
    let mut pending: Vec<(u32, &[u8])> = Vec::new();
    let mut offset = 32;

    while offset + frame_len <= wal.len() {
        let frame = &wal[offset..offset + frame_len];
        if &frame[8..12] != salt1 || &frame[12..16] != salt2 {
            break;
        }
        let expected_cksum = (
            u32::from_be_bytes([frame[16], frame[17], frame[18], frame[19]]),
            u32::from_be_bytes([frame[20], frame[21], frame[22], frame[23]]),
        );
        (s0, s1) = wal_checksum(&frame[0..8], little_endian, s0, s1);
        (s0, s1) = wal_checksum(&frame[24..frame_len], little_endian, s0, s1);
        if (s0, s1) != expected_cksum {
            break;
        }

        let page_no = u32::from_be_bytes([frame[0], frame[1], frame[2], frame[3]]);
        let commit_db_size = u32::from_be_bytes([frame[4], frame[5], frame[6], frame[7]]);
        pending.push((page_no, &frame[24..frame_len]));

        if commit_db_size > 0 {
            for (pno, pbytes) in pending.drain(..) {
                committed.insert(pno, pbytes);
            }
        }

        offset += frame_len;
    }

    committed
}

pub fn read_varint(bytes: &[u8]) -> Option<(u64, usize)> {
    let mut val = 0u64;
    for (idx, &b) in bytes.iter().take(9).enumerate() {
        if idx == 8 {
            val = (val << 8) | u64::from(b);
            return Some((val, 9));
        }
        val = (val << 7) | u64::from(b & 0x7f);
        if b & 0x80 == 0 {
            return Some((val, idx + 1));
        }
    }
    None
}

pub fn decode_record(payload: &[u8]) -> Option<Vec<SqlValue>> {
    let (hdr_len_u64, mut hdr_pos) = read_varint(payload)?;
    let hdr_len = usize::try_from(hdr_len_u64).ok()?;
    if hdr_len > payload.len() {
        return None;
    }

    let mut serial_types = Vec::new();
    while hdr_pos < hdr_len {
        let (st, n) = read_varint(&payload[hdr_pos..hdr_len])?;
        serial_types.push(st);
        hdr_pos += n;
    }

    let mut val_pos = hdr_len;
    let mut row = Vec::with_capacity(serial_types.len());
    for st in serial_types {
        match st {
            0 => row.push(SqlValue::Null),
            1 => {
                let b = *payload.get(val_pos)?;
                val_pos += 1;
                row.push(SqlValue::Int(i64::from(b as i8)));
            }
            2 => {
                let s = payload.get(val_pos..val_pos + 2)?;
                val_pos += 2;
                row.push(SqlValue::Int(i64::from(i16::from_be_bytes([s[0], s[1]]))));
            }
            3 => {
                let s = payload.get(val_pos..val_pos + 3)?;
                val_pos += 3;
                let sign = if s[0] & 0x80 != 0 { 0xff } else { 0x00 };
                let n = i32::from_be_bytes([sign, s[0], s[1], s[2]]);
                row.push(SqlValue::Int(i64::from(n)));
            }
            4 => {
                let s = payload.get(val_pos..val_pos + 4)?;
                val_pos += 4;
                row.push(SqlValue::Int(i64::from(i32::from_be_bytes([
                    s[0], s[1], s[2], s[3],
                ]))));
            }
            5 => {
                let s = payload.get(val_pos..val_pos + 6)?;
                val_pos += 6;
                let sign = if s[0] & 0x80 != 0 { 0xff } else { 0x00 };
                let n = i64::from_be_bytes([sign, sign, s[0], s[1], s[2], s[3], s[4], s[5]]);
                row.push(SqlValue::Int(n));
            }
            6 => {
                let s = payload.get(val_pos..val_pos + 8)?;
                val_pos += 8;
                row.push(SqlValue::Int(i64::from_be_bytes([
                    s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
                ])));
            }
            7 => {
                let s = payload.get(val_pos..val_pos + 8)?;
                val_pos += 8;
                row.push(SqlValue::Float(f64::from_be_bytes([
                    s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
                ])));
            }
            8 => row.push(SqlValue::Int(0)),
            9 => row.push(SqlValue::Int(1)),
            10 | 11 => row.push(SqlValue::Null),
            s if s >= 12 && s % 2 == 0 => {
                let len = usize::try_from((s - 12) / 2).ok()?;
                let s = payload.get(val_pos..val_pos + len)?;
                val_pos += len;
                row.push(SqlValue::Blob(s.to_vec()));
            }
            s => {
                let len = usize::try_from((s - 13) / 2).ok()?;
                let s = payload.get(val_pos..val_pos + len)?;
                val_pos += len;
                row.push(SqlValue::Text(String::from_utf8_lossy(s).into_owned()));
            }
        }
    }

    Some(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_varint(mut v: u64) -> Vec<u8> {
        if v <= 0x7f {
            return vec![v as u8];
        }
        let mut parts = Vec::new();
        parts.push((v & 0x7f) as u8);
        v >>= 7;
        while v > 0 {
            parts.push(((v & 0x7f) as u8) | 0x80);
            v >>= 7;
        }
        parts.reverse();
        parts
    }

    fn build_record(cols: &[SqlValue]) -> Vec<u8> {
        let mut header_types = Vec::new();
        let mut body = Vec::new();
        for col in cols {
            match col {
                SqlValue::Null => header_types.extend(encode_varint(0)),
                SqlValue::Int(0) => header_types.extend(encode_varint(8)),
                SqlValue::Int(1) => header_types.extend(encode_varint(9)),
                SqlValue::Int(n) => {
                    header_types.extend(encode_varint(6));
                    body.extend_from_slice(&n.to_be_bytes());
                }
                SqlValue::Float(f) => {
                    header_types.extend(encode_varint(7));
                    body.extend_from_slice(&f.to_be_bytes());
                }
                SqlValue::Text(t) => {
                    header_types.extend(encode_varint(13 + (t.len() as u64) * 2));
                    body.extend_from_slice(t.as_bytes());
                }
                SqlValue::Blob(b) => {
                    header_types.extend(encode_varint(12 + (b.len() as u64) * 2));
                    body.extend_from_slice(b);
                }
            }
        }
        let hdr_len = 1 + header_types.len();
        let mut out = Vec::new();
        out.extend(encode_varint(hdr_len as u64));
        out.extend(header_types);
        out.extend(body);
        out
    }

    fn write_leaf_page(page: &mut [u8], hdr_off: usize, records: &[Vec<u8>]) {
        page[hdr_off] = 0x0d;
        page[hdr_off + 3..hdr_off + 5].copy_from_slice(&(records.len() as u16).to_be_bytes());
        let mut write_end = page.len();
        for (idx, rec) in records.iter().enumerate() {
            let mut cell = Vec::new();
            cell.extend(encode_varint(rec.len() as u64));
            cell.extend(encode_varint((idx + 1) as u64));
            cell.extend_from_slice(rec);
            write_end -= cell.len();
            page[write_end..write_end + cell.len()].copy_from_slice(&cell);
            let ptr_off = hdr_off + 8 + idx * 2;
            page[ptr_off..ptr_off + 2].copy_from_slice(&(write_end as u16).to_be_bytes());
        }
    }

    #[test]
    fn decodes_varints_and_records() {
        assert_eq!(read_varint(&[0x05]), Some((5, 1)));
        assert_eq!(read_varint(&[0x81, 0x00]), Some((128, 2)));

        let rec = build_record(&[
            SqlValue::Null,
            SqlValue::Int(0),
            SqlValue::Int(1),
            SqlValue::Int(-42),
            SqlValue::Float(0.13),
            SqlValue::Text("opencode-go".into()),
        ]);
        let decoded = decode_record(&rec).unwrap();
        assert_eq!(decoded[0], SqlValue::Null);
        assert_eq!(decoded[1], SqlValue::Int(0));
        assert_eq!(decoded[2], SqlValue::Int(1));
        assert_eq!(decoded[3], SqlValue::Int(-42));
        assert_eq!(decoded[4], SqlValue::Float(0.13));
        assert_eq!(decoded[5], SqlValue::Text("opencode-go".into()));
    }

    #[test]
    fn reads_synthetic_db_with_wal_override() {
        let ps = 4096usize;
        let mut db = vec![0u8; ps * 2];
        db[0..16].copy_from_slice(b"SQLite format 3\0");
        db[16..18].copy_from_slice(&(ps as u16).to_be_bytes());
        db[20] = 0;

        let master_rec = build_record(&[
            SqlValue::Text("table".into()),
            SqlValue::Text("usage_history".into()),
            SqlValue::Text("usage_history".into()),
            SqlValue::Int(2),
            SqlValue::Text("CREATE TABLE usage_history(a,b)".into()),
        ]);
        write_leaf_page(&mut db[0..ps], 100, &[master_rec]);

        let base_row = build_record(&[SqlValue::Text("old".into()), SqlValue::Float(0.5)]);
        write_leaf_page(&mut db[ps..ps * 2], 0, &[base_row]);

        let mut wal_page2 = vec![0u8; ps];
        let new_row = build_record(&[SqlValue::Text("opencode-go".into()), SqlValue::Float(0.13)]);
        write_leaf_page(&mut wal_page2, 0, &[new_row]);

        let mut wal = vec![0u8; 32 + 24 + ps];
        wal[0..4].copy_from_slice(&0x377f_0682u32.to_be_bytes());
        wal[8..12].copy_from_slice(&(ps as u32).to_be_bytes());
        wal[16..20].copy_from_slice(&0x1122_3344u32.to_be_bytes());
        wal[20..24].copy_from_slice(&0x5566_7788u32.to_be_bytes());
        let (h0, h1) = wal_checksum(&wal[0..24], true, 0, 0);
        wal[24..28].copy_from_slice(&h0.to_be_bytes());
        wal[28..32].copy_from_slice(&h1.to_be_bytes());

        let frame = &mut wal[32..];
        frame[0..4].copy_from_slice(&2u32.to_be_bytes());
        frame[4..8].copy_from_slice(&2u32.to_be_bytes());
        frame[8..12].copy_from_slice(&0x1122_3344u32.to_be_bytes());
        frame[12..16].copy_from_slice(&0x5566_7788u32.to_be_bytes());
        frame[24..].copy_from_slice(&wal_page2);
        let (s0, s1) = wal_checksum(&frame[0..8], true, h0, h1);
        let (s0, s1) = wal_checksum(&frame[24..], true, s0, s1);
        frame[16..20].copy_from_slice(&s0.to_be_bytes());
        frame[20..24].copy_from_slice(&s1.to_be_bytes());

        let image = DbImage::open(&db, Some(&wal)).unwrap();
        let master = image.collect_table_rows(1).unwrap();
        assert_eq!(master.len(), 1);
        let rows = image.collect_table_rows(2).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], SqlValue::Text("opencode-go".into()));
        assert_eq!(rows[0][1], SqlValue::Float(0.13));
    }
}
