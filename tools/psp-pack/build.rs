// SPDX-License-Identifier: Apache-2.0
// setup189: this tool's stilwater-ffmpeg.dll (ffmpeg/: XMA2 + WMA like the desktop's, plus Bink) must lie beside psp-pack.exe.
fn main() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ffmpeg");
    println!("cargo:rustc-link-arg-bins={}", dir.join("stilwater-ffmpeg.lib").display());
    // source190: stilwater-audio's build script has just put the desktop's DLL (no Bink) there: put ours over it
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let profile = out.ancestors().nth(3).unwrap();
    for to in [profile.to_path_buf(), profile.join("deps")] {
        std::fs::copy(dir.join("stilwater-ffmpeg.dll"), to.join("stilwater-ffmpeg.dll")).expect("copying stilwater-ffmpeg.dll");
    }
    println!("cargo:rerun-if-changed=ffmpeg/stilwater-ffmpeg.dll");
    println!("cargo:rerun-if-changed=ffmpeg/stilwater-ffmpeg.lib");
    println!("cargo:rerun-if-changed=build.rs");
}
