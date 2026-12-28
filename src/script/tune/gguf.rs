//! GGUF 元数据解析、llama-bench 基准测试、显存估算与模型库自动调优。

use super::*;
use std::io::Seek;
use std::path::{Path, PathBuf};

/// 基准测试单组结果。
#[derive(Clone, Debug)]
pub struct BenchPoint {
    pub label: String,
    pub ngl: i32,
    pub fa: String,
    pub tps: f64, // tokens per second（tg 生成速度）
}

/// 从脚本中推断 llama-server 所在目录（用于外部导入的 .bat 未设 LLAMA_DIR 时定位同目录的 llama-bench）。
fn infer_llama_dir_from_content(content: &str, script_dir: Option<&Path>) -> Option<PathBuf> {
    for line in content.lines() {
        if is_script_comment(line) {
            continue;
        }
        for tok in split_cmd_tokens(line) {
            let expanded = expand_script_vars(&tok, content, script_dir);
            let low = expanded.to_ascii_lowercase();
            if low.ends_with("llama-server.exe") || low.ends_with("llama-server") {
                if let Some(parent) = Path::new(&expanded).parent() {
                    if !parent.as_os_str().is_empty() {
                        return Some(parent.to_path_buf());
                    }
                }
            }
        }
    }
    None
}

/// 实测基准优化：跑 llama-bench 测多组参数，返回结果列表（按 tps 降序）。
/// 返回 None 表示无法获取模型路径或找不到 llama-bench。
pub fn bench_optimize(s: &ModelScript, configured_llama_dir: &str) -> Option<Vec<BenchPoint>> {
    let content = s.read_content();
    let model = extract_model_path_in(&content, s.path.parent())?;
    let exe = if is_windows() { "llama-bench.exe" } else { "llama-bench" };

    // llama-bench 路径：优先用设置页 / current.txt 解析出的目录，其次脚本内的 LLAMA_DIR，
    // 再次从命令行中的 llama-server 路径推断同目录，最后回落 PATH
    let llama_bin = {
        let cfg_dir = configured_llama_dir.trim();
        if !cfg_dir.is_empty() {
            std::path::Path::new(cfg_dir).join(exe).display().to_string()
        } else if let Some(dir) = extract_var(&content, "LLAMA_DIR").filter(|d| !d.trim().is_empty()) {
            let expanded = expand_script_vars(&dir, &content, s.path.parent());
            std::path::Path::new(expanded.trim()).join(exe).display().to_string()
        } else if let Some(dir) = infer_llama_dir_from_content(&content, s.path.parent()) {
            dir.join(exe).display().to_string()
        } else {
            exe.to_string()
        }
    };

    // 测试矩阵：ngl 99（全 GPU）配 fa on/off，ngl 0（纯 CPU）对照
    let combos: Vec<(i32, &str)> = vec![
        (99, "on"),
        (99, "off"),
        (0, "on"),
    ];

    let mut results = Vec::new();
    for (ngl, fa) in combos {
        let label = if ngl == 99 {
            format!("GPU(ngl99) fa={}", fa)
        } else {
            format!("CPU(ngl0) fa={}", fa)
        };
        let mut cmd = crate::proc::hidden(&llama_bin);
        cmd.arg("-m").arg(&model)
            .arg("-ngl").arg(ngl.to_string())
            .arg("-fa").arg(fa)
            .arg("-n").arg("128")
            .arg("-p").arg("256")
            .arg("-r").arg("1")
            .arg("--no-warmup");
        let (ok, stdout) = crate::system::run_cmd_timeout(
            cmd,
            std::time::Duration::from_secs(90),
            false,
        );
        if !ok && stdout.is_empty() {
            continue;
        }
        let tps = parse_bench_tg(&stdout);
        if tps <= 0.0 {
            continue;
        }
        results.push(BenchPoint {
            label,
            ngl,
            fa: fa.to_string(),
            tps,
        });
    }

    if results.is_empty() {
        return None;
    }
    // 按 tps 降序
    results.sort_by(|a, b| b.tps.partial_cmp(&a.tps).unwrap_or(std::cmp::Ordering::Equal));
    Some(results)
}

// ============ GGUF 头解析：算 KV cache 好定 ctx ============

