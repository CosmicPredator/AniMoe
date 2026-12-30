use std::env;
use std::fs;
use std::path::PathBuf;

/// The local credential file the app compiles in, relative to the crate root.
const CREDENTIAL: &str = "src/credential.rs";
/// The template the credential file is copied from.
const CREDENTIAL_EXAMPLE: &str = "src/credential.example.rs";

fn main() {
    credentials();
    fonts();
    windows_icon();
}

/// Embeds the AniMoe logo as the executable's Windows icon resource, so the
/// taskbar entry and Explorer show it instead of the default Rust icon.
fn windows_icon() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=../../assets/icon/dev.animoe.ico");
    println!("cargo:rerun-if-changed=../../packaging/windows/animoe.rc");
    embed_resource::compile("../../packaging/windows/animoe.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("cannot compile the Windows app icon resource");
}

/// Checks the local AniList credential file exists and carries real values
/// rather than the example's placeholder markers or the bundled dev
/// placeholders, so the build panics before compiling until the user has
/// filled in their own AniList application credentials.
fn credentials() {
    println!("cargo:rerun-if-changed={CREDENTIAL}");
    println!("cargo:rerun-if-changed={CREDENTIAL_EXAMPLE}");

    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("cargo names the crate"));
    let path = manifest.join(CREDENTIAL);
    if !path.is_file() {
        panic!(
            "Missing crates/app/src/credential.rs — copy crates/app/src/credential.example.rs to crates/app/src/credential.rs and fill in CLIENT_ID, CLIENT_SECRET and REDIRECT_URI with your AniList application credentials (https://anilist.co/settings/developer). See credential.example.rs for details."
        );
    }
    let source = fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!(
            "Cannot read crates/app/src/credential.rs ({error}) — copy crates/app/src/credential.example.rs to crates/app/src/credential.rs and fill in CLIENT_ID, CLIENT_SECRET and REDIRECT_URI."
        )
    });

    let values: [(&str, &[&str], &str); 3] = [
        (
            "CLIENT_ID",
            &["YOUR_CLIENT_ID", "dev-client-id"],
            "AniList client id",
        ),
        (
            "CLIENT_SECRET",
            &["YOUR_CLIENT_SECRET", "dev-client-secret"],
            "AniList client secret",
        ),
        (
            "REDIRECT_URI",
            &["YOUR_REDIRECT_URI"],
            "AniList redirect URI",
        ),
    ];
    for (name, placeholders, label) in values {
        let Some(value) = const_str(&source, name) else {
            panic!(
                "Invalid crates/app/src/credential.rs: missing {name} — define `pub const {name}: &str = \"...\";` with your {label}."
            );
        };
        let value = value.trim();
        if value.is_empty() {
            panic!("Invalid crates/app/src/credential.rs: {name} is empty — fill in your {label}.");
        }
        if placeholders.contains(&value) {
            panic!(
                "Invalid crates/app/src/credential.rs: {name} still holds the placeholder `{value}` — replace it with your {label}."
            );
        }
    }
}

/// Naive scan for a `const NAME ... = "value";` string literal; enough for
/// the credential file and keeps the build script dependency-free.
fn const_str(source: &str, name: &str) -> Option<String> {
    let mut from = 0;
    while let Some(offset) = source[from..].find(name) {
        let start = from + offset;
        let end = start + name.len();
        from = end;

        let before = source[..start].trim_end();
        let Some(prefix) = before.strip_suffix("const") else {
            continue;
        };
        if prefix
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
        {
            continue;
        }
        if source[end..]
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
        {
            continue;
        }

        let rest = &source[end..];
        let Some(eq) = rest.find('=') else {
            continue;
        };
        let after_eq = &rest[eq + 1..];
        let Some(start_quote) = after_eq.find('"') else {
            continue;
        };
        if after_eq[..start_quote].contains(';') {
            continue;
        }
        let mut value = String::new();
        let mut chars = after_eq[start_quote + 1..].chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => return Some(value),
                '\\' => {
                    if let Some(next) = chars.next() {
                        value.push(next);
                    }
                }
                c => value.push(c),
            }
        }
    }
    None
}

/// Generates `OUT_DIR/fonts.rs`, the `FONTS` table of every TTF under the workspace's
/// `assets/fonts` folder, embedded through copies staged into `OUT_DIR`.
fn fonts() {
    let assets = workspace().join("assets/fonts");

    let faces = embed::folder(&assets, "ttf");
    let embedded = embed::embedded(&faces, |item| format!("fonts/{}.ttf", item.name));
    let source = format!("const FONTS: &[(&str, &[u8])] = {embedded};\n");

    let out = PathBuf::from(env::var("OUT_DIR").expect("cargo sets the output")).join("fonts.rs");
    fs::write(&out, source).expect("cannot write the font registry");
    println!("cargo:rerun-if-changed=build.rs");
}

/// The workspace root, reached through the crate's own manifest directory without touching the
/// filesystem, since `canonicalize` fails on a shared drive inside a Windows VM. Keeping the
/// manifest directory in the path lets cargo record every file this script reads relative to the
/// crate, so a target directory copied to another checkout stays fresh.
fn workspace() -> PathBuf {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("cargo names the crate"));
    manifest.join("..").join("..")
}
