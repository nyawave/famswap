use crate::game::{CONTENT_ROOT, Game};
use crate::{mp4, zen};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Group {
    Videos,
    Sprites,
    Mouth,
    Portrait,
    Cutscenes,
    Theme,
    Events,
    Endings,
    Paintings,
    Voice,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Group::Videos => "Video animations (main)",
            Group::Sprites => "Sprites (animation frames)",
            Group::Mouth => "Mouths (lip-sync over idle videos)",
            Group::Portrait => "Full-body portraits",
            Group::Cutscenes => "Cutscenes with the character",
            Group::Theme => "Character color theme (UI, lighting)",
            Group::Events => "Event CGs with the character",
            Group::Endings => "Ending thumbnails with the character",
            Group::Paintings => "Paintings of the character (search mode)",
            Group::Voice => "Voice lines",
        }
    }
    pub fn all() -> [Group; 10] {
        [
            Group::Videos,
            Group::Sprites,
            Group::Mouth,
            Group::Portrait,
            Group::Events,
            Group::Endings,
            Group::Paintings,
            Group::Cutscenes,
            Group::Theme,
            Group::Voice,
        ]
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SlotKind {
    Texture {
        format: String,
        width: u32,
        height: u32,
    },
    Video {
        width: u32,
        height: u32,
        duration: f64,
        fps: f64,
    },
    Audio {
        channels: u32,
        rate: u32,
        duration: f64,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Slot {
    pub key: String,
    pub group: Group,
    pub file: String,
    pub kind: SlotKind,
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<[u32; 4]>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub lines: BTreeMap<String, String>,
}

impl Slot {
    pub fn is_texture(&self) -> bool {
        matches!(self.kind, SlotKind::Texture { .. })
    }
    pub fn is_video(&self) -> bool {
        matches!(self.kind, SlotKind::Video { .. })
    }
    pub fn is_audio(&self) -> bool {
        matches!(self.kind, SlotKind::Audio { .. })
    }
    pub fn dims(&self) -> (u32, u32) {
        match self.kind {
            SlotKind::Texture { width, height, .. } | SlotKind::Video { width, height, .. } => {
                (width, height)
            }
            SlotKind::Audio { .. } => (0, 0),
        }
    }
}

pub const THEME_TEXTURES: &[&str] = &[
    "Art/UI/Daialogue/Bacchus_GUI_01_DaialogueBASE-02_psd/Bacchus_GUI_01_DaialogueBASE-02_Fam_Obi",
    "Art/UI/Common/Bacchus_GUI_03_FamLINE_fam_serif_shadow",
    "Art/UI/Common/Texture/fam_serif_Wait_icon",
    "Art/Shared/BaseMaterial/FILTER_FAM_Light",
    "Art/Shared/BaseMaterial/FILTER_FAM_Shadow",
];

pub const EVENT_TEXTURES: &[&str] = &[
    "EventScript/Event/EVENT_000/T_EVENT_000_020",
    "EventScript/Event/EVENT_000/T_EVENT_000_060_Wave",
    "EventScript/Event/EVENT_000/T_EVENT_000_095",
    "EventScript/Event/EVENT_000/T_EVENT_000_100",
    "EventScript/Event/EVENT_000/T_EVENT_000_120",
    "EventScript/Event/EVENT_020/T_EVENT_020_010",
    "EventScript/Event/EVENT_020/T_EVENT_020_020",
    "EventScript/Event/EVENT_020/T_EVENT_020_025",
    "EventScript/Event/EVENT_090/T_EVENT_040_010",
    "EventScript/Event/EVENT_090/T_EVENT_040_020",
    "EventScript/Event/EVENT_090/T_EVENT_040_030",
    "EventScript/Event/EVENT_090/T_EVENT_040_040",
    "EventScript/Event/EVENT_090/T_EVENT_040_050",
    "EventScript/Event/EVENT_END02/T_EVENT_030_010",
    "EventScript/Event/EVENT_END02/T_EVENT_030_020",
    "EventScript/Event/EVENT_END09/T_EVENT_050_030",
    "EventScript/Event/EVENT_END09/T_EVENT_050_040",
    "EventScript/Event/EVENT_END09/T_EVENT_050_060",
    "EventScript/Event/EVENT_END09/T_EVENT_050_070",
    "EventScript/Event/EVENT_END09/T_EVENT_050_080",
    "EventScript/Event/EVENT_END10/T_EVENT_060_010",
    "EventScript/Event/EVENT_END10/T_EVENT_060_020",
    "EventScript/Event/EVENT_END10/T_EVENT_060_030",
    "EventScript/Event/EVENT_END10/T_EVENT_060_040",
];

pub const ENDING_TEXTURES: &[&str] = &[
    "Art/UI/Ending/Thumbnail/T_ENDING_000",
    "Art/UI/Ending/Thumbnail/T_ENDING_010",
    "Art/UI/Ending/Thumbnail/T_ENDING_020",
    "Art/UI/Ending/Thumbnail/T_ENDING_060",
    "Art/UI/Ending/Thumbnail/T_ENDING_070",
    "Art/UI/Ending/Thumbnail/T_ENDING_080",
    "Art/UI/Ending/Thumbnail/T_ENDING_090",
    "Art/UI/Ending/Thumbnail/T_ENDING_100",
];

pub const PAINTING_TEXTURES: &[&str] = &[
    "Art/Enviroment/Prop/Texture/T_SPECIALART_000",
    "Art/Enviroment/Prop/Texture/T_SPECIALART_010",
    "Art/Enviroment/Prop/Texture/T_SPECIALART_020",
];

fn extra_group(key: &str) -> Option<Group> {
    if THEME_TEXTURES.contains(&key) {
        Some(Group::Theme)
    } else if EVENT_TEXTURES.contains(&key) {
        Some(Group::Events)
    } else if ENDING_TEXTURES.contains(&key) {
        Some(Group::Endings)
    } else if PAINTING_TEXTURES.contains(&key) {
        Some(Group::Paintings)
    } else {
        None
    }
}

pub const CUTSCENE_VIDEOS: &[&str] = &[
    "Movie/Logo/T_PRERENDER_OP_EN",
    "Movie/Logo/T_PRERENDER_OP_JP",
    "Movie/Logo/T_PRERENDER_OP_SC",
    "Movie/Event/T_EVENT_010_090",
    "Movie/Event/T_PRERENDER_PUKEY",
    "Movie/Event/T_PRERENDER_PUKEY_CORRIDO",
    "Movie/Event/T_SPECIALART_000",
    "Movie/Event/T_SPECIALART_010",
    "Movie/Event/T_SPECIALART_020",
    "Movie/Event/T_SPECIALART_030",
    "Movie/Player/T_PLAYER_PUKEYKISS_A",
];

pub fn describe(name: &str) -> String {
    let n = name.to_ascii_uppercase();
    let mut parts: Vec<&str> = Vec::new();
    let table: &[(&str, &str)] = &[
        ("STANDBY", "idle"),
        ("MABATAKI", "blink"),
        ("CLOSE", "eyes closed"),
        ("CHEERS", "toast"),
        ("DRINK", "drinking"),
        ("PUKE", "puking"),
        ("RESULT", "result reaction"),
        ("SUGGEST", "suggesting a rule"),
        ("YES", "agreeing"),
        ("WIN", "win"),
        ("BOW", "bow"),
        ("SHUFFLE", "shuffling"),
        ("RULE_CUTIN", "\"rule\" cut-in"),
        ("TRICK", "trick"),
        ("STAND", "full-body portrait"),
        ("MOUTH", "mouth (lip-sync)"),
        ("_KEY", "with key"),
        ("FRONT", "front layer"),
        ("BACK", "back layer"),
        ("STILL", "still frame"),
        ("T_EVENT_", "event CG"),
        ("_WAVE", "waving arm, 7×4 frame sheet"),
        ("T_ENDING_", "ending thumbnail"),
        ("PRERENDER_OP_EN", "opening (English titles)"),
        ("PRERENDER_OP_JP", "opening (Japanese titles)"),
        ("PRERENDER_OP_SC", "opening (Chinese titles)"),
        ("SPECIALART", "art scene"),
        ("PRERENDER", "prerendered cutscene"),
        ("PUKEYKISS", "Pukey Kiss"),
        ("FILTER_FAM_LIGHT", "colored light over the scene"),
        ("FILTER_FAM_SHADOW", "shadow over the scene"),
        ("OBI", "dialogue ribbon"),
        ("FAMLINE", "dialogue line backdrop"),
        ("WAIT_ICON", "\"next\" icon"),
    ];
    for (k, v) in table {
        if n.contains(k) && !parts.contains(v) {
            if *k == "STAND" && n.contains("STANDBY") {
                continue;
            }
            parts.push(v);
        }
    }
    for t in ["TYPEA", "TYPEB", "TYPEC"] {
        if n.contains(t) {
            parts.push(match t {
                "TYPEA" => "variant A",
                "TYPEB" => "variant B",
                _ => "variant C",
            });
        }
    }
    parts.join(", ")
}

fn file_name(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

pub fn discover(game: &Game) -> Result<Vec<Slot>> {
    let mut slots = Vec::new();
    let fam_tex_root = "Art/Character/Fam/";
    let mut tex_keys: Vec<(String, usize)> = Vec::new();
    for (path, idx) in &game.toc.files {
        let Some(rel) = path.strip_prefix(CONTENT_ROOT) else {
            continue;
        };
        let Some(key) = rel.strip_suffix(".uasset") else {
            continue;
        };
        if key.starts_with(fam_tex_root) || extra_group(key).is_some() {
            tex_keys.push((key.to_string(), *idx));
        }
    }
    tex_keys.sort();
    for (key, idx) in tex_keys {
        let name = file_name(&key);
        let extra = extra_group(&key);
        if extra.is_none() && !name.starts_with("T_") {
            continue;
        }
        let data = game.toc.read_entry(idx)?;
        let Ok(pkg) = zen::ZenPackage::parse(&data) else {
            continue;
        };
        if !pkg.names.iter().any(|n| n.starts_with("PF_")) || pkg.exports.len() != 1 {
            continue;
        }
        let Ok(tex) = zen::parse_texture(&data, &pkg) else {
            continue;
        };
        if !crate::texcodec::is_supported(&tex.pixel_format) {
            continue;
        }
        let (group, file) = if let Some(g) = extra {
            let dir = match g {
                Group::Events => "events",
                Group::Endings => "endings",
                Group::Paintings => "paintings",
                _ => "theme",
            };
            (g, format!("{dir}/{name}.png"))
        } else if key.contains("/Mouth/") {
            (Group::Mouth, format!("mouth/{name}.png"))
        } else if key.contains("/T_FAM_STAND/") {
            (Group::Portrait, format!("portrait/{name}.png"))
        } else {
            let rel = key
                .strip_prefix("Art/Character/Fam/Texture/")
                .unwrap_or(&key);
            (Group::Sprites, format!("sprites/{rel}.png"))
        };
        let (w, h) = (tex.mips[0].width, tex.mips[0].height);
        let note = if group == Group::Paintings {
            "painting in search mode".to_string()
        } else {
            describe(&key)
        };
        let visible = game
            .toc
            .find_file(&format!(
                "{CONTENT_ROOT}{}.uasset",
                crate::sprite::sprite_key(&key)
            ))
            .and_then(|i| game.toc.read_entry(i).ok())
            .and_then(|d| crate::sprite::find(&d))
            .map(|g| g.pixel_rect(w, h));
        slots.push(Slot {
            note,
            visible,
            lines: BTreeMap::new(),
            key,
            group,
            file,
            kind: SlotKind::Texture {
                format: tex.pixel_format.clone(),
                width: w,
                height: h,
            },
        });
    }
    let mut vids: Vec<(String, Group)> = Vec::new();
    for e in &game.pak.entries {
        let Some(rel) = e.path.strip_prefix(CONTENT_ROOT) else {
            continue;
        };
        let Some(key) = rel.strip_suffix(".mp4") else {
            continue;
        };
        if key.starts_with("Movie/Fam/") {
            vids.push((key.to_string(), Group::Videos));
        } else if CUTSCENE_VIDEOS.contains(&key) {
            vids.push((key.to_string(), Group::Cutscenes));
        }
    }
    vids.sort();
    for (key, group) in vids {
        let entry = game.pak.find(&format!("{CONTENT_ROOT}{key}.mp4")).unwrap();
        let data = game.pak.read(entry)?;
        let info = mp4::probe(&data).unwrap_or_default();
        let name = file_name(&key);
        let file = match group {
            Group::Cutscenes => format!("videos/cutscenes/{name}.mp4"),
            _ => format!("videos/{name}.mp4"),
        };
        slots.push(Slot {
            note: describe(&key),
            visible: None,
            lines: BTreeMap::new(),
            key,
            group,
            file,
            kind: SlotKind::Video {
                width: info.width,
                height: info.height,
                duration: info.duration,
                fps: info.fps,
            },
        });
    }
    slots.extend(discover_voices(game)?);
    Ok(slots)
}

pub const VOICE_DIR: &str = "Audio/Voice/";

pub fn voice_lines(game: &Game) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    let prefix = format!(
        "{CONTENT_ROOT}{}{}",
        crate::text::TEXT_DIR,
        crate::text::TEXT_PREFIX
    );
    for (path, idx) in &game.toc.files {
        if !path.starts_with(&prefix) || !path.ends_with(".uasset") {
            continue;
        }
        let Ok(data) = game.toc.read_entry(*idx) else {
            continue;
        };
        let Ok(pkg) = zen::ZenPackage::parse(&data) else {
            continue;
        };
        let Ok(ta) = crate::text::parse(&data, &pkg) else {
            continue;
        };
        for (key, texts) in ta.entries {
            let lines: &mut BTreeMap<String, String> = out.entry(key).or_default();
            for (l, t) in ta.langs.iter().zip(texts) {
                if !t.is_empty() {
                    lines.entry(l.to_lowercase()).or_insert(t);
                }
            }
        }
    }
    out
}

fn discover_voices(game: &Game) -> Result<Vec<Slot>> {
    let mut found: Vec<(String, usize)> = game
        .toc
        .files
        .iter()
        .filter_map(|(p, i)| {
            let key = p.strip_prefix(CONTENT_ROOT)?.strip_suffix(".uasset")?;
            key.starts_with(VOICE_DIR).then(|| (key.to_string(), *i))
        })
        .collect();
    if found.is_empty() {
        return Ok(Vec::new());
    }
    found.sort();
    let texts = voice_lines(game);
    let mut out = Vec::new();
    for (key, idx) in found {
        let data = game.toc.read_entry(idx)?;
        let Ok(pkg) = zen::ZenPackage::parse(&data) else {
            continue;
        };
        let Ok(sw) = crate::sound::SoundWave::parse(&data, &pkg) else {
            continue;
        };
        let name = file_name(&key);
        let lines = texts.get(name).cloned().unwrap_or_default();
        let note = lines
            .get("en")
            .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
            .unwrap_or_default();
        out.push(Slot {
            file: format!("voice/{name}.wav"),
            group: Group::Voice,
            kind: SlotKind::Audio {
                channels: sw.channels as u32,
                rate: sw.rate as u32,
                duration: sw.duration as f64,
            },
            note,
            visible: None,
            lines,
            key,
        });
    }
    Ok(out)
}

pub fn wildcard(pat: &str, s: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = s.chars().collect();
    let (mut pi, mut ti, mut star, mut mark) = (0usize, 0usize, None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi].eq_ignore_ascii_case(&t[ti])) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            pi += 1;
            mark = ti;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::describe;

    #[test]
    fn describe_does_not_repeat_folder_names() {
        assert_eq!(
            describe("EventScript/Event/EVENT_000/T_EVENT_000_020"),
            "event CG"
        );
        assert_eq!(describe("Movie/Event/T_EVENT_010_090"), "event CG");
        assert_eq!(
            describe("Movie/Event/T_PRERENDER_PUKEY"),
            "puking, prerendered cutscene"
        );
        assert_eq!(describe("Movie/Event/T_SPECIALART_000"), "art scene");
        assert_eq!(
            describe("Movie/Fam/T_FAM_STANDBY_A_TYPEA_MABATAKI"),
            "idle, blink, variant A"
        );
    }
}
