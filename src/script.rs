//! 模型脚本扫描、解析与启停。

use std::path::{Path, PathBuf};
use std::process::Command;

/// 脚本目录（相对可执行文件所在目录）
pub const SCRIPTS_DIR: &str = "scripts";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScriptKind {
    Llama,
    Strata,
    Sd,
    Diffusers,
}

impl ScriptKind {
    pub fn label(&self) -> &'static str {
        match self {
            ScriptKind::Llama => "llama.cpp",
            ScriptKind::Strata => "Strata",
            ScriptKind::Sd => "出图",
            ScriptKind::Diffusers => "diffusers",
        }
    }
    pub fn from_str(s: &str) -> Self {
        match s {
            "strata" => ScriptKind::Strata,
            "sd" | "saya" => ScriptKind::Sd,
            "diffusers" => ScriptKind::Diffusers,
            _ => ScriptKind::Llama,
        }
    }
}

#[derive(Clone)]
pub struct ModelScript {
    pub num: String,
    pub name: String,
    pub kind: ScriptKind,
    pub port: String,
    pub path: PathBuf,
    pub running: bool,
    pub model_files: Vec<String>,
}

impl ModelScript {
    pub fn details(&self) -> Vec<(String, String)> {
        let mut v = Vec::new();
        v.push(("脚本".to_string(), self.path.display().to_string()));
        v.push(("编号".to_string(), self.num.clone()));
        v
    }
}

/// 扫描 scripts 目录，解析所有模型脚本。
pub fn scan_scripts() -> Vec<ModelScript> {
    let dir = scripts_dir();
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(_) => return out,
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().map(|e| e == "sh").unwrap_or(false))
        .collect();
    paths.sort();

    for path in paths {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        // 只处理 NN-xxx.sh 格式（两位数字开头）
        let num: String = name.chars().take(2).collect();
        if num.len() != 2 || !num.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let content = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(_) => continue,
        };
        // 解析元数据
        let kind = parse_meta(&content, "@kind")
            .as_deref()
            .map(ScriptKind::from_str)
            .unwrap_or(ScriptKind::Llama);
        let label = parse_meta(&content, "@name").unwrap_or_else(|| name[3..].trim_end_matches(".sh").to_string());
        let port = parse_port(&content).unwrap_or_else(|| "8080".to_string());
        let model_files = extract_model_files(&content);
        out.push(ModelScript {
            num,
            name: label,
            kind,
            port,
            path,
            running: false,
            model_files,
        });
    }
    out
}

fn scripts_dir() -> PathBuf {
    // 1. 环境变量优先（可手动指定）
    if let Ok(dir) = std::env::var("AI_SCRIPTS_DIR") {
        let p = PathBuf::from(dir);
        if p.is_dir() {
            return p;
        }
    }
    // 2. 从当前可执行文件逐级向上找含 scripts/ 的目录
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("."));
    let mut cur = exe.parent().map(|p| p.to_path_buf());
    while let Some(dir) = cur {
        let cand = dir.join(SCRIPTS_DIR);
        if cand.is_dir() {
            return cand;
        }
        cur = dir.parent().map(|p| p.to_path_buf());
    }
    // 3. 兜底：当前工作目录 + 常见项目根
    for base in [".", "/mnt/raid0/AI", "../..", "../../.."] {
        let p = PathBuf::from(base).join(SCRIPTS_DIR);
        if p.is_dir() {
            return p;
        }
    }
    PathBuf::from(SCRIPTS_DIR)
}

fn parse_meta(content: &str, key: &str) -> Option<String> {
    for line in content.lines() {
        let line = line.trim().trim_start_matches('#').trim();
        if let Some(rest) = line.strip_prefix(key) {
            return Some(rest.trim().to_string());
        }
    }
    None
}

