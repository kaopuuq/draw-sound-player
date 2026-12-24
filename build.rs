use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const ICO_PATH: &str = "assets/icon.ico";

fn main() {
    println!("cargo:rerun-if-changed={ICO_PATH}");
    println!("cargo:rerun-if-changed=build.rs");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let ico_bytes = fs::read(ICO_PATH).expect("failed to read assets/icon.ico");
    let res_bytes = build_windows_res_from_ico(&ico_bytes)
        .expect("failed to build Windows .res resource from assets/icon.ico");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is not set"));
    let res_path = out_dir.join("app_icon.res");
    fs::write(&res_path, &res_bytes).expect("failed to write app_icon.res");

    match env::var("CARGO_CFG_TARGET_ENV").as_deref() {
        Ok("msvc") => {
            println!(
                "cargo:rustc-link-arg-bin=draw-sound-player={}",
                res_path.display()
            );
        }
        Ok("gnu") => {
            let obj_path = out_dir.join("app_icon.o");
            if compile_res_with_windres(&res_path, &obj_path) {
                println!(
                    "cargo:rustc-link-arg-bin=draw-sound-player={}",
                    obj_path.display()
                );
            }
        }
        _ => {}
    }
}

fn compile_res_with_windres(res_path: &Path, obj_path: &Path) -> bool {
    let candidates = ["x86_64-w64-mingw32-windres", "windres"];
    for tool in candidates {
        let status = Command::new(tool)
            .args([
                "-i",
                &res_path.to_string_lossy(),
                "-J",
                "res",
                "-O",
                "coff",
                "-o",
                &obj_path.to_string_lossy(),
            ])
            .status();
        if let Ok(s) = status
            && s.success()
        {
            return true;
        }
    }
    false
}

struct IcoEntry<'a> {
    width: u8,
    height: u8,
    color_count: u8,
    reserved: u8,
    planes: u16,
    bit_count: u16,
    data: &'a [u8],
}

fn parse_ico(ico: &[u8]) -> Result<Vec<IcoEntry<'_>>, String> {
    if ico.len() < 6 {
        return Err("ICO header too short".to_string());
    }
    let reserved = u16::from_le_bytes([ico[0], ico[1]]);
    let ico_type = u16::from_le_bytes([ico[2], ico[3]]);
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if reserved != 0 || ico_type != 1 || count == 0 {
        return Err("invalid ICO header".to_string());
    }
    let dir_end = 6 + count * 16;
    if ico.len() < dir_end {
        return Err("ICO directory truncated".to_string());
    }

    let mut entries = Vec::with_capacity(count);
    for i in 0..count {
        let base = 6 + i * 16;
        let width = ico[base];
        let height = ico[base + 1];
        let color_count = ico[base + 2];
        let reserved = ico[base + 3];
        let planes = u16::from_le_bytes([ico[base + 4], ico[base + 5]]);
        let bit_count = u16::from_le_bytes([ico[base + 6], ico[base + 7]]);
        let bytes_in_res =
            u32::from_le_bytes([ico[base + 8], ico[base + 9], ico[base + 10], ico[base + 11]])
                as usize;
        let image_offset = u32::from_le_bytes([
            ico[base + 12],
            ico[base + 13],
            ico[base + 14],
            ico[base + 15],
        ]) as usize;
        let end = image_offset
            .checked_add(bytes_in_res)
            .ok_or_else(|| "ICO entry offset overflow".to_string())?;
        if end > ico.len() {
            return Err("ICO image data out of bounds".to_string());
        }
        entries.push(IcoEntry {
            width,
            height,
            color_count,
            reserved,
            planes,
            bit_count,
            data: &ico[image_offset..end],
        });
    }
    Ok(entries)
}

fn push_res_entry(out: &mut Vec<u8>, res_type: u16, res_id: u16, memory_flags: u16, data: &[u8]) {
    let data_size = data.len() as u32;
    let header_size: u32 = 32; // 固定長（型・名前ともに 16bit ordinal の場合）

    out.extend_from_slice(&data_size.to_le_bytes());
    out.extend_from_slice(&header_size.to_le_bytes());
    // TYPE (ordinal)
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&res_type.to_le_bytes());
    // NAME (ordinal)
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&res_id.to_le_bytes());
    // DataVersion
    out.extend_from_slice(&0u32.to_le_bytes());
    // MemoryFlags
    out.extend_from_slice(&memory_flags.to_le_bytes());
    // LanguageId (0 = language neutral)
    out.extend_from_slice(&0u16.to_le_bytes());
    // Version
    out.extend_from_slice(&0u32.to_le_bytes());
    // Characteristics
    out.extend_from_slice(&0u32.to_le_bytes());

    out.extend_from_slice(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn build_windows_res_from_ico(ico: &[u8]) -> Result<Vec<u8>, String> {
    let entries = parse_ico(ico)?;
    let mut out = Vec::new();

    // 32-bit Windows .res ファイル先頭の空リソースヘッダ（32 バイト）
    push_res_entry(&mut out, 0, 0, 0, &[]);

    // RT_ICON (3) を ID 1..=N として登録
    for (idx, entry) in entries.iter().enumerate() {
        let icon_id = u16::try_from(idx + 1).map_err(|_| "too many icon entries".to_string())?;
        push_res_entry(&mut out, 3, icon_id, 0x1010, entry.data);
    }

    // RT_GROUP_ICON (14) を ID 1 として登録
    let mut group = Vec::with_capacity(6 + entries.len() * 14);
    group.extend_from_slice(&0u16.to_le_bytes()); // reserved
    group.extend_from_slice(&1u16.to_le_bytes()); // type = 1 (ICO)
    group.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    for (idx, entry) in entries.iter().enumerate() {
        let icon_id = (idx + 1) as u16;
        group.push(entry.width);
        group.push(entry.height);
        group.push(entry.color_count);
        group.push(entry.reserved);
        group.extend_from_slice(&entry.planes.to_le_bytes());
        group.extend_from_slice(&entry.bit_count.to_le_bytes());
        group.extend_from_slice(&(entry.data.len() as u32).to_le_bytes());
        group.extend_from_slice(&icon_id.to_le_bytes());
    }
    push_res_entry(&mut out, 14, 1, 0x1030, &group);

    Ok(out)
}
