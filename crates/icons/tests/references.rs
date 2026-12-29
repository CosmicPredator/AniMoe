//! T3 verification: icon asset resolution for every glyph referenced by the ported
//! code (list harvested from `"icons/*.svg"` string literals across the workspace),
//! plus the pack fallback chain documented in the plan (§3.6, §2.2).

/// Every literal icon path referenced from crates/{ui,views,input,router,app}/src.
const REFERENCED: &[&str] = &[
    "icons/arrow-right-left.svg",
    "icons/bell.svg",
    "icons/check.svg",
    "icons/chevron-down.svg",
    "icons/chevron-left.svg",
    "icons/chevron-right.svg",
    "icons/circle-alert.svg",
    "icons/circle-check.svg",
    "icons/circle-user-round.svg",
    "icons/clipboard-paste.svg",
    "icons/clock.svg",
    "icons/copy.svg",
    "icons/external-link.svg",
    "icons/folder.svg",
    "icons/heart.svg",
    "icons/house.svg",
    "icons/image-off.svg",
    "icons/info.svg",
    "icons/keyboard.svg",
    "icons/layout-grid.svg",
    "icons/library-big.svg",
    "icons/list.svg",
    "icons/loader-circle.svg",
    "icons/lock.svg",
    "icons/log-out.svg",
    "icons/minus.svg",
    "icons/panel-left-close.svg",
    "icons/panel-left-open.svg",
    "icons/pin.svg",
    "icons/plus.svg",
    "icons/scissors.svg",
    "icons/scroll.svg",
    "icons/search.svg",
    "icons/settings.svg",
    "icons/sliders-horizontal.svg",
    "icons/text-select.svg",
    "icons/triangle-alert.svg",
    "icons/tv.svg",
    "icons/undo-2.svg",
    "icons/user-round.svg",
    "icons/wifi-off.svg",
    "icons/window-close.svg",
    "icons/window-maximize.svg",
    "icons/window-minimize.svg",
    "icons/window-restore.svg",
    "icons/x.svg",
];

#[test]
fn base_pack_is_lucide() {
    assert_eq!(icons::BASE, "lucide");
    assert_eq!(icons::active().id, "lucide");
    assert!(icons::pack("lucide").is_some());
}

#[test]
fn lucide_pack_has_122_icons() {
    let lucide = icons::pack("lucide").expect("lucide pack");
    assert_eq!(
        lucide.icons().len(),
        122,
        "lucide must carry the full copied set"
    );
}

#[test]
fn every_referenced_glyph_resolves_to_embedded_bytes() {
    for reference in REFERENCED {
        let path = icons::path(reference);
        assert!(
            icons::asset(&path).is_some(),
            "`{reference}` does not resolve through icons::path → icons::asset (path came back `{path}`)"
        );
    }
}

#[test]
fn fallback_chain_prefers_shared_then_base() {
    // `scroll` lives only in common/ and must chase through to it from the active pack.
    let path = icons::path("icons/scroll.svg");
    assert_eq!(path, "icons/common/scroll.svg");
    // A lucide-only glyph resolves to the lucide pack.
    let path = icons::path("icons/tv.svg");
    assert_eq!(path, "icons/lucide/tv.svg");
}

#[test]
fn window_glyphs_live_in_common() {
    for name in [
        "window-close",
        "window-minimize",
        "window-maximize",
        "window-restore",
        "scroll",
    ] {
        let path = format!("icons/common/{name}.svg");
        assert!(icons::asset(&path).is_some(), "missing {path}");
    }
}

#[test]
fn unknown_glyph_falls_back_to_the_given_path() {
    // The documented behaviour: no pack has it, so `path` returns the input untouched
    // (after logging "icons: … is in no pack"), letting gpui surface the missing asset.
    assert_eq!(
        icons::path("icons/no-such-glyph-anywhere.svg"),
        "icons/no-such-glyph-anywhere.svg"
    );
}

#[test]
fn set_falls_back_to_base_for_unknown_packs() {
    icons::set("lucide");
    assert_eq!(icons::active().id, "lucide");
    icons::set("does-not-exist");
    assert_eq!(
        icons::active().id,
        "lucide",
        "unknown pack id must keep the base pack"
    );
}
