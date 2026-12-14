//! 不依赖 egui `LauncherApp` 的模型导入核心，供 Tauri commands 复用。

use crate::config::Config;
use crate::model_store::{LlamaModel, ModelStore};
use crate::script::{self, ModelScript};
use crate::ui::library::{
    collect_dropped_model_paths_counted, probe_scanned_model, same_model_path, ScannedModel,
};

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportModelsResult {
    pub added_names: Vec<String>,
    pub duplicates: usize,
    pub scanned: usize,
}

/// 扫描文件/目录并入库。只有实际新增模型时才写 models.json。
pub(crate) fn import_paths(
    raw_paths: Vec<std::path::PathBuf>,
) -> Result<ImportModelsResult, String> {
    let paths = collect_dropped_model_paths_counted(raw_paths, None);
    let items = paths.into_iter().map(probe_scanned_model).collect();
    import_scanned_models(items)
}

/// 入库已经探测完成的模型，供远程下载完成后直接携带 mmproj 复用同一套导入逻辑。
/// 只有实际新增模型时才写 models.json；保存失败会作为错误返回。
pub(crate) fn import_scanned_models(
    items: Vec<ScannedModel>,
) -> Result<ImportModelsResult, String> {
    let config = Config::load();
    let scripts = script::scan_scripts();
    let mut store = ModelStore::load();
    let result = add_scanned_models(&mut store, items, &config, &scripts);
    if !result.added_names.is_empty() {
        store
            .save()
            .map_err(|e| format!("保存 models.json 失败：{e}"))?;
    }
    Ok(result)
}

fn available_model_name(models: &[LlamaModel], base_name: &str) -> String {
    if !models
        .iter()
        .any(|m| m.name.eq_ignore_ascii_case(base_name))
    {
        return base_name.to_string();
    }
    let mut n = 2usize;
    loop {
        let candidate = format!("{base_name} ({n})");
        if !models
            .iter()
            .any(|m| m.name.eq_ignore_ascii_case(&candidate))
        {
            return candidate;
        }
        n += 1;
    }
}

fn available_port(
    models: &[LlamaModel],
    scripts: &[ModelScript],
    config: &Config,
    is_strata: bool,
) -> u16 {
    let router_port = if config.router_enabled {
        let port = script::normalize_port_token(&config.router_port);
        if port.is_empty() {
            "8000".to_string()
        } else {
            port
        }
    } else {
        String::new()
    };
    let lan_ports = [
        script::normalize_port_token(&config.lan_port_chat),
        script::normalize_port_token(&config.lan_port_strata),
        script::normalize_port_token(&config.lan_port_draw),
    ];
    let mut port = if is_strata { 8192u16 } else { 8092u16 };
    while port < u16::MAX {
        let candidate = port.to_string();
        let taken = models.iter().any(|m| {
            let configured = script::normalize_port_token(&m.port);
            let effective = if configured.is_empty() {
                script::model_default_port(m).to_string()
            } else {
                configured
            };
            effective == candidate
                || script::port_override_for(&format!("m:{}", m.name))
                    .is_some_and(|p| script::normalize_port_token(&p) == candidate)
        }) || scripts.iter().any(|s| {
            script::normalize_port_token(&s.port) == candidate
                || script::normalize_port_token(&script::configured_port(s)) == candidate
                || script::port_override_for(&script::script_key(s))
                    .is_some_and(|p| script::normalize_port_token(&p) == candidate)
        }) || lan_ports.iter().any(|p| p == &candidate)
            || router_port == candidate;
        if !taken {
            break;
        }
        port += 1;
    }
    port
}

fn model_base_name(item: &ScannedModel) -> String {
    if let Some(name) = item.display_name.as_deref() {
        return name.to_string();
    }
    let raw_name = item
        .path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("model");
    for extension in [".strata", ".gguf"] {
        if raw_name.len() > extension.len()
            && raw_name.is_char_boundary(raw_name.len() - extension.len())
            && raw_name[raw_name.len() - extension.len()..].eq_ignore_ascii_case(extension)
        {
            return raw_name[..raw_name.len() - extension.len()].to_string();
        }
    }
    raw_name.to_string()
}