/// GGUF `general.file_type` 枚举值 → 人类可读量化名称（对齐 llama.cpp `LLAMA_FTYPE_*`）。
pub fn gguf_file_type_name(ft: u32) -> Option<&'static str> {
    Some(match ft {
        0 => "F32",
        1 => "F16",
        2 => "Q4_0",
        3 => "Q4_1",
        7 => "Q8_0",
        8 => "Q5_0",
        9 => "Q5_1",
        10 => "Q2_K",
        11 => "Q3_K_S",
        12 => "Q3_K_M",
        13 => "Q3_K_L",
        14 => "Q4_K_S",
        15 => "Q4_K_M",
        16 => "Q5_K_S",
        17 => "Q5_K_M",
        18 => "Q6_K",
        19 => "IQ2_XXS",
        20 => "IQ2_XS",
        21 => "Q2_K_S",
        22 => "IQ3_XS",
        23 => "IQ3_XXS",
        24 => "IQ1_S",
        25 => "IQ4_NL",
        26 => "IQ3_S",
        27 => "IQ3_M",
        28 => "IQ2_S",
        29 => "IQ2_M",
        30 => "IQ4_XS",
        31 => "IQ1_M",
        32 => "BF16",
        36 => "TQ1_0",
        37 => "TQ2_0",
        38 => "MXFP4_MOE",
        _ => return None,
    })
}

/// GGUF 头里挑出来的模型规格与 KV cache 估算参数。
#[derive(Clone, Default)]
pub struct GgufMeta {
    /// general.architecture，比如 qwen4exp / qwen35 / qwen35moe / gemma4 / hy_v3
    pub arch: String,
    /// general.name（模型官方名，导入 Ollama blob 或重命名后也能识别原名）
    pub name: String,
    /// general.size_label（参数规模标签，如 35B-A3B / 8B / 72B）
    pub size_label: String,
    /// general.file_type（GGUF 量化类型编号）
    pub file_type: Option<u32>,
    /// general.organization 或 general.author
    pub organization: String,
    /// general.license
    pub license: String,
    pub block_count: u64,
    pub head_count: u64,
    pub head_count_kv: u64,
    pub embedding_length: u64,
    pub feed_forward_length: u64,
    pub context_length: u64,
    /// 显式给的 key/value 维度（Qwen 这类会给，比 embedding/heads 更准）
    pub key_length: u64,
    pub value_length: u64,
    /// 混合注意力模型（Qwen3.5 这类）：每隔 N 层才有一层全注意力，只有这些层占 KV
    pub full_attention_interval: u64,
    /// 滑动窗口注意力大小（如 Mistral / Gemma 的 sliding_window）
    pub sliding_window: u64,
    /// RoPE 旋转位置编码基频（`<arch>.rope.freq_base`）
    pub rope_freq_base: f32,
    /// 词表大小（优先取 `<arch>.vocab_size` 或 `tokenizer.ggml.tokens` 数组长度）
    pub vocab_size: u64,
    /// MoE 模型总专家数与每 token 激活专家数（如 Qwen4 128 专家 / 8 激活）
    pub expert_count: u64,
    pub expert_used_count: u64,
    /// GGUF 张量总数、是否内置聊天模板及模板正文（上限 64 KiB）
    pub tensor_count: u64,
    pub has_chat_template: bool,
    pub chat_template: String,
}

impl GgufMeta {
    /// 解析后的量化名称（来自 `general.file_type`）。
    pub fn quant_name(&self) -> Option<&'static str> {
        self.file_type.and_then(gguf_file_type_name)
    }

    /// 每 token 的 KV cache 字节数（f16 存 K 和 V，各一份）。
    pub fn kv_bytes_per_token(&self) -> u64 {
        if self.block_count == 0
            || self.head_count_kv == 0
            || self.head_count == 0
            || self.embedding_length == 0
        {
            return 0;
        }
        let head_dim = self.embedding_length / self.head_count;
        let k = if self.key_length > 0 { self.key_length } else { head_dim };
        let v = if self.value_length > 0 { self.value_length } else { head_dim };
        // 混合注意力：每 full_attention_interval 层至少有 1 层全注意力存 KV（向上取整避免低估或归零）
        let layers = if self.full_attention_interval > 0 {
            self.block_count.div_ceil(self.full_attention_interval)
        } else {
            self.block_count
        };
        if layers == 0 {
            return 0;
        }
        // k + v 两份，每份 f16 两个字节（防损坏 GGUF 头部超大数值触发溢出）
        k.checked_add(v)
            .and_then(|kv| layers.checked_mul(self.head_count_kv)?.checked_mul(kv)?.checked_mul(2))
            .unwrap_or(0)
    }
}

struct GgufReader<R: std::io::Read + std::io::Seek> {
    r: R,
    file_len: u64,
}

