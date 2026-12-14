use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::Duration,
};

use slint::{
    ComponentHandle, ModelRc, Timer, TimerMode, VecModel,
    winit_030::{
        EventResult, WinitWindowAccessor,
        winit::{
            dpi::PhysicalPosition,
            dpi::PhysicalSize,
            event::{ElementState, MouseButton, WindowEvent},
            window::WindowLevel,
        },
    },
};
use windows_sys::Win32::{
    Foundation::RECT,
    UI::WindowsAndMessaging::{SPI_GETWORKAREA, SystemParametersInfoW},
};

use crate::{
    agents,
    model::{AgentQuotaReport, AgentStatus, MetricKind, TierStyle, freshness, unix_now},
};

const AUTO_REFRESH_SECONDS: u64 = 30;
const WINDOW_WIDTH: f32 = 344.0;

slint::slint! {
    #[edition = "1.19"]
    import { ScrollView } from "std-widgets.slint";

    export struct AgentTabItem {
        name: string,
        active: bool,
    }

    export struct OverviewRowItem {
        index: int,
        name: string,
        tier: string,
        tier-tone: int,
        headline: string,
        subcaption: string,
        has-bar: bool,
        percent: int,
        bar-tone: int,
    }

    export struct MetricCardItem {
        label: string,
        value: string,
        detail: string,
        kind: int,
        percent: int,
        bar-tone: int,
    }

    component HeaderIconBtn inherits Rectangle {
        in property <string> glyph;
        callback invoked;
        width: 28px;
        height: 28px;
        border-radius: 7px;
        background: tap.has-hover ? #ffffff12 : transparent;
        Text {
            text: glyph;
            color: #9ba7ae;
            font-size: 14px;
            horizontal-alignment: center;
            vertical-alignment: center;
        }
        tap := TouchArea { clicked => { root.invoked(); } }
    }

    component RefreshBtn inherits Rectangle {
        in property <bool> spinning;
        callback invoked;
        width: 28px;
        height: 28px;
        border-radius: 7px;
        background: tap.has-hover ? #ffffff12 : transparent;
        Path {
            x: 6px;
            y: 6px;
            width: 16px;
            height: 16px;
            commands: "M 13 6 C 12 3 9 2 6 3 C 3 4 2 7 3 10 C 4 13 7 14 10 13 C 11 13 12 12 13 11 M 13 2 L 13 6 L 9 6";
            fill: transparent;
            stroke: root.spinning ? #8ce0b3ff : #9ba7aeff;
            stroke-width: 1.4px;
        }
        tap := TouchArea { clicked => { root.invoked(); } }
    }

    component PinBtn inherits Rectangle {
        in property <bool> pinned;
        callback invoked;
        width: 28px;
        height: 28px;
        border-radius: 7px;
        background: tap.has-hover ? #ffffff12 : transparent;
        Path {
            x: 6px;
            y: 5px;
            width: 16px;
            height: 18px;
            commands: "M 5 2 L 11 2 L 11 7 L 14 10 L 14 11 L 2 11 L 2 10 L 5 7 Z M 8 11 L 8 16";
            fill: transparent;
            stroke: root.pinned ? #8ce0b3ff : #9ba7aeff;
            stroke-width: 1.4px;
        }
        if !root.pinned : Path {
            x: 6px;
            y: 6px;
            width: 16px;
            height: 16px;
            commands: "M 3 3 L 13 13";
            fill: transparent;
            stroke: #9ba7aeff;
            stroke-width: 1.4px;
        }
        tap := TouchArea { clicked => { root.invoked(); } }
    }

    component TierBadge inherits Rectangle {
        in property <string> text-label;
        in property <int> tone;
        height: 18px;
        border-radius: 5px;
        background: tone == 1 ? #193328ff :
                    tone == 2 ? #192d3bff :
                    tone == 3 ? #332919ff :
                    tone == 4 ? #292238ff :
                    tone == 5 ? #23282cff : #252c31ff;
        HorizontalLayout {
            padding-left: 6px;
            padding-right: 6px;
            Text {
                text: root.text-label;
                color: tone == 1 ? #8ce0b3ff :
                       tone == 2 ? #83c5f7ff :
                       tone == 3 ? #f2c572ff :
                       tone == 4 ? #c5a6f7ff :
                       tone == 5 ? #87949cff : #b8c3c9ff;
                font-size: 10px;
                font-weight: 600;
                vertical-alignment: center;
            }
        }
    }

    export component AgentQuotaApp inherits Window {
        title: "Agent 额度";
        no-frame: true;
        always-on-top: true;
        resize-border-width: 8px;
        background: transparent;
        min-width: 300px;
        min-height: 210px;
        preferred-width: 344px;
        preferred-height: root.window-height * 1px;

        in-out property <int> window-height: 300;
        in-out property <int> selected-tab: 0;
        in-out property <bool> pinned: true;
        in-out property <bool> refreshing: false;
        in-out property <int> agent-count: 0;
        in-out property <string> footer-left: "正在检测本地 Agent…";
        in-out property <string> footer-right: "";

        in-out property <[AgentTabItem]> tabs;
        in-out property <[OverviewRowItem]> overview-rows;

        // Detail view properties
        in-out property <string> detail-name: "";
        in-out property <string> detail-tier: "";
        in-out property <int> detail-tier-tone: 0;
        in-out property <string> detail-source: "";
        in-out property <string> detail-warning: "";
        in-out property <[MetricCardItem]> detail-metrics;

        callback select-tab(int);
        callback refresh-all();
        callback toggle-pin();
        callback minimize-window();
        callback close-app();

        Rectangle {
            width: parent.width;
            height: parent.height;
            border-radius: 14px;
            clip: true;
            background: #14181bff;
            border-width: 1px;
            border-color: #ffffff14;

            // Title bar
            Rectangle {
                x: 0;
                y: 0;
                width: parent.width;
                height: 42px;
                background: #101417ff;

                Rectangle {
                    x: 14px;
                    y: 17px;
                    width: 8px;
                    height: 8px;
                    border-radius: 4px;
                    background: root.refreshing ? #f2c572ff : #8ce0b3ff;
                }

                Text {
                    x: 28px;
                    y: 0;
                    width: 110px;
                    height: parent.height;
                    text: "Agent 额度";
                    color: #eef2f3ff;
                    font-size: 14px;
                    font-weight: 700;
                    vertical-alignment: center;
                }

                if root.agent-count > 0 : Rectangle {
                    x: 108px;
                    y: 12px;
                    width: 24px;
                    height: 18px;
                    border-radius: 9px;
                    background: #ffffff10;
                    Text {
                        width: parent.width;
                        height: parent.height;
                        text: root.agent-count;
                        color: #9ba7aeff;
                        font-size: 10px;
                        font-weight: 600;
                        horizontal-alignment: center;
                        vertical-alignment: center;
                    }
                }

                RefreshBtn {
                    x: parent.width - 126px;
                    y: 7px;
                    spinning: root.refreshing;
                    invoked => { root.refresh-all(); }
                }
                PinBtn {
                    x: parent.width - 96px;
                    y: 7px;
                    pinned: root.pinned;
                    invoked => { root.toggle-pin(); }
                }
                HeaderIconBtn {
                    x: parent.width - 66px;
                    y: 7px;
                    glyph: "−";
                    invoked => { root.minimize-window(); }
                }
                HeaderIconBtn {
                    x: parent.width - 36px;
                    y: 7px;
                    glyph: "×";
                    invoked => { root.close-app(); }
                }
            }

            // Tab bar
            Flickable {
                x: 12px;
                y: 48px;
                width: parent.width - 24px;
                height: 28px;
                content-width: tab-row.preferred-width;
                content-height: 28px;

                tab-row := HorizontalLayout {
                    height: 28px;
                    spacing: 4px;
                    for tab[idx] in root.tabs : Rectangle {
                        height: 26px;
                        border-radius: 7px;
                        background: tab.active ? #232b30ff : (tab-tap.has-hover ? #ffffff0a : transparent);
                        border-width: tab.active ? 1px : 0px;
                        border-color: #ffffff14;
                        HorizontalLayout {
                            padding-left: 10px;
                            padding-right: 10px;
                            Text {
                                text: tab.name;
                                color: tab.active ? #eef2f3ff : #8c98a0ff;
                                font-size: 11px;
                                font-weight: tab.active ? 600 : 400;
                                vertical-alignment: center;
                            }
                        }
                        tab-tap := TouchArea {
                            clicked => { root.select-tab(idx); }
                        }
                    }
                }
            }

            Rectangle {
                x: 12px;
                y: 80px;
                width: parent.width - 24px;
                height: 1px;
                background: #ffffff10;
            }

            // Main scrollable body
            ScrollView {
                x: 12px;
                y: 86px;
                width: parent.width - 24px;
                height: parent.height - 116px;

                VerticalLayout {
                    width: parent.width - 4px;
                    spacing: 6px;
                    padding-top: 2px;
                    padding-bottom: 6px;

                    // Overview view
                    if root.selected-tab == 0 && root.agent-count == 0 : Rectangle {
                        height: 84px;
                        border-radius: 10px;
                        background: #1b2125ff;
                        VerticalLayout {
                            padding: 14px;
                            spacing: 4px;
                            Text {
                                text: root.refreshing ? "正在扫描本地 Agent…" : "未检测到已配置的 Agent";
                                color: #dce3e6ff;
                                font-size: 12px;
                                font-weight: 600;
                            }
                            Text {
                                text: "支持 Codex、Claude Code、OpenCode、Copilot、Gemini CLI、Cursor";
                                color: #7e8a91ff;
                                font-size: 11px;
                                wrap: word-wrap;
                            }
                        }
                    }

                    if root.selected-tab == 0 : VerticalLayout {
                        spacing: 6px;
                        for row in root.overview-rows : Rectangle {
                            height: 54px;
                            border-radius: 10px;
                            background: row-tap.has-hover ? #21282dff : #1b2125ff;
                            border-width: 1px;
                            border-color: #ffffff0a;

                            row-tap := TouchArea {
                                clicked => { root.select-tab(row.index + 1); }
                            }

                            HorizontalLayout {
                                padding-left: 12px;
                                padding-right: 12px;
                                padding-top: 8px;
                                padding-bottom: 8px;
                                spacing: 8px;

                                VerticalLayout {
                                    horizontal-stretch: 1;
                                    spacing: 4px;
                                    HorizontalLayout {
                                        spacing: 6px;
                                        alignment: start;
                                        Text {
                                            text: row.name;
                                            color: #e8eef0ff;
                                            font-size: 13px;
                                            font-weight: 600;
                                            vertical-alignment: center;
                                        }
                                        TierBadge {
                                            text-label: row.tier;
                                            tone: row.tier-tone;
                                        }
                                    }
                                    Text {
                                        text: row.subcaption;
                                        color: #859299ff;
                                        font-size: 10px;
                                        overflow: elide;
                                    }
                                }

                                VerticalLayout {
                                    width: 82px;
                                    alignment: center;
                                    spacing: 5px;
                                    Text {
                                        text: row.headline;
                                        color: row.bar-tone == 0 ? #8ce0b3ff :
                                               row.bar-tone == 1 ? #f2c572ff :
                                               row.bar-tone == 2 ? #f08b8bff : #9ba7aeff;
                                        font-size: 14px;
                                        font-weight: 700;
                                        horizontal-alignment: right;
                                    }
                                    if row.has-bar : Rectangle {
                                        width: 82px;
                                        height: 4px;
                                        border-radius: 2px;
                                        background: #2f383dff;
                                        Rectangle {
                                            x: 0;
                                            y: 0;
                                            width: parent.width * row.percent / 100;
                                            height: parent.height;
                                            border-radius: 2px;
                                            background: row.bar-tone == 0 ? #8ce0b3ff :
                                                        row.bar-tone == 1 ? #f2c572ff : #f08b8bff;
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // Agent Detail view
                    if root.selected-tab > 0 : VerticalLayout {
                        spacing: 7px;

                        Rectangle {
                            height: 36px;
                            border-radius: 9px;
                            background: #1b2125ff;
                            HorizontalLayout {
                                padding-left: 12px;
                                padding-right: 12px;
                                spacing: 8px;
                                Text {
                                    text: root.detail-name;
                                    color: #eef2f3ff;
                                    font-size: 13px;
                                    font-weight: 700;
                                    vertical-alignment: center;
                                }
                                TierBadge {
                                    y: 9px;
                                    text-label: root.detail-tier;
                                    tone: root.detail-tier-tone;
                                }
                                Rectangle { horizontal-stretch: 1; }
                                Text {
                                    text: root.detail-source;
                                    color: #7f8c93ff;
                                    font-size: 10px;
                                    vertical-alignment: center;
                                }
                            }
                        }

                        if root.detail-warning != "" : Rectangle {
                            border-radius: 9px;
                            background: #2e241aff;
                            border-width: 1px;
                            border-color: #f2c57233;
                            HorizontalLayout {
                                padding: 10px;
                                Text {
                                    text: root.detail-warning;
                                    color: #f2c572ff;
                                    font-size: 11px;
                                    wrap: word-wrap;
                                }
                            }
                        }

                        for metric in root.detail-metrics : Rectangle {
                            height: metric.kind == 0 ? 64px : 52px;
                            border-radius: 10px;
                            background: #1b2125ff;
                            border-width: 1px;
                            border-color: #ffffff0a;

                            if metric.kind == 0 : VerticalLayout {
                                padding-left: 12px;
                                padding-right: 12px;
                                padding-top: 9px;
                                padding-bottom: 9px;
                                spacing: 6px;

                                HorizontalLayout {
                                    Text {
                                        text: metric.label;
                                        color: #dde4e7ff;
                                        font-size: 12px;
                                        font-weight: 600;
                                        horizontal-stretch: 1;
                                    }
                                    Text {
                                        text: metric.value;
                                        color: metric.bar-tone == 0 ? #8ce0b3ff :
                                               metric.bar-tone == 1 ? #f2c572ff : #f08b8bff;
                                        font-size: 13px;
                                        font-weight: 700;
                                    }
                                }

                                Rectangle {
                                    height: 5px;
                                    border-radius: 3px;
                                    background: #2f383dff;
                                    Rectangle {
                                        x: 0;
                                        y: 0;
                                        width: parent.width * metric.percent / 100;
                                        height: parent.height;
                                        border-radius: 3px;
                                        background: metric.bar-tone == 0 ? #8ce0b3ff :
                                                    metric.bar-tone == 1 ? #f2c572ff : #f08b8bff;
                                    }
                                }

                                Text {
                                    text: metric.detail;
                                    color: #828f96ff;
                                    font-size: 10px;
                                    overflow: elide;
                                }
                            }

                            if metric.kind != 0 : HorizontalLayout {
                                padding-left: 12px;
                                padding-right: 12px;
                                padding-top: 8px;
                                padding-bottom: 8px;
                                spacing: 8px;

                                VerticalLayout {
                                    horizontal-stretch: 1;
                                    spacing: 3px;
                                    Text {
                                        text: metric.label;
                                        color: #dde4e7ff;
                                        font-size: 12px;
                                        font-weight: 600;
                                    }
                                    Text {
                                        text: metric.detail;
                                        color: #828f96ff;
                                        font-size: 10px;
                                        overflow: elide;
                                    }
                                }

                                Text {
                                    text: metric.value;
                                    color: metric.kind == 1 || metric.kind == 2 ? #8ce0b3ff : #b8c3c9ff;
                                    font-size: 13px;
                                    font-weight: 700;
                                    vertical-alignment: center;
                                }
                            }
                        }
                    }
                }
            }

            // Footer
            Rectangle {
                x: 0;
                y: parent.height - 26px;
                width: parent.width;
                height: 26px;
                background: #101417ff;

                Text {
                    x: 14px;
                    width: parent.width - 90px;
                    height: parent.height;
                    text: root.footer-left;
                    color: #7c888fff;
                    font-size: 10px;
                    vertical-alignment: center;
                    overflow: elide;
                }
                Text {
                    x: parent.width - 74px;
                    width: 60px;
                    height: parent.height;
                    text: root.footer-right;
                    color: #7c888fff;
                    font-size: 10px;
                    horizontal-alignment: right;
                    vertical-alignment: center;
                }
            }
        }
    }
}

struct UiState {
    reports: Vec<AgentQuotaReport>,
    selected_tab: usize,
    last_refresh_at: Option<i64>,
    elapsed_seconds: u64,
    receiver: Option<Receiver<Vec<AgentQuotaReport>>>,
}

impl UiState {
    fn new() -> Self {
        Self {
            reports: Vec::new(),
            selected_tab: 0,
            last_refresh_at: None,
            elapsed_seconds: 0,
            receiver: None,
        }
    }

    fn start_refresh(&mut self) {
        if self.receiver.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(agents::collect_all());
        });
        self.receiver = Some(rx);
    }

    fn poll(&mut self) -> bool {
        let Some(rx) = self.receiver.as_ref() else {
            return false;
        };
        match rx.try_recv() {
            Ok(reports) => {
                self.reports = reports;
                if self.selected_tab > self.reports.len() {
                    self.selected_tab = 0;
                }
                self.last_refresh_at = Some(unix_now());
                self.elapsed_seconds = 0;
                self.receiver = None;
                true
            }
            Err(TryRecvError::Empty) => false,
            Err(TryRecvError::Disconnected) => {
                self.receiver = None;
                true
            }
        }
    }
}

fn tier_tone(style: TierStyle) -> i32 {
    match style {
        TierStyle::Neutral => 0,
        TierStyle::Mint => 1,
        TierStyle::Sky => 2,
        TierStyle::Amber => 3,
        TierStyle::Violet => 4,
        TierStyle::Muted => 5,
    }
}

fn percent_tone(remaining: f64) -> i32 {
    if remaining >= 30.0 {
        0
    } else if remaining >= 10.0 {
        1
    } else {
        2
    }
}

fn compute_window_height(state: &UiState) -> i32 {
    let base = 122; // header + tab bar + divider + footer + padding
    let body = if state.selected_tab == 0 {
        if state.reports.is_empty() {
            92
        } else {
            (state.reports.len() as i32) * 60
        }
    } else if let Some(report) = state.reports.get(state.selected_tab - 1) {
        let mut h = 44; // detail header
        if !matches!(report.status, AgentStatus::Ok) {
            h += 46;
        }
        for metric in &report.metrics {
            h += match metric.kind {
                MetricKind::Percentage { .. } => 70,
                _ => 58,
            };
        }
        h.max(96)
    } else {
        100
    };

    (base + body).clamp(216, 440)
}

fn resize_window_height(ui: &AgentQuotaApp, logical_height: i32) {
    ui.set_window_height(logical_height);
    ui.window().with_winit_window(|window| {
        let scale = window.scale_factor();
        let current = window.inner_size();
        let target_w = if current.width == 0 {
            (WINDOW_WIDTH as f64 * scale).round() as u32
        } else {
            current.width
        };
        let target_h = (logical_height as f64 * scale).round() as u32;
        if current.height != target_h {
            let _ = window.request_inner_size(PhysicalSize::new(target_w, target_h));
        }
    });
}

fn apply_state(ui: &AgentQuotaApp, state: &UiState, resize: bool) {
    ui.set_agent_count(state.reports.len() as i32);
    ui.set_selected_tab(state.selected_tab as i32);
    ui.set_refreshing(state.receiver.is_some());

    let mut tabs = vec![AgentTabItem {
        name: "全部".into(),
        active: state.selected_tab == 0,
    }];
    for (idx, report) in state.reports.iter().enumerate() {
        tabs.push(AgentTabItem {
            name: report.kind.short_name().into(),
            active: state.selected_tab == idx + 1,
        });
    }
    ui.set_tabs(ModelRc::new(VecModel::from(tabs)));

    let overview: Vec<OverviewRowItem> = state
        .reports
        .iter()
        .enumerate()
        .map(|(index, report)| {
            let (has_bar, percent, bar_tone) = match report.primary_percent {
                Some(p) => (true, p.round().clamp(0.0, 100.0) as i32, percent_tone(p)),
                None => {
                    let tone = match report.status {
                        AgentStatus::Ok => 0,
                        AgentStatus::Warning(_) => 1,
                        AgentStatus::Unavailable(_) => 3,
                    };
                    (false, 0, tone)
                }
            };
            OverviewRowItem {
                index: index as i32,
                name: report.kind.display_name().into(),
                tier: report.tier.badge_text().into(),
                tier_tone: tier_tone(report.tier.style()),
                headline: report.headline.clone().into(),
                subcaption: report.subcaption.clone().into(),
                has_bar,
                percent,
                bar_tone,
            }
        })
        .collect();
    ui.set_overview_rows(ModelRc::new(VecModel::from(overview)));

    if state.selected_tab > 0 {
        if let Some(report) = state.reports.get(state.selected_tab - 1) {
            ui.set_detail_name(report.kind.display_name().into());
            ui.set_detail_tier(report.tier.badge_text().into());
            ui.set_detail_tier_tone(tier_tone(report.tier.style()));
            ui.set_detail_source(report.source_hint.clone().into());

            let warning = match &report.status {
                AgentStatus::Ok => String::new(),
                AgentStatus::Warning(msg) | AgentStatus::Unavailable(msg) => msg.clone(),
            };
            ui.set_detail_warning(warning.into());

            let metrics: Vec<MetricCardItem> = report
                .metrics
                .iter()
                .map(|m| match &m.kind {
                    MetricKind::Percentage {
                        remaining_percent,
                        used_percent,
                        reset_label,
                    } => {
                        let rem = remaining_percent.round().clamp(0.0, 100.0) as i32;
                        let used = used_percent.round().clamp(0.0, 100.0) as i32;
                        MetricCardItem {
                            label: m.label.clone().into(),
                            value: format!("{rem}%").into(),
                            detail: format!("已用 {used}% · {reset_label}").into(),
                            kind: 0,
                            percent: rem,
                            bar_tone: percent_tone(*remaining_percent),
                        }
                    }
                    MetricKind::Balance { formatted, detail } => MetricCardItem {
                        label: m.label.clone().into(),
                        value: formatted.clone().into(),
                        detail: detail.clone().into(),
                        kind: 1,
                        percent: 0,
                        bar_tone: 0,
                    },
                    MetricKind::Unlimited { detail } => MetricCardItem {
                        label: m.label.clone().into(),
                        value: "无限制".into(),
                        detail: detail.clone().into(),
                        kind: 2,
                        percent: 100,
                        bar_tone: 0,
                    },
                    MetricKind::Info { value, detail } => MetricCardItem {
                        label: m.label.clone().into(),
                        value: value.clone().into(),
                        detail: detail.clone().into(),
                        kind: 3,
                        percent: 0,
                        bar_tone: 3,
                    },
                })
                .collect();
            ui.set_detail_metrics(ModelRc::new(VecModel::from(metrics)));
        }
    }

    let footer_left = if state.receiver.is_some() {
        "正在刷新 Agent 额度…".into()
    } else if state.reports.is_empty() {
        "未检测到本地 Agent".into()
    } else {
        format!("已检测 {} 个 Agent · 每 {} 秒自动刷新", state.reports.len(), AUTO_REFRESH_SECONDS)
    };
    ui.set_footer_left(footer_left.into());
    ui.set_footer_right(
        state
            .last_refresh_at
            .map(|t| freshness(Some(t)))
            .unwrap_or_default()
            .into(),
    );

    if resize {
        resize_window_height(ui, compute_window_height(state));
    }
}

pub fn run() {
    let ui = AgentQuotaApp::new().expect("无法创建 Slint 窗口");

    let pos_ui = ui.as_weak();
    let pos_timer = Timer::default();
    pos_timer.start(TimerMode::SingleShot, Duration::from_millis(80), move || {
        if let Some(ui) = pos_ui.upgrade() {
            place_initial_window(&ui);
        }
    });

    let cursor_position = Rc::new(Cell::new((-1.0f64, -1.0f64)));
    let drag_cursor = cursor_position.clone();
    ui.window().on_winit_window_event(move |slint_window, event| {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                cursor_position.set((position.x, position.y));
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let (x, y) = drag_cursor.get();
                slint_window.with_winit_window(|window| {
                    let scale = window.scale_factor();
                    if y < 42.0 * scale && x < window.inner_size().width as f64 - 132.0 * scale {
                        let _ = window.drag_window();
                    }
                });
            }
            _ => {}
        }
        EventResult::Propagate
    });

    let state = Rc::new(RefCell::new(UiState::new()));
    state.borrow_mut().start_refresh();
    apply_state(&ui, &state.borrow(), true);

    {
        let st = state.clone();
        let weak = ui.as_weak();
        ui.on_select_tab(move |idx| {
            let mut st = st.borrow_mut();
            let target = idx.max(0) as usize;
            st.selected_tab = if target <= st.reports.len() { target } else { 0 };
            if let Some(ui) = weak.upgrade() {
                apply_state(&ui, &st, true);
            }
        });
    }

    {
        let st = state.clone();
        let weak = ui.as_weak();
        ui.on_refresh_all(move || {
            let mut st = st.borrow_mut();
            st.start_refresh();
            if let Some(ui) = weak.upgrade() {
                apply_state(&ui, &st, false);
            }
        });
    }

    {
        let pinned = Rc::new(Cell::new(true));
        let weak = ui.as_weak();
        ui.on_toggle_pin(move || {
            let next = !pinned.get();
            pinned.set(next);
            if let Some(ui) = weak.upgrade() {
                ui.set_pinned(next);
                ui.window().with_winit_window(|window| {
                    window.set_window_level(if next {
                        WindowLevel::AlwaysOnTop
                    } else {
                        WindowLevel::Normal
                    });
                });
            }
        });
    }

    {
        let weak = ui.as_weak();
        ui.on_minimize_window(move || {
            if let Some(ui) = weak.upgrade() {
                ui.window().with_winit_window(|window| window.set_minimized(true));
            }
        });
    }

    {
        let weak = ui.as_weak();
        ui.on_close_app(move || {
            if let Some(ui) = weak.upgrade() {
                ui.window().with_winit_window(|window| {
                    if let Ok(pos) = window.outer_position() {
                        crate::save_window_position(pos.x, pos.y);
                    }
                });
                let _ = ui.hide();
            }
        });
    }

    let tick_state = state.clone();
    let tick_ui = ui.as_weak();
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_secs(1), move || {
        let mut st = tick_state.borrow_mut();
        st.elapsed_seconds += 1;
        if st.elapsed_seconds >= AUTO_REFRESH_SECONDS {
            st.elapsed_seconds = 0;
            st.start_refresh();
        }
        let finished = st.poll();
        if finished || st.elapsed_seconds % 5 == 0 {
            if let Some(ui) = tick_ui.upgrade() {
                apply_state(&ui, &st, finished);
            }
        }
    });

    ui.run().expect("Slint 事件循环启动失败");
}

fn primary_work_area() -> Option<RECT> {
    let mut area = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    unsafe {
        (SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut area as *mut RECT).cast(), 0) != 0)
            .then_some(area)
    }
}

fn place_initial_window(ui: &AgentQuotaApp) {
    ui.window().with_winit_window(|window| {
        if let Some((x, y)) = crate::read_window_position() {
            window.set_outer_position(PhysicalPosition::new(x, y));
        } else if let Some(work_area) = primary_work_area() {
            let size = window.outer_size();
            let margin = (16.0_f64 * window.scale_factor()).round() as i32;
            let x = work_area.right - size.width as i32 - margin;
            let y = work_area.bottom - size.height as i32 - margin;
            window.set_outer_position(PhysicalPosition::new(x, y));
        }
    });
}
