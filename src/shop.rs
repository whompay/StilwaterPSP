// SPDX-License-Identifier: Apache-2.0
//! s12 shop12: working retail stores on the PSP (Friendly Fire, Freckle Bitch's, Brown Baggers).
//!
//! Data: `shops.pak` (plain text, psp-pack shops.rs: store positions, kinds, items, prices and
//! the retail US_Strings the screen uses). Behaviour = desktop stilwater shops.rs / store_ui.rs
//! (shop30): the trigger prompt HUD_PRESS_BLANK_TO_BLANK "Press %s to %s." with the store
//! action message, the store screen (title band, category tabs, gold selection bar, Cost /
//! Current Ammo info, PURCHASE / BACK legend), PURCHASING / INSUFFICIENT FUNDS / NOTICE /
//! CONFIRM-leave dialogs. PSP: Triangle = the retail interact button (also car in / out),
//! Cross = purchase, Circle = back, L / R = tabs. The world is frozen while the menu is open.
//! Weapons go into the hud.rs wheel loadout (`HudUi::owned`), an owned gun sells ammo
//! (`MagScalar` magazines for a tenth of its cost, desktop GUESSED), food / drinks heal.
//! Triggers: the store counter (store interiors, int12) and the outside nav (until an
//! interior is loaded the `_al` city building is a closed box). RAM: text + a few Vecs (~10 KiB).

use alloc::{borrow::ToOwned, format, string::String, vec::Vec};
use glam::Vec3;
use psp::sys::CtrlButtons;

#[allow(unused_imports)]
use crate::float::FloatExt as _;
use crate::game::Game;
use crate::hud::HudUi;
use crate::sr_ui::{self, Align, FontAtlas, UiQuad, rect_uv, sprites};
use crate::ui::UiPak;

/// Trigger reach (m) round the counter / outside nav (GUESSED; desktop shops.rs REACH 1.5 m).
const REACH: f32 = 2.0;
const REACH_Y: f32 = 3.0;

struct Item {
    weapon: bool,
    slot: usize,
    cost: i32,
    /// weapon: magazines per ammo buy; food: health (0..1)
    value: f32,
    tab: String,
    name: String,
    /// s17 cloth17: cloth.pak entry (clothing stores)
    cloth: Option<u16>,
}

#[allow(dead_code)]
struct Kind {
    ch: u8,
    title: String,
    prompt: String,
    leave: String,
    items: Vec<usize>,
}

pub struct Store {
    pub kind: u8,
    list: usize,
    pub counter: Vec3,
    pub outside: Vec3,
    pub name: String,
}

#[derive(Clone, PartialEq)]
enum Dialog {
    Confirm { item: usize, yes: bool },
    Funds(usize),
    Notice(String, String),
    Leave { yes: bool },
}

struct Menu {
    store: usize,
    tab: usize,
    sel: usize,
    dialog: Option<Dialog>,
}

pub struct Shops {
    strings: Vec<(String, String)>,
    kinds: Vec<Kind>,
    items: Vec<Item>,
    pub stores: Vec<Store>,
    near: Option<usize>,
    menu: Option<Menu>,
    /// Result line after a purchase (text, seconds left).
    msg: Option<(String, f32)>,
    /// Set when the store interior is loaded (int12): only the counter triggers.
    pub interior_only: bool,
    /// Prompt reason when the store can't be used (car / mission).
    blocked: Option<String>,
    pub purchases: u32,
    /// s17 cloth17: worn cloth.pak entries, preview request (Some(None) = back to worn), bought entry
    pub cloth_worn: Vec<u16>,
    cloth_req: Option<Option<u16>>,
    cloth_wear: Option<u16>,
    cloth_prev: Option<u16>,
}

fn log(s: &str) {
    crate::frontend::log(s);
}

fn free_kib() -> (i32, i32) {
    unsafe { (psp::sys::sceKernelTotalFreeMemSize() as i32 / 1024, psp::sys::sceKernelMaxFreeMemSize() as i32 / 1024) }
}

impl Shops {
    pub fn open() -> Option<Self> {
        let raw = crate::video::read_all("shops.pak")?;
        let txt = core::str::from_utf8(&raw).ok()?;
        let mut s = Self { strings: Vec::new(), kinds: Vec::new(), items: Vec::new(), stores: Vec::new(), near: None, menu: None, msg: None, interior_only: false, blocked: None, purchases: 0, cloth_worn: Vec::new(), cloth_req: None, cloth_wear: None, cloth_prev: None };
        for l in txt.lines() {
            let l = l.trim_end_matches('\r');
            let (head, tail) = l.split_once('|').unwrap_or((l, ""));
            let t: Vec<&str> = head.split_whitespace().collect();
            match t.first().copied() {
                Some("T") => {
                    if let Some((k, v)) = l[2..].split_once('=') {
                        s.strings.push((k.trim().to_owned(), v.to_owned()));
                    }
                }
                Some("L") if t.len() >= 3 => {
                    // title = the rest of the head after "L i ch"
                    let title = head.splitn(4, ' ').nth(3).unwrap_or("").trim().to_owned();
                    let parts: Vec<&str> = l.splitn(2, '|').collect();
                    let rest: Vec<&str> = parts.get(1).copied().unwrap_or("").split('|').collect();
                    s.kinds.push(Kind {
                        ch: t[2].as_bytes().first().copied().unwrap_or(b'?'),
                        title,
                        prompt: rest.first().copied().unwrap_or("enter").to_owned(),
                        leave: rest.get(1).copied().unwrap_or("").to_owned(),
                        items: Vec::new(),
                    });
                }
                Some("I") if t.len() >= 7 => {
                    let list: usize = t[1].parse().unwrap_or(0);
                    let i = s.items.len();
                    s.items.push(Item {
                        weapon: t[2] == "w",
                        slot: t[3].parse().unwrap_or(0),
                        cost: t[4].parse().unwrap_or(0),
                        value: t[5].parse().unwrap_or(0.0),
                        tab: t[6].to_owned(),
                        name: tail.to_owned(),
                        cloth: None, // s17 cloth17
                    });
                    if let Some(k) = s.kinds.get_mut(list) {
                        k.items.push(i);
                    }
                }
                Some("S") if t.len() >= 9 => {
                    let f = |i: usize| t[i].parse::<f32>().unwrap_or(0.0);
                    s.stores.push(Store {
                        kind: t[1].as_bytes().first().copied().unwrap_or(b'?'),
                        list: t[2].parse().unwrap_or(0),
                        counter: Vec3::new(f(3), f(4), f(5)),
                        outside: Vec3::new(f(6), f(7), f(8)),
                        name: tail.to_owned(),
                    });
                }
                _ => {}
            }
        }
        let (fr, lg) = free_kib();
        log(&format!(
            "shop12: shops.pak {} bytes: {} stores, {} kinds, {} items, {} strings, free {fr} KiB, largest {lg} KiB",
            raw.len(),
            s.stores.len(),
            s.kinds.len(),
            s.items.len(),
            s.strings.len()
        ));
        (!s.stores.is_empty()).then_some(s)
    }

