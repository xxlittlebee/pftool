// Build script: generates the application icon and Windows version resource
// automatically so the repository only needs pure text source files.

#[path = "src/icon.rs"]
mod icon;

use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn write_ico(path: &PathBuf) {
    let sizes = [16usize, 24, 32, 48, 64, 128, 256];
    let images: Vec<Vec<u8>> = sizes
        .iter()
        .map(|&s| icon::dib_bytes(s, &icon::render_rgba(s)))
        .collect();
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

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/icon.rs");

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let ico_path = out_dir.join("app.ico");
    write_ico(&ico_path);

    // windres prefers forward slashes inside quoted rc strings (handles spaces cleanly).
    let ico_rc = ico_path.to_string_lossy().replace('\\', "/");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
    let pkg_ver = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "1.5.0".to_string());
    let parts: Vec<u32> = pkg_ver.split('.').filter_map(|s| s.parse().ok()).collect();
    let (ma, mi, pa) = (parts.first().copied().unwrap_or(1), parts.get(1).copied().unwrap_or(0), parts.get(2).copied().unwrap_or(0));
    let ver_csv = format!("{},{},{},0", ma, mi, pa);
    let ver4 = format!("{}.{}.{}.0", ma, mi, pa);
    let orig_name = format!("pftool-{}.exe", pkg_ver);
    let rc_text = format!(
        r#"1 ICON "{ico_rc}"
1 VERSIONINFO
FILEVERSION {ver_csv}
PRODUCTVERSION {ver_csv}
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
            VALUE "OriginalFilename", "{orig_name}"
            VALUE "Comments", "English Name: Personal Folder Transfer Tool"
            VALUE "FileVersion", "{ver4}"
            VALUE "ProductVersion", "{ver4}"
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

    // Preferred: GNU windres. Our generated .rc contains no #include/#define macros, so the
    // preprocessor only needs to pass the file text through. Use native findstr.exe (/v outputs
    // all lines of a never-matching pattern) instead of a .cmd wrapper (windres spawns .cmd via
    // CreateProcess which cannot execute batch files directly), and point TMP/TEMP to a scratch
    // folder inside OUT_DIR so security software doesn't block temp writes in user TEMP dirs.
    let obj = out_dir.join("app_icon.o");
    let wtmp = out_dir.join("wtmp");
    let _ = fs::create_dir_all(&wtmp);
    let findstr = std::env::var("SystemRoot")
        .map(|sr| format!("{}/System32/findstr.exe", sr.trim_end_matches('\\').replace('\\', "/")))
        .unwrap_or_else(|_| "C:/Windows/System32/findstr.exe".to_string());
    let windres = Command::new("windres")
        .current_dir(&out_dir)
        .env("TMP", &wtmp)
        .env("TEMP", &wtmp)
        .arg("-c").arg("65001")
        .arg("-i").arg("app.rc")
        .arg("-o").arg(&obj)
        .args(["-O", "coff", "--use-temp-file"])
        .arg(format!("--preprocessor={}", findstr))
        .arg("--preprocessor-arg=/v")
        .arg("--preprocessor-arg=/c:PFT_NEVER_MATCH_9Z8X")
        .status();
    let _ = fs::remove_dir_all(&wtmp);
    if let Ok(st) = windres {
        if st.success() {
            println!("cargo:rustc-link-arg={}", obj.display());
            return;
        }
        eprintln!("windres exited unsuccessfully: {}", st);
    } else if let Err(e) = windres {
        eprintln!("failed to spawn windres: {}", e);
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
