// SPDX-License-Identifier: Apache-2.0
//! s12 shop12: `shops.pak` (plain text despite the name: the runner copies *.pak) = the retail stores for the PSP store menus (src/shop.rs).
//!
//! Port of the desktop stilwater shops.rs load_catalog / store_ui.rs (shop30), in short:
//! * WHERE (VERIFIED, same as hud.rs pois): every `.cts` `$Trigger` with a store
//!   `Trigger action`; counter = its `Start nav`. Display name + `Outside_Nav` from
//!   shops_sr_city*.xtbl (`Shop_Trigger`). Until a store interior is loaded the PSP uses the
//!   outside nav (the `_al` city is a closed box).
//! * Friendly Fire (`weapon store`): store_weapons.xtbl `Weapons_List` (VERIFIED) limited to the
//!   weapons player.pak has meshes / clips for (weapons.rs WEAPONS, molotov left out: no throw on
//!   the PSP); price = items_inventory.xtbl `Cost` (VERIFIED). Owned gun -> ammo:
//!   `MagScalar` magazines for a tenth of the cost (desktop shops.rs, GUESSED).
//! * Freckle Bitch's: drugs.xtbl `Food` / `Drink` (`Cost`, `Health_Restore`, VERIFIED); the
//!   restore is read as percent of the health bar (GUESSED; desktop heals hit points).
//! * Brown Baggers (liquor): drugs.xtbl `Booze` (LIQUORS tab) + `Weed` (DRUGS tab) (desktop s31
//!   stock, GUESSED); retail Health_Restore 0 -> +15 % (GUESSED, so a buy does something).
//! * Other stores (clothing, hair, tattoo, jewelry, surgeon, music, mechanic): title + prompt
//!   only (no stock on the PSP yet).
//! * Strings: US_Strings.txt (HUD_PRESS_BLANK_TO_BLANK, STORE_*, WPNSTOR_*, ...).
//!
//! Format (text, one record per line, '|' separates the free-text tail):
//!   `T KEY=text`                                         retail string
//!   `L list kind title|prompt msg|leave question`         store kind (menu)
//!   `I list item_kind slot cost value TABKEY|name`        item (w weapon, f food/drink)
//!   `S kind list cx cy cz ox oy oz|name`                 store (ENGINE space: x = -game x;
//!                                                         c = counter, o = outside)

use sr_formats::vpp::PackSet;
use std::collections::HashMap;
use std::fmt::Write as _;

/// Store kinds: (`Trigger action`, kind char, title key, prompt key, leave key).
const KINDS: [(&str, char, &str, &str, &str); 10] = [
    ("weapon store", 'g', "WPNSTOR_TITLE_FRIENDLY_FIRE", "STORE_WEAPON STORE_MSG", "WPNSTOR_LEAVE_FULL_FRIENDLY_FIRE"),
    ("freckle bitches", 'f', "CELL_FRECKLE", "TRIGGER_FOOD", "FB_LEAVE_FULL"),
    ("liquor store", 'l', "LIQUORSTORE_STORE_NAME_1", "STORE_LIQUOR STORE_MSG", "LIQUORSTORE_LEAVE_FULL"),
    ("clothing store", 'c', "CLOTHES_STORE_TITLE", "STORE_CLOTHING STORE_MSG", ""),
    ("hair salon", 'h', "", "STORE_HAIR_SALON_MSG", ""),
    ("tattoo parlor", 't', "TATTOO_STORE_TITLE", "STORE_TATTOO_PARLOR_MSG", ""),
    ("jewelry store", 'j', "", "STORE_JEWELRY_STORE_MSG", ""),
    ("plastic surgeon", 'p', "SURGEON_STORE_NAME_1", "STORE_PLASTIC SURGEON_MSG", ""),
    ("music store", 'm', "MUSIC_STORE_NAME_1", "STORE_MUSIC STORE_MSG", "MUSIC_STORE_LEAVE_FULL"),
    ("car mechanic", 'k', "", "STORE_CAR_MECHANIC_MSG", ""),
];