    /// s17 cloth17: the clothing stores (kind 'c') sell the cloth.pak catalog (slot = tab).
    pub fn add_cloth(&mut self, cat: Vec<(u16, u8, String, String, i32)>, worn: Vec<u16>) {
        let kinds: Vec<usize> = (0..self.kinds.len()).filter(|&k| self.kinds[k].ch == b'c').collect();
        if kinds.is_empty() || cat.is_empty() {
            return;
        }
        let n = cat.len();
        for (e, slot, label, name, price) in cat {
            let i = self.items.len();
            self.items.push(Item { weapon: false, slot: slot as usize, cost: price, value: 0.0, tab: label, name, cloth: Some(e) });
            for &k in &kinds {
                self.kinds[k].items.push(i);
            }
        }
        self.cloth_worn = worn;
        let (fr, lg) = free_kib();
        log(&format!("cloth17: {n} clothing items in {} store kinds, worn {:?}, free {fr} KiB, largest {lg} KiB", kinds.len(), self.cloth_worn));
    }

    /// s17 cloth17: (preview request, bought entry) since the last call.
    pub fn take_cloth(&mut self) -> (Option<Option<u16>>, Option<u16>) {
        (self.cloth_req.take(), self.cloth_wear.take())
    }

    /// s17 cloth17: a clothing store menu is open.
    pub fn cloth_open(&self) -> bool {
        self.menu.as_ref().is_some_and(|m| self.kind(m.store).is_some_and(|k| k.ch == b'c'))
    }

    fn txt(&self, key: &str, fallback: &str) -> String {
        self.strings.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map_or_else(|| fallback.to_owned(), |(_, v)| v.clone())
    }

    pub fn is_open(&self) -> bool {
        self.menu.is_some()
    }

    /// Store index of the nearest store of `kind` (QA / interiors).
    pub fn nearest(&self, at: Vec3, kind: u8) -> Option<usize> {
        let d = |p: Vec3| Vec3::new(p.x - at.x, 0.0, p.z - at.z).length();
        (0..self.stores.len()).filter(|&i| self.stores[i].kind == kind).min_by(|&a, &b| d(self.stores[a].outside).total_cmp(&d(self.stores[b].outside)))
    }

    fn find_near(&self, at: Vec3) -> Option<usize> {
        let inside = |p: Vec3| Vec3::new(p.x - at.x, 0.0, p.z - at.z).length() < REACH && (p.y - at.y).abs() < REACH_Y;
        self.stores.iter().position(|s| inside(s.counter) || (!self.interior_only && inside(s.outside) && !crate::interior::has_door(&s.name) /* s13 int13: through the door */))
    }

    /// Open the store menu (QA / interiors).
    pub fn open_menu(&mut self, store: usize) {
        if store < self.stores.len() {
            self.menu = Some(Menu { store, tab: 0, sel: 0, dialog: None });
            let (fr, lg) = free_kib();
            log(&format!("shop12: open {} ({}), free {fr} KiB, largest {lg} KiB", self.stores[store].name, self.kinds.get(self.stores[store].list).map_or("", |k| k.title.as_str())));
        }
    }

    fn kind(&self, store: usize) -> Option<&Kind> {
        self.kinds.get(self.stores.get(store)?.list)
    }

