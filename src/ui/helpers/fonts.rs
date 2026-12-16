//! 系统 CJK 字体探测、加载与预热。

use crate::*;

/// egui 的字体图集是「用到才光栅化」的：界面上第一次出现某个字时，那一帧要重新生成
/// 字体纹理并上传，表现为「切几次标签页就卡一下」。启动时把界面里会出现的字先排一遍版，
/// 之后就不会再有这种一次性卡顿。
pub(crate) fn warm_up_fonts(ctx: &egui::Context, extra: &[String]) {
    use egui_phosphor::regular as icons;
    let mut sample = String::from(
        "详情调参日志速度模型库设置全部脚本删除选中导入脚本启动停止切换到此出图文件夹打开网页\
自动优改名保存修改参数清空检测本机环境数据目录绿色软件压缩包纯净模式不加会接管整个网页界面的\
插件第三方启动器时不受这里影响仍走自己局域网共享允许内其他设备访问服务监听对话绘图口放行防火\
墙刷新程序路径可指定各推理序的录根识别子包含留空则用默认值版本未选定后说明配置保存在项目文\
件号已停止运行中加载中显存温度端口状态调优额外上下文线程批并接受率草稿缓存预填解码速度\
共扫到个工作流生成为启动项扫描正在读取失败成功请先设置磁盘显存占用被进程需要重启才能生效\
模型引擎通用网络关于代理令牌版本项目信息模型与绘图引擎路径代理、令牌与局域网启动、日志与主题\
版本与项目信息一键停止监测监控概览详细保存快照空闲推理中未加载模型等待请求实测不可用功率\
风扇频率系统内存上下文占用最近请求对话缓存启动以来的能耗磁盘读取读取吞吐量暂无请求用量记录\
詳情調參日誌設定啟動網路關於繁體中文日本語起動停止設定詳細調整ログモデル一覧韓国語실행중지설정상세로그",
    );
    for e in extra {
        sample.push_str(e);
    }
    let ids = [
        egui::FontId::proportional(11.0),
        egui::FontId::proportional(12.0),
        egui::FontId::proportional(13.0),
        egui::FontId::proportional(14.0),
        egui::FontId::proportional(15.0),
        egui::FontId::proportional(17.0),
        egui::FontId::proportional(18.0),
        egui::FontId::proportional(20.0),
        egui::FontId::monospace(11.0),
        egui::FontId::monospace(12.0),
    ];
    let mut icon_sample = String::new();
    for icon in [
        icons::SQUARES_FOUR,
        icons::BOOKS,
        icons::SLIDERS_HORIZONTAL,
        icons::GAUGE,
        icons::TERMINAL_WINDOW,
        icons::CHART_BAR,
        icons::CPU,
        icons::GEAR_SIX,
        icons::GLOBE,
        icons::INFO,
        icons::ARROW_LEFT,
        icons::STOP_CIRCLE,
        icons::CAMERA,
        icons::THERMOMETER,
        icons::LIGHTNING,
        icons::LINK_SIMPLE,
        icons::HARD_DRIVES,
        icons::STACK,
        icons::CHART_LINE_UP,
        icons::FAN,
        icons::CLOCK,
        icons::PLAY,
        icons::SWAP,
        icons::ARROW_SQUARE_OUT,
        icons::FOLDER_OPEN,
        icons::FOLDER_PLUS,
        icons::FILE_PLUS,
        icons::DOWNLOAD_SIMPLE,
        icons::CLOUD_ARROW_DOWN,
        icons::FLOPPY_DISK,
        icons::PENCIL_SIMPLE,
        icons::COPY,
        icons::TRASH,
        icons::CHECK_SQUARE,
        icons::STETHOSCOPE,
        icons::EYE,
        icons::SPARKLE,
        icons::ARROW_CLOCKWISE,
        icons::BROOM,
        icons::ARROW_UP,
        icons::LINK,
        icons::STAR,
        icons::PLUS,
        icons::WARNING,
        icons::WIFI_HIGH,
        icons::KEY,
        icons::SHIELD_CHECK,
        icons::ARROWS_CLOCKWISE,
        icons::PLUG,
        icons::EXPORT,
        icons::MAGNIFYING_GLASS,
        icons::WRENCH,
        icons::ARROW_COUNTER_CLOCKWISE,
        icons::LIST_BULLETS,
        icons::CHECK,
        icons::CHECK_CIRCLE,
        icons::HEARTBEAT,
        icons::X,
        icons::SQUARE,
        icons::CROSSHAIR,
        icons::TROPHY,
        icons::PAPER_PLANE_RIGHT,
        icons::IMAGE,
        icons::ARROW_DOWN,
    ] {
        icon_sample.push_str(icon);
    }
    let icon_ids = [
        theme::icon_font(12.0),
        theme::icon_font(13.0),
        theme::icon_font(14.5),
        theme::icon_font(16.0),
        theme::icon_font(18.0),
        theme::icon_font(19.0),
    ];
    ctx.fonts(|f| {
        for id in &ids {
            let _ = f.layout_no_wrap(sample.clone(), id.clone(), egui::Color32::WHITE);
        }
        for id in &icon_ids {
            let _ = f.layout_no_wrap(icon_sample.clone(), id.clone(), egui::Color32::WHITE);
        }
    });
}


