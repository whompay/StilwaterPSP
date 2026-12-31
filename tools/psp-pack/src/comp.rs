// SPDX-License-Identifier: Apache-2.0
//! s17 comp17: `comp.pak` = data of the retail MISSION COMPLETED / UNLOCKED screens (src/comp.rs).
//! The art of the screens themselves (hud_sheet_09/10/15 cells, giant gold / silver fonts, px_thin)
//! is already in hud.pak; this pak only adds
//! * the unlock pictures (`lock-<name>.peg_xbox2`, 256x256 retail -> 128x128 CLUT8), each stored as
//!   its own one-texture SWH1 blob so the PSP reads ONE picture per screen and frees it after,
//! * the strings (US_Strings.txt): MISSION_SUCCESS_SUB_TEXT, SUCCESS_CASH_TEXT, SUCCESS_RESPECT_TEXT,
//!   UNLOCKABLE_TITLE_CAPS, HUD_CONTINUE_TEXT, every MSN_*_DISPLAY_NAME and the UNL_* of the table,
//! * the unlockables table (desktop comp110_unlockables.rs = retail unlockables.xtbl, VERIFIED s110).
//!
//! Layout (little endian): "SWC1", u32 version 1, u32 pictures, u32 pic_table_off, u32 text_off,
//! u32 text_len, 8 B pad; picture record (48 B): name[32], u32 off, u32 len, 8 B pad (blob = SWH1
//! pak, 1 texture, 0 fonts, same layout as hud.pak). Text (UTF-8, '\n' lines, '\t' fields):
//! `s <KEY> <value>` and `u <name> <display> <desc> <picture>`.

use crate::texture;
use sr_formats::vpp::PackSet;
use std::collections::HashMap;

include!("comp110_unlockables_s19.rs"); // s19 fix: local snapshot (desktop file now needs map55/log)

const KEYS: [&str; 5] = ["MISSION_SUCCESS_SUB_TEXT", "SUCCESS_CASH_TEXT", "SUCCESS_RESPECT_TEXT", "UNLOCKABLE_TITLE_CAPS", "HUD_CONTINUE_TEXT"];

fn strings(bytes: &[u8]) -> Vec<(String, String)> {
    let text = if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let u: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&u)
    } else {
        bytes.iter().map(|&b| b as char).collect()
    };
    let mut v = Vec::new();
    for line in text.lines() {
        if let Some((k, val)) = line.split_once('=') {
            let k = k.trim();
            if !k.is_empty() {
                v.push((k.to_ascii_uppercase(), val.trim_end_matches('\r').trim().replace(['\t', '\n'], " ")));
            }
        }
    }
    v
}

/// One-texture SWH1 blob (hud.rs layout, no fonts, no POIs).
fn swh1(name: &str, t: &texture::UiTexture, lw: usize, lh: usize) -> Vec<u8> {
    let mut b: Vec<u8> = Vec::new();
    let p32 = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
    let align = |b: &mut Vec<u8>| {
        while b.len() % 16 != 0 {
            b.push(0);
        }
    };
    b.extend_from_slice(b"SWH1");
    for _ in 0..7 {
        p32(&mut b, 0);
    }
    align(&mut b);
    let clut = b.len() as u32;
    for c in &t.clut {
        p32(&mut b, *c);
    }
    align(&mut b);
    let data = b.len() as u32;
    b.extend_from_slice(&t.data);
    align(&mut b);
    let tex_off = b.len() as u32;
    let mut a = [0u8; 32];
    let k = name.len().min(31);
    a[..k].copy_from_slice(&name.as_bytes()[..k]);
    b.extend_from_slice(&a);
    for v in [t.w, t.h, t.cw, t.ch, lw, lh] {
        b.extend_from_slice(&(v as u16).to_le_bytes());
    }
    p32(&mut b, clut);
    p32(&mut b, data);
    b.extend_from_slice(&[0u8; 12]);
    let font_off = b.len() as u32;
    for (i, v) in [1u32, 1, 0, tex_off, font_off].iter().enumerate() {
        b[4 + i * 4..8 + i * 4].copy_from_slice(&v.to_le_bytes());
    }
    b
}