    /// Tab keys of a store, in item order.
    fn tabs(&self, store: usize) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        if let Some(k) = self.kind(store) {
            for &i in &k.items {
                if !out.iter().any(|t| *t == self.items[i].tab) {
                    out.push(self.items[i].tab.clone());
                }
            }
        }
        out
    }

    fn rows(&self, m: &Menu) -> Vec<usize> {
        let tabs = self.tabs(m.store);
        let cur = tabs.get(m.tab).cloned().unwrap_or_default();
        self.kind(m.store).map(|k| k.items.iter().copied().filter(|&i| self.items[i].tab == cur).collect()).unwrap_or_default()
    }

    /// (price, is ammo, OWNED (nothing to buy), ammo full) of an item now.
    fn price(&self, i: usize, hud: &HudUi) -> (i32, bool, bool, bool) {
        let it = &self.items[i];
        if let Some(e) = it.cloth {
            return (it.cost, false, self.cloth_worn.contains(&e), false); // s17 cloth17: worn = OWNED
        }
        if !it.weapon {
            return (it.cost, false, false, false);
        }
        if !hud.owned[it.slot] {
            return (it.cost, false, false, false);
        }
        match hud.guns[it.slot] {
            Some(g) => {
                let (m, r) = hud.ammo[it.slot];
                let full = m + r >= hud.max_rounds[it.slot].max(g.mag);
                ((it.cost / 10).max(1), true, false, full)
            }
            None => (0, false, true, false),
        }
    }

    /// Buy item `i`: false = not enough cash.
    fn buy(&mut self, i: usize, hud: &mut HudUi, game: &mut Game) -> bool {
        let (price, ammo, owned, full) = self.price(i, hud);
        if owned || full {
            return true;
        }
        if game.cash < price {
            return false;
        }
        if let Some(e) = self.items[i].cloth {
            // s17 cloth17: clothing: pay, wear it (console.rs -> cloth::wear)
            let before = game.cash;
            game.cash -= price;
            self.cloth_wear = Some(e);
            self.cloth_prev = None;
            self.purchases += 1;
            let name = self.items[i].name.clone();
            self.msg = Some((format!("{} {name}", self.txt("STORE_PURCHASED", "PURCHASED")), 2.0));
            let (fr, lg) = free_kib();
            log(&format!("cloth17: purchase '{name}' for ${price}: cash {before} -> {}, free {fr} KiB, largest {lg} KiB", game.cash));
            return true;
        }
        let before = game.cash;
        let h0 = game.health;
        game.cash -= price;
        let it = &self.items[i];
        let name = it.name.clone();
        if it.weapon && ammo {
            if let Some(g) = hud.guns[it.slot] {
                let max = hud.max_rounds[it.slot].max(g.mag);
                let (m, r) = hud.ammo[it.slot];
                let add = g.mag * (it.value.max(1.0) as u32);
                hud.ammo[it.slot].1 = (r + add).min(max.saturating_sub(m));
            }
        } else if it.weapon {
            hud.owned[it.slot] = true;
            if let Some(g) = hud.guns[it.slot] {
                hud.ammo[it.slot] = (g.mag, g.reserve);
            }
            hud.selected = Some(it.slot); // desktop shops.rs: the bought weapon is equipped
        } else {
            game.health = (game.health + it.value).min(1.0);
        }
        self.purchases += 1;
        self.msg = Some((format!("{} {name}{}", self.txt("STORE_PURCHASED", "PURCHASED"), if ammo { " Ammo" } else { "" }), 2.0));
        let (fr, lg) = free_kib();
        log(&format!(
            "shop12: purchase '{name}'{} for ${price}: cash {before} -> {}, health {h0:.2} -> {:.2}, ammo {:?}, free {fr} KiB, largest {lg} KiB",
            if ammo { " ammo" } else { "" },
            game.cash,
            game.health,
            hud.ammo
        ));
        true
    }

    /// Prompt / Triangle at a store. Returns `pressed` without Triangle when it opened the menu.
    pub fn step(&mut self, pressed: CtrlButtons, game: &Game, mission_busy: bool, wheel: bool, dt: f32) -> CtrlButtons {
        if let Some((_, t)) = self.msg.as_mut() {
            *t -= dt;
            if *t <= 0.0 {
                self.msg = None;
            }
        }
        self.near = self.find_near(game.player);
        self.blocked = None;
        let Some(n) = self.near else { return pressed };
        if game.in_car {
            self.blocked = Some(self.txt("HUD_TRIGGER_NEEDS_ON_FOOT", "You must be on foot to activate this trigger."));
            return pressed;
        }
        if mission_busy {
            self.blocked = Some(self.txt("HUD_TRIGGER_DISABLED_MISSION", "You can't visit here during this mission."));
            return pressed;
        }
        if !wheel && pressed.contains(CtrlButtons::TRIANGLE) {
            self.open_menu(n);
            return pressed & !CtrlButtons::TRIANGLE;
        }
        pressed
    }

    /// Menu input (button edges). Returns false when the menu is closed.
    pub fn input(&mut self, press: CtrlButtons, hud: &mut HudUi, game: &mut Game) -> bool {
        let Some(mut m) = self.menu.take() else { return false };
        let tabs = self.tabs(m.store).len().max(1);
        let back = press.contains(CtrlButtons::CIRCLE);
        let accept = press.contains(CtrlButtons::CROSS);
        let toggle = press.intersects(CtrlButtons::LEFT | CtrlButtons::RIGHT | CtrlButtons::UP | CtrlButtons::DOWN);
        let mut close = false;
        match m.dialog.take() {
            Some(Dialog::Confirm { item, yes }) => {
                if toggle {
                    m.dialog = Some(Dialog::Confirm { item, yes: !yes });
                } else if accept && yes {
                    if !self.buy(item, hud, game) {
                        m.dialog = Some(Dialog::Funds(item));
                    }
                } else if !(accept || back) {
                    m.dialog = Some(Dialog::Confirm { item, yes });
                }
            }
            Some(Dialog::Leave { yes }) => {
                if toggle {
                    m.dialog = Some(Dialog::Leave { yes: !yes });
                } else if accept && yes {
                    close = true;
                } else if !(accept || back) {
                    m.dialog = Some(Dialog::Leave { yes });
                }
            }
            Some(d) => {
                if !(accept || back) {
                    m.dialog = Some(d);
                }
            }
            None => {
                let rows = self.rows(&m);
                let n = rows.len();
                if press.contains(CtrlButtons::LTRIGGER) && tabs > 1 {
                    m.tab = (m.tab + tabs - 1) % tabs;
                    m.sel = 0;
                } else if press.contains(CtrlButtons::RTRIGGER) && tabs > 1 {
                    m.tab = (m.tab + 1) % tabs;
                    m.sel = 0;
                } else if press.contains(CtrlButtons::DOWN) && n > 0 {
                    m.sel = (m.sel + 1) % n;
                } else if press.contains(CtrlButtons::UP) && n > 0 {
                    m.sel = (m.sel + n - 1) % n;
                } else if back {
                    if self.kind(m.store).is_some_and(|k| !k.leave.is_empty()) {
                        m.dialog = Some(Dialog::Leave { yes: true });
                    } else {
                        close = true;
                    }
                } else if accept {
                    if let Some(&i) = rows.get(m.sel) {
                        let (_, _, owned, full) = self.price(i, hud);
                        if owned {
                            m.dialog = Some(Dialog::Notice(self.txt("MENU_TITLE_NOTICE", "NOTICE"), self.txt("STORE_OWNED", "OWNED")));
                        } else if full {
                            let t = self.txt("WPNSTOR_TEXT_MAX_AMMO_STORE", "You can't hold any more ammo\\nfor the following item: \"%s.\"").replacen("%s", &self.items[i].name, 1);
                            m.dialog = Some(Dialog::Notice(self.txt("MENU_TITLE_NOTICE", "NOTICE"), t));
                        } else {
                            m.dialog = Some(Dialog::Confirm { item: i, yes: true });
                        }
                    }
                }
            }
        }
        // s17 cloth17: preview the selected clothing row on the player (not the worn ones)
        let want = if close { None } else { self.rows(&m).get(m.sel).and_then(|&i| self.items[i].cloth).filter(|e| !self.cloth_worn.contains(e)) };
        if want != self.cloth_prev {
            self.cloth_prev = want;
            self.cloth_req = Some(want);
        }
        if close {
            log(&format!("shop12: left {}, cash {}", self.stores[m.store].name, game.cash));
            self.menu = None;
            return true; // this frame still belongs to the menu (the Circle / Cross edge)
        }
        self.menu = Some(m);
        true
    }

    /// Prompt (no menu) or the store screen.
    pub fn build(&self, out: &mut Vec<UiQuad>, pak: Option<&UiPak>, hud: &HudUi, game: &Game, paused: bool) {
        if paused {
            return;
        }
        let Some(pak) = pak else { return };
        let Some(text) = pak.fonts.iter().find(|(n, _)| n.eq_ignore_ascii_case("px_thin.vf3_xbox2")).map(|(_, f)| f) else { return };
        let fonts = Fonts {
            text,
            gold: pak.fonts.iter().find(|(n, _)| n.eq_ignore_ascii_case("px_giantvar2.vf3_xbox2")).map(|(_, f)| f),
            silver: pak.fonts.iter().find(|(n, _)| n.eq_ignore_ascii_case("px_giantvar.vf3_xbox2")).map(|(_, f)| f),
            outline: pak.fonts.iter().find(|(n, _)| n.eq_ignore_ascii_case("px_giantout.vf3_xbox2")).map(|(_, f)| f),
        };
        let mut r = R::new(out, &fonts);
        match &self.menu {
            None => {
                if let Some((t, left)) = &self.msg {
                    r.text(t, 640.0, 560.0, 13.0, [1.0, 0.82, 0.25, left.min(0.5) * 2.0], 0, true);
                }
                let Some(n) = self.near else { return };
                if let Some(b) = &self.blocked {
                    r.text(b, 640.0, 600.0, 12.0, TEXT, 0, true);
                    return;
                }
                let msg = self.kind(n).map_or("enter", |k| k.prompt.as_str()).to_owned();
                let full = self.txt("HUD_PRESS_BLANK_TO_BLANK", "Press %s to %s.");
                let (a, b) = full.split_once("%s").unwrap_or(("Press ", " to %s."));
                let b = b.replacen("%s", &msg, 1);
                // centred line: "Press " [triangle] " to purchase weapons."
                let (cap, gh) = (13.0, 30.0);
                let w = r.measure(a, cap) + gh + 8.0 + r.measure(&b, cap);
                let x0 = 640.0 - w * 0.5;
                let yc = 600.0;
                r.solid(x0 - 18.0, yc - 24.0, w + 36.0, 48.0, [0.0, 0.0, 0.0, 0.55]);
                r.text(a, x0, yc, cap, TEXT, -1, true);
                let gx = x0 + r.measure(a, cap) + 4.0;
                r.glyph(Glyph::Triangle, gx, yc, gh);
                r.text(&b, gx + gh + 4.0, yc, cap, TEXT, -1, true);
            }
            Some(m) => self.draw_menu(&mut r, m, hud, game),
        }
    }

    /// s13 int13: store door prompt "Press [triangle] to enter <what>." (interior.rs doors)
    pub fn build_door(&self, out: &mut Vec<UiQuad>, pak: Option<&UiPak>, what: &str) {
        self.build_prompt(out, pak, &format!("enter {what}")); // s18 save18: shared with the save point prompt
    }

    /// s35 homie35: retail MSN_VK01_RESCUE_GIRLS "Press [recruit] to rescue the girls." (the same line as build_prompt)
    pub fn build_recruit(&self, out: &mut Vec<UiQuad>, pak: Option<&UiPak>) {
        let Some(text) = pak.and_then(|p| p.fonts.iter().find(|(n, _)| n.eq_ignore_ascii_case("px_thin.vf3_xbox2"))).map(|(_, f)| f) else { return };
        let fonts = Fonts { text, gold: None, silver: None, outline: None };
        let mut r = R::new(out, &fonts);
        let (a, b, cap, gh, yc) = ("Press ", " to rescue the girls.", 13.0, 44.0, 600.0);
        let (wa, wb) = (r.measure(a, cap), r.measure(b, cap));
        let w = wa + gh + 8.0 + wb;
        let x0 = 640.0 - w * 0.5;
        r.solid(x0 - 18.0, yc - 24.0, w + 36.0, 48.0, [0.0, 0.0, 0.0, 0.55]);
        r.text(a, x0, yc, cap, TEXT, -1, true);
        let gx = x0 + wa + 4.0;
        r.glyph(Glyph::Up, gx, yc, gh);
        r.text(b, gx + gh + 4.0, yc, cap, TEXT, -1, true);
    }

    /// s18 save18: "Press [triangle] to <action>." (store doors, save points)
    pub fn build_prompt(&self, out: &mut Vec<UiQuad>, pak: Option<&UiPak>, action: &str) {
        let Some(pak) = pak else { return };
        let Some(text) = pak.fonts.iter().find(|(n, _)| n.eq_ignore_ascii_case("px_thin.vf3_xbox2")).map(|(_, f)| f) else { return };
        let fonts = Fonts { text, gold: None, silver: None, outline: None };
        let mut r = R::new(out, &fonts);
        let full = self.txt("HUD_PRESS_BLANK_TO_BLANK", "Press %s to %s.");
        let (a, b) = full.split_once("%s").unwrap_or(("Press ", " to %s."));
        let b = b.replacen("%s", action, 1);
        let (cap, gh) = (13.0, 30.0);
        let w = r.measure(a, cap) + gh + 8.0 + r.measure(&b, cap);
        let x0 = 640.0 - w * 0.5;
        let yc = 600.0;
        r.solid(x0 - 18.0, yc - 24.0, w + 36.0, 48.0, [0.0, 0.0, 0.0, 0.55]);
        r.text(a, x0, yc, cap, TEXT, -1, true);
        let gx = x0 + r.measure(a, cap) + 4.0;
        r.glyph(Glyph::Triangle, gx, yc, gh);
        r.text(&b, gx + gh + 4.0, yc, cap, TEXT, -1, true);
    }

    fn draw_menu(&self, r: &mut R, m: &Menu, hud: &HudUi, game: &Game) {
        let Some(k) = self.kind(m.store) else { return };
        let store = &self.stores[m.store];
        let title = if k.title.is_empty() { store.name.to_ascii_uppercase() } else { k.title.clone() };
        r.frame(&title);
        // cash (retail store screen top right)
        r.text(&format!("${}", game.cash), 1180.0, 66.0, 15.0, [0.55, 0.85, 0.35, 1.0], 1, true);
        let tabs = self.tabs(m.store);
        let labels: Vec<String> = tabs.iter().map(|t| self.txt(t, t)).collect();
        if labels.len() > 1 {
            r.tabs(&labels, m.tab);
        } else if let Some(l) = labels.first() {
            r.big(l, 640.0, 112.0, 19.0, true);
        }
        // left panel (desktop store_ui.rs: panel centred on x 360, player visible on the right)
        let rows = self.rows(m);
        let xc = if k.ch == b'c' { 330.0 } else { 400.0 }; // s17 cloth17: clothing: room for the player on the right
        let (pl, pr) = (xc - 250.0, xc + 250.0);
        let pitch = 32.0;
        let first = 200.0;
        // s17 cloth17: long lists (clothing) scroll: at most MAX_ROWS rows round the selection
        const MAX_ROWS: usize = 11;
        let top = if rows.len() > MAX_ROWS { m.sel.saturating_sub(MAX_ROWS / 2).min(rows.len() - MAX_ROWS) } else { 0 };
        let all_rows = rows;
        let rows: Vec<usize> = all_rows.iter().copied().skip(top).take(MAX_ROWS).collect();
        let nr = rows.len().max(1) as f32;
        r.solid(pl - 24.0, first - 48.0, pr - pl + 48.0, (nr - 1.0) * pitch + 170.0, [0.0, 0.0, 0.0, 0.55]);
        r.fleur(xc, first - 30.0);
        if rows.is_empty() {
            let t = if k.items.is_empty() { self.txt("MAP_STORE_CLOSED", "Closed") } else { self.txt("STORE_INVENTORY_EMPTY", "There is nothing left to purchase!") };
            r.text(&t, xc, first, 13.5, ROW_DIM, 0, false);
        }
        for (row, &i) in rows.iter().enumerate() {
            let yc = first + row as f32 * pitch;
            let sel = row + top == m.sel; // s17 cloth17: scrolled list
            let (price, ammo, owned, full) = self.price(i, hud);
            let tc = if sel {
                r.spr(S13, R_SELECT, pl, yc - 15.0, pr - pl, 30.0, WHITE);
                [0.0, 0.0, 0.0, 1.0]
            } else {
                [0.85, 0.85, 0.85, 1.0]
            };
            let it = &self.items[i];
            let label = if ammo { format!("{} Ammo", it.name) } else { it.name.clone() };
            r.text(&label, pl + 8.0, yc, if sel { 15.0 } else { 13.5 }, tc, -1, false);
            let p = if owned {
                self.txt("STORE_OWNED", "OWNED")
            } else if full {
                self.txt("AMMO_MAX_REACHED", "MAX")
            } else {
                format!("${price}")
            };
            r.text(&p, pr - 8.0, yc, 12.5, tc, 1, false);
        }
        // info lines (Cost, Current Ammo / health) of the selected item
        let iy = first + (nr - 1.0) * pitch + 48.0;
        r.solid(pl, iy - 16.0, pr - pl, 1.5, [0.80, 0.80, 0.80, 0.9]);
        if let Some(&i) = all_rows.get(m.sel) {
            let (price, _, owned, _) = self.price(i, hud);
            let it = &self.items[i];
            let mut info: Vec<(String, String)> = Vec::new();
            if !owned {
                info.push((self.txt("STORE_PRICE", "Cost"), format!("${price}")));
            }
            if it.weapon && hud.owned[it.slot] && hud.guns[it.slot].is_some() {
                let (a, b) = hud.ammo[it.slot];
                info.push((self.txt("CURRENT_AMMO", "Current Ammo"), format!("{}", a + b)));
            }
            if !it.weapon && it.value > 0.0 {
                info.push((String::from("Health"), format!("+{}%", (it.value * 100.0).round() as i32)));
            }
            for (j, (a, b)) in info.iter().enumerate() {
                let y = iy + 8.0 + j as f32 * 26.0;
                r.text(a, pl + 8.0, y, 12.5, ROW_DIM, -1, false);
                r.text(b, pr - 8.0, y, 12.5, TEXT, 1, false);
            }
        }
        r.legend(Glyph::Cross, &self.txt("CONTROL_PURCHASE", "PURCHASE"), 140.0, 596.0);
        r.legend(Glyph::Circle, &self.txt("CONTROL_BACK", "BACK"), 140.0, 641.0);
        if tabs.len() > 1 {
            r.legend(Glyph::Lr, "TABS", 900.0, 641.0);
        }
        // dialog
        let dialog = m.dialog.as_ref().map(|d| match d {
            Dialog::Confirm { item, yes } => {
                let (price, ammo, _, _) = self.price(*item, hud);
                let name = if ammo { format!("{} ammo", self.items[*item].name) } else { self.items[*item].name.clone() };
                let t = self.txt("STORE_TEXT_CONFIRM_PURCHASE_FULL", "Do you wish to purchase \"%s\" for %s?").replacen("%s", &name, 1).replacen("%s", &format!("${price}"), 1);
                (self.txt("STORE_TITLE_PURCHASING", "PURCHASING"), t, *yes, true)
            }
            Dialog::Funds(i) => {
                let t = self.txt("STORE_TEXT_INSUFFICIENT_FUNDS_BLANK", "You do not have enough money to purchase\\n\"%s.\"").replacen("%s", &self.items[*i].name, 1);
                (self.txt("STORE_TITLE_INSUFFICIENT_FUNDS", "INSUFFICIENT FUNDS"), t, true, false)
            }
            Dialog::Notice(a, b) => (a.clone(), b.clone(), true, false),
            Dialog::Leave { yes } => (self.txt("MENU_TITLE_CONFIRM", "CONFIRM"), k.leave.clone(), *yes, true),
        });
        if let Some((title, text, yes, question)) = dialog {
            r.full([0.0, 0.0, 0.0, 0.45]);
            let (x0, y0, w, h) = (340.0, 240.0, 600.0, 230.0);
            r.solid(x0, y0, w, h, [0.0, 0.0, 0.0, 0.88]);
            r.solid(x0, y0, w, 2.0, [0.55, 0.55, 0.55, 0.9]);
            r.solid(x0, y0 + h - 2.0, w, 2.0, [0.55, 0.55, 0.55, 0.9]);
            r.big(&title, 640.0, y0 + 32.0, 17.0, true);
            for (j, line) in text.split("\\n").enumerate() {
                r.text(line, 640.0, y0 + 82.0 + j as f32 * 28.0, 12.5, TEXT, 0, false);
            }
            if question {
                for (j, (label, on)) in [("YES", yes), ("NO", !yes)].iter().enumerate() {
                    let x = 560.0 + j as f32 * 160.0;
                    let y = y0 + h - 40.0;
                    if *on {
                        r.spr(S13, R_SELECT, x - 60.0, y - 14.0, 120.0, 28.0, WHITE);
                    }
                    r.text(label, x, y, 14.0, if *on { [0.0, 0.0, 0.0, 1.0] } else { TEXT }, 0, false);
                }
            } else {
                r.text("OK", 640.0, y0 + h - 40.0, 14.0, TEXT, 0, false);
            }
        }
    }
}

