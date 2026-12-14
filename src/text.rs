use crate::util::*;
use crate::zen::ZenPackage;
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const TEXT_DIR: &str = "Text/";
pub const TEXT_PREFIX: &str = "DA_LocalizeTextData_";

pub struct TextAsset {
    pub langs: Vec<String>,
    pub entries: Vec<(String, Vec<String>)>,
    head: [u8; 2],
    entry_head: [u8; 2],
    tail: Vec<u8>,
}

pub fn parse(data: &[u8], pkg: &ZenPackage) -> Result<TextAsset> {
    if pkg.exports.len() != 1 {
        bail!("expected a single export");
    }
    let (es, ee) = pkg.export_range(0);
    let ex = &data[es..ee];
    let mut r = Rd::new(ex);
    let head: [u8; 2] = r.bytes(2)?.try_into()?;
    let n = r.i32()?;
    if !(1..=64).contains(&n) {
        bail!("unexpected text table format");
    }
    let mut langs = Vec::new();
    for _ in 0..n {
        langs.push(r.fstring()?);
    }
    let ne = r.i32()?;
    let mut entries = Vec::new();
    let mut entry_head = [0x00, 0x05];
    for _ in 0..ne {
        entry_head = r.bytes(2)?.try_into()?;
        let k = r.fstring()?;
        let m = r.i32()?;
        let mut t = Vec::with_capacity(m as usize);
        for _ in 0..m {
            t.push(r.fstring()?);
        }
        entries.push((k, t));
    }
    let tail = ex[r.pos..].to_vec();
    if tail.len() > 16 {
        bail!("text table has unknown fields");
    }
    Ok(TextAsset {
        langs,
        entries,
        head,
        entry_head,
        tail,
    })
}

