//! Minimal deterministic ZIP (stored entries, UTF-8 names) writer.

use crate::contracts::{AppError, AppResult, ErrorKind};

const LOCAL_SIGNATURE: u32 = 0x0403_4B50;
const CENTRAL_SIGNATURE: u32 = 0x0201_4B50;
const END_SIGNATURE: u32 = 0x0605_4B50;
const UTF8_FLAG: u16 = 0x0800;
const DOS_TIME: u16 = 0;
const DOS_DATE: u16 = ((2020 - 1980) << 9) | (1 << 5) | 1;

struct Entry {
    name: String,
    data: Vec<u8>,
    crc: u32,
    local_offset: u32,
}

pub(crate) fn build_store_zip(entries: &[(String, Vec<u8>)]) -> AppResult<Vec<u8>> {
    if entries.len() > u16::MAX as usize {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "ZIP entry count exceeds 65535",
        ));
    }
    let mut output = Vec::new();
    let mut written = Vec::new();
    for (raw_name, data) in entries {
        let name = safe_zip_name(raw_name)?;
        if data.len() > u32::MAX as usize {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                format!("ZIP entry '{name}' exceeds 4 GiB"),
            ));
        }
        let name_bytes = name.as_bytes();
        if name_bytes.len() > u16::MAX as usize {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                format!("ZIP entry name too long: {name}"),
            ));
        }
        let offset = u32::try_from(output.len())
            .map_err(|_| AppError::new(ErrorKind::InvalidData, "ZIP archive exceeds 4 GiB"))?;
        let crc = crc32(data);
        write_u32(&mut output, LOCAL_SIGNATURE);
        write_u16(&mut output, 20);
        write_u16(&mut output, UTF8_FLAG);
        write_u16(&mut output, 0);
        write_u16(&mut output, DOS_TIME);
        write_u16(&mut output, DOS_DATE);
        write_u32(&mut output, crc);
        write_u32(&mut output, data.len() as u32);
        write_u32(&mut output, data.len() as u32);
        write_u16(&mut output, name_bytes.len() as u16);
        write_u16(&mut output, 0);
        output.extend_from_slice(name_bytes);
        output.extend_from_slice(data);
        written.push(Entry {
            name,
            data: data.clone(),
            crc,
            local_offset: offset,
        });
    }

    let central_offset = u32::try_from(output.len())
        .map_err(|_| AppError::new(ErrorKind::InvalidData, "ZIP archive exceeds 4 GiB"))?;
    for entry in &written {
        let name_bytes = entry.name.as_bytes();
        write_u32(&mut output, CENTRAL_SIGNATURE);
        write_u16(&mut output, 20);
        write_u16(&mut output, 20);
        write_u16(&mut output, UTF8_FLAG);
        write_u16(&mut output, 0);
        write_u16(&mut output, DOS_TIME);
        write_u16(&mut output, DOS_DATE);
        write_u32(&mut output, entry.crc);
        write_u32(&mut output, entry.data.len() as u32);
        write_u32(&mut output, entry.data.len() as u32);
        write_u16(&mut output, name_bytes.len() as u16);
        write_u16(&mut output, 0);
        write_u16(&mut output, 0);
        write_u16(&mut output, 0);
        write_u16(&mut output, 0);
        write_u32(&mut output, 0);
        write_u32(&mut output, entry.local_offset);
        output.extend_from_slice(name_bytes);
    }
    let central_size = u32::try_from(output.len())
        .map_err(|_| AppError::new(ErrorKind::InvalidData, "ZIP archive exceeds 4 GiB"))?
        - central_offset;
    write_u32(&mut output, END_SIGNATURE);
    write_u16(&mut output, 0);
    write_u16(&mut output, 0);
    write_u16(&mut output, written.len() as u16);
    write_u16(&mut output, written.len() as u16);
    write_u32(&mut output, central_size);
    write_u32(&mut output, central_offset);
    write_u16(&mut output, 0);
    Ok(output)
}

fn safe_zip_name(raw: &str) -> AppResult<String> {
    let normalized = raw.replace('\\', "/");
    let trimmed = normalized.trim_start_matches('/');
    if trimmed.is_empty()
        || trimmed
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            format!("unsafe ZIP entry path '{raw}'"),
        ));
    }
    Ok(trimmed.to_string())
}

pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn write_u16(output: &mut Vec<u8>, value: u16) {
    output.extend_from_slice(&value.to_le_bytes());
}

fn write_u32(output: &mut Vec<u8>, value: u32) {
    output.extend_from_slice(&value.to_le_bytes());
}