// ---------------------------------------------------------------- painter (menu.rs R, fonts borrowed from hud.pak)

const S13: (&str, f32, f32) = ("hud_sheet_13.tga", 512.0, 512.0);
const S15: (&str, f32, f32) = ("hud_sheet_15.tga", 768.0, 512.0);
const R_FLEUR: [f32; 4] = [2.0, 20.0, 257.0, 40.0];
const R_SELECT: [f32; 4] = [1.0, 108.0, 138.0, 21.0];
const R_ARROW_L: [f32; 4] = [261.0, 19.0, 16.0, 21.0];
const R_ARROW_R: [f32; 4] = [279.0, 19.0, 16.0, 21.0];
const R_SWIRL_WIDE: [f32; 4] = [231.0, 148.0, 283.0, 87.0];
const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const TEXT: [f32; 4] = [0.95, 0.95, 0.95, 1.0];
const ROW_DIM: [f32; 4] = [0.55, 0.55, 0.55, 1.0];
const TEXT_BOOST: f32 = 1.35;

struct Fonts<'a> {
    text: &'a FontAtlas,
    gold: Option<&'a FontAtlas>,
    silver: Option<&'a FontAtlas>,
    outline: Option<&'a FontAtlas>,
}

#[derive(Clone, Copy)]
enum Glyph {
    Cross,
    Circle,
    Triangle,
    Lr,
    /// s35 homie35: D-pad up
    Up,
}

