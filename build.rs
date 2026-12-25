// Build script: generates the application icon and Windows version resource
// automatically so the repository only needs pure text source files.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn sd_rbox(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hx - r);
    let qy = (py - cy).abs() - (hy - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    ox.hypot(oy) + qx.max(qy).min(0.0) - r
}

fn render_rgba(size: usize) -> Vec<u8> {
    let mut out = vec![0u8; size * size * 4];
    let scale = 64.0 / size as f32;
    for y in 0..size {
        for x in 0..size {
            let mut acc = [0.0f64; 4];
            // 4x4 sub-pixel supersampling for smooth, artifact-free edges.
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = (x as f32 + (sx as f32 + 0.5) * 0.25) * scale;
                    let py = (y as f32 + (sy as f32 + 0.5) * 0.25) * scale;
                    let d_bg = sd_rbox(px, py, 32.0, 32.0, 26.0, 26.0, 12.5);
                    let a_bg = (0.5 - d_bg).clamp(0.0, 1.0) as f64;
                    let d_tab = sd_rbox(px, py, 21.5, 21.5, 8.5, 3.2, 1.6);
                    let d_body = sd_rbox(px, py, 32.0, 35.5, 20.0, 12.0, 3.2);
                    let a_fg = (0.5 - d_tab.min(d_body)).clamp(0.0, 1.0) as f64;
                    let t = ((py - 6.0) / 52.0).clamp(0.0, 1.0) as f64;
                    let br = 59.0 + (37.0 - 59.0) * t;
                    let bgc = 130.0 + (99.0 - 130.0) * t;
                    let bb = 246.0 + (235.0 - 246.0) * t;
                    let oa = a_fg + a_bg * (1.0 - a_fg);
                    if oa > 0.0 {
                        acc[0] += 255.0 * a_fg + br * a_bg * (1.0 - a_fg);
                        acc[1] += 255.0 * a_fg + bgc * a_bg * (1.0 - a_fg);
                        acc[2] += 255.0 * a_fg + bb * a_bg * (1.0 - a_fg);
                        acc[3] += oa;
                    }
                }
            }
            let a = (acc[3] / 16.0).clamp(0.0, 1.0);
            let idx = (y * size + x) * 4;
            if a > 0.00001 {
                out[idx] = (acc[0] / 16.0 / a).round().clamp(0.0, 255.0) as u8;
                out[idx + 1] = (acc[1] / 16.0 / a).round().clamp(0.0, 255.0) as u8;
                out[idx + 2] = (acc[2] / 16.0 / a).round().clamp(0.0, 255.0) as u8;
            }
            out[idx + 3] = (a * 255.0).round() as u8;
        }
    }
    out
}

fn dib_bytes(size: usize, rgba: &[u8]) -> Vec<u8> {
    let mask_stride = ((size + 31) / 32) * 4;
    let img_size = size * size * 4;
    let mut v = Vec::with_capacity(40 + img_size + mask_stride * size);
    let push_u32 = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_le_bytes());
    push_u32(&mut v, 40);
    push_u32(&mut v, size as u32);
    push_u32(&mut v, (size * 2) as u32);
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&32u16.to_le_bytes());
    push_u32(&mut v, 0);
    push_u32(&mut v, img_size as u32);
    push_u32(&mut v, 0);
    push_u32(&mut v, 0);
    push_u32(&mut v, 0);
    push_u32(&mut v, 0);
    for y in (0..size).rev() {
        for x in 0..size {
            let i = (y * size + x) * 4;
            v.push(rgba[i + 2]);
            v.push(rgba[i + 1]);
            v.push(rgba[i]);
            v.push(rgba[i + 3]);
        }
    }
    v.resize(40 + img_size + mask_stride * size, 0u8);
    v
}

fn write_ico(path: &PathBuf) {
    let sizes = [16usize, 24, 32, 48, 64, 128, 256];
    let images: Vec<Vec<u8>> = sizes.iter().map(|&s| dib_bytes(s, &render_rgba(s))).collect();
    let mut ico = Vec::new();
    ico.extend_from_slice(&0u16.to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len();
    for (i, &s) in sizes.iter().enumerate() {
        ico.push(if s >= 256 { 0 } else { s as u8 });
        ico.push(if s >= 256 { 0 } else { s as u8 });
        ico.push(0);
        ico.push(0);
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&32u16.to_le_bytes());
        ico.extend_from_slice(&(images[i].len() as u32).to_le_bytes());
        ico.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += images[i].len();
    }
    for img in images {
        ico.extend_from_slice(&img);
    }
    fs::write(path, ico).expect("write generated icon");
}

