//! Small read-only ZIP + raw DEFLATE reader used for Paradox save metadata.
//!
//! Only the metadata entry is materialized; gamestate payloads are never read
//! into memory. Stored and DEFLATE-compressed entries are supported.

use flate2::read::DeflateDecoder;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const EOCD_SIG: u32 = 0x0605_4b50;
const CENTRAL_SIG: u32 = 0x0201_4b50;
const LOCAL_SIG: u32 = 0x0403_4b50;
const MAX_ENTRIES: usize = 4096;
const MAX_CENTRAL_BYTES: u64 = 8 * 1024 * 1024;
const MAX_COMPRESSED_META_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Clone, Debug)]
struct ZipEntry {
    name: String,
    method: u16,
    crc32: u32,
    compressed_size: u64,
    uncompressed_size: u64,
    local_header_offset: u64,
}

fn u16_at(bytes: &[u8], offset: usize) -> Result<u16, String> {
    let slice = bytes
        .get(offset..offset + 2)
        .ok_or_else(|| "ZIP 数据被截断".to_string())?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn u32_at(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| "ZIP 数据被截断".to_string())?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_exact_at(file: &mut File, offset: u64, length: usize) -> Result<Vec<u8>, String> {
    if length > MAX_CENTRAL_BYTES as usize {
        return Err("ZIP 中央目录过大".to_string());
    }
    let mut data = vec![0u8; length];
    file.seek(SeekFrom::Start(offset))
        .map_err(|error| format!("ZIP 定位失败: {error}"))?;
    file.read_exact(&mut data)
        .map_err(|error| format!("ZIP 读取失败: {error}"))?;
    Ok(data)
}

fn zip64_extra_value(extra: &[u8], wanted_tag: u16) -> Option<u64> {
    let mut cursor = 0usize;
    while cursor + 4 <= extra.len() {
        let tag = u16::from_le_bytes([extra[cursor], extra[cursor + 1]]);
        let length = u16::from_le_bytes([extra[cursor + 2], extra[cursor + 3]]) as usize;
        cursor += 4;
        let value = extra.get(cursor..cursor + length)?;
        if tag == wanted_tag && value.len() >= 8 {
            return Some(u64::from_le_bytes([
                value[0], value[1], value[2], value[3], value[4], value[5], value[6], value[7],
            ]));
        }
        cursor += length;
    }
    None
}

fn read_entries(
    file: &mut File,
    archive_start: u64,
    file_length: u64,
) -> Result<Vec<ZipEntry>, String> {
    if archive_start >= file_length {
        return Err("ZIP 起始偏移超出文件".to_string());
    }
    let available = file_length - archive_start;
    let tail_len = available.min(65_557) as usize;
    let tail_offset = file_length - tail_len as u64;
    let tail = read_exact_at(file, tail_offset, tail_len)?;

    let mut eocd_pos = None;
    if tail_len >= 22 {
        for pos in (0..=tail_len - 22).rev() {
            if u32_at(&tail, pos).ok() != Some(EOCD_SIG) {
                continue;
            }
            let Some(comment_len) = u16_at(&tail, pos + 20).ok() else {
                continue;
            };
            if pos + 22 + comment_len as usize == tail_len {
                eocd_pos = Some(pos);
                break;
            }
        }
    }
    let eocd_pos = eocd_pos.ok_or_else(|| "未找到 ZIP 结束目录".to_string())?;
    let eocd = &tail[eocd_pos..];
    let disk_number = u16_at(eocd, 4)?;
    let central_disk = u16_at(eocd, 6)?;
    let entries_on_disk = u16_at(eocd, 8)? as usize;
    let total_entries = u16_at(eocd, 10)? as usize;
    let central_size = u32_at(eocd, 12)? as u64;
    let central_offset = u32_at(eocd, 16)? as u64;
    if disk_number != 0 || central_disk != 0 || entries_on_disk != total_entries {
        return Err("不支持分卷 ZIP".to_string());
    }
    if total_entries > MAX_ENTRIES {
        return Err("ZIP 条目数量超过上限".to_string());
    }
    if total_entries == 0xFFFF
        || central_size == u32::MAX as u64
        || central_offset == u32::MAX as u64
    {
        return Err("暂不支持 ZIP64 存档".to_string());
    }
    if central_size > MAX_CENTRAL_BYTES {
        return Err("ZIP 中央目录过大".to_string());
    }
    let central_abs = archive_start
        .checked_add(central_offset)
        .ok_or_else(|| "ZIP 中央目录偏移溢出".to_string())?;
    if central_abs + central_size > file_length {
        return Err("ZIP 中央目录超出文件".to_string());
    }
    let central = read_exact_at(file, central_abs, central_size as usize)?;
    let mut entries = Vec::with_capacity(total_entries);
    let mut cursor = 0usize;
    for _ in 0..total_entries {
        if cursor + 46 > central.len() {
            return Err("ZIP 中央目录项被截断".to_string());
        }
        if u32_at(&central, cursor)? != CENTRAL_SIG {
            return Err("ZIP 中央目录签名无效".to_string());
        }
        let flags = u16_at(&central, cursor + 8)?;
        let method = u16_at(&central, cursor + 10)?;
        let crc32 = u32_at(&central, cursor + 16)?;
        let compressed_size = u32_at(&central, cursor + 20)? as u64;
        let uncompressed_size = u32_at(&central, cursor + 24)? as u64;
        let name_len = u16_at(&central, cursor + 28)? as usize;
        let extra_len = u16_at(&central, cursor + 30)? as usize;
        let comment_len = u16_at(&central, cursor + 32)? as usize;
        let local_header_offset = u32_at(&central, cursor + 42)? as u64;
        let name_start = cursor + 46;
        let extra_start = name_start + name_len;
        let comment_start = extra_start + extra_len;
        let next = comment_start + comment_len;
        if next > central.len() {
            return Err("ZIP 中央目录项长度无效".to_string());
        }
        if flags & 0x0001 != 0 {
            return Err("不支持加密 ZIP 条目".to_string());
        }
        let name_bytes = &central[name_start..extra_start];
        let name = String::from_utf8_lossy(name_bytes)
            .trim_start_matches('\u{feff}')
            .replace('\\', "/");
        let extra = &central[extra_start..comment_start];
        let mut compressed_size = compressed_size;
        let mut uncompressed_size = uncompressed_size;
        let mut local_header_offset = local_header_offset;
        if compressed_size == u32::MAX as u64
            || uncompressed_size == u32::MAX as u64
            || local_header_offset == u32::MAX as u64
        {
            let mut zip64 = extra;
            if compressed_size == u32::MAX as u64 {
                compressed_size = zip64_extra_value(zip64, 0x0001)
                    .ok_or_else(|| "ZIP64 extra 缺少压缩大小".to_string())?;
                if let Some(rest) = zip64.get(8..) {
                    zip64 = rest;
                }
            }
            if uncompressed_size == u32::MAX as u64 {
                uncompressed_size = zip64_extra_value(zip64, 0x0001)
                    .or_else(|| zip64_extra_value(extra, 0x0001))
                    .ok_or_else(|| "ZIP64 extra 缺少原始大小".to_string())?;
            }
            if local_header_offset == u32::MAX as u64 {
                local_header_offset =
                    zip64_extra_value(extra, 0x0001).unwrap_or(local_header_offset);
            }
        }
        entries.push(ZipEntry {
            name,
            method,
            crc32,
            compressed_size,
            uncompressed_size,
            local_header_offset,
        });
        cursor = next;
    }
    Ok(entries)
}

fn open_entries(path: &Path, archive_start: u64) -> Result<(File, Vec<ZipEntry>), String> {
    let mut file = File::open(path).map_err(|error| format!("打开 ZIP 失败: {error}"))?;
    let file_length = file
        .metadata()
        .map_err(|error| format!("读取 ZIP 元数据失败: {error}"))?
        .len();
    let entries = read_entries(&mut file, archive_start, file_length)?;
    Ok((file, entries))
}

/// Read one matching ZIP entry without touching any other entry payload.
pub(crate) fn read_zip_entry<F>(
    path: &Path,
    archive_start: u64,
    predicate: F,
    max_output: usize,
) -> Result<Option<Vec<u8>>, String>
where
    F: Fn(&str) -> bool,
{
    let (mut file, entries) = open_entries(path, archive_start)?;
    let Some(entry) = entries.iter().find(|entry| predicate(&entry.name)) else {
        return Ok(None);
    };
    if entry.uncompressed_size > max_output as u64 {
        return Err(format!(
            "ZIP 元数据条目 {} 超过 {} 字节上限",
            entry.name, max_output
        ));
    }
    if entry.compressed_size > MAX_COMPRESSED_META_BYTES {
        return Err(format!("ZIP 元数据条目 {} 压缩后过大", entry.name));
    }
    let local_abs = archive_start
        .checked_add(entry.local_header_offset)
        .ok_or_else(|| "ZIP 本地头偏移溢出".to_string())?;
    let header = read_exact_at(&mut file, local_abs, 30)?;
    if u32_at(&header, 0)? != LOCAL_SIG {
        return Err("ZIP 本地文件头签名无效".to_string());
    }
    let name_len = u16_at(&header, 26)? as u64;
    let extra_len = u16_at(&header, 28)? as u64;
    let data_offset = local_abs
        .checked_add(30 + name_len + extra_len)
        .ok_or_else(|| "ZIP 数据偏移溢出".to_string())?;
    let compressed = read_exact_at(&mut file, data_offset, entry.compressed_size as usize)?;
    let output = match entry.method {
        0 => {
            if compressed.len() as u64 != entry.uncompressed_size {
                return Err("ZIP 存储条目大小不一致".to_string());
            }
            compressed
        }
        8 => {
            let mut decoder = DeflateDecoder::new(compressed.as_slice());
            let mut output = Vec::new();
            decoder
                .by_ref()
                .take(max_output as u64 + 1)
                .read_to_end(&mut output)
                .map_err(|error| format!("DEFLATE 解压失败: {error}"))?;
            if output.len() > max_output {
                return Err("DEFLATE 解压结果超过上限".to_string());
            }
            output
        }
        other => return Err(format!("不支持的 ZIP 压缩方法 {other}")),
    };
    if output.len() as u64 != entry.uncompressed_size {
        return Err("ZIP 条目解压大小不一致".to_string());
    }
    if crc32(&output) != entry.crc32 {
        return Err("ZIP 条目 CRC 校验失败".to_string());
    }
    Ok(Some(output))
}

pub(crate) fn list_zip_entry_names(path: &Path, archive_start: u64) -> Result<Vec<String>, String> {
    let (_file, entries) = open_entries(path, archive_start)?;
    Ok(entries.into_iter().map(|entry| entry.name).collect())
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}