/// 将已探测模型加入内存中的模型库，保持 egui 导入的命名、端口和 Strata 配置语义。
fn add_scanned_models(
    store: &mut ModelStore,
    items: Vec<ScannedModel>,
    config: &Config,
    scripts: &[ModelScript],
) -> ImportModelsResult {
    let mut result = ImportModelsResult {
        scanned: items.len(),
        ..Default::default()
    };
    for item in items {
        let path = item.path.display().to_string();
        if store.models.iter().any(|m| same_model_path(&m.path, &path)) {
            result.duplicates += 1;
            continue;
        }
        let name = available_model_name(&store.models, &model_base_name(&item));
        let is_strata = script::is_strata_file(&path)
            || (!item.arch.is_empty() && script::engine_for_arch(&item.arch) == "strata");
        let port = available_port(&store.models, scripts, config, is_strata);
        let mut mmproj = item.mmproj;
        let mut params = if is_strata {
            crate::model_store::ModelParams {
                ple_gguf: item.ple_gguf,
                ngram: item.ngram,
                ..Default::default()
            }
        } else {
            crate::model_store::ModelParams {
                shard: item.shard,
                ..Default::default()
            }
        };
        if is_strata {
            if let Some(config_path) = item.matched_strata_cfg.as_ref() {
                script::apply_strata_config_to_model(config_path, &mut params, &mut mmproj);
            }
        }
        store.upsert(LlamaModel {
            name: name.clone(),
            path,
            mmproj,
            port: port.to_string(),
            params,
            arch: item.arch,
            file_size: item.file_size,
            ..Default::default()
        });
        result.added_names.push(name);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scanned(path: &str) -> ScannedModel {
        ScannedModel {
            path: std::path::PathBuf::from(path),
            arch: String::new(),
            mmproj: String::new(),
            shard: String::new(),
            ple_gguf: String::new(),
            ngram: String::new(),
            file_size: 0,
            display_name: None,
            matched_strata_cfg: None,
        }
    }

    #[test]
    fn duplicate_paths_are_counted_and_names_get_numeric_suffixes() {
        let existing_path = if cfg!(windows) {
            r"D:\models\same.gguf"
        } else {
            "/models/same.gguf"
        };
        let other_path = if cfg!(windows) {
            r"D:\other\same.gguf"
        } else {
            "/other/same.gguf"
        };
        let third_path = if cfg!(windows) {
            r"E:\models\same.GGUF"
        } else {
            "/third/same.GGUF"
        };
        let mut store = ModelStore {
            models: vec![LlamaModel {
                name: "same".into(),
                path: existing_path.into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let result = add_scanned_models(
            &mut store,
            vec![
                scanned(existing_path),
                scanned(other_path),
                scanned(third_path),
            ],
            &Config::default(),
            &[],
        );
        assert_eq!(result.scanned, 3);
        assert_eq!(result.duplicates, 1);
        assert_eq!(result.added_names, ["same (2)", "same (3)"]);
    }

    #[test]
    fn sequential_imports_avoid_existing_ports_and_strata_uses_its_own_range() {
        let mut store = ModelStore {
            models: vec![LlamaModel {
                name: "existing".into(),
                port: "8092".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let first = scanned(if cfg!(windows) {
            r"D:\models\a.gguf"
        } else {
            "/models/a.gguf"
        });
        let second = scanned(if cfg!(windows) {
            r"D:\models\b.gguf"
        } else {
            "/models/b.gguf"
        });
        let mut strata = scanned(if cfg!(windows) {
            r"D:\models\c.strata"
        } else {
            "/models/c.strata"
        });
        strata.arch.clear();
        let result = add_scanned_models(
            &mut store,
            vec![first, second, strata],
            &Config::default(),
            &[],
        );
        assert_eq!(result.added_names.len(), 3);
        assert_eq!(store.models[1].port, "8093");
        assert_eq!(store.models[2].port, "8094");
        assert_eq!(store.models[3].port, "8192");
    }

    #[test]
    fn name_allocator_skips_case_insensitive_existing_suffixes() {
        let models = vec![
            LlamaModel {
                name: "Model".into(),
                ..Default::default()
            },
            LlamaModel {
                name: "model (2)".into(),
                ..Default::default()
            },
        ];
        assert_eq!(available_model_name(&models, "model"), "model (3)");
        assert_eq!(available_model_name(&models, "other"), "other");
    }
}