#[cfg(target_os = "windows")]
fn short_path_no_space(path: &std::path::Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetShortPathNameW(lpszlongpath: *const u16, lpszshortpath: *mut u16, cchbuffer: u32) -> u32;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut buf = [0u16; 1024];
    let n = unsafe { GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
    if n == 0 || n as usize >= buf.len() {
        return None;
    }
    let s = String::from_utf16_lossy(&buf[..n as usize]);
    if s.contains(' ') { None } else { Some(s.replace('\\', "/")) }
}

#[cfg(not(target_os = "windows"))]
fn short_path_no_space(_path: &std::path::Path) -> Option<String> {
    None
}

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=build.rs");

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let ico_path = out_dir.join("app.ico");
    write_ico(&ico_path);

    // windres prefers forward slashes inside quoted rc strings (handles spaces cleanly).
    let ico_rc = ico_path.to_string_lossy().replace('\\', "/");
    let rc_text = format!(
        r#"1 ICON "{ico_rc}"
1 VERSIONINFO
FILEVERSION 1,0,0,0
PRODUCTVERSION 1,0,0,0
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "080404b0"
        BEGIN
            VALUE "FileDescription", "个人文件夹转移工具"
            VALUE "ProductName", "个人文件夹转移工具"
            VALUE "InternalName", "PftTool"
            VALUE "OriginalFilename", "个人文件夹转移工具-1.0.0.exe"
            VALUE "Comments", "English Name: Personal Folder Transfer Tool"
            VALUE "FileVersion", "1.0.0.0"
            VALUE "ProductVersion", "1.0.0"
            VALUE "CompanyName", "iceshell"
            VALUE "LegalCopyright", "Copyright (C) 2026 iceshell"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0804, 1200
    END
END
"#
    );
    let rc_path = out_dir.join("app.rc");
    fs::write(&rc_path, rc_text).expect("write app.rc");

    // Preferred: GNU windres. Since windres builds its preprocessor popen command
    // without quoting paths, run it with OUT_DIR as cwd, pass a bare "app.rc" filename,
    // and supply a tiny pass-through .cmd preprocessor via a space-free (8.3) path.
    let obj = out_dir.join("app_icon.o");
    let mut pp_path = out_dir.join("pp.cmd");
    fs::write(&pp_path, b"@echo off\r\nfor %%F in (%*) do set \"LAST=%%F\"\r\ntype \"%LAST%\"\r\n")
        .expect("write pp.cmd");
    let short_pp = short_path_no_space(&pp_path);
    let pp_arg = match short_pp {
        Some(p) => p,
        None => {
            // Fallback location without spaces in path.
            let tmp_pp = std::env::temp_dir().join(format!("pft_pp_{}.cmd", std::process::id()));
            if !tmp_pp.to_string_lossy().contains(' ') {
                fs::copy(&pp_path, &tmp_pp).expect("copy pp.cmd to temp");
                pp_path = tmp_pp;
                pp_path.to_string_lossy().replace('\\', "/")
            } else {
                pp_path.to_string_lossy().replace('\\', "/")
            }
        }
    };
    let windres = Command::new("windres")
        .current_dir(&out_dir)
        .arg("-c").arg("65001")
        .arg("-i").arg("app.rc")
        .arg("-o").arg(&obj)
        .args(["-O", "coff", "--use-temp-file"])
        .arg(format!("--preprocessor={}", pp_arg))
        .status();
    if let Ok(st) = windres {
        if st.success() {
            println!("cargo:rustc-link-arg={}", obj.display());
            return;
        }
    }

    // Fallback: Windows SDK rc.exe (produces .res linked by MSVC link.exe).
    let res = out_dir.join("app.res");
    let rc_status = Command::new("rc.exe")
        .arg("/nologo")
        .arg(format!("/fo{}", res.display()))
        .arg(&rc_path)
        .status();
    match rc_status {
        Ok(st) if st.success() => {
            println!("cargo:rustc-link-arg={}", res.display());
        }
        _ => panic!(
            "Failed to compile Windows resources: install binutils 'windres' or Windows SDK 'rc.exe'."
        ),
    }
}