impl<R: std::io::Read + std::io::Seek> GgufReader<R> {
    fn take_exact(&mut self, buf: &mut [u8]) -> Option<()> {
        self.r.read_exact(buf).ok()
    }
    fn skip_bytes(&mut self, n: u64) -> Option<()> {
        let pos = self.r.stream_position().ok()?;
        let end = pos.checked_add(n)?;
        if end > self.file_len {
            return None;
        }
        let off = i64::try_from(n).ok()?;
        self.r.seek_relative(off).ok()
    }
    fn u8(&mut self) -> Option<u8> {
        let mut b = [0u8; 1];
        self.take_exact(&mut b)?;
        Some(b[0])
    }
    fn i8(&mut self) -> Option<i8> {
        self.u8().map(|v| v as i8)
    }
    fn u16(&mut self) -> Option<u16> {
        let mut b = [0u8; 2];
        self.take_exact(&mut b)?;
        Some(u16::from_le_bytes(b))
    }
    fn i16(&mut self) -> Option<i16> {
        let mut b = [0u8; 2];
        self.take_exact(&mut b)?;
        Some(i16::from_le_bytes(b))
    }
    fn u32(&mut self) -> Option<u32> {
        let mut b = [0u8; 4];
        self.take_exact(&mut b)?;
        Some(u32::from_le_bytes(b))
    }
    fn i32(&mut self) -> Option<i32> {
        let mut b = [0u8; 4];
        self.take_exact(&mut b)?;
        Some(i32::from_le_bytes(b))
    }
    fn f32(&mut self) -> Option<f32> {
        let mut b = [0u8; 4];
        self.take_exact(&mut b)?;
        Some(f32::from_le_bytes(b))
    }
    fn u64(&mut self) -> Option<u64> {
        let mut b = [0u8; 8];
        self.take_exact(&mut b)?;
        Some(u64::from_le_bytes(b))
    }
    fn i64(&mut self) -> Option<i64> {
        let mut b = [0u8; 8];
        self.take_exact(&mut b)?;
        Some(i64::from_le_bytes(b))
    }
    fn f64(&mut self) -> Option<f64> {
        let mut b = [0u8; 8];
        self.take_exact(&mut b)?;
        Some(f64::from_le_bytes(b))
    }
    fn string(&mut self) -> Option<String> {
        let n = self.u64()?;
        // 单个字符串上限 16 MiB，且必须在分配前校验不超过文件剩余字节，避免截断文件触发无效巨额分配
        let pos = self.r.stream_position().ok()?;
        if n > 16 * 1024 * 1024 || pos.checked_add(n)? > self.file_len {
            return None;
        }
        let mut b = vec![0u8; n as usize];
        self.take_exact(&mut b)?;
        Some(String::from_utf8_lossy(&b).to_string())
    }
    fn scalar_size(ty: u32) -> Option<u64> {
        match ty {
            0 | 1 | 7 => Some(1),
            2 | 3 => Some(2),
            4..=6 => Some(4),
            10..=12 => Some(8),
            _ => None,
        }
    }
    /// 按 GGUF 的类型编号跳过一段值（标量数组直接 O(1) seek，嵌套数组限制深度防栈溢出）。
    fn skip(&mut self, ty: u32, depth: u8) -> Option<()> {
        if depth > 8 {
            return None;
        }
        if let Some(sz) = Self::scalar_size(ty) {
            return self.skip_bytes(sz);
        }
        match ty {
            8 => {
                let n = self.u64()?;
                if n > 64 * 1024 * 1024 {
                    return None;
                }
                self.skip_bytes(n)?;
            }
            9 => {
                let et = self.u32()?;
                let n = self.u64()?;
                if let Some(sz) = Self::scalar_size(et) {
                    let bytes = n.checked_mul(sz)?;
                    self.skip_bytes(bytes)?;
                } else {
                    if n > 2_000_000 {
                        return None;
                    }
                    for _ in 0..n {
                        self.skip(et, depth + 1)?;
                    }
                }
            }
            _ => return None,
        }
        Some(())
    }
}

