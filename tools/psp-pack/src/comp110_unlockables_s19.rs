// s19 fix: snapshot of desktop stilwater/crates/stilwater/src/mission/comp110_unlockables.rs l.1-142 (desktop rew112 added frame112 using crate::map55 + log, not in psp-pack)
/// Retail unlockables.xtbl (VERIFIED, generated s110): (name, DisplayName key, Description key, Image_Source, Type).
pub const UNLOCKABLES: &[(&str, &str, &str, &str, &str)] = &[
    ("activity_location", "UNL_FINAL_ACT_LEVEL_COMPLETE", "UNL_DESC_NEW_MISSION", "lock-inv_lrpg", "Custom"),
    ("00_city", "UNL_00_CITY", "UNL_DESC_00_CITY", "lock-misc_homies1", "Custom"),
    ("25_city", "UNL_25_CITY", "UNL_DESC_25_CITY", "lock-misc_homies2", "Custom"),
    ("50_city", "UNL_50_CITY", "UNL_DESC_50_CITY", "lock-misc_homies3", "Custom"),
    ("all_chop", "UNL_ALL_CHOP", "UNL_DESC_ALL_CHOP", "lock-misc_cardisc", "Repair_Discount"),
    ("all_derby1", "UNL_ALL_DERBY1", "UNL_DESC_ALL_DERBY1", "lock-car_demo", "Vehicle"),
    ("all_derby2", "UNL_ALL_DERBY2", "UNL_DESC_ALL_DERBY2", "lock-car_demo", "Vehicle"),
    ("all_drug", "UNL_ALL_DRUG", "UNL_DESC_ALL_DRUG", "lock-notoriety_50", "Notoriety"),
    ("all_escort", "UNL_ALL_ESCORT", "UNL_DESC_ALL_ESCORT", "lock-car_all_escort", "Vehicle"),
    ("all_fraud", "UNL_ALL_FRAUD", "UNL_DESC_ALL_FRAUD", "lock-regen_health", "Health"),
    ("all_hijack", "UNL_ALL_HIJACK", "UNL_DESC_ALL_HIJACK", "lock-car_all_hijack", "Vehicle"),
    ("all_hitman1", "UNL_ALL_HITMAN1", "UNL_DESC_ALL_HITMAN1", "lock-misc_ammodisc", "Discount"),
    ("all_hitman2", "UNL_ALL_HITMAN2", "UNL_DESC_ALL_HITMAN2", "lock-inv_lrpg", "Crib_Weapon"),
    ("all_mayhem", "UNL_ALL_MAYHEM", "UNL_DESC_ALL_MAYHEM", "lock-invc_rpg", "Crib_Weapon"),
    ("all_pimping", "UNL_ALL_PIMPING", "UNL_DESC_ALL_PIMPING", "lock-inv_pimpcane", "Crib_Weapon"),
    ("all_racing", "UNL_ALL_RACING", "UNL_DESC_ALL_RACING", "lock-misc_cardisc", "Discount"),
    ("all_tagging", "UNL_ALL_TAGGING", "UNL_DESC_ALL_TAGGING", "lock-regen_sprint", "Sprint_Bonus"),
    ("cd_collectible1", "UNL_CD_COLLECTIBLE1", "UNL_DESC_CD_COLLECTIBLE1", "lock-misc_music", "Music"),
    ("cd_collectible2", "UNL_CD_COLLECTIBLE2", "UNL_DESC_CD_COLLECTIBLE2", "lock-misc_music", "Music"),
    ("cd_collectible3", "UNL_CD_COLLECTIBLE3", "UNL_DESC_CD_COLLECTIBLE3", "lock-misc_music", "Music"),
    ("cd_collectible4", "UNL_CD_COLLECTIBLE4", "UNL_DESC_CD_COLLECTIBLE4", "lock-misc_music", "Music"),
    ("cd_collectible5", "UNL_CD_COLLECTIBLE5", "UNL_DESC_CD_COLLECTIBLE5", "lock-misc_music", "Music"),
    ("cd_collectible6", "UNL_CD_COLLECTIBLE6", "UNL_DESC_CD_COLLECTIBLE6", "lock-misc_music", "Music"),
    ("chicken_ned", "UNL_CHICKEN_NED", "UNL_DESC_CHICKEN_NED", "lock-homie_mascot", "Homie"),
    ("lc10", "UNL_LC10", "UNL_DESC_LC10", "lock-crib_lopez", "Crib"),
    ("lc10_2", "UNL_LC10_2", "UNL_DESC_LC10_2", "lock-car_story_lc", "Vehicle"),
    ("lc10_3", "UNL_TSS04_2", "UNL_DESC_TSS04_2", "lock-car_s_dex", "Vehicle"),
    ("lc_chop", "UNL_LC_CHOP", "UNL_DESC_LC_CHOP", "lock-car_lc_chop", "Vehicle"),
    ("lc_drug", "UNL_LC_DRUG", "UNL_DESC_LC_DRUG", "lock-notoriety_lc", "Notoriety"),
    ("lc_escort", "UNL_LC_ESCORT", "UNL_DESC_LC_ESCORT", "lock-cloth_zoot", "Clothes"),
    ("lc_fraud", "UNL_LC_FRAUD", "UNL_DESC_LC_FRAUD", "lock-dmg_car", "Damage"),
    ("lc_hijack", "UNL_LC_HIJACK", "UNL_DESC_LC_HIJACK", "lock-cloth_race", "Clothes"),
    ("lc_hitman", "UNL_LC_HITMAN", "UNL_DESC_LC_HITMAN", "lock-inv_sfalcongold", "Crib_Weapon"),
    ("lc_mayhem", "UNL_LC_MAYHEM", "UNL_DESC_LC_MAYHEM", "lock-invc_molotov", "Crib_Weapon"),
    ("lc_pimping", "UNL_LC_PIMPING", "UNL_DESC_LC_PIMPING", "lock-cloth_pimp", "Clothes"),
    ("lc_racing", "UNL_LC_RACING", "UNL_DESC_LC_RACING", "lock-misc_cardisc", "Discount"),
    ("lc_tagging", "UNL_LC_TAGGING", "UNL_DESC_LC_TAGGING", "lock-regen_sprint", "Sprint_Bonus"),
    ("new_mission", "UNL_NEW_MISSION", "UNL_DESC_NEW_MISSION", "lock-misc_mission", "Mission_Stronghold"),
    ("tss01", "UNL_TSS01", "UNL_DESC_TSS01", "lock-homie_wheel", "Homie"),
    ("tss01a", "UNL_TSS01A", "UNL_DESC_TSS01A", "lock-crib_saintsrow", "Crib"),
    ("tss_pimping", "UNL_TSS_PIMPING", "UNL_DESC_TSS_PIMPING", "lock-homie_will", "Homie"),
    ("vk09", "UNL_VK09", "UNL_DESC_VK09", "lock-crib_penthouse", "Crib"),
    ("vk09_2", "UNL_VK09_2", "UNL_DESC_VK09_2", "lock-car_story_vk", "Vehicle"),
    ("vk09_3", "UNL_TSS04_3", "UNL_DESC_TSS04_3", "lock-car_s_jgat", "Vehicle"),
    ("vk_chop", "UNL_VK_CHOP", "UNL_DESC_VK_CHOP", "lock-car_vk_chop", "Vehicle"),
    ("vk_drug", "UNL_VK_DRUG", "UNL_DESC_VK_DRUG", "lock-notoriety_vk", "Notoriety"),
    ("vk_escort", "UNL_VK_ESCORT", "UNL_DESC_VK_ESCORT", "lock-homie_sam", "Homie"),
    ("vk_fraud", "UNL_VK_FRAUD", "UNL_DESC_VK_FRAUD", "lock-dmg_bullets", "Damage"),
    ("vk_hijack", "UNL_VK_HIJACK", "UNL_DESC_VK_HIJACK", "lock-misc_jewlry", "Clothes"),
    ("vk_hitman", "UNL_VK_HITMAN", "UNL_DESC_VK_HITMAN", "lock-inv_tec9b", "Crib_Weapon"),
    ("vk_mayhem", "UNL_VK_MAYHEM", "UNL_DESC_VK_MAYHEM", "lock-invc_grenade", "Crib_Weapon"),
    ("vk_pimping", "UNL_VK_PIMPING", "UNL_DESC_VK_PIMPING", "lock-misc_jewlry", "Clothes"),
    ("vk_racing", "UNL_VK_RACING", "UNL_DESC_VK_RACING", "lock-misc_cardisc", "Discount"),
    ("vk_tagging", "UNL_VK_TAGGING", "UNL_DESC_VK_TAGGING", "lock-regen_sprint", "Sprint_Bonus"),
    ("wr09", "UNL_WR09", "UNL_DESC_WR09", "lock-crib_price", "Crib"),
    ("wr09_2", "UNL_WR09_3", "UNL_DESC_WR09_3", "lock-car_story_wr", "Vehicle"),
    ("wr09_3", "UNL_TSS04_1", "UNL_DESC_TSS04_1", "lock-car_s_little", "Vehicle"),
    ("wr_chop", "UNL_WR_CHOP", "UNL_DESC_WR_CHOP", "lock-car_wr_chop", "Vehicle"),
    ("zombie_lin", "UNL_ZOMBIE_LIN", "UNL_DESC_ZOMBIE_LIN", "lock-homie_zombie", "Homie"),
    ("wr_tagging", "UNL_WR_TAGGING", "UNL_DESC_WR_TAGGING", "lock-regen_sprint", "Sprint_Bonus"),
    ("wr_stronghold_price", "UNL_WR09_2", "UNL_DESC_WR09_2", "lock-car_s_jprice", "Vehicle"),
    ("wr_racing", "UNL_WR_RACING", "UNL_DESC_WR_RACING", "lock-misc_cardisc", "Discount"),
    ("wr_drug1", "UNL_WR_DRUG1", "UNL_DESC_WR_DRUG1", "lock-notoriety_wr", "Notoriety"),
    ("wr_drug2", "UNL_WR_DRUG2", "UNL_DESC_WR_DRUG2", "lock-homie_laura", "Homie"),
    ("wr_escort", "UNL_WR_ESCORT", "UNL_DESC_WR_ESCORT", "lock-car_wr_escort", "Vehicle"),
    ("wr_fraud", "UNL_WR_FRAUD", "UNL_DESC_WR_FRAUD", "lock-dmg_explode", "Damage"),
    ("wr_hijack", "UNL_WR_HIJACK", "UNL_DESC_WR_HIJACK", "lock-car_wr_hijack", "Vehicle"),
    ("wr_hitman1", "UNL_WR_HITMAN1", "UNL_DESC_WR_HITMAN1", "lock-inv_spas12b", "Crib_Weapon"),
    ("wr_hitman2", "UNL_WR_HITMAN2", "UNL_DESC_WR_HITMAN2", "lock-homie_wong", "Homie"),
    ("wr_mayhem", "UNL_WR_MAYHEM", "UNL_DESC_WR_MAYHEM", "lock-invc_pipebomb", "Crib_Weapon"),
    ("wr_pimping", "UNL_WR_PIMPING", "UNL_DESC_WR_PIMPING", "lock-car_wr_snatch", "Vehicle"),
];

