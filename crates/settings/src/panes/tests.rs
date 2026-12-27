//! Every pane's search table against the rows in its source.

use std::fs;
use std::path::Path;

/// Every entry of a pane's `SEARCH` names a row the pane builds, and every
/// row it builds has an entry. A pane is `NAME.rs` and the files in `NAME/`.
#[test]
fn the_search_tables_match_the_rows() {
    let panes = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("src/panes");
    for pane in &crate::PANES {
        let mut files = vec![panes.join(format!("{}.rs", pane.name))];
        if let Ok(folder) = fs::read_dir(panes.join(pane.name)) {
            files.extend(folder.map(|entry| entry.unwrap().path()));
        }
        let sources: Vec<String> = files
            .iter()
            .map(|f| fs::read_to_string(f).unwrap_or_else(|e| panic!("{}: {e}", f.display())))
            .collect();
        let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
        // Displays names a group after its output.
        let loose_groups: &[&str] = match pane.name {
            "displays" => &["Display"],
            _ => &[],
        };
        posture_settings_kit::search::anchors::check(
            pane.name,
            pane.search,
            &sources,
            loose_groups,
        );
    }
}