/// 只流式读取 gguf 头部的 metadata（不加载权重，也不再预分配 64MB 缓冲）。失败返回 None。
///
/// 注意 key 的前缀跟着 `general.architecture` 走：先收集数值/浮点 KV 再按 `<arch>.<字段>` 匹配，
/// 即使 `general.architecture` 出现在后方也能正确读取。
pub fn read_gguf_meta(path: &str) -> Option<GgufMeta> {
    let fmeta = std::fs::metadata(path).ok()?;
    if !fmeta.is_file() {
        return None;
    }
    let f = std::fs::File::open(path).ok()?;
    let mut c = GgufReader {
        r: std::io::BufReader::with_capacity(64 * 1024, f),
        file_len: fmeta.len(),
    };
    let mut magic = [0u8; 4];
    c.take_exact(&mut magic)?;
    if &magic != b"GGUF" {
        return None;
    }
    let version = c.u32()?;
    if !(2..=3).contains(&version) {
        return None;
    }
    let tensor_count = c.u64()?;
    let kv_count = c.u64()?;
    if kv_count > 65_536 {
        return None;
    }

    let mut arch = String::new();
    let mut general_name = String::new();
    let mut size_label = String::new();
    let mut organization = String::new();
    let mut license = String::new();
    let mut file_type: Option<u32> = None;
    let mut tokens_vocab: u64 = 0;
    let mut has_chat_template = false;
    let mut chat_template = String::new();
    let mut nums: Vec<(String, u64)> = Vec::new();
    let mut floats: Vec<(String, f32)> = Vec::new();
    for _ in 0..kv_count {
        let key = c.string()?;
        let ty = c.u32()?;
        let mut num: Option<u64> = None;
        let mut flt: Option<f32> = None;
        let mut arr_max: Option<u64> = None;
        match ty {
            0 => num = Some(c.u8()? as u64),
            1 => num = u64::try_from(c.i8()?).ok(),
            2 => num = Some(c.u16()? as u64),
            3 => num = u64::try_from(c.i16()?).ok(),
            4 => num = Some(c.u32()? as u64),
            5 => num = u64::try_from(c.i32()?).ok(),
            6 => {
                let v = c.f32()?;
                if v.is_finite() && v > 0.0 {
                    flt = Some(v);
                }
            }
            10 => num = Some(c.u64()?),
            11 => num = u64::try_from(c.i64()?).ok(),
            12 => {
                let v = c.f64()? as f32;
                if v.is_finite() && v > 0.0 {
                    flt = Some(v);
                }
            }
            8 => {
                match key.as_str() {
                    "general.architecture" => arch = c.string()?,
                    "general.name" => general_name = c.string()?,
                    "general.size_label" => size_label = c.string()?,
                    "general.organization" => organization = c.string()?,
                    "general.author" => {
                        let a = c.string()?;
                        if organization.is_empty() {
                            organization = a;
                        }
                    }
                    "general.license" => license = c.string()?,
                    "tokenizer.chat_template" => {
                        has_chat_template = true;
                        let n = c.u64()?;
                        let pos = c.r.stream_position().ok()?;
                        if pos.checked_add(n)? > c.file_len {
                            return None;
                        }
                        if n <= 65_536 {
                            let mut b = vec![0u8; n as usize];
                            c.take_exact(&mut b)?;
                            chat_template = String::from_utf8_lossy(&b).to_string();
                        } else if n <= 64 * 1024 * 1024 {
                            c.skip_bytes(n)?;
                        } else {
                            return None;
                        }
                    }
                    _ => {
                        c.skip(8, 0)?;
                    }
                }
                continue;
            }
            9 => {
                // head_count_kv / full_attention_interval 这类有时是每层一个值的数组，取最大值；
                // tokenizer.ggml.tokens 顺便记录数组长度作为词表大小，避免额外分配字符串内存。
                let et = c.u32()?;
                let n = c.u64()?;
                if key == "tokenizer.ggml.tokens" && n > 0 {
                    tokens_vocab = n;
                }
                if matches!(et, 2 | 4 | 5 | 10 | 11) && n <= 4096 {
                    for _ in 0..n {
                        let v_opt = match et {
                            2 => Some(c.u16()? as u64),
                            4 => Some(c.u32()? as u64),
                            5 => u64::try_from(c.i32()?).ok(),
                            10 => Some(c.u64()?),
                            11 => u64::try_from(c.i64()?).ok(),
                            _ => None,
                        };
                        if let Some(v) = v_opt {
                            arr_max = Some(arr_max.map_or(v, |m: u64| m.max(v)));
                        }
                    }
                } else if let Some(sz) = GgufReader::<std::io::BufReader<std::fs::File>>::scalar_size(et) {
                    let bytes = n.checked_mul(sz)?;
                    c.skip_bytes(bytes)?;
                } else {
                    if n > 2_000_000 {
                        return None;
                    }
                    for _ in 0..n {
                        c.skip(et, 1)?;
                    }
                }
            }
            _ => {
                c.skip(ty, 0)?;
            }
        }
        if key == "general.file_type" {
            if let Some(v) = num.and_then(|n| u32::try_from(n).ok()) {
                file_type = Some(v);
            }
            continue;
        }
        if let Some(v) = num.or(arr_max) {
            nums.push((key, v));
        } else if let Some(v) = flt {
            floats.push((key, v));
        }
    }

    let mut meta = GgufMeta::default();
    let prefix = if arch.is_empty() {
        String::new()
    } else {
        format!("{}.", arch)
    };
    for (key, n) in nums {
        let suffix = if prefix.is_empty() {
            key.as_str()
        } else if let Some(rest) = key.strip_prefix(&prefix) {
            rest
        } else {
            continue;
        };
        match suffix {
            "block_count" => meta.block_count = n,
            "attention.head_count" => meta.head_count = n,
            "attention.head_count_kv" => meta.head_count_kv = n,
            "embedding_length" => meta.embedding_length = n,
            "feed_forward_length" => meta.feed_forward_length = n,
            "context_length" => meta.context_length = n,
            "attention.key_length" => meta.key_length = n,
            "attention.value_length" => meta.value_length = n,
            "full_attention_interval" => meta.full_attention_interval = n,
            "attention.sliding_window" => meta.sliding_window = n,
            "vocab_size" => meta.vocab_size = n,
            "expert_count" => meta.expert_count = n,
            "expert_used_count" => meta.expert_used_count = n,
            _ => {}
        }
    }
    for (key, f) in floats {
        let suffix = if prefix.is_empty() {
            key.as_str()
        } else if let Some(rest) = key.strip_prefix(&prefix) {
            rest
        } else {
            continue;
        };
        if suffix == "rope.freq_base" {
            meta.rope_freq_base = f;
        }
    }
    meta.arch = arch;
    meta.name = general_name;
    meta.size_label = size_label;
    meta.file_type = file_type;
    meta.organization = organization;
    meta.license = license;
    if meta.vocab_size == 0 {
        meta.vocab_size = tokens_vocab;
    }
    meta.tensor_count = tensor_count;
    meta.has_chat_template = has_chat_template;
    meta.chat_template = chat_template;
    if meta.arch.is_empty()
        && meta.name.is_empty()
        && meta.block_count == 0
        && meta.head_count == 0
    {
        return None;
    }
    // 老模型可能缺 head_count_kv，退化成 MHA
    if meta.head_count_kv == 0 {
        meta.head_count_kv = meta.head_count;
    }
    Some(meta)
}