// ---------------------------------------------------------------- rew112: retail rewards + applied unlockables
// STILWATER_REW112=0 = old (mission lua re-registration wins, mission_change_reward ignored, 3 homie slots always).

/// rew112 switch (default ON).
pub fn rew112_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_REW112").as_deref() != Ok("0"))
}

/// rew112: retail story rewards (cash, respect) as the MISSION COMPLETED screen shows them. VERIFIED from
/// mission_global.lua mission_add(.., cash, props, ..) with is_compressed_prologue() = false, read at boot
/// BEFORE any <mission>.lua is loaded (so tss03.lua's stale tss03_init 0/0 and vk03a.lua's
/// VK3a_PROPS_REWARD = 1000 do not count), + tss01.lua:411 mission_change_reward(1000, 0) on the
/// win path (tss01_cutscene2_win; retail frame SR1_ISSUES/retail_complete_1 'Canonized' $1,000).
/// tss01 is 200 / 0 on the lose path (tss01_cutscene2_lose has no mission_change_reward).
pub const RETAIL_REWARDS112: &[(&str, i64, i64)] = &[
    ("lc01", 0, 0), ("lc02", 500, 0), ("lc03", 750, 0), ("lc04", 0, 0), ("lc05", 0, 0), ("lc06", 1500, 0),
    ("lc07", 3000, 0), ("lc08", 0, 0), ("lc09", 0, 0), ("lc10", 0, 0),
    ("tss01", 1000, 0), ("tss01a", 500, 500), ("tss02", 0, 0), ("tss03", 3000, 0), ("tss04", 5000, 0), ("tss05", 0, 0),
    ("vk01", 0, 0), ("vk02", 0, 0), ("vk03a", 0, 0), ("vk04a", 1000, 0), ("vk05", 0, 0), ("vk06a", 0, 0),
    ("vk06b", 0, 0), ("vk07", 0, 0), ("vk08", 0, 0), ("vk09", 0, 0),
    ("wr01", 500, 0), ("wr02", 0, 0), ("wr03", 0, 0), ("wr04", 1500, 0), ("wr05", 2000, 0), ("wr06", 0, 0),
    ("wr07", 3000, 0), ("wr08", 4000, 0), ("wr09", 5000, 0),
];