fn parse_port(content: &str) -> Option<String> {
    // 优先读 @port 元数据
    if let Some(p) = parse_meta(content, "@port") {
        if p.chars().all(|c| c.is_ascii_digit()) {
            return Some(p);
        }
    }
    // 找 PORT=xxx
    for line in content.lines() {
        let line = line.trim();
        if line.starts_with("PORT=") {
            let v = line.trim_start_matches("PORT=").trim();
            // 去掉引号
            let v = v.trim_matches('"').trim_matches('\'');
            // 处理 ${SAYA_PORT:-8081} 这种
            if v.contains(":-") {
                if let Some(start) = v.rfind(":-") {
                    let num = v[start + 2..].trim_matches('}');
                    if num.chars().all(|c| c.is_ascii_digit()) {
                        return Some(num.to_string());
                    }
                }
            } else if v.chars().all(|c| c.is_ascii_digit()) {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn extract_model_files(content: &str) -> Vec<String> {
    let mut files = Vec::new();
    for line in content.lines() {
        let line = line.trim();
        for key in ["MODEL=", "MMPROJ=", "MTP=", "DIFFUSION=", "LLM=", "VAE=", "LORA_FILE="] {
            if line.starts_with(key) {
                let v = line.trim_start_matches(key).trim().trim_matches('"').trim_matches('\'');
                if let Some(name) = Path::new(v).file_name().and_then(|n| n.to_str()) {
                    if name.ends_with(".gguf") || name.ends_with(".safetensors") || name.ends_with(".bin") {
                        files.push(name.to_string());
                    }
                }
            }
        }
    }
    files
}

/// 判断脚本是否在运行：端口监听 + 模型文件指纹。
pub fn is_running(s: &ModelScript, procs: &str) -> bool {
    if !port_listening(&s.port) {
        return false;
    }
    if !s.model_files.is_empty() {
        return s.model_files.iter().all(|f| procs.contains(f.as_str()));
    }
    // 无模型文件时按类型判断
    match s.kind {
        ScriptKind::Strata => procs.contains("strata"),
        ScriptKind::Sd => procs.contains("sd-server") || procs.contains("_saya-proxy"),
        ScriptKind::Diffusers => procs.contains("serve_saya.py"),
        ScriptKind::Llama => procs.contains("llama-server"),
    }
}

fn port_listening(port: &str) -> bool {
    let out = Command::new("ss")
        .args(["-ltn"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    out.contains(&format!(":{} ", port))
}

/// 启动脚本：先停掉其他正在运行的（互斥）。
pub fn start_script(s: &ModelScript, all: &[ModelScript]) -> String {
    // 停掉其他正在运行的
    let mut stopped = Vec::new();
    for other in all {
        if other.num != s.num && other.running {
            stop_script(other);
            stopped.push(other.num.clone());
        }
    }
    let out = Command::new("bash")
        .arg(&s.path)
        .env("AI_IN_TERMINAL", "1")
        .spawn();
    match out {
        Ok(_) => {
            if stopped.is_empty() {
                format!("已启动 {} 号", s.num)
            } else {
                format!("已启动 {} 号（停掉 {}）", s.num, stopped.join(","))
            }
        }
        Err(e) => format!("启动失败：{}", e),
    }
}

/// 停止脚本。
pub fn stop_script(s: &ModelScript) -> String {
    let out = Command::new("bash")
        .arg(&s.path)
        .arg("--stop")
        .output();
    match out {
        Ok(o) if o.status.success() => format!("已停止 {} 号", s.num),
        _ => {
            // 兜底：直接 pkill
            match s.kind {
                ScriptKind::Strata => {
                    let _ = Command::new("pkill").args(["-f", "strata-host"]).output();
                }
                ScriptKind::Sd | ScriptKind::Diffusers => {
                    let _ = Command::new("pkill").args(["-f", "sd-server"]).output();
                    let _ = Command::new("pkill").args(["-f", "_saya-proxy.py"]).output();
                    let _ = Command::new("pkill").args(["-f", "serve_saya.py"]).output();
                }
                ScriptKind::Llama => {
                    let _ = Command::new("pkill")
                        .args(["-f", &format!("llama-server .*--port {}", s.port)])
                        .output();
                }
            }
            format!("已停止 {} 号", s.num)
        }
    }
}

/// 一键组合：调用 50-一键脚本。
pub fn combo(mode: &str) -> String {
    let arg = match mode {
        "all" => "",
        "chat" => "--chat-only",
        "draw" => "--draw-only",
        "stop" => "--stop",
        "status" => "--status",
        _ => "",
    };
    let script = scripts_dir().parent().map(|p| p.join("50-一键-聊天加自拍.sh"));
    let script = match script {
        Some(p) if p.exists() => p,
        _ => {
            // 兜底：从旧目录找
            let old = std::path::PathBuf::from("/home/hermit/Desktop/AI/50-一键-聊天加自拍.sh");
            if old.exists() {
                old
            } else {
                return "找不到 50-一键脚本".to_string();
            }
        }
    };
    let mut cmd = Command::new("bash");
    cmd.arg(&script).env("AI_IN_TERMINAL", "1");
    if !arg.is_empty() {
        cmd.arg(arg);
    }
    match cmd.output() {
        Ok(_o) => format!("一键组合 {} 完成", mode),
        Err(e) => format!("失败：{}", e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_scan() {
        let scripts = scan_scripts();
        println!("扫描到 {} 个脚本", scripts.len());
        assert!(scripts.len() >= 20, "应该扫描到至少 20 个脚本");
        for s in &scripts {
            println!("  {} [{}] :{}  {}", s.num, s.kind.label(), s.port, s.name);
        }
    }
}