#[cfg(not(target_os = "macos"))]
fn query_nvidia_smi_vram_mb() -> Option<(u64, u64)> {
    let (ok, text) = crate::system::run_nvidia_smi_timeout(
        &[
            "--query-gpu=memory.used,memory.total",
            "--format=csv,noheader,nounits",
        ],
        std::time::Duration::from_secs(5),
    );
    if ok || !text.is_empty() {
        let mut sum_used = 0u64;
        let mut sum_total = 0u64;
        let mut found = false;
        for line in text.lines() {
            let mut it = line.split(',');
            if let (Some(u), Some(t)) = (
                it.next().and_then(|s| s.trim().parse::<u64>().ok()),
                it.next().and_then(|s| s.trim().parse::<u64>().ok()),
            ) {
                if t > 0 {
                    sum_used = sum_used.saturating_add(u);
                    sum_total = sum_total.saturating_add(t);
                    found = true;
                }
            }
        }
        if found {
            return Some((sum_used, sum_total));
        }
    }
    None
}

/// 显存（MB）：返回 (已用, 总共)。
pub(in crate::script) fn vram_mb() -> Option<(u64, u64)> {
    #[cfg(target_os = "windows")]
    {
        if let Some(v) = query_nvidia_smi_vram_mb() {
            return Some(v);
        }
        // 非 NVIDIA 显卡（AMD/Intel）兜底：优先读 64 位注册表 qwMemorySize（避免 WMI AdapterRAM 32 位 4GB 截断），
        // 缺失时再回退 Win32_VideoController.AdapterRAM。
        let ps_cmd = "\
$bytes = [uint64]0; \
try { \
  $reg = Get-ItemProperty 'HKLM:\\SYSTEM\\ControlSet001\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0*' -ErrorAction SilentlyContinue; \
  foreach ($item in $reg) { \
    $v = $item.'HardwareInformation.qwMemorySize'; \
    if ($null -eq $v) { continue }; \
    $b = [uint64]0; \
    if ($v -is [byte[]]) { \
      if ($v.Length -ge 8) { $b = [BitConverter]::ToUInt64($v, 0) } \
      elseif ($v.Length -ge 4) { $b = [uint64][BitConverter]::ToUInt32($v, 0) } \
    } else { \
      try { $b = [uint64]$v } catch {} \
    }; \
    if ($b -gt $bytes) { $bytes = $b } \
  } \
} catch {}; \
if ($bytes -le 0) { \
  try { \
    $vc = Get-CimInstance Win32_VideoController -ErrorAction SilentlyContinue | Where-Object { $_.AdapterRAM -gt 0 }; \
    if ($vc) { $bytes = [uint64](($vc | Measure-Object -Property AdapterRAM -Maximum).Maximum) } \
  } catch {} \
}; \
if ($bytes -gt 0) { Write-Output $bytes }";
        let mut ps = crate::proc::hidden(crate::proc::sys_tool("powershell"));
        ps.args(["-NoProfile", "-NonInteractive", "-Command", ps_cmd]);
        let (ps_ok, ps_out) = crate::system::run_cmd_timeout(
            ps,
            std::time::Duration::from_secs(5),
            false,
        );
        if ps_ok || !ps_out.is_empty() {
            let max_bytes = ps_out
                .lines()
                .filter_map(|l| l.trim().parse::<u64>().ok())
                .max()
                .unwrap_or(0);
            let total_mb = max_bytes / (1024 * 1024);
            if total_mb >= 512 {
                return Some((0, total_mb));
            }
        }
        None
    }
    #[cfg(target_os = "macos")]
    {
        // Apple Silicon / macOS 统一内存：按物理内存的 75% 作为 Metal 推荐工作集上限估算
        let (used_mb, total_mb) = crate::system::macos_memory_mb()?;
        let gpu_budget = (total_mb * 3 / 4).max(1);
        Some((used_mb.min(gpu_budget), gpu_budget))
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        if let Some(v) = query_nvidia_smi_vram_mb() {
            return Some(v);
        }
        let mut sum_used = 0u64;
        let mut sum_total = 0u64;
        let mut found = false;
        for card in 0..8 {
            let u = format!("/sys/class/drm/card{}/device/mem_info_vram_used", card);
            let t = format!("/sys/class/drm/card{}/device/mem_info_vram_total", card);
            if let (Ok(u), Ok(t)) = (std::fs::read_to_string(&u), std::fs::read_to_string(&t)) {
                if let (Ok(u), Ok(t)) = (u.trim().parse::<u64>(), t.trim().parse::<u64>()) {
                    if t > 0 {
                        sum_used = sum_used.saturating_add(u / 1048576);
                        sum_total = sum_total.saturating_add(t / 1048576);
                        found = true;
                    }
                }
            }
        }
        if found {
            return Some((sum_used, sum_total));
        }
        None
    }
}

