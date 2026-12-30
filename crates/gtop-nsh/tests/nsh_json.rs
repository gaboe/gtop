//! The capabilities of nsh.json are the grants the app needs. Without the window grant the
//! app opens no window, and without the clipboard and picker grants its copy buttons and its
//! folder picker do nothing.

use std::path::Path;

#[test]
fn nsh_json_grants_the_capabilities_the_app_needs() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("nsh.json");
    let text = std::fs::read_to_string(&path).unwrap();
    let manifest: serde_json::Value = serde_json::from_str(&text).unwrap();
    let capabilities = &manifest["capabilities"];
    assert_eq!(capabilities["application"], true, "the application grant");
    let windows = &capabilities["windows"];
    let kinds = windows["kinds"].as_array().expect("the window kinds");
    assert!(
        kinds.iter().any(|kind| kind == "normal"),
        "no grant for a normal window: {kinds:?}"
    );
    assert!(
        windows["max"].as_u64().unwrap_or(0) >= 1,
        "the window grant allows no window"
    );
    assert_eq!(capabilities["clipboard"], true, "the clipboard grant");
    assert_eq!(capabilities["picker"], true, "the picker grant");
}