pub fn rebuild(data: &[u8], pkg: &ZenPackage, ta: &TextAsset) -> Vec<u8> {
    let (es, ee) = pkg.export_range(0);
    let mut ex = Vec::new();
    ex.extend_from_slice(&ta.head);
    put_i32(&mut ex, ta.langs.len() as i32);
    for l in &ta.langs {
        write_fstring(&mut ex, l);
    }
    put_i32(&mut ex, ta.entries.len() as i32);
    for (k, t) in &ta.entries {
        ex.extend_from_slice(&ta.entry_head);
        write_fstring(&mut ex, k);
        put_i32(&mut ex, t.len() as i32);
        for s in t {
            write_fstring(&mut ex, s);
        }
    }
    ex.extend_from_slice(&ta.tail);
    let mut out = Vec::with_capacity(data.len() + ex.len());
    out.extend_from_slice(&data[..es]);
    out.extend_from_slice(&ex);
    out.extend_from_slice(&data[ee..]);
    let pos = pkg.exports[0].entry_pos + 8;
    out[pos..pos + 8].copy_from_slice(&(ex.len() as u64).to_le_bytes());
    out
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct NameForms {
    #[serde(default)]
    pub full: String,
    #[serde(default)]
    pub short: String,
}

pub fn original_names() -> BTreeMap<&'static str, (&'static str, &'static str)> {
    let mut m = BTreeMap::new();
    m.insert("ja", ("ファム・スール", "ファム"));
    m.insert("en", ("Femme Soule", "Femme"));
    m.insert("zh-hans", ("梵·醺儿", "梵"));
    m.insert("zh-hant", ("法姆・蘇爾", "法姆"));
    m.insert("ko", ("팜 술", "팜"));
    m.insert("fr", ("Femme Soûle", "Femme"));
    m.insert("ru", ("Фамм Суль", "Фамм"));
    for l in ["de", "pl", "pt-br", "es", "es-419", "it", "tr", "th"] {
        m.insert(l, ("Femme Soule", "Femme"));
    }
    m
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TextReplace {
    #[serde(default = "star")]
    pub lang: String,
    pub find: String,
    pub replace: String,
}
fn star() -> String {
    "*".into()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TextRules {
    #[serde(default)]
    pub names: BTreeMap<String, NameForms>,
    #[serde(default)]
    pub overrides: BTreeMap<String, BTreeMap<String, String>>,
    #[serde(default)]
    pub replace: Vec<TextReplace>,
}

impl TextRules {
    pub fn is_empty(&self) -> bool {
        self.names.is_empty() && self.overrides.is_empty() && self.replace.is_empty()
    }
    fn forms_for(&self, lang: &str) -> Option<NameForms> {
        let mut f = self
            .names
            .get(lang)
            .cloned()
            .or_else(|| self.names.get("default").cloned())?;
        let d = self.names.get("default").cloned().unwrap_or_default();
        if f.full.is_empty() {
            f.full = if d.full.is_empty() {
                f.short.clone()
            } else {
                d.full.clone()
            };
        }
        if f.short.is_empty() {
            f.short = if d.short.is_empty() {
                f.full.clone()
            } else {
                d.short.clone()
            };
        }
        if f.full.is_empty() {
            return None;
        }
        Some(f)
    }
}

fn script_of(c: char) -> u8 {
    let u = c as u32;
    if c.is_ascii_alphanumeric() || (0xC0..=0x24F).contains(&u) {
        1
    } else if (0x400..=0x52F).contains(&u) {
        2
    } else if (0xAC00..=0xD7A3).contains(&u) || (0x1100..=0x11FF).contains(&u) {
        3
    } else {
        0
    }
}

fn is_boundary(neigh: Option<char>, edge: char) -> bool {
    match neigh {
        None => true,
        Some(n) => {
            let s = script_of(edge);
            s == 0 || script_of(n) != s
        }
    }
}

fn replace_word(s: &str, from: &str, to: &str) -> (String, Vec<usize>) {
    if from.is_empty() {
        return (s.to_string(), vec![]);
    }
    let first = from.chars().next().unwrap();
    let last = from.chars().last().unwrap();
    let mut out = String::with_capacity(s.len());
    let mut ends = Vec::new();
    let mut i = 0;
    while let Some(off) = s[i..].find(from) {
        let at = i + off;
        let before = s[..at].chars().last();
        let after = s[at + from.len()..].chars().next();
        out.push_str(&s[i..at]);
        let right_ok = script_of(last) == 3 || is_boundary(after, last);
        if is_boundary(before, first) && right_ok {
            out.push_str(to);
            ends.push(out.len());
        } else {
            out.push_str(from);
        }
        i = at + from.len();
    }
    out.push_str(&s[i..]);
    (out, ends)
}

fn has_batchim(c: char) -> Option<bool> {
    let u = c as u32;
    if (0xAC00..=0xD7A3).contains(&u) {
        Some(!(u - 0xAC00).is_multiple_of(28))
    } else {
        None
    }
}

fn fix_korean_particles(s: &str, ends: &[usize], name: &str) -> String {
    let Some(last) = name.chars().last() else {
        return s.to_string();
    };
    if has_batchim(last) != Some(false) {
        return s.to_string();
    }
    let table: &[(&str, &str)] = &[
        ("이랑", "랑"),
        ("과의", "와의"),
        ("과도", "와도"),
        ("과는", "와는"),
        ("과만", "와만"),
        ("을까", "를까"),
        ("이에요", "예요"),
        ("이었", "였"),
        ("이라", "라"),
        ("이야", "야"),
        ("이여", "여"),
        ("으로", "로"),
        ("이", "가"),
        ("은", "는"),
        ("을", "를"),
        ("과", "와"),
        ("아", "야"),
    ];
    let mut out = String::new();
    let mut prev = 0;
    for &e in ends {
        out.push_str(&s[prev..e]);
        let rest = &s[e..];
        let mut consumed = 0;
        for (from, to) in table {
            if let Some(after) = rest.strip_prefix(from) {
                let next = after.chars().next();
                let word_end = next.map(|c| has_batchim(c).is_none()).unwrap_or(true);
                if word_end || from.chars().count() > 1 {
                    out.push_str(to);
                    consumed = from.len();
                    break;
                }
            }
        }
        prev = e + consumed;
    }
    out.push_str(&s[prev..]);
    out
}

fn upper(s: &str) -> String {
    s.to_uppercase()
}
fn lower(s: &str) -> String {
    s.to_lowercase()
}

pub fn apply_names(lang: &str, s: &str, rules: &TextRules) -> String {
    let orig = original_names();
    let (Some(&(ofull, oshort)), Some(new)) = (orig.get(lang), rules.forms_for(lang)) else {
        return s.to_string();
    };
    let mut cur = s.to_string();
    let mut pairs: Vec<(String, String)> = vec![(ofull.into(), new.full.clone())];
    if upper(ofull) != ofull {
        pairs.push((upper(ofull), upper(&new.full)));
    }
    pairs.push((oshort.into(), new.short.clone()));
    if upper(oshort) != oshort {
        pairs.push((upper(oshort), upper(&new.short)));
        pairs.push((lower(oshort), lower(&new.short)));
    }
    for (from, to) in pairs {
        if from == to {
            continue;
        }
        let (next, ends) = replace_word(&cur, &from, &to);
        cur = if lang == "ko" {
            fix_korean_particles(&next, &ends, &to)
        } else {
            next
        };
    }
    cur
}

pub struct Change {
    pub asset: String,
    pub key: String,
    pub lang: String,
    pub before: String,
    pub after: String,
}

pub fn apply(asset: &str, ta: &mut TextAsset, rules: &TextRules) -> Vec<Change> {
    let mut changes = Vec::new();
    let langs = ta.langs.clone();
    for (key, texts) in ta.entries.iter_mut() {
        for (li, text) in texts.iter_mut().enumerate() {
            let lang = langs.get(li).map(|s| s.as_str()).unwrap_or("");
            let mut s = apply_names(lang, text, rules);
            for r in &rules.replace {
                if (r.lang == "*" || r.lang == lang) && !r.find.is_empty() {
                    s = s.replace(&r.find, &r.replace);
                }
            }
            if let Some(ov) = rules
                .overrides
                .get(key.as_str())
                .and_then(|m| m.get(lang).or_else(|| m.get("*")))
            {
                s = ov.clone();
            }
            if s != *text {
                changes.push(Change {
                    asset: asset.to_string(),
                    key: key.clone(),
                    lang: lang.to_string(),
                    before: std::mem::replace(text, s.clone()),
                    after: s,
                });
            }
        }
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rules(full: &str, short: &str) -> TextRules {
        let mut r = TextRules::default();
        r.names.insert(
            "default".into(),
            NameForms {
                full: full.into(),
                short: short.into(),
            },
        );
        r
    }
    #[test]
    fn latin() {
        let r = rules("Lilith Rose", "Lilith");
        assert_eq!(
            apply_names("en", "Femme Soule's Note", &r),
            "Lilith Rose's Note"
        );
        assert_eq!(
            apply_names("en", "Femme femme femme femme.", &r),
            "Lilith lilith lilith lilith."
        );
        assert_eq!(apply_names("en", "FEMME", &r), "LILITH");
        assert_eq!(apply_names("en", "Femmes", &r), "Femmes");
        assert_eq!(apply_names("tr", "Femme'in", &r), "Lilith'in");
    }
    #[test]
    fn korean() {
        let mut r = TextRules::default();
        r.names.insert(
            "ko".into(),
            NameForms {
                full: "릴리스 로즈".into(),
                short: "리리".into(),
            },
        );
        assert_eq!(
            apply_names("ko", "팜이랑 하고 싶어", &r),
            "리리랑 하고 싶어"
        );
        assert_eq!(apply_names("ko", "팜의 취기", &r), "리리의 취기");
        assert_eq!(apply_names("ko", "팜은 웃었다", &r), "리리는 웃었다");
        assert_eq!(apply_names("ko", "팜이 마신다", &r), "리리가 마신다");
        assert_eq!(apply_names("ko", "팜 술의 비밀", &r), "릴리스 로즈의 비밀");
        assert_eq!(
            apply_names("ko", "팜 술과의 건배", &r),
            "릴리스 로즈와의 건배"
        );
        assert_eq!(
            apply_names("ko", "난 팜 술이라고 해", &r),
            "난 릴리스 로즈라고 해"
        );
    }
    #[test]
    fn cjk() {
        let mut r = TextRules::default();
        r.names.insert(
            "ja".into(),
            NameForms {
                full: "リリス・ローズ".into(),
                short: "リリス".into(),
            },
        );
        assert_eq!(
            apply_names("ja", "ファム・スールの秘密", &r),
            "リリス・ローズの秘密"
        );
        assert_eq!(
            apply_names("ja", "ファムと遊びたい", &r),
            "リリスと遊びたい"
        );
    }
}
