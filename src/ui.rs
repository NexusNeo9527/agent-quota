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
            dpi::{PhysicalPosition, PhysicalSize},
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
    model::{AgentQuotaReport, AgentStatus, MetricKind},
    settings::AppSettings,
};

const WINDOW_WIDTH: f32 = 340.0;

slint::slint! {
    #[edition = "1.19"]
    import { ScrollView } from "std-widgets.slint";

    export struct VisibleAgentRow {
        agent-id: string,
        name: string,
        tier: string,
        headline: string,
        has-bar: bool,
        percent: int,
        headline-tone: int,
    }

    export struct MetricRowItem {
        label: string,
        value: string,
        detail: string,
        kind: int,
        percent: int,
        bar-tone: int,
    }

    export struct SettingsAgentRow {
        agent-id: string,
        name: string,
        tier: string,
        enabled: bool,
    }

    component HeaderIcon inherits Rectangle {
        in property <string> commands;
        in property <color> stroke-color: #88929dff;
        in property <color> hover-bg: #181b1fff;
        callback invoked;
        width: 26px;
        height: 26px;
        border-radius: 6px;
        background: tap.has-hover ? root.hover-bg : transparent;
        Path {
            x: 5px;
            y: 5px;
            width: 16px;
            height: 16px;
            viewbox-x: 0;
            viewbox-y: 0;
            viewbox-width: 16;
            viewbox-height: 16;
            commands: root.commands;
            fill: transparent;
            stroke: root.stroke-color;
            stroke-width: 1.4px;
        }
        tap := TouchArea { clicked => { root.invoked(); } }
    }

    component PinBtn inherits Rectangle {
        in property <bool> pinned;
        callback invoked;
        width: 26px;
        height: 26px;
        border-radius: 6px;
        background: tap.has-hover ? #181b1fff : transparent;
        Path {
            x: 5px;
            y: 4px;
            width: 16px;
            height: 18px;
            viewbox-x: 0;
            viewbox-y: 0;
            viewbox-width: 16;
            viewbox-height: 18;
            commands: "M 5 2 L 11 2 L 11 7 L 14 10 L 14 11 L 2 11 L 2 10 L 5 7 Z M 8 11 L 8 16";
            fill: transparent;
            stroke: root.pinned ? #4cd492ff : #88929dff;
            stroke-width: 1.4px;
        }
        if !root.pinned : Path {
            x: 5px;
            y: 5px;
            width: 16px;
            height: 16px;
            viewbox-x: 0;
            viewbox-y: 0;
            viewbox-width: 16;
            viewbox-height: 16;
            commands: "M 3 3 L 13 13";
            fill: transparent;
            stroke: #88929dff;
            stroke-width: 1.4px;
        }
        tap := TouchArea { clicked => { root.invoked(); } }
    }

    component ToggleSwitch inherits Rectangle {
        in property <bool> checked;
        width: 32px;
        height: 17px;
        border-radius: 9px;
        background: root.checked ? #38b874ff : #23272dff;

        Rectangle {
            x: root.checked ? 17px : 2px;
            y: 2px;
            width: 13px;
            height: 13px;
            border-radius: 7px;
            background: #eef1f4ff;
        }
    }

    export component AgentQuotaApp inherits Window {
        title: "Agent 额度";
        icon: @image-url("../assets/app-icon-preview.png");
        no-frame: true;
        always-on-top: true;
        resize-border-width: 8px;
        background: transparent;
        min-width: 300px;
        min-height: 200px;
        preferred-width: 340px;
        preferred-height: root.window-height * 1px;

        in-out property <int> window-height: 320;
        // 0 = List, 1 = Detail, 2 = Settings
        in-out property <int> view-mode: 0;
        in-out property <bool> pinned: true;
        in-out property <bool> refreshing: false;
        in-out property <bool> filter-active: false;
        in-out property <int> total-count: 0;
        in-out property <int> visible-count: 0;
        in-out property <int> refresh-interval: 30;

        in-out property <[VisibleAgentRow]> visible-rows;
        in-out property <[SettingsAgentRow]> settings-agents;

        // Detail properties
        in-out property <string> detail-name: "";
        in-out property <string> detail-tier: "";
        in-out property <string> detail-headline: "";
        in-out property <int> detail-headline-tone: 0;
        in-out property <string> detail-alert: "";
        in-out property <[MetricRowItem]> detail-metrics;

        callback open-detail(string);
        callback go-back();
        callback toggle-settings();
        callback select-live-only();
        callback set-refresh-interval(int);
        callback toggle-agent(string);
        callback enable-all-agents();
        callback hide-current-agent();
        callback refresh-all();
        callback toggle-pin();
        callback minimize-window();
        callback close-app();

        Rectangle {
            width: parent.width;
            height: parent.height;
            border-radius: 10px;
            clip: true;
            background: #111315ff;
            border-width: 1px;
            border-color: #23272dff;

            // Header (40px)
            Rectangle {
                x: 0;
                y: 0;
                width: parent.width;
                height: 40px;
                background: #111315ff;

                if root.view-mode == 0 : Text {
                    x: 16px;
                    y: 0;
                    width: parent.width - 170px;
                    height: parent.height;
                    text: "Agent 额度";
                    color: #eef1f4ff;
                    font-size: 13px;
                    font-weight: 600;
                    vertical-alignment: center;
                }

                if root.view-mode > 0 : HorizontalLayout {
                    x: 8px;
                    y: 0;
                    height: parent.height;
                    spacing: 4px;
                    alignment: start;

                    HeaderIcon {
                        y: 7px;
                        commands: "M 10 4 L 6 8 L 10 12";
                        stroke-color: #eef1f4ff;
                        invoked => { root.go-back(); }
                    }

                    Text {
                        text: root.view-mode == 1 ? root.detail-name : "筛选";
                        color: #eef1f4ff;
                        font-size: 13px;
                        font-weight: 600;
                        vertical-alignment: center;
                    }
                }

                HeaderIcon {
                    x: parent.width - 150px;
                    y: 7px;
                    commands: "M 2 4 L 14 4 M 5 2 L 5 6 M 2 8 L 14 8 M 11 6 L 11 10 M 2 12 L 14 12 M 6 10 L 6 14";
                    stroke-color: (root.view-mode == 2 || root.filter-active) ? #4cd492ff : #88929dff;
                    invoked => { root.toggle-settings(); }
                }
                HeaderIcon {
                    x: parent.width - 122px;
                    y: 7px;
                    commands: "M 13 6 C 12 3 9 2 6 3 C 3 4 2 7 3 10 C 4 13 7 14 10 13 C 11 13 12 12 13 11 M 13 2 L 13 6 L 9 6";
                    stroke-color: root.refreshing ? #4cd492ff : #88929dff;
                    invoked => { root.refresh-all(); }
                }
                PinBtn {
                    x: parent.width - 94px;
                    y: 7px;
                    pinned: root.pinned;
                    invoked => { root.toggle-pin(); }
                }
                HeaderIcon {
                    x: parent.width - 66px;
                    y: 7px;
                    commands: "M 3 8 L 13 8";
                    invoked => { root.minimize-window(); }
                }
                HeaderIcon {
                    x: parent.width - 38px;
                    y: 7px;
                    commands: "M 4 4 L 12 12 M 12 4 L 4 12";
                    hover-bg: #e06c7522;
                    invoked => { root.close-app(); }
                }
            }

            Rectangle {
                x: 0;
                y: 40px;
                width: parent.width;
                height: 1px;
                background: #1d2127ff;
            }

            // View 0: Flat Hairline List
            if root.view-mode == 0 : ScrollView {
                x: 0;
                y: 41px;
                width: parent.width;
                height: parent.height - 41px;

                VerticalLayout {
                    width: root.width - 8px;

                    if root.visible-count == 0 : VerticalLayout {
                        padding-top: 56px;
                        padding-left: 16px;
                        padding-right: 16px;
                        spacing: 10px;
                        alignment: center;

                        Text {
                            text: root.total-count == 0 ?
                                  (root.refreshing ? "扫描中…" : "未检测到 Agent") :
                                  "无匹配 Agent";
                            color: #88929dff;
                            font-size: 12.5px;
                            horizontal-alignment: center;
                        }

                        if root.total-count > 0 : Rectangle {
                            height: 26px;
                            border-radius: 6px;
                            background: reset-tap.has-hover ? #181b1fff : transparent;
                            Text {
                                width: parent.width;
                                height: parent.height;
                                text: "重置筛选";
                                color: #4cd492ff;
                                font-size: 12px;
                                font-weight: 600;
                                horizontal-alignment: center;
                                vertical-alignment: center;
                            }
                            reset-tap := TouchArea {
                                clicked => { root.enable-all-agents(); }
                            }
                        }
                    }

                    for row[idx] in root.visible-rows : Rectangle {
                        height: 44px;
                        background: row-tap.has-hover ? #181b1fff : transparent;

                        row-tap := TouchArea {
                            clicked => { root.open-detail(row.agent-id); }
                        }

                        HorizontalLayout {
                            padding-left: 16px;
                            padding-right: 16px;
                            spacing: 8px;

                            HorizontalLayout {
                                horizontal-stretch: 1;
                                spacing: 7px;
                                alignment: start;

                                Text {
                                    text: row.name;
                                    color: #eef1f4ff;
                                    font-size: 13px;
                                    font-weight: 500;
                                    vertical-alignment: center;
                                }
                                Text {
                                    text: row.tier;
                                    color: #88929dff;
                                    font-size: 11.5px;
                                    vertical-alignment: center;
                                }
                            }

                            if row.has-bar : Rectangle {
                                y: 20px;
                                width: 48px;
                                height: 3px;
                                border-radius: 2px;
                                background: #23272dff;
                                Rectangle {
                                    x: 0;
                                    y: 0;
                                    width: parent.width * row.percent / 100;
                                    height: parent.height;
                                    border-radius: 2px;
                                    background: row.headline-tone == 0 ? #4cd492ff :
                                                row.headline-tone == 1 ? #e5a93cff : #e06c75ff;
                                }
                            }

                            Text {
                                min-width: 44px;
                                text: row.headline;
                                color: row.headline-tone == 0 ? #4cd492ff :
                                       row.headline-tone == 1 ? #e5a93cff :
                                       row.headline-tone == 2 ? #e06c75ff : #88929dff;
                                font-size: 13px;
                                font-weight: 600;
                                horizontal-alignment: right;
                                vertical-alignment: center;
                            }
                        }

                        if idx < root.visible-rows.length - 1 : Rectangle {
                            x: 16px;
                            y: parent.height - 1px;
                            width: parent.width - 32px;
                            height: 1px;
                            background: #1d2127ff;
                        }
                    }
                }
            }

            // View 1: Agent Detail
            if root.view-mode == 1 : ScrollView {
                x: 0;
                y: 41px;
                width: parent.width;
                height: parent.height - 41px;

                VerticalLayout {
                    width: root.width - 8px;
                    padding-left: 16px;
                    padding-right: 16px;
                    padding-top: 14px;
                    padding-bottom: 14px;
                    spacing: 12px;

                    HorizontalLayout {
                        spacing: 8px;
                        Text {
                            text: root.detail-tier;
                            color: #88929dff;
                            font-size: 12.5px;
                            vertical-alignment: center;
                            horizontal-stretch: 1;
                        }
                        Text {
                            text: root.detail-headline;
                            color: root.detail-headline-tone == 0 ? #4cd492ff :
                                   root.detail-headline-tone == 1 ? #e5a93cff :
                                   root.detail-headline-tone == 2 ? #e06c75ff : #eef1f4ff;
                            font-size: 22px;
                            font-weight: 600;
                            vertical-alignment: center;
                        }
                    }

                    if root.detail-alert != "" : Text {
                        text: root.detail-alert;
                        color: #e5a93cff;
                        font-size: 11.5px;
                        wrap: word-wrap;
                    }

                    if root.detail-metrics.length > 0 : Rectangle {
                        height: 1px;
                        background: #1d2127ff;
                    }

                    for metric[idx] in root.detail-metrics : VerticalLayout {
                        spacing: 6px;

                        if metric.kind == 0 : VerticalLayout {
                            spacing: 6px;

                            HorizontalLayout {
                                Text {
                                    text: metric.label;
                                    color: #eef1f4ff;
                                    font-size: 12.5px;
                                    font-weight: 500;
                                    horizontal-stretch: 1;
                                }
                                Text {
                                    text: metric.value;
                                    color: metric.bar-tone == 0 ? #4cd492ff :
                                           metric.bar-tone == 1 ? #e5a93cff : #e06c75ff;
                                    font-size: 13px;
                                    font-weight: 600;
                                }
                            }

                            Rectangle {
                                height: 4px;
                                border-radius: 2px;
                                background: #23272dff;
                                Rectangle {
                                    x: 0;
                                    y: 0;
                                    width: parent.width * metric.percent / 100;
                                    height: parent.height;
                                    border-radius: 2px;
                                    background: metric.bar-tone == 0 ? #4cd492ff :
                                                metric.bar-tone == 1 ? #e5a93cff : #e06c75ff;
                                }
                            }

                            Text {
                                text: metric.detail;
                                color: #88929dff;
                                font-size: 11px;
                                horizontal-alignment: right;
                            }
                        }

                        if metric.kind != 0 : VerticalLayout {
                            spacing: 3px;

                            HorizontalLayout {
                                Text {
                                    text: metric.label;
                                    color: #88929dff;
                                    font-size: 12.5px;
                                    horizontal-stretch: 1;
                                    vertical-alignment: center;
                                }
                                Text {
                                    text: metric.value;
                                    color: metric.kind == 1 || metric.kind == 2 ? #4cd492ff : #eef1f4ff;
                                    font-size: 13px;
                                    font-weight: 600;
                                    vertical-alignment: center;
                                }
                            }

                            if metric.detail != "" : Text {
                                text: metric.detail;
                                color: #5c6672ff;
                                font-size: 11px;
                                horizontal-alignment: right;
                            }
                        }

                        if idx < root.detail-metrics.length - 1 : Rectangle {
                            height: 1px;
                            background: #1d2127ff;
                        }
                    }

                    Rectangle {
                        height: 1px;
                        background: #1d2127ff;
                    }

                    Rectangle {
                        height: 28px;
                        border-radius: 6px;
                        background: hide-tap.has-hover ? #181b1fff : transparent;
                        Text {
                            width: parent.width;
                            height: parent.height;
                            text: "隐藏";
                            color: hide-tap.has-hover ? #eef1f4ff : #5c6672ff;
                            font-size: 11.5px;
                            horizontal-alignment: center;
                            vertical-alignment: center;
                        }
                        hide-tap := TouchArea {
                            clicked => { root.hide-current-agent(); }
                        }
                    }
                }
            }

            // View 2: Filter & Settings
            if root.view-mode == 2 : ScrollView {
                x: 0;
                y: 41px;
                width: parent.width;
                height: parent.height - 41px;

                VerticalLayout {
                    width: root.width - 8px;

                    // Refresh interval selector
                    Rectangle {
                        height: 40px;
                        HorizontalLayout {
                            padding-left: 16px;
                            padding-right: 14px;
                            spacing: 4px;
                            Text {
                                text: "自动刷新";
                                color: #eef1f4ff;
                                font-size: 12.5px;
                                font-weight: 500;
                                vertical-alignment: center;
                                horizontal-stretch: 1;
                            }
                            for opt in [
                                { label: "15s", val: 15 },
                                { label: "30s", val: 30 },
                                { label: "60s", val: 60 },
                                { label: "手动", val: 0 },
                            ] : Rectangle {
                                y: 8px;
                                height: 24px;
                                border-radius: 5px;
                                background: root.refresh-interval == opt.val ? #181b1fff : transparent;
                                HorizontalLayout {
                                    padding-left: 7px;
                                    padding-right: 7px;
                                    Text {
                                        text: opt.label;
                                        color: root.refresh-interval == opt.val ? #4cd492ff : #88929dff;
                                        font-size: 11px;
                                        font-weight: root.refresh-interval == opt.val ? 600 : 400;
                                        vertical-alignment: center;
                                    }
                                }
                                opt-tap := TouchArea {
                                    clicked => { root.set-refresh-interval(opt.val); }
                                }
                            }
                        }
                        Rectangle {
                            x: 0;
                            y: parent.height - 1px;
                            width: parent.width;
                            height: 1px;
                            background: #1d2127ff;
                        }
                    }

                    // Agent toggles
                    for item[idx] in root.settings-agents : Rectangle {
                        height: 40px;
                        background: item-tap.has-hover ? #181b1fff : transparent;

                        item-tap := TouchArea {
                            clicked => { root.toggle-agent(item.agent-id); }
                        }

                        HorizontalLayout {
                            padding-left: 16px;
                            padding-right: 16px;
                            spacing: 8px;

                            HorizontalLayout {
                                horizontal-stretch: 1;
                                spacing: 7px;
                                alignment: start;
                                Text {
                                    text: item.name;
                                    color: item.enabled ? #eef1f4ff : #5c6672ff;
                                    font-size: 12.5px;
                                    font-weight: 500;
                                    vertical-alignment: center;
                                }
                                Text {
                                    text: item.tier;
                                    color: #5c6672ff;
                                    font-size: 11px;
                                    vertical-alignment: center;
                                }
                            }

                            ToggleSwitch {
                                y: 11px;
                                checked: item.enabled;
                            }
                        }

                        if idx < root.settings-agents.length - 1 : Rectangle {
                            x: 16px;
                            y: parent.height - 1px;
                            width: parent.width - 32px;
                            height: 1px;
                            background: #1d2127ff;
                        }
                    }

                    if root.settings-agents.length > 0 : Rectangle {
                        height: 36px;
                        Rectangle {
                            x: 0;
                            y: 0;
                            width: parent.width;
                            height: 1px;
                            background: #1d2127ff;
                        }
                        HorizontalLayout {
                            padding-left: 16px;
                            padding-right: 16px;
                            spacing: 12px;

                            Rectangle {
                                horizontal-stretch: 1;
                                border-radius: 5px;
                                background: live-only-tap.has-hover ? #181b1fff : transparent;
                                Text {
                                    width: parent.width;
                                    height: parent.height;
                                    text: "仅选有额度";
                                    color: #88929dff;
                                    font-size: 11.5px;
                                    font-weight: 500;
                                    horizontal-alignment: center;
                                    vertical-alignment: center;
                                }
                                live-only-tap := TouchArea {
                                    clicked => { root.select-live-only(); }
                                }
                            }

                            if root.filter-active : Rectangle {
                                horizontal-stretch: 1;
                                border-radius: 5px;
                                background: show-all-tap.has-hover ? #181b1fff : transparent;
                                Text {
                                    width: parent.width;
                                    height: parent.height;
                                    text: "全部显示";
                                    color: #4cd492ff;
                                    font-size: 11.5px;
                                    font-weight: 600;
                                    horizontal-alignment: center;
                                    vertical-alignment: center;
                                }
                                show-all-tap := TouchArea {
                                    clicked => { root.enable-all-agents(); }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    List,
    Detail,
    Settings,
}

impl ViewMode {
    fn as_int(self) -> i32 {
        match self {
            Self::List => 0,
            Self::Detail => 1,
            Self::Settings => 2,
        }
    }
}

struct UiState {
    reports: Vec<AgentQuotaReport>,
    settings: AppSettings,
    view_mode: ViewMode,
    selected_agent_id: Option<String>,
    elapsed_seconds: u64,
    receiver: Option<Receiver<Vec<AgentQuotaReport>>>,
}

impl UiState {
    fn new(settings: AppSettings) -> Self {
        Self {
            reports: Vec::new(),
            settings,
            view_mode: ViewMode::List,
            selected_agent_id: None,
            elapsed_seconds: 0,
            receiver: None,
        }
    }

    fn is_report_visible(&self, report: &AgentQuotaReport) -> bool {
        self.settings.is_agent_enabled(report.kind.id())
    }

    fn visible_reports(&self) -> Vec<&AgentQuotaReport> {
        self.reports
            .iter()
            .filter(|r| self.is_report_visible(r))
            .collect()
    }

    fn selected_report(&self) -> Option<&AgentQuotaReport> {
        let id = self.selected_agent_id.as_deref()?;
        self.reports.iter().find(|r| r.kind.id() == id)
    }

    fn has_active_filter(&self) -> bool {
        self.reports
            .iter()
            .any(|r| !self.settings.is_agent_enabled(r.kind.id()))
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
                if self.view_mode == ViewMode::Detail && self.selected_report().is_none() {
                    self.view_mode = ViewMode::List;
                    self.selected_agent_id = None;
                }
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

fn percent_tone(remaining: f64) -> i32 {
    if remaining >= 30.0 {
        0
    } else if remaining >= 10.0 {
        1
    } else {
        2
    }
}

fn report_headline_tone(report: &AgentQuotaReport) -> i32 {
    if let Some(p) = report.primary_percent {
        return percent_tone(p);
    }
    match report.status {
        AgentStatus::Ok => {
            if matches!(
                report.headline.as_str(),
                "已安装" | "已配置" | "未订阅" | "按量"
            ) {
                3
            } else {
                0
            }
        }
        AgentStatus::Alert(_) => 1,
    }
}

fn compute_window_height(state: &UiState) -> i32 {
    let height = match state.view_mode {
        ViewMode::List => {
            let visible = state.visible_reports().len() as i32;
            let body = if visible == 0 { 160 } else { visible * 44 };
            42 + body
        }
        ViewMode::Detail => {
            if let Some(report) = state.selected_report() {
                let mut h = 42 + 28 + 30 + 28 + 16;
                if matches!(report.status, AgentStatus::Alert(_)) {
                    h += 24;
                }
                for metric in &report.metrics {
                    h += match &metric.kind {
                        MetricKind::Percentage { .. } => 56,
                        MetricKind::Balance { detail, .. }
                        | MetricKind::Unlimited { detail }
                        | MetricKind::Info { detail, .. } => {
                            if detail.is_empty() { 34 } else { 48 }
                        }
                    };
                }
                h
            } else {
                200
            }
        }
        ViewMode::Settings => {
            let count = state.reports.len() as i32;
            let action_row = if count > 0 { 36 } else { 0 };
            42 + 40 + count * 40 + action_row
        }
    };

    height.clamp(200, 460)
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

fn apply_state(
    ui: &AgentQuotaApp,
    state: &UiState,
    view_mode_cell: &Cell<i32>,
    resize: bool,
) {
    let mode_int = state.view_mode.as_int();
    view_mode_cell.set(mode_int);

    let visible = state.visible_reports();
    let total_count = state.reports.len();
    let visible_count = visible.len();

    ui.set_view_mode(mode_int);
    ui.set_pinned(state.settings.pinned);
    ui.set_refreshing(state.receiver.is_some());
    ui.set_filter_active(state.has_active_filter());
    ui.set_total_count(total_count as i32);
    ui.set_visible_count(visible_count as i32);
    ui.set_refresh_interval(state.settings.refresh_interval_secs as i32);

    let visible_rows: Vec<VisibleAgentRow> = visible
        .iter()
        .map(|report| {
            let (has_bar, percent) = match report.primary_percent {
                Some(p) => (true, p.round().clamp(0.0, 100.0) as i32),
                None => (false, 0),
            };
            VisibleAgentRow {
                agent_id: report.kind.id().into(),
                name: report.kind.display_name().into(),
                tier: report.tier.badge_text().into(),
                headline: report.headline.clone().into(),
                has_bar,
                percent,
                headline_tone: report_headline_tone(report),
            }
        })
        .collect();
    ui.set_visible_rows(ModelRc::new(VecModel::from(visible_rows)));

    let settings_rows: Vec<SettingsAgentRow> = state
        .reports
        .iter()
        .map(|report| SettingsAgentRow {
            agent_id: report.kind.id().into(),
            name: report.kind.display_name().into(),
            tier: report.tier.badge_text().into(),
            enabled: state.settings.is_agent_enabled(report.kind.id()),
        })
        .collect();
    ui.set_settings_agents(ModelRc::new(VecModel::from(settings_rows)));

    if state.view_mode == ViewMode::Detail {
        if let Some(report) = state.selected_report() {
            ui.set_detail_name(report.kind.display_name().into());
            ui.set_detail_tier(report.tier.badge_text().into());
            ui.set_detail_headline(report.headline.clone().into());
            ui.set_detail_headline_tone(report_headline_tone(report));

            let alert = match &report.status {
                AgentStatus::Ok => String::new(),
                AgentStatus::Alert(msg) => msg.clone(),
            };
            ui.set_detail_alert(alert.into());

            let metrics: Vec<MetricRowItem> = report
                .metrics
                .iter()
                .map(|m| match &m.kind {
                    MetricKind::Percentage {
                        remaining_percent,
                        reset_label,
                        ..
                    } => {
                        let rem = remaining_percent.round().clamp(0.0, 100.0) as i32;
                        MetricRowItem {
                            label: m.label.clone().into(),
                            value: format!("{rem}%").into(),
                            detail: reset_label.clone().into(),
                            kind: 0,
                            percent: rem,
                            bar_tone: percent_tone(*remaining_percent),
                        }
                    }
                    MetricKind::Balance { formatted, detail } => MetricRowItem {
                        label: m.label.clone().into(),
                        value: formatted.clone().into(),
                        detail: detail.clone().into(),
                        kind: 1,
                        percent: 0,
                        bar_tone: 0,
                    },
                    MetricKind::Unlimited { detail } => MetricRowItem {
                        label: m.label.clone().into(),
                        value: "无限制".into(),
                        detail: detail.clone().into(),
                        kind: 2,
                        percent: 100,
                        bar_tone: 0,
                    },
                    MetricKind::Info { value, detail } => MetricRowItem {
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

    if resize {
        resize_window_height(ui, compute_window_height(state));
    }
}

pub fn run() {
    let settings = AppSettings::load();
    let initial_pinned = settings.pinned;
    let ui = AgentQuotaApp::new().expect("无法创建 Slint 窗口");

    ui.set_pinned(initial_pinned);
    ui.window().with_winit_window(|window| {
        window.set_window_level(if initial_pinned {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        });
    });

    let pos_ui = ui.as_weak();
    let pos_timer = Timer::default();
    pos_timer.start(TimerMode::SingleShot, Duration::from_millis(80), move || {
        if let Some(ui) = pos_ui.upgrade() {
            place_initial_window(&ui);
        }
    });

    let view_mode_cell = Rc::new(Cell::new(0i32));
    let cursor_position = Rc::new(Cell::new((-1.0f64, -1.0f64)));
    let drag_cursor = cursor_position.clone();
    let drag_mode = view_mode_cell.clone();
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
                let mode = drag_mode.get();
                slint_window.with_winit_window(|window| {
                    let scale = window.scale_factor();
                    let min_x = if mode > 0 { 38.0 * scale } else { 0.0 };
                    let max_x = window.inner_size().width as f64 - 154.0 * scale;
                    if y < 40.0 * scale && x >= min_x && x < max_x {
                        let _ = window.drag_window();
                    }
                });
            }
            _ => {}
        }
        EventResult::Propagate
    });

    let state = Rc::new(RefCell::new(UiState::new(settings)));
    state.borrow_mut().start_refresh();
    apply_state(&ui, &state.borrow(), &view_mode_cell, true);

    {
        let st = state.clone();
        let vm = view_mode_cell.clone();
        let weak = ui.as_weak();
        ui.on_open_detail(move |agent_id| {
            let mut st = st.borrow_mut();
            st.selected_agent_id = Some(agent_id.to_string());
            st.view_mode = ViewMode::Detail;
            if let Some(ui) = weak.upgrade() {
                apply_state(&ui, &st, &vm, true);
            }
        });
    }

    {
        let st = state.clone();
        let vm = view_mode_cell.clone();
        let weak = ui.as_weak();
        ui.on_go_back(move || {
            let mut st = st.borrow_mut();
            st.view_mode = ViewMode::List;
            st.selected_agent_id = None;
            if let Some(ui) = weak.upgrade() {
                apply_state(&ui, &st, &vm, true);
            }
        });
    }

    {
        let st = state.clone();
        let vm = view_mode_cell.clone();
        let weak = ui.as_weak();
        ui.on_toggle_settings(move || {
            let mut st = st.borrow_mut();
            st.view_mode = if st.view_mode == ViewMode::Settings {
                ViewMode::List
            } else {
                ViewMode::Settings
            };
            if let Some(ui) = weak.upgrade() {
                apply_state(&ui, &st, &vm, true);
            }
        });
    }

    {
        let st = state.clone();
        let vm = view_mode_cell.clone();
        let weak = ui.as_weak();
        ui.on_select_live_only(move || {
            let mut st = st.borrow_mut();
            let live_flags: Vec<(String, bool)> = st
                .reports
                .iter()
                .map(|r| (r.kind.id().to_owned(), r.has_live_quota()))
                .collect();
            for (id, live) in live_flags {
                st.settings.set_agent_enabled(&id, live);
            }
            st.settings.save();
            if let Some(ui) = weak.upgrade() {
                apply_state(&ui, &st, &vm, true);
            }
        });
    }

    {
        let st = state.clone();
        let vm = view_mode_cell.clone();
        let weak = ui.as_weak();
        ui.on_set_refresh_interval(move |secs| {
            let mut st = st.borrow_mut();
            st.settings.set_refresh_interval(secs.max(0) as u64);
            st.elapsed_seconds = 0;
            st.settings.save();
            if let Some(ui) = weak.upgrade() {
                apply_state(&ui, &st, &vm, false);
            }
        });
    }

    {
        let st = state.clone();
        let vm = view_mode_cell.clone();
        let weak = ui.as_weak();
        ui.on_toggle_agent(move |agent_id| {
            let mut st = st.borrow_mut();
            st.settings.toggle_agent(agent_id.as_str());
            st.settings.save();
            if let Some(ui) = weak.upgrade() {
                apply_state(&ui, &st, &vm, true);
            }
        });
    }

    {
        let st = state.clone();
        let vm = view_mode_cell.clone();
        let weak = ui.as_weak();
        ui.on_enable_all_agents(move || {
            let mut st = st.borrow_mut();
            st.settings.enable_all();
            st.settings.save();
            if let Some(ui) = weak.upgrade() {
                apply_state(&ui, &st, &vm, true);
            }
        });
    }

    {
        let st = state.clone();
        let vm = view_mode_cell.clone();
        let weak = ui.as_weak();
        ui.on_hide_current_agent(move || {
            let mut st = st.borrow_mut();
            if let Some(id) = st.selected_agent_id.clone() {
                st.settings.set_agent_enabled(&id, false);
                st.settings.save();
            }
            st.view_mode = ViewMode::List;
            st.selected_agent_id = None;
            if let Some(ui) = weak.upgrade() {
                apply_state(&ui, &st, &vm, true);
            }
        });
    }

    {
        let st = state.clone();
        let vm = view_mode_cell.clone();
        let weak = ui.as_weak();
        ui.on_refresh_all(move || {
            let mut st = st.borrow_mut();
            st.start_refresh();
            if let Some(ui) = weak.upgrade() {
                apply_state(&ui, &st, &vm, false);
            }
        });
    }

    {
        let st = state.clone();
        let weak = ui.as_weak();
        ui.on_toggle_pin(move || {
            let mut st = st.borrow_mut();
            let next = !st.settings.pinned;
            st.settings.pinned = next;
            st.settings.save();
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
    let tick_vm = view_mode_cell.clone();
    let tick_ui = ui.as_weak();
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_secs(1), move || {
        let mut st = tick_state.borrow_mut();
        st.elapsed_seconds += 1;
        let interval = st.settings.refresh_interval_secs;
        if interval > 0 && st.elapsed_seconds >= interval {
            st.elapsed_seconds = 0;
            st.start_refresh();
        }
        let finished = st.poll();
        if finished {
            if let Some(ui) = tick_ui.upgrade() {
                apply_state(&ui, &st, &tick_vm, true);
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
