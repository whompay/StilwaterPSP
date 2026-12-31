use std::{env, fs, path::PathBuf};

include!("port.rs");

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("psp") {
        return;
    }

    // s35 look35: build id for the perf35 log lines: UTC time of the build (this script runs again when src changes)
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let days = t / 86400;
    let (z, era) = (days + 719_468, (days + 719_468) / 146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    println!("cargo:rustc-env=SW_BUILD_ID={:02}{:02}-{:02}{:02}{:02}", if mp < 10 { mp + 3 } else { mp - 9 }, doy - (153 * mp + 2) / 5 + 1, t / 3600 % 24, t / 60 % 60, t % 60);
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=port.rs");
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut modules = String::new();
    for (name, collections) in [
        ("input", ""),
        ("retail", ""),
        (
            "player_move",
            "use alloc::{borrow::ToOwned, format, string::String, vec, vec::Vec};",
        ),
        ("sr1", "use alloc::{format, string::String, vec, vec::Vec};"),
    ] {
        let path = format!("../stilwater/crates/stilwater-move/src/{name}.rs");
        println!("cargo:rerun-if-changed={path}");
        let mut source = fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
        if name == "sr1" {
            source = source.replace(
                "pub mod clip {",
                "pub mod clip {\n    use alloc::{vec, vec::Vec};",
            );
            // s16 act16: clip-track lookups with an inline key (was a format! String per lookup, every step)
            for (from, to) in [
                ("self.tracks.get(&self.name(short))", "self.tracks.get(crate::ui::TexName::join(&self.set, short).as_str())"),
                ("self.clips.tracks.get(&format!(\"{}_{}\", self.clips.set, o.short))", "self.clips.tracks.get(crate::ui::TexName::join(&self.clips.set, o.short).as_str())"),
            ] {
                assert!(source.matches(from).count() == 1, "sr1 act16: {from} not found once");
                source = source.replace(from, to);
            }
        }
        // The handheld has no process environment: every env switch
        // (`static ON: OnceLock<..>` + `std::env::var(..)`) becomes its desktop default.
        let mut lines: Vec<String> = Vec::new();
        let mut it = source.lines().peekable();
        while let Some(line) = it.next() {
            if line.contains("std::sync::OnceLock<") {
                let next = it.next().unwrap_or_default();
                let indent = &next[..next.len() - next.trim_start().len()];
                // s27 gfx27: OnceLock<f32> (desktop s135 fence135_cut) = its `.unwrap_or(<default>)` value
                let f32_default = next.split(".unwrap_or(").nth(1).and_then(|r| r.split(')').next()).map(str::to_owned);
                let value: &str = if line.contains("OnceLock<bool>") {
                    if next.contains("map_or(false") { "false" } else { "true" }
                } else if line.contains("OnceLock<f32>") {
                    f32_default.as_deref().expect("s27 gfx27: OnceLock<f32> without unwrap_or")
                } else {
                    "None"
                };
                assert!(next.contains("std::env::var"), "unexpected OnceLock in {path}");
                lines.push(format!("{indent}{value}"));
            } else {
                lines.push(line.to_owned());
            }
        }
        source = lines.join("\n");
        source = source
            .replace("std::collections::HashMap", "alloc::collections::BTreeMap")
            .replace(
                "use alloc::collections::BTreeMap;",
                "use alloc::collections::BTreeMap as HashMap;",
            )
            .replace("std::f32::consts", "core::f32::consts")
            .replace("std::str::", "core::str::")
            .replace("std::sync::atomic", "core::sync::atomic"); // s27 gfx27: desktop s135 CLIMB135 AtomicBool in sr1.rs
        let prelude = format!(
            "#[allow(unused_imports)] use crate::float::FloatExt as _;\n{collections}\nuse glam::Vec3;"
        );
        assert!(
            source.contains("use glam::Vec3;"),
            "Missing import in {path}"
        );
        source = source.replacen("use glam::Vec3;", &prelude, 1);
        let file = output.join(format!("{name}.rs"));
        fs::write(&file, source).unwrap();
        modules.push_str(&format!(
            "#[allow(dead_code)] #[path = {file:?}] mod {name};\n"
        ));
    }
    // the desktop HUD (sr-ui) and its VF3 font reader (sr-font)
    for (name, path, port) in [
        ("sr_font", "../stilwater/crates/sr-font/src/lib.rs", port_sr_font as fn(&str) -> String),
        ("sr_ui", "../stilwater/crates/sr-ui/src/lib.rs", port_sr_ui),
        ("fx", "../stilwater/crates/stilwater/src/fx.rs", port_fx),
    ] {
        println!("cargo:rerun-if-changed={path}");
        let file = output.join(format!("{name}.rs"));
        fs::write(&file, port(&fs::read_to_string(path).unwrap())).unwrap();
        modules.push_str(&format!("#[allow(dead_code)] #[path = {file:?}] mod {name};\n"));
    }
    println!("cargo:rerun-if-changed=port.rs");
    fs::write(output.join("movement.rs"), modules).unwrap();
}
