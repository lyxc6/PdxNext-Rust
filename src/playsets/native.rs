//! One-time, read-only import of game-owned playsets without a launcher database.
use super::*;

fn eu5_id(path: &Path, rows: &[ModEntry]) -> Option<String> {
    if let Some(row) = rows.iter().find(|row| {
        [row.path.as_deref(), row.archive_path.as_deref()]
            .into_iter()
            .flatten()
            .any(|p| fs_util::same_path(p, path))
    }) {
        return Some(row.id.clone());
    }
    // The same subscription may now live in another library.
    let id = path.file_name()?.to_str()?;
    let key = fs_util::norm_key(path).replace('\\', "/");
    (is_ascii_digits(id) && key.ends_with(&format!("/steamapps/workshop/content/3450310/{id}")))
        .then(|| format!("mod/ugc_{id}.mod"))
}

fn parse_set(
    node: &Value,
    game: &GameInstallation,
    rows: &[ModEntry],
    active_id: Option<&str>,
) -> Option<PlaySet> {
    let cs2 = game.id == "cities_skylines_2";
    let name = if cs2 {
        &node["presentation"]["name"]
    } else {
        &node["name"]
    };
    let id = node["id"].as_str().filter(|id| !id.is_empty());
    if cs2 && !id.is_some_and(loadfile::looks_like_uuid) {
        return None;
    }
    let entries = if cs2 {
        &node["mods"]
    } else {
        &node["orderedListMods"]
    };
    let mut mods = Vec::new();
    for (position, item) in entries.as_array()?.iter().enumerate() {
        let mod_id = if cs2 {
            let source = item["sourceId"].as_str()?;
            if item["source"] != "pdx_mods" || !is_ascii_digits(source) {
                return None;
            }
            format!("pdx:{source}")
        } else {
            eu5_id(Path::new(item["path"].as_str()?), rows)?
        };
        mods.push(PlaySetMod {
            mod_id,
            enabled: item["isEnabled"].as_bool().unwrap_or(true),
            position,
        });
    }
    let disabled_dlcs = node["DLC"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["isEnabled"] == false)
        .filter_map(|item| item["paradoxAppId"].as_str().map(str::to_owned))
        .collect();
    Some(PlaySet {
        id: id.map(str::to_owned).unwrap_or_else(fs_util::new_uuid),
        game_id: game.id.clone(),
        name: validate_name(name.as_str()?).ok()?,
        active: if cs2 {
            active_id == id
        } else {
            node["isActive"] == true
        },
        mods,
        disabled_dlcs,
        updated_at: fs_util::now_iso(),
    })
}

impl PlaySetService {
    pub(super) fn import_native_once(
        &self,
        game: &GameInstallation,
    ) -> AppResult<OfficialImportSummary> {
        let marker = format!("playset_native_import:v1:{}", game.id);
        if self.meta_get(&marker)?.is_some() {
            return Ok(OfficialImportSummary {
                status: "done".into(),
                already_done: true,
                ..Default::default()
            });
        }
        let doc = loadfile::read_load_file(&loadfile::load_file_path(game))?;
        let Some(nodes) = doc.raw["playsets"]
            .as_array()
            .filter(|nodes| !nodes.is_empty())
        else {
            return Ok(OfficialImportSummary {
                status: "empty".into(),
                ..Default::default()
            });
        };
        let rows = if game.id == "eu5" {
            mods::scan_for_launch(game)?
        } else {
            vec![]
        };
        let active = doc.raw["activePlaysetId"].as_str();
        let candidates: Vec<_> = nodes
            .iter()
            .filter_map(|node| parse_set(node, game, &rows, active))
            .collect();
        let complete = candidates.len() == nodes.len();
        let summary = self.mutate(None, |sets| {
            let mut result = OfficialImportSummary {
                status: "ready".into(),
                ..Default::default()
            };
            let mut has_active = sets.iter().any(|s| s.game_id == game.id && s.active);
            for mut set in candidates {
                if sets.iter().any(|s| {
                    s.id.eq_ignore_ascii_case(&set.id)
                        || (s.game_id == game.id
                            && s.name.to_lowercase() == set.name.to_lowercase())
                }) {
                    continue;
                }
                set.active &= !has_active;
                if set.active {
                    has_active = true;
                    result.activated = Some(set.id.clone());
                }
                sets.push(set);
                result.imported += 1;
            }
            result.skipped = nodes.len() - result.imported;
            Ok(result)
        })?;
        if complete {
            self.meta_put(&marker, "done")?;
        }
        Ok(summary)
    }
}
