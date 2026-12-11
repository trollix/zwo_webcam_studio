//! Discover and validate UI translations, then embed the catalog at build time.
use serde_json::{Map, Value};
use std::{collections::BTreeMap, env, fs, path::PathBuf};

fn valid_code(code: &str) -> bool {
    let mut parts = code.split('-');
    let first = parts.next().unwrap_or_default();
    (2..=3).contains(&first.len())
        && first.bytes().all(|b| b.is_ascii_lowercase())
        && parts.all(|part| {
            (2..=8).contains(&part.len())
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

fn placeholders(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    for tail in text.split('{').skip(1) {
        if let Some((name, _)) = tail.split_once('}') {
            found.push(name);
        }
    }
    found.sort_unstable();
    found
}

fn validate(
    reference: &Map<String, Value>,
    translated: &Map<String, Value>,
    code: &str,
    prefix: &str,
) -> usize {
    let mut missing = 0;
    for (key, value) in translated {
        let path = format!("{prefix}{key}");
        let original = reference
            .get(key)
            .unwrap_or_else(|| panic!("{code}: unknown translation key {path}"));
        match (original, value) {
            (Value::String(original), Value::String(value)) => {
                assert!(!value.trim().is_empty(), "{code}: empty translation {path}");
                assert_eq!(
                    placeholders(original),
                    placeholders(value),
                    "{code}: placeholder mismatch in {path}"
                );
            }
            (Value::Object(original), Value::Object(value)) => {
                missing += validate(original, value, code, &format!("{path}."));
            }
            _ => panic!("{code}: invalid translation type at {path}"),
        }
    }
    missing
        + reference
            .keys()
            .filter(|key| !translated.contains_key(*key))
            .count()
}

fn main() {
    let dir = PathBuf::from("src/camera/zwo/web/locales");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut catalog = BTreeMap::new();
    for entry in fs::read_dir(&dir).expect("Read translation directory") {
        let path = entry.expect("Read translation entry").path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        println!("cargo:rerun-if-changed={}", path.display());
        let code = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .expect("UTF-8 locale filename");
        assert!(
            valid_code(code),
            "Invalid locale filename: {}",
            path.display()
        );
        let content = fs::read_to_string(&path).expect("Read translation JSON");
        let dictionary: Value = serde_json::from_str(&content)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let object = dictionary
            .as_object()
            .expect("Translation must be a JSON object");
        assert!(
            object
                .get("languageName")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty()),
            "{code}: languageName is required"
        );
        catalog.insert(code.to_owned(), dictionary);
    }
    let english = catalog
        .get("en")
        .and_then(Value::as_object)
        .expect("English locale en.json is required");
    for (code, dictionary) in &catalog {
        let missing = validate(
            english,
            dictionary.as_object().expect("Translation object"),
            code,
            "",
        );
        if missing > 0 {
            println!(
                "cargo:warning={code}: {missing} missing translation entries or groups; English fallback will be used"
            );
        }
    }
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR")).join("locales.json");
    fs::write(
        output,
        serde_json::to_vec(&catalog).expect("Serialize translation catalog"),
    )
    .expect("Write embedded translation catalog");
}