struct R<'a> {
    q: &'a mut Vec<UiQuad>,
    fonts: &'a Fonts<'a>,
    s: f32,
    ox: f32,
    oy: f32,
}

impl<'a> R<'a> {
    fn new(q: &'a mut Vec<UiQuad>, fonts: &'a Fonts<'a>) -> Self {
        let (w, h) = (480.0f32, 272.0f32);
        let s = (h / 720.0).min(w / 1280.0);
        Self { q, fonts, s, ox: (w - 1280.0 * s) * 0.5, oy: (h - 720.0 * s) * 0.5 }
    }
    fn x(&self, x: f32) -> f32 {
        self.ox + x * self.s
    }
    fn y(&self, y: f32) -> f32 {
        self.oy + y * self.s
    }
    fn solid(&mut self, x: f32, y: f32, w: f32, h: f32, c: [f32; 4]) {
        let q = UiQuad::solid(self.x(x), self.y(y), w * self.s, h * self.s, c);
        self.q.push(q);
    }
    fn full(&mut self, c: [f32; 4]) {
        self.q.push(UiQuad::solid(0.0, 0.0, 480.0, 272.0, c));
    }
    #[allow(clippy::too_many_arguments)]
    fn spr(&mut self, sheet: (&str, f32, f32), r: [f32; 4], x: f32, y: f32, w: f32, h: f32, c: [f32; 4]) {
        let mut u = UiQuad::solid(self.x(x), self.y(y), w * self.s, h * self.s, c);
        u.texture = Some(sheet.0.into()); // s16 act16: inline TexName
        u.uv = rect_uv([r[0] / sheet.1, r[1] / sheet.2, (r[0] + r[2]) / sheet.1, (r[1] + r[3]) / sheet.2]);
        self.q.push(u);
    }
    fn px(&self, cap: f32) -> f32 {
        cap * TEXT_BOOST * self.s / 0.68
    }
    fn measure(&self, t: &str, cap: f32) -> f32 {
        let f = self.fonts.text;
        f.font.measure(t) * self.px(cap) / f.font.height().max(1) as f32 / self.s
    }
    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, t: &str, x: f32, yc: f32, cap: f32, c: [f32; 4], align: i32, shadow: bool) {
        let px = self.px(cap);
        let x0 = self.x(x) - self.measure(t, cap) * self.s * (align + 1) as f32 * 0.5;
        let y0 = self.y(yc) - px * 0.56;
        if shadow {
            sr_ui::text(self.q, self.fonts.text, t, x0 + 1.0, y0 + 1.0, px, [0.0, 0.0, 0.0, c[3] * 0.85], Align::Left);
        }
        sr_ui::text(self.q, self.fonts.text, t, x0, y0, px, c, Align::Left);
    }
    fn big_w(&self, t: &str, cap: f32) -> f32 {
        match self.fonts.gold {
            Some(g) => g.font.measure(t) * (cap * TEXT_BOOST * self.s / 0.62) / g.font.height().max(1) as f32 / self.s,
            None => self.measure(t, cap),
        }
    }
    fn big(&mut self, t: &str, xc: f32, yc: f32, cap: f32, gold: bool) {
        let face = if gold { self.fonts.gold } else { self.fonts.silver };
        match face {
            Some(g) => {
                let px = cap * TEXT_BOOST * self.s / 0.62;
                let tw = g.font.measure(t) * px / g.font.height().max(1) as f32;
                let (x, y) = (self.x(xc) - tw * 0.5, self.y(yc) - px * 0.52);
                if let Some(o) = self.fonts.outline {
                    sr_ui::text(self.q, o, t, x, y, px, [1.0, 1.0, 1.0, 0.9], Align::Left);
                }
                sr_ui::text(self.q, g, t, x, y, px, WHITE, Align::Left);
            }
            None => {
                let c = if gold { [0.98, 0.78, 0.22, 1.0] } else { [0.62, 0.62, 0.62, 1.0] };
                self.text(t, xc, yc, cap, c, 0, true);
            }
        }
    }
    fn fleur(&mut self, xc: f32, yc: f32) {
        self.spr(S13, R_FLEUR, xc - 126.0, yc - 19.5, 252.0, 39.0, WHITE);
    }
    /// Retail menu frame: dark title band + rules, bottom legend band (menu.rs frame).
    fn frame(&mut self, title: &str) {
        let s = self.s;
        let yb = (self.oy + 90.0 * s).round();
        self.q.push(UiQuad::solid(0.0, 0.0, 480.0, yb, [0.0, 0.0, 0.0, 0.6]));
        const N: usize = 12;
        for i in 0..N {
            let t = (i as f32 + 0.5) / N as f32;
            let ya = (self.oy + (520.0 + 98.0 * i as f32 / N as f32) * s).round();
            let yb = (self.oy + (520.0 + 98.0 * (i + 1) as f32 / N as f32) * s).round();
            self.q.push(UiQuad::solid(0.0, ya, 480.0, (yb - ya).max(0.0), [0.0, 0.0, 0.0, 0.6 * t]));
        }
        let y618 = (self.oy + 618.0 * s).round();
        self.q.push(UiQuad::solid(0.0, y618, 480.0, 272.0 - y618, [0.0, 0.0, 0.0, 0.7]));
        self.q.push(UiQuad::solid(0.0, self.oy + 89.0 * s, 480.0, 2.0 * s, [0.55, 0.55, 0.55, 0.9]));
        self.q.push(UiQuad::solid(0.0, self.oy + 617.0 * s, 480.0, 2.0 * s, [0.55, 0.55, 0.55, 0.9]));
        self.spr(S15, R_SWIRL_WIDE, 405.0, 44.0, 470.0, 46.0, [0.25, 0.25, 0.25, 0.9]);
        self.big(title, 640.0, 66.0, 22.0, true);
    }
    /// "<L  prev  CURRENT  next  R>" tab bar (menu.rs tabs).
    fn tabs(&mut self, labels: &[String], cur: usize) {
        let n = labels.len();
        let (prev, next) = ((cur + n - 1) % n, (cur + 1) % n);
        let (cw, pw, nw) = (self.big_w(&labels[cur], 19.0), self.big_w(&labels[prev], 13.5), self.big_w(&labels[next], 13.5));
        let gap = 24.0;
        let px = 640.0 - cw * 0.5 - gap - pw * 0.5;
        let nx = 640.0 + cw * 0.5 + gap + nw * 0.5;
        if n > 2 {
            self.big(&labels[prev], px, 112.0, 13.5, false);
        }
        self.big(&labels[cur], 640.0, 112.0, 19.0, true);
        self.big(&labels[next], nx, 112.0, 13.5, false);
        let lx = px - pw * 0.5 - 16.0;
        let rx = nx + nw * 0.5 + 16.0;
        self.spr(S13, R_ARROW_L, lx - 14.0, 102.0, 14.0, 20.0, [0.9, 0.9, 0.9, 1.0]);
        self.shoulder("L", lx - 52.0, 112.0);
        self.spr(S13, R_ARROW_R, rx, 102.0, 14.0, 20.0, [0.9, 0.9, 0.9, 1.0]);
        self.shoulder("R", rx + 18.0, 112.0);
    }
    fn shoulder(&mut self, t: &str, x: f32, yc: f32) {
        self.solid(x, yc - 12.0, 34.0, 24.0, [0.55, 0.55, 0.58, 0.95]);
        self.solid(x + 2.0, yc - 10.0, 30.0, 20.0, [0.18, 0.18, 0.2, 0.95]);
        self.text(t, x + 17.0, yc, 12.0, WHITE, 0, false);
    }
    /// PSP face button glyph (menu.rs glyph + Triangle), `h` reference px high, left edge `x`.
    fn glyph(&mut self, g: Glyph, x: f32, yc: f32, h: f32) -> f32 {
        let s = self.s;
        let (cx, cy) = (self.x(x + h * 0.5), self.y(yc));
        let d = h * s;
        if let Glyph::Lr = g {
            self.shoulder("L", x, yc);
            self.shoulder("R", x + 38.0, yc);
            return 72.0;
        }
        self.q.push(UiQuad::sprite_centered(&sprites::DISC, cx, cy, d, d, [0.12, 0.12, 0.14, 0.95]));
        match g {
            Glyph::Cross => {
                for a in [core::f32::consts::FRAC_PI_4, -core::f32::consts::FRAC_PI_4] {
                    self.q.push(UiQuad::solid(cx - d * 0.3, cy - d * 0.05, d * 0.6, d * 0.1, [0.49, 0.65, 1.0, 1.0]).rotated(a));
                }
            }
            Glyph::Circle => {
                self.q.push(UiQuad::sprite_centered(&sprites::RING_WHITE, cx, cy, d * 0.56, d * 0.56, [1.0, 0.36, 0.42, 1.0]));
            }
            Glyph::Triangle => {
                // PSP triangle (green): three bars round the centre
                let c = [0.25, 0.85, 0.65, 1.0];
                let (rr, len, th) = (d * 0.15, d * 0.53, d * 0.1);
                for k in 0..3 {
                    let a = core::f32::consts::PI + k as f32 * core::f32::consts::TAU / 3.0; // bottom edge first
                    let (mx, my) = (cx - a.sin() * rr, cy - a.cos() * rr);
                    self.q.push(UiQuad::solid(mx - len * 0.5, my - th * 0.5, len, th, c).rotated(-a));
                }
            }
            Glyph::Up => {
                // s35 homie35: the D-pad (grey cross) with the upper arm lit
                let (len, th) = (d * 0.84, d * 0.28);
                let grey = [0.34, 0.34, 0.37, 1.0];
                self.q.push(UiQuad::solid(cx - len * 0.5, cy - th * 0.5, len, th, grey));
                self.q.push(UiQuad::solid(cx - th * 0.5, cy + th * 0.5, th, (len - th) * 0.5, grey));
                self.q.push(UiQuad::solid(cx - th * 0.5, cy - len * 0.5, th, (len - th) * 0.5, [1.0, 1.0, 1.0, 1.0]));
            }
            Glyph::Lr => {}
        }
        h
    }
    fn legend(&mut self, g: Glyph, label: &str, x: f32, yc: f32) {
        let gw = self.glyph(g, x, yc, 30.0);
        self.text(label, x + gw + 8.0, yc, 15.0, TEXT, -1, true);
    }
}