pub fn build(packs: &PackSet, out: &str, size: usize) {
    let strs = packs.read("US_Strings.txt").map(|b| strings(&b)).unwrap_or_default();
    let map: HashMap<String, String> = strs.iter().cloned().collect();
    println!("comp: {} strings in US_Strings.txt", strs.len());
    let mut text = String::new();
    for k in KEYS {
        match map.get(k) {
            Some(v) => text.push_str(&format!("s\t{k}\t{v}\n")),
            None => println!("  string {k}: NOT FOUND"),
        }
    }
    let mut names = 0;
    for (k, v) in &strs {
        if k.starts_with("MSN_") && k.ends_with("_DISPLAY_NAME") {
            text.push_str(&format!("s\t{k}\t{v}\n"));
            names += 1;
        }
    }
    println!("comp: {names} mission display names");
    // pictures: every distinct Image_Source of the table
    let mut pics: Vec<String> = Vec::new();
    for u in UNLOCKABLES {
        let s = |k: &str| map.get(&k.to_ascii_uppercase()).cloned().unwrap_or_default();
        text.push_str(&format!("u\t{}\t{}\t{}\t{}\n", u.0, s(u.1), s(u.2), u.3.to_ascii_lowercase()));
        if !pics.iter().any(|p| p.eq_ignore_ascii_case(u.3)) {
            pics.push(u.3.to_ascii_lowercase());
        }
    }
    if !pics.iter().any(|p| p == "lock-misc_mission") {
        pics.push("lock-misc_mission".into()); // fallback picture of unknown unlocks (desktop)
    }
    let mut blobs: Vec<(String, Vec<u8>)> = Vec::new();
    for p in &pics {
        let peg = format!("{p}.peg_xbox2");
        let Ok(d) = packs.read(&peg) else {
            println!("  picture {p}: {peg} NOT FOUND");
            continue;
        };
        let Ok(entries) = sr_formats::peg::entries(&d) else {
            println!("  picture {p}: bad peg");
            continue;
        };
        let want = [format!("{p}.tga"), p.clone()];
        let e = entries.iter().find(|e| want.iter().any(|w| e.name.eq_ignore_ascii_case(w))).or(entries.first());
        let Some(e) = e else { continue };
        match sr_formats::peg::decode(&d, e) {
            Ok(t) => {
                let scale = size as f32 / t.width.max(t.height) as f32;
                let ut = texture::ui(t.width, t.height, &t.rgba, scale.min(1.0));
                println!("  picture {p}: {} {}x{} -> {}x{}", e.name, t.width, t.height, ut.cw, ut.ch);
                blobs.push((p.clone(), swh1(p, &ut, t.width, t.height)));
            }
            Err(err) => println!("  picture {p}: {err}"),
        }
    }
    // write
    let mut b: Vec<u8> = Vec::new();
    b.extend_from_slice(b"SWC1");
    b.extend_from_slice(&[0u8; 28]);
    let mut offs = Vec::new();
    for (_, blob) in &blobs {
        while b.len() % 16 != 0 {
            b.push(0);
        }
        offs.push((b.len() as u32, blob.len() as u32));
        b.extend_from_slice(blob);
    }
    while b.len() % 16 != 0 {
        b.push(0);
    }
    let table = b.len() as u32;
    for ((name, _), (o, l)) in blobs.iter().zip(&offs) {
        let mut a = [0u8; 32];
        let k = name.len().min(31);
        a[..k].copy_from_slice(&name.as_bytes()[..k]);
        b.extend_from_slice(&a);
        b.extend_from_slice(&o.to_le_bytes());
        b.extend_from_slice(&l.to_le_bytes());
        b.extend_from_slice(&[0u8; 8]);
    }
    let text_off = b.len() as u32;
    b.extend_from_slice(text.as_bytes());
    for (i, v) in [1u32, blobs.len() as u32, table, text_off, text.len() as u32].iter().enumerate() {
        b[4 + i * 4..8 + i * 4].copy_from_slice(&v.to_le_bytes());
    }
    std::fs::write(out, &b).expect("write comp.pak");
    println!("comp: {} pictures, {} unlockables, text {} B -> {} KiB ({out})", blobs.len(), UNLOCKABLES.len(), text.len(), b.len() / 1024);
}
