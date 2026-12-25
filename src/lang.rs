//! Programmas valodas. LV, EN un DE ir iebūvētas; citas nolasa no `lang\*.ini` blakus programmai.
//!
//! Izvēlētā valoda pieder loga pavedienam, tāpēc tekstus veido tikai tajā, nevis porta pavedienā.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::OnceLock;

type Texts = HashMap<String, String>;

const ENGLISH: &str = include_str!("../lang/en.ini");
const BUILT_IN: [(&str, &str); 3] = [
    ("lv", include_str!("../lang/lv.ini")),
    ("en", ENGLISH),
    ("de", include_str!("../lang/de.ini")),
];
pub const DEFAULT: &str = "lv";
/// Failus ar `_` sākumā par valodām neuzskata.
const TEMPLATE: &str = "_template.ini";
const TEMPLATE_HELP: &str = "\
; 1. Copy this file and name the copy after your language, for example fr.ini.
; 2. Translate the text to the right of each = sign. Keep the names on the left.
; 3. Keep the words in braces, such as {port}: the program puts a value there.
; 4. Save as UTF-8, then choose \"Reload language files\" in the program.
; Lines that are missing or empty are shown in English.

";

#[derive(Clone)]
pub struct Language {
    pub code: String,
    pub name: String,
    texts: Rc<Texts>,
}

impl Language {
    fn new(code: &str, ini: &str) -> Self {
        let texts = parse(ini);
        let name = texts.get("language_name").cloned().unwrap_or_else(|| code.to_string());
        Self { code: code.to_string(), name, texts: Rc::new(texts) }
    }
}

thread_local! {
    static CURRENT: RefCell<Rc<Texts>> = RefCell::new(Rc::new(parse(BUILT_IN[0].1)));
}

pub fn select(language: &Language) {
    CURRENT.set(language.texts.clone());
}

/// Teksts izvēlētajā valodā; ja tā nav, tad angliski.
pub fn t(key: &str) -> String {
    static FALLBACK: OnceLock<Texts> = OnceLock::new();
    CURRENT
        .with_borrow(|texts| texts.get(key).cloned())
        .or_else(|| FALLBACK.get_or_init(|| parse(ENGLISH)).get(key).cloned())
        .unwrap_or_else(|| key.to_string())
}

/// `tf!("status_opened", port = name)` tulkojumā ieliek vērtību `{port}` vietā.
#[macro_export]
macro_rules! tf {
    ($key:expr, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::lang::fill(&$crate::lang::t($key), &[$((stringify!($name), $value.to_string())),+])
    };
}

/// Aizpilda vienā piegājienā, tāpēc iekavas pašās vērtībās paliek neskartas.
pub fn fill(template: &str, values: &[(&str, String)]) -> String {
    let mut result = String::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        result.push_str(&rest[..start]);
        rest = &rest[start..];
        let known = values.iter().find_map(|(name, value)| {
            let after = rest[1..].strip_prefix(name)?.strip_prefix('}')?;
            Some((value, after))
        });
        match known {
            Some((value, after)) => {
                result.push_str(value);
                rest = after;
            }
            None => {
                result.push('{');
                rest = &rest[1..];
            }
        }
    }
    result + rest
}

/// `atslēga = teksts`; komentāri sākas ar `;` vai `#`, sadaļas `[...]` neņem vērā.
fn parse(ini: &str) -> Texts {
    ini.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with([';', '#', '[']))
        .filter_map(|line| line.split_once('='))
        .map(|(key, text)| (key.trim().to_string(), text.trim().to_string()))
        .filter(|(_, text)| !text.is_empty())
        .collect()
}

/// Windows Notepad var saglabāt UTF-8 ar vai bez BOM un arī UTF-16.
fn decode(bytes: &[u8]) -> Option<String> {
    match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8(rest.to_vec()).ok(),
        [0xFF, 0xFE, rest @ ..] => {
            let units: Vec<u16> =
                rest.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
            String::from_utf16(&units).ok()
        }
        _ => String::from_utf8(bytes.to_vec()).ok(),
    }
}

/// Mape `lang` blakus programmas failam.
pub fn folder() -> PathBuf {
    let program = std::env::current_exe().unwrap_or_default();
    program.parent().unwrap_or(Path::new("")).join("lang")
}

/// Iebūvētās valodas un faili no mapes. Fails ar iebūvētas valodas kodu to aizstāj.
pub fn available(folder: &Path) -> (Vec<Language>, Vec<String>) {
    let mut languages: Vec<_> =
        BUILT_IN.iter().map(|(code, ini)| Language::new(code, ini)).collect();
    let mut errors = Vec::new();
    let mut files: Vec<_> =
        std::fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.path()).collect();
    files.sort();
    for path in files {
        let is_ini = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ini"));
        let code = path.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
        if !is_ini || code.starts_with('_') {
            continue;
        }
        let text = std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| decode(&bytes).ok_or_else(|| t("language_file_encoding")));
        match text {
            Ok(text) => {
                let language = Language::new(&code, &text);
                match languages.iter_mut().find(|l| l.code == code) {
                    Some(existing) => *existing = language,
                    None => languages.push(language),
                }
            }
            Err(error) => {
                let file = path.file_name().unwrap_or_default().to_string_lossy();
                errors.push(tf!("language_file_error", file = file, error = error));
            }
        }
    }
    (languages, errors)
}

