// SPDX-License-Identifier: AGPL-3.0-or-later
//! The files the package ships beside the plugin, against the plugin.
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use classical_organ_core::document::FORMAT;
use oscairn_classical_organ::params::TABLE;
use oscairn_layout::Param;
use serde_json::Value;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn json(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// The parameters an element or a page names, and the pickers' types.
fn named(v: &Value, params: &mut HashSet<u64>, pickers: &mut Vec<(String, String)>) {
    if v["element"] == "item-picker" {
        let text = |k: &str| v[k].as_str().unwrap().to_owned();
        pickers.push((text("id"), text("type")));
    }
    params.extend(v["parameter"]["id"].as_u64());
    let children = v.as_array().into_iter().flatten().chain(v.as_object().into_iter().flat_map(|o| o.values()));
    children.for_each(|c| named(c, params, pickers));
}

#[test]
fn the_layouts_are_valid_and_reach_every_parameter() {
    let params: Vec<Param> = TABLE
        .iter()
        .map(|p| {
            let (name, module) = (p.name.to_owned(), p.module.to_owned());
            Param { id: p.id, name, module, field: String::new(), index: 0, stepped: p.is_stepped(), view: 0 }
        })
        .collect();
    for (file, mode) in [("classical-organ.json", "full"), ("classical-organ-compact.json", "compact")] {
        let path = root().join("Layouts").join(file);
        oscairn_layout::check(&std::fs::read(&path).unwrap(), file, &params).unwrap();
        let layout = json(&path);
        assert_eq!(layout["screen"]["mode"], mode);
        let (mut used, mut pickers) = (HashSet::new(), Vec::new());
        named(&layout, &mut used, &mut pickers);
        assert_eq!(used, TABLE.iter().map(|p| u64::from(p.id)).collect(), "{file}");
        assert_eq!(pickers, [("model".to_owned(), FORMAT.to_owned())]);
    }
}

#[test]
fn the_type_file_is_the_models() {
    let t = json(&root().join("Types/org.oscairn.classical-organ/model.json"));
    assert_eq!((&t["id"], &t["recognize"]["format"]), (&FORMAT.into(), &FORMAT.into()));
    assert_eq!(t["folder"], format!("Items/{FORMAT}"));
    assert_eq!(
        (&t["recognize"]["folder"], &t["recognize"]["document"]),
        (&".oorgan-model".into(), &"model.json".into())
    );
}
