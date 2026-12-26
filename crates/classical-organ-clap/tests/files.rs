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
            Param { id: p.id, name, module, stepped: p.is_stepped(), ..Param::default() }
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
        // div-0..div-7 live directly on the main tab bar; overflow blocks div-8..div-15 live under `more-stops`
        let pages = layout["pages"].as_array().unwrap();
        let more = pages.iter().find(|p| p["id"] == "more-stops").unwrap()["pages"].as_array().unwrap();
        assert!(pages.iter().all(|p| p["id"] != "switches"));
        for k in 0..16 {
            let ids: Vec<u64> = (1000 + 32 * k..1032 + 32 * k).collect();
            let tabs = if k < 8 {
                pages.iter().find(|p| p["id"] == format!("div-{k}")).unwrap()
            } else {
                &more[(k - 8) as usize]
            };
            assert_eq!((&tabs["id"], &tabs["titleFromModule"]), (&format!("div-{k}").into(), &true.into()));
            let widget = &tabs["elements"][0];
            assert!(root().join("Layouts").join(widget["source"].as_str().unwrap()).is_file());
            assert_eq!(widget["data"][0], format!("stops-{k}"));
            let bound = widget["parameters"].as_array().unwrap().iter().map(|p| p["id"].as_u64().unwrap());
            assert_eq!(bound.collect::<Vec<_>>(), ids);
            let fallback =
                widget["fallback"].as_array().unwrap().iter().map(|e| e["parameter"]["id"].as_u64().unwrap());
            assert_eq!(fallback.collect::<Vec<_>>(), ids);
        }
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