/// CPU 物理核数（不是超线程数，llama.cpp 用物理核最快；进程内 OnceLock 缓存避免反复起 PowerShell）。
pub fn physical_cores() -> usize {
    static CORES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *CORES.get_or_init(|| {
        #[cfg(target_os = "windows")]
        {
            let mut cmd = crate::proc::hidden(sys_tool("powershell"));
            cmd.args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "(Get-CimInstance Win32_Processor | Measure-Object -Property NumberOfCores -Sum).Sum",
            ]);
            let (_, out) = crate::system::run_cmd_timeout(
                cmd,
                std::time::Duration::from_secs(5),
                false,
            );
            if let Ok(n) = out.trim().parse::<usize>() {
                if n > 0 {
                    return n;
                }
            }
        }
        #[cfg(target_os = "macos")]
        {
            let mut cmd = crate::proc::hidden("sysctl");
            cmd.args(["-n", "hw.physicalcpu"]);
            let (_, out) = crate::system::run_cmd_timeout(
                cmd,
                std::time::Duration::from_secs(3),
                false,
            );
            if let Ok(n) = out.trim().parse::<usize>() {
                if n > 0 {
                    return n;
                }
            }
        }
        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        {
            if let Ok(entries) = std::fs::read_dir("/sys/devices/system/cpu") {
                let mut cores = std::collections::HashSet::new();
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    let name = name.to_string_lossy();
                    if let Some(rest) = name.strip_prefix("cpu") {
                        if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
                            let topo = entry.path().join("topology");
                            if let (Ok(pkg), Ok(core)) = (
                                std::fs::read_to_string(topo.join("physical_package_id")),
                                std::fs::read_to_string(topo.join("core_id")),
                            ) {
                                let pkg = pkg.trim();
                                let core = core.trim();
                                if !pkg.is_empty() && !core.is_empty() {
                                    cores.insert((pkg.to_string(), core.to_string()));
                                }
                            }
                        }
                    }
                }
                if !cores.is_empty() {
                    return cores.len();
                }
            }
            if let Ok(t) = std::fs::read_to_string("/proc/cpuinfo") {
                let n = t
                    .lines()
                    .filter(|l| l.starts_with("cpu cores"))
                    .filter_map(|l| l.split(':').nth(1))
                    .filter_map(|v| v.trim().parse::<usize>().ok())
                    .max()
                    .unwrap_or(0);
                if n > 0 {
                    return n;
                }
            }
        }
        std::thread::available_parallelism()
            .map(|n| (n.get() / 2).max(1))
            .unwrap_or(4)
    })
}

/// 按显存余量估一个能塞下的 ctx（取 2 的幂，且不超过模型训练长度；分片模型自动累计全部分片体积）。
pub(in crate::script) fn estimate_ctx(model_path: &str, meta: &GgufMeta) -> String {
    let kv = meta.kv_bytes_per_token();
    let file_size = crate::ui::total_model_file_size(Path::new(model_path));
    let Some((used, total)) = vram_mb() else {
        return String::new();
    };
    if kv == 0 {
        return String::new();
    }
    // 当前占用里含桌面/浏览器，按调优时的实测占用留出来
    let free = total.saturating_sub(used).saturating_mul(1024 * 1024);
    // 权重按 1.1 倍（激活/量化开销）；再留 3GB 给 CUDA context / compute buffer
    // （实测 9B Q4 + 262144 ctx 会把 20GB 卡吃到 19.5GB，必须留足余量）
    let usable = free
        .saturating_sub(file_size.saturating_add(file_size / 10))
        .saturating_sub(3 * 1024 * 1024 * 1024);
    // 再打 85 折，避免刚好卡在边界上导致启动即 OOM
    let usable = usable.saturating_mul(85) / 100;
    let cap = if meta.context_length > 0 {
        meta.context_length.min(262144)
    } else {
        262144
    };
    if cap < 2048 {
        return cap.to_string();
    }
    let ctx = (usable / kv).min(cap);
    // 取不超过它的最大 2 的幂，夹在 2048..cap
    let mut pow = 2048u64;
    while pow * 2 <= ctx && pow * 2 <= cap {
        pow *= 2;
    }
    pow.clamp(2048, cap).to_string()
}

