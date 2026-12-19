// Windows only treats us as a modern app (Windows 10+, comctl32 v6, per-monitor DPI v2) with a manifest.
// Without one, the shell hands back a generic icon for packaged apps (Outlook, Terminal, Settings...).
//
// On both x86_64-pc-windows-msvc (+crt-static / cargo-xwin / native MSVC) and x86_64-pc-windows-gnu,
// we emit a deterministic COFF `.rsrc` object carrying both RT_VERSION (VS_VERSION_INFO) and
// RT_MANIFEST (PerMonitorV2) without requiring rc.exe or windres. This preserves full binary
// identity (reducing antivirus false positives such as issue #8) across both toolchains.
use embed_manifest::manifest::DpiAwareness;
use embed_manifest::{embed_manifest, new_manifest};
use std::{env, fs, path::PathBuf};

const PRODUCT: &str = "MacDock for WinRust";
const DESCRIPTION: &str = "MacDock Liquid Glass dock and macOS-style menu bar (WinRust topbar.exe)";
const COMPANY: &str = "Jayson Christopher Lim / WinRust";
const COPYRIGHT: &str = "Copyright (c) 2026 Jayson Christopher Lim (MIT); selective portions Copyright (c) 2026 Rover1218 (MIT); WinRust integration Copyright (c) 2026 Lemxy.";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let manifest = new_manifest("WinRust.MacDock").dpi_awareness(DpiAwareness::PerMonitorV2);
    let target = env::var("TARGET").unwrap_or_default();
    if target.starts_with("x86_64-pc-windows-msvc") || target.starts_with("x86_64-pc-windows-gnu") {
        let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.8.0".to_string());
        let obj = rsrc_object(&version_info(&version), manifest.to_string().as_bytes());
        let ext = if target.contains("msvc") { "obj" } else { "o" };
        let path = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join(format!("macdock-rsrc.{ext}"));
        fs::write(&path, obj).expect("unable to write resource object");
        println!("cargo:rustc-link-arg-bins={}", path.display());
        return;
    }
    // Non-x86_64 Windows targets (e.g. aarch64-pc-windows-msvc): delegate manifest embedding.
    embed_manifest(manifest).expect("unable to embed manifest");
}

fn utf16z(s: &str) -> Vec<u8> {
    s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

fn pad4(b: &mut Vec<u8>) {
    let aligned = (b.len() + 3) & !3;
    b.resize(aligned, 0);
}

/// One node of the VERSIONINFO tree: wLength, wValueLength, wType, key, padding, value, padding, children.
fn node(key: &str, value: &[u8], value_len: u16, text: bool, children: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0, 0];
    b.extend(value_len.to_le_bytes());
    b.extend((text as u16).to_le_bytes());
    b.extend(utf16z(key));
    pad4(&mut b);
    b.extend(value);
    for c in children {
        pad4(&mut b);
        b.extend(c);
    }
    let len = b.len() as u16;
    b[0..2].copy_from_slice(&len.to_le_bytes());
    b
}

fn string(key: &str, val: &str) -> Vec<u8> {
    let v = utf16z(val);
    node(key, &v, (v.len() / 2) as u16, true, &[])
}

fn version_info(version: &str) -> Vec<u8> {
    let mut parts = version.split(['.', '-', '+']).map(|p| p.parse::<u16>().unwrap_or(0));
    let (ma, mi, pa) = (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    );
    let ms = ((ma as u32) << 16) | mi as u32;
    let ls = (pa as u32) << 16;
    let fixed: Vec<u8> = [
        0xFEEF04BD,
        0x0001_0000,
        ms,
        ls,
        ms,
        ls,
        0x3F,
        0,
        0x0004_0004, // VOS_NT_WINDOWS32
        1,           // VFT_APP
        0,
        0,
        0,
    ]
    .iter()
    .flat_map(|d: &u32| d.to_le_bytes())
    .collect();
    let v4 = format!("{ma}.{mi}.{pa}.0");
    let table = node(
        "040904B0",
        &[],
        0,
        true,
        &[
            string("CompanyName", COMPANY),
            string("FileDescription", DESCRIPTION),
            string("FileVersion", &v4),
            string("InternalName", "topbar"),
            string("LegalCopyright", COPYRIGHT),
            string("OriginalFilename", "topbar.exe"),
            string("ProductName", PRODUCT),
            string("ProductVersion", version),
            string(
                "Comments",
                "Upstream MacDock @ d8faa702e286294121ca916303bbdfcce9756c68; PixelPerch @ c73b9271dc6e2d974fab979589a619cfcec0ab83 (MIT)",
            ),
        ],
    );
    let strings = node("StringFileInfo", &[], 0, true, &[table]);
    let translation = node("Translation", &[0x09, 0x04, 0xB0, 0x04], 4, false, &[]);
    let vars = node("VarFileInfo", &[], 0, true, &[translation]);
    node("VS_VERSION_INFO", &fixed, fixed.len() as u16, false, &[strings, vars])
}