/// Izveido mapi un tulkojuma paraugu; jau esošu paraugu nemaina.
pub fn create_template(folder: &Path) -> io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let path = folder.join(TEMPLATE);
    if !path.exists() {
        let text = format!("\u{FEFF}{TEMPLATE_HELP}{ENGLISH}").replace('\r', "");
        std::fs::write(&path, text.replace('\n', "\r\n"))?;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn placeholders(text: &str) -> BTreeSet<&str> {
        text.split('{').skip(1).filter_map(|part| Some(part.split_once('}')?.0)).collect()
    }

    #[test]
    fn built_in_languages_are_complete() {
        let english = parse(ENGLISH);
        for (code, ini) in BUILT_IN {
            let texts = parse(ini);
            let keys = |t: &Texts| t.keys().cloned().collect::<BTreeSet<_>>();
            assert_eq!(keys(&texts), keys(&english), "{code}");
            for (key, text) in &texts {
                assert_eq!(placeholders(text), placeholders(&english[key]), "{code}: {key}");
            }
        }
    }

    /// Katrai atslēgai kodā ir teksts, un katru tekstu kāds lieto.
    #[test]
    fn code_and_files_use_the_same_keys() {
        let code = [
            include_str!("main.rs"),
            include_str!("about.rs"),
            include_str!("builder.rs"),
            include_str!("modbus.rs"),
            include_str!("link.rs"),
            include_str!("lang.rs"),
            include_str!("window.rs"),
            include_str!("controls.rs"),
            include_str!("profiles.rs"),
            include_str!("sensors.rs"),
            include_str!("scan.rs"), include_str!("layout.rs"), include_str!("look.rs"), include_str!("theme.rs"),
        ]
        .map(|file| file.split("#[cfg(test)]\nmod tests").next().unwrap())
        .concat();
        let texts = parse(ENGLISH);
        for start in ["(t(\"", " t(\"", "tf!(\""] {
            for part in code.split(start).skip(1) {
                let key = part.split('"').next().unwrap();
                let is_key = key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
                assert!(!is_key || key.is_empty() || texts.contains_key(key), "nav teksta: {key}");
            }
        }
        for key in texts.keys() {
            assert!(code.contains(&format!("\"{key}\"")), "lieks teksts: {key}");
        }
    }

    #[test]
    fn values_are_filled_once() {
        let values = [("a", "{b}".to_string()), ("b", "2".to_string())];
        assert_eq!(fill("{a} {b} {c} {", &values), "{b} 2 {c} {");
    }

    #[test]
    fn user_files_add_replace_and_fall_back() {
        let folder = std::env::temp_dir().join(format!("cuk-cuk-lang-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(available(&folder).0.len(), 3); // mapes nav

        let template = create_template(&folder).unwrap();
        assert_eq!(available(&folder).0.len(), 3); // paraugs nav valoda
        assert_eq!(parse(&decode(&std::fs::read(&template).unwrap()).unwrap()), parse(ENGLISH));

        std::fs::write(folder.join("fr.ini"), "\u{FEFF}[text]\r\nlanguage_name = Français\r\nsend=Envoyer = oui\r\ncancel =\r\n").unwrap();
        let utf16: Vec<u8> = "\u{FEFF}language_name=Русский\r\nsend=Отправить"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        std::fs::write(folder.join("RU.INI"), utf16).unwrap();
        std::fs::write(folder.join("de.ini"), "language_name=Mein Deutsch").unwrap();
        std::fs::write(folder.join("bad.ini"), [b'a', b'=', 0xE2, 0xEE]).unwrap();
        std::fs::write(folder.join("notes.txt"), "send=x").unwrap();

        let (languages, errors) = available(&folder);
        std::fs::remove_dir_all(&folder).unwrap();
        let names: Vec<_> = languages.iter().map(|l| (l.code.as_str(), l.name.as_str())).collect();
        let expected = [
            ("lv", "Latviešu"),
            ("en", "English"),
            ("de", "Mein Deutsch"),
            ("fr", "Français"),
            ("ru", "Русский"),
        ];
        assert_eq!(names.iter().collect::<BTreeSet<_>>(), expected.iter().collect());
        assert!(errors.len() == 1 && errors[0].contains("bad.ini"));

        select(languages.iter().find(|l| l.code == "fr").unwrap());
        assert_eq!(t("send"), "Envoyer = oui");
        assert_eq!(t("cancel"), "Cancel"); // tukšs teksts ir angliski
        assert_eq!(t("nav_tādas"), "nav_tādas");
    }
}