/// 实时估算模型推理显存占用（返回 `(权重含开销字节, KV缓存字节, 合计含运行缓冲字节)`）。
///
/// - `kv_quant`: `f16` / `bf16` (1.0×), `q8_0` / `int8` / `fp8` / `k8v8` (0.5×), `k8v4` (0.375×),
///   `q5_0` / `q5_1` (0.34375×), `q4_0` / `q4_1` / `iq4_nl` (0.25×)；其余默认按 `f16` (1.0×)。
/// - `kv_unified`: 开启统一 KV 池时按 1 份计算，关闭时乘以并发槽数 `parallel`。
pub fn estimate_vram_usage(
    weight_bytes: u64,
    kv_bytes_per_token_f16: u64,
    ctx_tokens: u64,
    kv_quant: &str,
    parallel: u64,
    kv_unified: bool,
) -> (u64, u64, u64) {
    let weight_overhead = weight_bytes.saturating_add(weight_bytes / 10);
    let (num, den): (u64, u64) = match kv_quant.trim().to_ascii_lowercase().as_str() {
        "q8_0" | "int8" | "fp8" | "f8_e4m3" | "k8v8" => (1, 2),
        "k8v4" => (3, 8),
        "q5_0" | "q5_1" => (11, 32),
        "q4_0" | "q4_1" | "iq4_nl" | "int4" | "k4v4" | "fp4" => (1, 4),
        _ => (1, 1),
    };
    let slots = if kv_unified { 1 } else { parallel.max(1) };
    let kv_raw = kv_bytes_per_token_f16
        .saturating_mul(ctx_tokens)
        .saturating_mul(slots);
    let kv_bytes = kv_raw.saturating_mul(num) / den;
    let compute_buf: u64 = if weight_bytes > 0 { 1024 * 1024 * 1024 } else { 0 };
    let total = weight_overhead
        .saturating_add(kv_bytes)
        .saturating_add(compute_buf);
    (weight_overhead, kv_bytes, total)
}

/// 对任意 .gguf 模型自动调优：跑 llama-bench 测 ngl/fa 组合，返回最优参数集。
/// `llama_bin_dir` 为含 llama-bench 的目录，`model_path` 为 .gguf 路径。
/// 返回 None 表示 bench 失败（如找不到 llama-bench）。
pub fn auto_tune_model(llama_bin_dir: &str, model_path: &str) -> Option<crate::model_store::ModelParams> {
    let bin_dir = llama_bin_dir.trim();
    let model_path = model_path.trim();
    if bin_dir.is_empty() || model_path.is_empty() || is_strata_file(model_path) {
        return None;
    }
    let exe = if is_windows() { "llama-bench.exe" } else { "llama-bench" };
    let bench = std::path::Path::new(bin_dir).join(exe);
    if !bench.exists() {
        return None;
    }

    // 测试矩阵
    let combos: Vec<(i32, &str)> = vec![
        (99, "on"),
        (99, "off"),
        (0, "on"),
    ];

    let mut best_ngl = 99;
    let mut best_fa = "on".to_string();
    let mut best_tps = 0.0;

    for (ngl, fa) in combos {
        let mut cmd = crate::proc::hidden(&bench);
        cmd.arg("-m").arg(model_path)
            .arg("-ngl").arg(ngl.to_string())
            .arg("-fa").arg(fa)
            .arg("-n").arg("128")
            .arg("-p").arg("256")
            .arg("-r").arg("1")
            .arg("--no-warmup");
        let (_, stdout) = crate::system::run_cmd_timeout(
            cmd,
            std::time::Duration::from_secs(90),
            false,
        );
        if !stdout.is_empty() {
            let tps = parse_bench_tg(&stdout);
            if tps > best_tps {
                best_tps = tps;
                best_ngl = ngl;
                best_fa = fa.to_string();
            }
        }
    }

    if best_tps <= 0.0 {
        return None;
    }

    // ctx 按 gguf 头 + 当前显存余量估；读不出头就留空（= 用 llama.cpp 默认）
    // 若内置 chat_template 或为 Qwen4 / Qwen3.5 架构，自动开启 --jinja
    let meta = read_gguf_meta(model_path);
    let ctx = match meta.as_ref() {
        Some(m) => estimate_ctx(model_path, m),
        None => String::new(),
    };
    let jinja = meta.as_ref().is_some_and(|m| {
        let arch = m.arch.to_ascii_lowercase();
        m.has_chat_template || arch.contains("qwen4") || arch.contains("qwen35")
    });
    Some(crate::model_store::ModelParams {
        ctx,
        ngl: best_ngl.to_string(),
        fa: best_fa,
        // 物理核数：超线程对 llama.cpp 反而慢
        threads: physical_cores().to_string(),
        // 显存宽松给 2048，紧就退到 512
        batch: "2048".to_string(),
        parallel: "1".to_string(),
        jinja,
        extra: String::new(),
        // llama.cpp 的自动调优不碰 Strata 专用项，留空即用默认
        ..Default::default()
    })
}