// ---------------------------------------------------------------- QA (STILWATER_QA_SHOP builds)
// Frames 100-520: Friendly Fire (buy the T3K Urban SMG, then pistol ammo), Brown Baggers (buy a
// drink at 40 % health), Freckle Bitch's with $30 (INSUFFICIENT FUNDS), then back to the start.

/// Scripted buttons of the shop QA route.
pub fn qa_input(f: u32) -> CtrlButtons {
    match f {
        120 | 320 | 420 => CtrlButtons::TRIANGLE,
        145 | 155 => CtrlButtons::RTRIGGER,
        215 => CtrlButtons::LTRIGGER,
        175 | 195 | 225 | 235 | 275 | 345 | 355 | 385 | 440 | 450 | 470 | 490 => CtrlButtons::CROSS,
        255 | 375 | 480 => CtrlButtons::CIRCLE,
        _ => CtrlButtons::empty(),
    }
}

/// Shot paths of the shop QA route.
pub fn qa_shot(f: u32) -> Option<&'static core::ffi::CStr> {
    Some(match f {
        110 => c"ms0:/PSP/stilwater-qa-shop01.bmp",
        135 => c"ms0:/PSP/stilwater-qa-shop02.bmp",
        165 => c"ms0:/PSP/stilwater-qa-shop03.bmp",
        185 => c"ms0:/PSP/stilwater-qa-shop04.bmp",
        205 => c"ms0:/PSP/stilwater-qa-shop05.bmp",
        245 => c"ms0:/PSP/stilwater-qa-shop06.bmp",
        265 => c"ms0:/PSP/stilwater-qa-shop07.bmp",
        290 => c"ms0:/PSP/stilwater-qa-shop08.bmp",
        310 => c"ms0:/PSP/stilwater-qa-shop09.bmp",
        335 => c"ms0:/PSP/stilwater-qa-shop10.bmp",
        365 => c"ms0:/PSP/stilwater-qa-shop11.bmp",
        410 => c"ms0:/PSP/stilwater-qa-shop12.bmp",
        460 => c"ms0:/PSP/stilwater-qa-shop13.bmp",
        _ => return None,
    })
}

