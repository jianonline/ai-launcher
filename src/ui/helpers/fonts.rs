//! 系统 CJK 字体探测、加载与预热。

use crate::*;

/// egui 的字体图集是「用到才光栅化」的：界面上第一次出现某个字时，那一帧要重新生成
/// 字体纹理并上传，表现为「切几次标签页就卡一下」。启动时把界面里会出现的字先排一遍版，
/// 之后就不会再有这种一次性卡顿。
pub(crate) fn warm_up_fonts(ctx: &egui::Context, extra: &[String]) {
    let mut sample = String::from(
        "详情调参日志速度模型库设置全部脚本删除选中导入脚本启动停止切换到此出图文件夹打开网页\
自动优改名保存修改参数清空检测本机环境数据目录绿色软件压缩包纯净模式不加会接管整个网页界面的\
插件第三方启动器时不受这里影响仍走自己局域网共享允许内其他设备访问服务监听对话绘图口放行防火\
墙刷新程序路径可指定各推理序的录根识别子包含留空则用默认值版本未选定后说明配置保存在项目文\
件号已停止运行中加载中显存温度端口状态调优额外上下文线程批并接受率草稿缓存预填解码速度\
共扫到个工作流生成为启动项扫描正在读取失败成功请先设置磁盘显存占用被进程需要重启才能生效\
詳情調參日誌設定啟動網路關於繁體中文日本語起動停止設定詳細調整ログモデル一覧韓国語실행중지설정상세로그",
    );
    for e in extra {
        sample.push_str(e);
    }
    let ids = [
        egui::FontId::proportional(11.0),
        egui::FontId::proportional(12.0),
        egui::FontId::proportional(13.0),
        egui::FontId::proportional(15.0),
        egui::FontId::proportional(17.0),
        egui::FontId::proportional(20.0),
        egui::FontId::monospace(11.0),
    ];
    ctx.fonts(|f| {
        for id in &ids {
            let _ = f.layout_no_wrap(sample.clone(), id.clone(), egui::Color32::WHITE);
        }
    });
}


pub(crate) fn setup_fonts(ctx: &egui::Context) {
    use egui::{FontDefinitions, FontFamily};
    let mut fonts = FontDefinitions::default();
    let mut loaded_paths: Vec<String> = Vec::new();
    let mut load_first = |name: &str, candidates: &[String]| {
        for path in candidates {
            if loaded_paths.iter().any(|p| p == path) {
                return;
            }
            if std::path::Path::new(path.as_str()).exists() {
                if let Ok(bytes) = std::fs::read(path) {
                    fonts
                        .font_data
                        .insert(name.to_owned(), egui::FontData::from_owned(bytes));
                    for family in [FontFamily::Proportional, FontFamily::Monospace] {
                        fonts
                            .families
                            .entry(family)
                            .or_default()
                            .push(name.to_owned());
                    }
                    loaded_paths.push(path.clone());
                    return;
                }
            }
        }
    };
    // 主 CJK 字体（覆盖简繁中文）+ 日文/韩文回退字体，避免切换多语言时出现方块字
    load_first("cjk", &cjk_font_candidates());
    load_first("cjk_jp", &jp_font_candidates());
    load_first("cjk_kr", &kr_font_candidates());
    ctx.set_fonts(fonts);
}

/// 各平台常见的中文字体路径（按优先级排列）。
fn cjk_font_candidates() -> Vec<String> {
    #[cfg(target_os = "windows")]
    {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_string());
        [
            "msyh.ttc",   // 微软雅黑
            "msjh.ttc",   // 微软正黑体
            "msyhbd.ttc", // 微软雅黑 Bold
            "simhei.ttf", // 黑体
            "Deng.ttf",   // 等线
            "simsun.ttc", // 宋体
            "NotoSansCJKsc-Regular.otf",
        ]
        .iter()
        .map(|f| format!("{}\\Fonts\\{}", windir, f))
        .collect()
    }
    #[cfg(target_os = "macos")]
    {
        [
            "/System/Library/Fonts/PingFang.ttc",
            "/System/Library/Fonts/STHeiti Medium.ttc",
            "/System/Library/Fonts/STHeiti Light.ttc",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        [
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Light.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Medium.ttc",
            "/usr/share/fonts/sarasa-gothic/Sarasa-Regular.ttc",
            "/usr/share/fonts/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/wenquanyi/wqy-zenhei/wqy-zenhei.ttc",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }
}

/// 日文回退字体候选。
fn jp_font_candidates() -> Vec<String> {
    #[cfg(target_os = "windows")]
    {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_string());
        ["YuGothR.ttc", "meiryo.ttc", "msgothic.ttc"]
            .iter()
            .map(|f| format!("{}\\Fonts\\{}", windir, f))
            .collect()
    }
    #[cfg(target_os = "macos")]
    {
        [
            "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
            "/System/Library/Fonts/Hiragino Sans W3.ttc",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            "/System/Library/Fonts/AquaKana.ttc",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        [
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/fonts-japanese-gothic.ttf",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }
}

/// 韩文回退字体候选。
fn kr_font_candidates() -> Vec<String> {
    #[cfg(target_os = "windows")]
    {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_string());
        ["malgun.ttf", "gulim.ttc"]
            .iter()
            .map(|f| format!("{}\\Fonts\\{}", windir, f))
            .collect()
    }
    #[cfg(target_os = "macos")]
    {
        ["/System/Library/Fonts/AppleSDGothicNeo.ttc"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        [
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/nanum/NanumGothic.ttf",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }
}