/// PSP wheel slot + tab of the weapons the store may sell (src/hud.rs SLOTS).
const GUNS: [(&str, u8, &str); 6] = [
    ("baseball_bat", 0, "WPNCAT_MELEE"),
    ("glock", 1, "WPNCAT_PISTOL"),
    ("tec9", 2, "WPNCAT_SUB_MACHINE_GUN"),
    ("pump_action_shotgun", 3, "WPNCAT_SHOTGUN"),
    ("ak47", 4, "WPNCAT_RIFLE"),
    ("rpg_launcher", 6, "WPNCAT_SPECIAL"),
];

/// Strings the PSP store screen uses.
const KEYS: [&str; 22] = [
    "HUD_PRESS_BLANK_TO_BLANK", "STORE_TEXT_CONFIRM_PURCHASE_FULL", "STORE_TEXT_INSUFFICIENT_FUNDS_BLANK", "STORE_TITLE_PURCHASING",
    "STORE_TITLE_INSUFFICIENT_FUNDS", "STORE_OWNED", "CURRENT_AMMO", "AMMO_MAX_REACHED", "CONTROL_PURCHASE", "CONTROL_BACK", "STORE_PRICE",
    "MENU_TITLE_NOTICE", "MENU_TITLE_CONFIRM", "WPNSTOR_TEXT_MAX_AMMO_STORE", "STORE_PURCHASED", "MAP_STORE_CLOSED", "HUD_TRIGGER_NEEDS_ON_FOOT",
    "HUD_TRIGGER_DISABLED_MISSION", "FB_SUBTITLE_FOOD", "LIQUORSTORE_SUBTITLE_LIQUORS", "LIQUORSTORE_SUBTITLE_DRUGS", "STORE_INVENTORY_EMPTY",
];
const TABS: [&str; 6] = ["WPNCAT_MELEE", "WPNCAT_PISTOL", "WPNCAT_SUB_MACHINE_GUN", "WPNCAT_SHOTGUN", "WPNCAT_RIFLE", "WPNCAT_SPECIAL"];

/// Booze / weed health (GUESSED, retail Health_Restore 0).
const BOOZE_HEAL: f32 = 0.15;

fn strings(bytes: &[u8]) -> HashMap<String, String> {
    let text = if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let u: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&u)
    } else {
        bytes.iter().map(|&b| b as char).collect()
    };
    let mut map = HashMap::new();
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            let k = k.trim();
            if !k.is_empty() {
                map.insert(k.to_ascii_lowercase(), v.trim_end_matches('\r').trim().to_string());
            }
        }
    }
    map
}

fn nums(v: &sr_cutscene::Value) -> Vec<f32> {
    match v {
        sr_cutscene::Value::Vector(v) => v.clone(),
        sr_cutscene::Value::Number(n) => vec![*n],
        other => other
            .to_string()
            .split(|c: char| c.is_ascii_whitespace() || c == ',' || c == '[' || c == ']' || c == '<' || c == '>')
            .filter_map(|t| t.parse::<f32>().ok())
            .collect(),
    }
}

fn table(packs: &PackSet, name: &str) -> Option<sr_tables::Table> {
    let b = packs.read(name).ok()?;
    sr_tables::Table::parse(name, &b).ok()
}

fn clean(s: &str) -> String {
    s.replace(['|', '\r', '\n'], " ").trim().to_owned()
}