impl Shops {
    /// QA teleports / cash set-up of the shop route (before the game update of frame `f`).
    pub fn qa_step(&mut self, f: u32, world: &mut crate::world::World, game: &mut Game, back: &mut Option<Vec3>) {
        let go = |s: &mut Self, world: &mut crate::world::World, game: &mut Game, kind: u8| {
            let Some(i) = s.nearest(game.player, kind) else {
                log(&format!("shop12 QA: no store of kind {}", kind as char));
                return;
            };
            let st = &s.stores[i];
            let (o, c) = (st.outside, st.counter);
            world.stream_height(o);
            let at = crate::game::place(world, o);
            let d = c - at;
            let facing = if Vec3::new(d.x, 0.0, d.z).length() > 0.3 { (-d.x).atan2(-d.z) } else { game.facing };
            game.teleport(at, facing);
            log(&format!("shop12 QA f{f}: at {} ({}) outside {o:?} -> {at:?}, counter {c:?}, {:.1} m apart", st.name, kind as char, Vec3::new(d.x, 0.0, d.z).length()));
        };
        match f {
            100 => {
                *back = Some(game.player);
                game.cash = 2000;
                game.health = 0.4;
                go(self, world, game, b'g');
            }
            300 => go(self, world, game, b'l'),
            400 => go(self, world, game, b'f'),
            430 => game.cash = 30,
            510 => {
                if let Some(p) = back.take() {
                    game.teleport(p, game.facing);
                }
                log(&format!("shop12 QA f{f}: done, {} purchases, cash {}, health {:.2}", self.purchases, game.cash, game.health));
            }
            _ => {}
        }
    }
}