/// rew112: unlockable_unlock calls of each story success function (VERIFIED research/interiors/lua:
/// tss01.lua:284-285, tss01a.lua:75, lc10.lua:119-121, vk09.lua:186-188, wr09.lua:188-190).
pub fn story_unlocks112(mission: &str) -> &'static [&'static str] {
    match mission.to_ascii_lowercase().as_str() {
        "tss01" => &["00_city", "tss01"],
        "tss01a" => &["tss01a"],
        "lc10" => &["lc10", "lc10_2", "lc10_3"],
        "vk09" => &["vk09", "vk09_2", "vk09_3"],
        "wr09" => &["wr09", "wr09_2", "wr09_3"],
        _ => &[],
    }
}

/// rew112: unlockables earned by the completed missions (derived, so saves need no new field).
pub fn unlocked112(done: &[String]) -> Vec<&'static str> {
    done.iter().flat_map(|m| story_unlocks112(m).iter().copied()).collect()
}

/// rew112: homie slots. VERIFIED: unlockables 00_city / 25_city / 50_city 'Natural Leader' = up to 1 / 2 / 3
/// homies (UNL_DESC_*_CITY), 00_city from tss01_success; no homies before it. GUESSED: 25_city / 50_city are
/// the engine's (no Lua call) share of hoods owned by the Saints >= 25 % / 50 % (`owned` = fraction, None =
/// hood state not loaded -> 1 slot).
pub fn homie_slots112(done: &[String], owned: Option<f32>) -> usize {
    if !unlocked112(done).contains(&"00_city") {
        return 0;
    }
    match owned {
        Some(f) if f >= 0.5 => 3,
        Some(f) if f >= 0.25 => 2,
        _ => 1,
    }
}

static SLOTS112: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(usize::MAX);

/// rew112: homie slots the game allows now (None = not set yet / switch off -> homies.rs default).
pub fn homie_slots_now112() -> Option<usize> {
    let n = SLOTS112.load(std::sync::atomic::Ordering::Relaxed);
    (rew112_on() && n != usize::MAX).then_some(n)
}

