// SPDX-License-Identifier: Apache-2.0
//! s33 vis33: `psp-pack <packfiles> visdump <out.bin>`: every render triangle of the exterior full chunks for the
//! offline drawn-versus-blocking checks. 48 B per triangle: 9 x f32 corners, u16 chunk (order of fine::exterior_bases,
//! = colldump), u16 texture (line in <out.bin>.txt), u32 instance (= the collision instance), u8 kind (1 building /
//! ground, 2 prop, 3 never drawn by retail: norender / helper / water / position only / proxy textures), u8 submesh
//! flags (low byte), u16 mesh.
use crate::lower;
use sr_formats::vpp::PackSet;
use std::io::Write;

pub fn visdump(packs: &PackSet, out: &str) {
    let bases = crate::fine::exterior_bases(packs);
    let (_, low, _) = crate::ground_maps(packs, &bases, [-3000.0, -3000.0], [3000.0, 3000.0]);
    let mut f = std::io::BufWriter::with_capacity(1 << 22, std::fs::File::create(out).expect("create"));
    let mut names: Vec<String> = Vec::new();
    let mut index: std::collections::HashMap<String, u16> = Default::default();
    let mut n = 0usize;
    for (ci, b) in bases.iter().enumerate() {
        let Ok(d) = packs.read(&format!("{b}.bbchunk_xbox2")) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        for (mi, m) in ch.meshes.iter().enumerate() {
            let ground = crate::ground_under(&low, m.bounds_min, m.bounds_max);
            for sm in &m.submeshes {
                let skip = sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_WATER | sr_chunk::SUBMESH_POSITION_ONLY;
                let name = sm.texture.map_or(String::from("-"), |t| lower(&ch.textures[t]));
                let kind = if sm.flags & skip != 0 || name == "-" || ["proxy", "norender", "shadow", "shd_", "missing"].iter().any(|p| name.starts_with(p)) {
                    3u8
                } else if crate::props::is_prop(m.bounds_min, m.bounds_max, ground, &name) {
                    2
                } else {
                    1
                };
                let id = *index.entry(name.clone()).or_insert_with(|| {
                    names.push(name);
                    (names.len() - 1) as u16
                });
                for t in m.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize].chunks_exact(3) {
                    let p = [t[0], t[1], t[2]].map(|i| m.positions[i as usize]);
                    if p.iter().flatten().any(|x| !x.is_finite()) {
                        continue;
                    }
                    let mut r = [0u8; 48];
                    for (k, x) in p.iter().flatten().enumerate() {
                        r[k * 4..k * 4 + 4].copy_from_slice(&x.to_le_bytes());
                    }
                    r[36..38].copy_from_slice(&(ci as u16).to_le_bytes());
                    r[38..40].copy_from_slice(&id.to_le_bytes());
                    r[40..44].copy_from_slice(&(m.instance as u32).to_le_bytes());
                    r[44] = kind;
                    r[45] = sm.flags as u8;
                    r[46..48].copy_from_slice(&(mi as u16).to_le_bytes());
                    f.write_all(&r).expect("write");
                    n += 1;
                }
            }
        }
    }
    f.flush().expect("flush");
    std::fs::write(format!("{out}.txt"), names.join("\n")).expect("names");
    std::fs::write(format!("{out}.chunks.txt"), bases.join("\n")).expect("chunks");
    println!("visdump: {n} triangles, {} textures, {} chunks", names.len(), bases.len());
}