pub(crate) fn setup_fonts(ctx: &egui::Context) {
    use egui::{FontData, FontDefinitions, FontFamily};
    let mut fonts = FontDefinitions::default();

    // 1. 注册独立 Phosphor 图标字体族，与正文 Inter / 等宽 JetBrains Mono 彻底隔离，避免 PUA 码位碰撞
    fonts.font_data.insert(
        "phosphor".to_owned(),
        egui_phosphor::Variant::Regular.font_data(),
    );
    fonts.families.insert(
        FontFamily::Name(std::sync::Arc::from("phosphor")),
        vec!["phosphor".to_owned()],
    );

    fonts.font_data.insert(
        "inter".to_owned(),
        FontData::from_static(include_bytes!("../../../assets/fonts/InterVariable.ttf")),
    );
    fonts.font_data.insert(
        "jetbrains_mono".to_owned(),
        FontData::from_static(include_bytes!(
            "../../../assets/fonts/JetBrainsMono-Regular.ttf"
        )),
    );

    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    prop.retain(|k| k != "inter" && k != "phosphor");
    prop.insert(0, "inter".to_owned());

    let mono = fonts.families.entry(FontFamily::Monospace).or_default();
    mono.retain(|k| k != "jetbrains_mono" && k != "phosphor");
    mono.insert(0, "jetbrains_mono".to_owned());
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

#[cfg(test)]
mod fonts_tests {
    use super::setup_fonts;
    use crate::theme;

    #[test]
    fn embedded_fonts_and_phosphor_layout_cleanly() {
        let ctx = egui::Context::default();
        setup_fonts(&ctx);
        let (mut prop_w, mut mono_w, mut icon_widths) = (0.0, 0.0, Vec::new());
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            (prop_w, mono_w, icon_widths) = ctx.fonts(|f| {
                let prop = f
                    .layout_no_wrap(
                        "AI Launcher 123.4 tok/s".to_owned(),
                        egui::FontId::proportional(14.0),
                        egui::Color32::WHITE,
                    )
                    .size()
                    .x;
                let mono = f
                    .layout_no_wrap(
                        "8080 21.4 GB".to_owned(),
                        egui::FontId::monospace(12.0),
                        egui::Color32::WHITE,
                    )
                    .size()
                    .x;
                let icons = [
                    egui_phosphor::regular::GEAR_SIX,
                    egui_phosphor::regular::CHART_BAR,
                    egui_phosphor::regular::GAUGE,
                    egui_phosphor::regular::THERMOMETER,
                    egui_phosphor::regular::LIGHTNING,
                ]
                .into_iter()
                .map(|ic| {
                    f.layout_no_wrap(ic.to_owned(), theme::icon_font(19.0), egui::Color32::WHITE)
                        .size()
                        .x
                })
                .collect();
                (prop, mono, icons)
            });
        });
        assert!(prop_w > 0.0, "Inter proportional layout width should be > 0");
        assert!(mono_w > 0.0, "JetBrains Mono layout width should be > 0");
        assert!(
            icon_widths.iter().all(|w| *w > 0.0),
            "All Phosphor icon widths should be > 0: {:?}",
            icon_widths
        );
    }
}