/// 从 llama-bench 的 md 输出解析生成速度（tg 行的 t/s）。
pub(in crate::script) fn parse_bench_tg(md: &str) -> f64 {
    for line in md.lines() {
        let cells: Vec<&str> = line
            .split('|')
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .collect();
        let has_tg_cell = cells.iter().any(|c| {
            c.strip_prefix("tg")
                .is_some_and(|r| !r.is_empty() && r.chars().all(|ch| ch.is_ascii_digit()))
        });
        if !has_tg_cell {
            continue;
        }
        // 取最后一个非空单元格的数值（排除带 ± 的误差部分）
        if let Some(last) = cells.last() {
            let num: String = last
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            if let Ok(v) = num.parse::<f64>() {
                if v.is_finite() && v > 0.0 {
                    return v;
                }
            }
        }
    }
    0.0
}

#[cfg(test)]
mod gguf_audit_tests {
    use super::*;

    #[test]
    fn test_read_gguf_meta_rejects_truncated_scalar_kv_and_int4_kv_vram() {
        // 构造 GGUF v3 头：1 条 u32 KV，但在 u32 数值处截断（仅剩 2 字节）
        let mut buf = Vec::new();
        buf.extend_from_slice(b"GGUF");
        buf.extend_from_slice(&3u32.to_le_bytes()); // version
        buf.extend_from_slice(&0u64.to_le_bytes()); // tensor_count
        buf.extend_from_slice(&1u64.to_le_bytes()); // kv_count
        let key = b"llama.block_count";
        buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
        buf.extend_from_slice(key);
        buf.extend_from_slice(&4u32.to_le_bytes()); // GGUF_TYPE_UINT32
        buf.extend_from_slice(&[0x20, 0x00]); // 截断的 u32
        let p = std::env::temp_dir().join(format!(
            "ai-launcher-trunc-gguf-{}.gguf",
            std::process::id()
        ));
        std::fs::write(&p, &buf).unwrap();
        assert!(read_gguf_meta(&p.display().to_string()).is_none());
        let _ = std::fs::remove_file(&p);

        // int4 / k4v4 / fp4 均应与 q4_0 一致按 0.25x 估算 KV 显存
        let (_, kv_q4, _) = estimate_vram_usage(0, 4096, 1000, "q4_0", 1, false);
        for alias in ["int4", "k4v4", "fp4"] {
            let (_, kv_a, _) = estimate_vram_usage(0, 4096, 1000, alias, 1, false);
            assert_eq!(kv_a, kv_q4, "KV 量化 {alias} 应按 0.25x 估算");
        }

        // 构造 GGUF v3 头：1 条 string KV，但声明长度超出文件尾（防止 skip_bytes 静默越界 seek）
        let mut trunc_str = Vec::new();
        trunc_str.extend_from_slice(b"GGUF");
        trunc_str.extend_from_slice(&3u32.to_le_bytes());
        trunc_str.extend_from_slice(&0u64.to_le_bytes());
        trunc_str.extend_from_slice(&2u64.to_le_bytes());
        let k1 = b"general.architecture";
        trunc_str.extend_from_slice(&(k1.len() as u64).to_le_bytes());
        trunc_str.extend_from_slice(k1);
        trunc_str.extend_from_slice(&8u32.to_le_bytes()); // string
        let v1 = b"llama";
        trunc_str.extend_from_slice(&(v1.len() as u64).to_le_bytes());
        trunc_str.extend_from_slice(v1);
        let k2 = b"general.description";
        trunc_str.extend_from_slice(&(k2.len() as u64).to_le_bytes());
        trunc_str.extend_from_slice(k2);
        trunc_str.extend_from_slice(&8u32.to_le_bytes()); // string (skipped)
        trunc_str.extend_from_slice(&4096u64.to_le_bytes()); // 声称 4096 字节，但实际已到 EOF
        let p2 = std::env::temp_dir().join(format!(
            "ai-launcher-trunc-skip-gguf-{}.gguf",
            std::process::id()
        ));
        std::fs::write(&p2, &trunc_str).unwrap();
        assert!(read_gguf_meta(&p2.display().to_string()).is_none());
        let _ = std::fs::remove_file(&p2);
    }
}