/// A COFF object with one .rsrc section holding RT_VERSION 1 and RT_MANIFEST 1 (language 1033), the same
/// layout cvtres/windres writes. Each data entry's address is section-relative and gets an ADDR32NB relocation.
fn rsrc_object(version: &[u8], manifest: &[u8]) -> Vec<u8> {
    fn table(n: u16) -> Vec<u8> {
        let mut t = vec![0; 16];
        t[14..16].copy_from_slice(&n.to_le_bytes());
        t
    }
    fn entry(id: u32, offset: u32, dir: bool) -> Vec<u8> {
        let mut e = id.to_le_bytes().to_vec();
        e.extend((offset | if dir { 0x8000_0000 } else { 0 }).to_le_bytes());
        e
    }
    // Directory layout (all sizes fixed): root 0..32, type dirs (name ids) 32..80, name dirs (languages)
    // 80..128, data entries 128..160, then the data.
    let mut s = Vec::new();
    s.extend(table(2));
    s.extend(entry(16, 32, true)); // RT_VERSION (ids ascending)
    s.extend(entry(24, 56, true)); // RT_MANIFEST
    s.extend(table(1));
    s.extend(entry(1, 80, true));
    s.extend(table(1));
    s.extend(entry(1, 104, true));
    s.extend(table(1));
    s.extend(entry(1033, 128, false));
    s.extend(table(1));
    s.extend(entry(1033, 144, false));
    let ver_at = 160u32;
    let man_at = (ver_at + version.len() as u32 + 7) & !7;
    for (at, len) in [(ver_at, version.len()), (man_at, manifest.len())] {
        s.extend(at.to_le_bytes());
        s.extend((len as u32).to_le_bytes());
        s.extend([0; 8]);
    }
    assert_eq!(s.len(), 160);
    s.extend(version);
    s.resize(man_at as usize, 0);
    s.extend(manifest);
    let aligned = (s.len() + 7) & !7;
    s.resize(aligned, 0);

    let relocs: [u32; 2] = [128, 144];
    let raw_at = 20 + 40;
    let reloc_at = raw_at + s.len();
    let sym_at = reloc_at + relocs.len() * 10;
    let mut o = Vec::new();
    o.extend(0x8664u16.to_le_bytes()); // IMAGE_FILE_MACHINE_AMD64
    o.extend(1u16.to_le_bytes()); // one section (.rsrc)
    o.extend(0u32.to_le_bytes()); // timestamp 0: reproducible builds
    o.extend((sym_at as u32).to_le_bytes());
    o.extend(2u32.to_le_bytes()); // section symbol + its aux record
    o.extend([0; 4]);
    o.extend(b".rsrc\0\0\0");
    o.extend([0; 8]);
    o.extend((s.len() as u32).to_le_bytes());
    o.extend((raw_at as u32).to_le_bytes());
    o.extend((reloc_at as u32).to_le_bytes());
    o.extend([0; 4]);
    o.extend((relocs.len() as u16).to_le_bytes());
    o.extend([0; 2]);
    o.extend([0x40, 0x00, 0x30, 0x40]); // IMAGE_SCN_CNT_INITIALIZED_DATA | ALIGN_4BYTES | MEM_READ
    o.extend(&s);
    for r in relocs {
        o.extend(r.to_le_bytes());
        o.extend(0u32.to_le_bytes()); // symbol 0: the section
        o.extend(3u16.to_le_bytes()); // IMAGE_REL_AMD64_ADDR32NB
    }
    o.extend(b".rsrc\0\0\0");
    o.extend([0; 4]);
    o.extend(1u16.to_le_bytes());
    o.extend([0, 0, 3, 1]); // IMAGE_SYM_CLASS_STATIC, one aux record
    o.extend((s.len() as u32).to_le_bytes());
    o.extend((relocs.len() as u16).to_le_bytes());
    o.extend([0; 12]);
    o.extend([4, 0, 0, 0]); // empty string table
    o
}