pub fn build(packs: &PackSet, out: &str) {
    let strs = packs.read("US_Strings.txt").map(|b| strings(&b)).unwrap_or_default();
    let s = |k: &str| strs.get(&k.to_ascii_lowercase()).cloned();
    // .cts navpoints (game space) + store triggers
    let mut navs: HashMap<String, [f32; 3]> = HashMap::new();
    let mut trig: Vec<(String, String, String)> = Vec::new(); // (trigger, start nav, action)
    let mut cts: Vec<String> = packs.by_extension("cts").map(|(_, e)| e.name.to_ascii_lowercase()).filter(|n| !n.contains("camera") && !n.starts_with("e3_")).collect();
    cts.sort();
    cts.dedup();
    let mut shown = false;
    for name in &cts {
        let Ok(bytes) = packs.read(name) else { continue };
        let Ok(file) = sr_cutscene::parse(&bytes) else { continue };
        for o in file.objects_named("Navpoint") {
            let Some(n) = o.name.clone() else { continue };
            let Some(p) = o.field("Pos").map(|f| nums(&f.value)).filter(|v| v.len() == 3) else { continue };
            navs.entry(n.trim().to_ascii_lowercase()).or_insert([p[0], p[1], p[2]]);
        }
        for o in file.objects_named("Trigger") {
            let Some(n) = o.name.clone() else { continue };
            let Some(a) = o.field("Trigger action").and_then(|f| f.value.as_text()) else { continue };
            let a = a.trim().to_ascii_lowercase();
            if !KINDS.iter().any(|k| k.0 == a) {
                continue;
            }
            if !shown {
                shown = true;
                println!("  shops: first store trigger {n} in {name}: fields {:?}", o.fields.iter().map(|d| format!("{}={}", d.key, d.value)).collect::<Vec<_>>());
            }
            let start = o.field("Start nav").and_then(|f| f.value.as_text()).map(|t| t.trim().to_owned()).unwrap_or_else(|| n.clone());
            trig.push((n.trim().to_ascii_lowercase(), start.to_ascii_lowercase(), a));
        }
    }
    trig.sort();
    trig.dedup();
    // shops_sr_city*.xtbl: Shop_Trigger -> (Name, Outside_Nav)
    let mut shop_rows: HashMap<String, (String, String)> = HashMap::new();
    for t in ["shops_sr_city.xtbl", "shops_sr_city_frecklebitchs.xtbl"] {
        let Some(t) = table(packs, t) else { continue };
        for r in t.records() {
            if let (Some(n), Some(tr)) = (r.text_at("Name"), r.text_at("Shop_Trigger")) {
                let outside = r.text_at("Outside_Nav").unwrap_or("").trim().to_ascii_lowercase();
                shop_rows.insert(tr.trim().to_ascii_lowercase(), (n.trim().to_owned(), outside));
            }
        }
    }
    let mut txt = String::new();
    let _ = writeln!(txt, "# shops.txt: psp-pack shops (s12 shop12). T string, L store kind, I item, S store (engine space)");
    for k in KEYS.iter().chain(TABS.iter()) {
        if let Some(v) = s(k) {
            let _ = writeln!(txt, "T {k}={}", v.replace(['\r', '\n'], " "));
        }
    }
    // store kinds (lists)
    for (i, (action, ch, title, prompt, leave)) in KINDS.iter().enumerate() {
        let title = if title.is_empty() { String::new() } else { s(title).unwrap_or_default().to_uppercase() };
        let _ = writeln!(txt, "L {i} {ch} {}|{}|{}", clean(&title), clean(&s(prompt).unwrap_or_else(|| "enter".into())), clean(&if leave.is_empty() { String::new() } else { s(leave).unwrap_or_default() }));
        let _ = action;
    }
    // Friendly Fire
    let costs: HashMap<String, i64> = table(packs, "items_inventory.xtbl")
        .map(|t| t.records().iter().filter_map(|r| Some((r.text_at("Name")?.trim().to_ascii_lowercase(), r.i64_at("Cost")?))).collect())
        .unwrap_or_default();
    let mut sold: Vec<String> = Vec::new();
    let mut mag_scalar = 1.0f32;
    if let Some(t) = table(packs, "store_weapons.xtbl") {
        for r in t.records() {
            mag_scalar = r.f32_at("MagScalar").unwrap_or(1.0).max(1.0);
            if let Some(list) = r.child_ci("Weapons_List") {
                for e in &list.children {
                    if let Some(w) = e.text_at("Weapon") {
                        sold.push(w.trim().to_ascii_lowercase());
                    }
                }
            }
        }
    }
    let mut items = 0;
    for (w, slot, tab) in GUNS {
        if !sold.iter().any(|x| x == w) {
            println!("  shops: {w} not in store_weapons.xtbl");
            continue;
        }
        let cost = costs.get(w).copied().unwrap_or(0);
        let name = s(w).unwrap_or_else(|| w.replace('_', " "));
        let _ = writeln!(txt, "I 0 w {slot} {cost} {mag_scalar} {tab}|{}", clean(&name));
        items += 1;
    }
    // Freckle Bitch's + Brown Baggers (drugs.xtbl)
    let mut drug_lines: Vec<(u8, String)> = Vec::new(); // (order: food, booze, weed) so LIQUORS is the first liquor tab
    if let Some(t) = table(packs, "drugs.xtbl") {
        for r in t.records() {
            let Some(n) = r.text_at("Name") else { continue };
            let Some(g) = r.child_ci("Drug_Type").and_then(|t| t.children.first()) else { continue };
            let group = g.name.to_ascii_lowercase();
            let heal = g.f32_at("Health_Restore").unwrap_or(0.0);
            let cost = r.i64_at("Cost").unwrap_or(0);
            let disp = r.text_at("DisplayName").map(str::trim).unwrap_or("");
            let name = s(disp).or_else(|| s(n.trim())).unwrap_or_else(|| n.trim().replace('_', " "));
            let (order, list, tab, value) = match group.as_str() {
                "food" | "drink" => (0, 1, "FB_SUBTITLE_FOOD", heal / 100.0),
                "booze" => (1, 2, "LIQUORSTORE_SUBTITLE_LIQUORS", if heal > 0.0 { heal / 100.0 } else { BOOZE_HEAL }),
                "weed" => (2, 2, "LIQUORSTORE_SUBTITLE_DRUGS", if heal > 0.0 { heal / 100.0 } else { BOOZE_HEAL }),
                _ => continue,
            };
            drug_lines.push((order, format!("I {list} f 0 {cost} {value:.3} {tab}|{}", clean(&name))));
            items += 1;
        }
    }
    drug_lines.sort_by_key(|l| l.0); // stable: retail order inside a tab
    for (_, l) in drug_lines {
        let _ = writeln!(txt, "{l}");
    }
    // stores
    let church = [734.9f32, 103.3f32];
    let mut stores = 0;
    let mut near: Vec<(f32, String)> = Vec::new();
    for (t, start, action) in &trig {
        let Some(k) = KINDS.iter().position(|k| k.0 == action) else { continue };
        let Some(c) = navs.get(start).or_else(|| navs.get(t)).copied() else { continue };
        let (name, outside) = shop_rows.get(t).cloned().unwrap_or_else(|| (String::new(), String::new()));
        let o = navs.get(&outside).copied().unwrap_or(c);
        let name = if name.is_empty() { s(KINDS[k].2).unwrap_or_else(|| action.clone()) } else { name };
        let _ = writeln!(txt, "S {} {k} {:.2} {:.2} {:.2} {:.2} {:.2} {:.2}|{}", KINDS[k].1, -c[0], c[1], c[2], -o[0], o[1], o[2], clean(&name));
        stores += 1;
        let d = (-c[0] - church[0]).hypot(c[2] - church[1]);
        near.push((d, format!("{name} ({action}, trigger {t}) counter engine ({:.1}, {:.1}, {:.1}) outside ({:.1}, {:.1}, {:.1}) outside_nav '{outside}'", -c[0], c[1], c[2], -o[0], o[1], o[2])));
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (d, l) in near.iter().take(8) {
        println!("  shops: {d:.0} m from the church: {l}");
    }
    std::fs::write(out, txt.as_bytes()).expect("write shops.pak");
    println!("  shops: {stores} stores ({} triggers), {items} items, mag scalar {mag_scalar}, {} bytes -> {out}", trig.len(), txt.len());
}
