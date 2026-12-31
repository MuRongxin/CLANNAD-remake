//! Android 无障碍桥接的**协议层**。
//!
//! 协议层（快照 JSON、播报路由、事件枚举、动作编码）**平台无关**：Linux 宿主机
//! `cargo test` 可以全覆盖，只有 [`bridge`] 子模块带 `#[cfg(target_os = "android")]`。
//! Windows 端复用同一份协议层，不各自造一套。
//!
//! 两条硬规则：
//!
//! * **整页快照，不做增量合并**：Java 侧合并增量会产生幽灵节点与悬空父子关系，
//!   而经过 A2 窗口虚拟化后每页最多 ≤96 个节点，整页重推的代价可以接受。
//!   只有语义树真的脏了才推一次。
//! * **物理像素**：`SemanticNode::bounds` 一律是逻辑 1280×720 坐标，序列化前
//!   必须用 [`physical_bounds`] 换算成窗口物理像素，否则读屏的触摸探索会点错位置。

use super::diff::{physical_bounds, SemanticNode};
use super::ids::NodeId;
use super::narration::{Announcement, AnnouncementKind};
use crate::settings::{AccessibilityMode, AccessibilitySettings};
use accesskit::{Action as PlatformAction, Live, Role};
use serde::Serialize;

/// 一次投影的完整快照：只在脏变更时整页推给 Java。
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub root: NodeId,
    pub focus: NodeId,
    /// `ids::view` 槽位。
    pub view: u8,
    pub title: String,
    pub modal: bool,
    pub nodes: Vec<SemanticNode>,
}

/// 逻辑坐标 → 物理像素的换算参数。
///
/// 来自 `renderer.geometry(ignore_safe_area)`，与 `src/runtime.rs` 的 IME 坐标
/// 换算完全同源：换算口径一旦分叉，读屏点击位置就会和画面错位。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    /// 物理像素 / 逻辑像素。
    pub scale: f64,
    /// 画布左上角在屏幕上的物理偏移。
    pub origin: [f64; 2],
}

impl Geometry {
    pub fn new(scale: f32, origin_x: f32, origin_y: f32) -> Self {
        Self {
            scale: f64::from(scale),
            origin: [f64::from(origin_x), f64::from(origin_y)],
        }
    }
}

/// 平台动作的紧凑编码：与 `AccessibilityHost.ActionRouter` 一一对应。
///
/// 数值只增不改：Java 侧按整数回传，重新编号会让旧客户端认错动作。
pub const ACTION_CLICK: i32 = 0;
pub const ACTION_INCREMENT: i32 = 1;
pub const ACTION_DECREMENT: i32 = 2;
pub const ACTION_SCROLL_UP: i32 = 3;
pub const ACTION_SCROLL_DOWN: i32 = 4;

/// 「没有自定义动作」的哨兵值：Java 侧用 `-1` 表示只回传标准动作。
pub const NO_CUSTOM_ACTION: i32 = -1;

/// 紧凑编码 → 平台动作。未知编码一律拒绝，不猜。
pub fn action_from_code(code: i32) -> Option<PlatformAction> {
    Some(match code {
        ACTION_CLICK => PlatformAction::Click,
        ACTION_INCREMENT => PlatformAction::Increment,
        ACTION_DECREMENT => PlatformAction::Decrement,
        ACTION_SCROLL_UP => PlatformAction::ScrollUp,
        ACTION_SCROLL_DOWN => PlatformAction::ScrollDown,
        _ => return None,
    })
}

/// 平台动作 → 紧凑编码。语义层不导出的动作返回 `None`。
pub fn code_from_action(action: PlatformAction) -> Option<i32> {
    Some(match action {
        PlatformAction::Click => ACTION_CLICK,
        PlatformAction::Increment => ACTION_INCREMENT,
        PlatformAction::Decrement => ACTION_DECREMENT,
        PlatformAction::ScrollUp => ACTION_SCROLL_UP,
        PlatformAction::ScrollDown => ACTION_SCROLL_DOWN,
        _ => return None,
    })
}

/// Java 侧回调进 Rust 的事件。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AndroidEvent {
    /// 读屏（触摸浏览或语音反馈服务）开关变化。
    ScreenReaderChanged(bool),
    /// 读屏对某个节点执行了动作。
    NodeAction {
        node_id: u64,
        action: PlatformAction,
        custom_id: Option<i32>,
    },
    /// 内置 TTS 的一条播报结束：成功、失败或被打断都必须回调，
    /// 否则 Rust 侧的 `audio.narrating()` 通道锁会永远泄漏。
    SpeechFinished { generation: u64 },
}

/// 一条播报的去向。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Route {
    /// 交给内置 TTS（`AccessibilitySpeech`）。
    Speech,
    /// 交给系统读屏（`AccessibilityHost` 的 `LIVE_ANNOUNCER` / `announce`）。
    Host,
    /// 丢弃。
    Drop,
}

/// 播报路由门控：防双声道撞音。
///
/// `Auto` 下检测到 TalkBack 时，正文与界面播报一律走系统无障碍通道，
/// **绝不同时拉起 `AccessibilitySpeech`**；只有玩家显式切到 `SelfVoicing`
/// 才驱动内置 TTS，`ScreenReaderOnly` 永不初始化 TTS。
pub fn route(mode: AccessibilityMode, screen_reader_active: bool) -> Route {
    match mode {
        AccessibilityMode::Off => Route::Drop,
        AccessibilityMode::SelfVoicing => Route::Speech,
        AccessibilityMode::ScreenReaderOnly => Route::Host,
        // 没有读屏就没有无障碍运行时，自然没有播报。
        AccessibilityMode::Auto if screen_reader_active => Route::Host,
        AccessibilityMode::Auto => Route::Drop,
    }
}

/// 是否必须打断在途播报。
///
/// 台词主/副语言是同一句的两段，必须排队（`QUEUE_ADD`）；其余一切都是
/// 「玩家明确要求」或「不能错过的演出」，必须抢占（`QUEUE_FLUSH`）。
pub fn interrupts(kind: AnnouncementKind) -> bool {
    !matches!(kind, AnnouncementKind::Secondary)
}

/// 下发给 `AccessibilitySpeech.speak` 的参数。
#[derive(Clone, Debug, PartialEq)]
pub struct SpeechRequest {
    pub generation: u64,
    pub text: String,
    /// BCP-47 语言标签。
    pub lang: String,
    pub rate: f32,
    pub volume: f32,
    pub interrupt: bool,
}

/// 一条播报 → 内置 TTS 请求。
pub fn speech_request(
    announcement: &Announcement,
    settings: AccessibilitySettings,
) -> SpeechRequest {
    SpeechRequest {
        generation: announcement.generation,
        text: announcement.text.clone(),
        lang: announcement.language.bcp47().to_owned(),
        rate: settings.tts_rate,
        volume: settings.tts_volume,
        interrupt: interrupts(announcement.kind),
    }
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::Window => "window",
        Role::Group | Role::Toolbar => "group",
        Role::AlertDialog => "dialog",
        Role::Status => "status",
        Role::Button | Role::MenuItem => "button",
        Role::Switch | Role::CheckBox | Role::RadioButton => "switch",
        Role::Tab => "tab",
        Role::Slider | Role::ProgressIndicator => "slider",
        Role::List => "list",
        Role::ListItem | Role::ListBoxOption => "list_item",
        // 文本输入与纯文本一律按 `label` 上报：紧凑角色集里没有更贴切的槽位，
        // 读屏至少能念出内容，不会把玩家引到一个点不动的控件上。
        _ => "label",
    }
}

fn action_name(action: PlatformAction) -> Option<&'static str> {
    Some(match action {
        PlatformAction::Click => "click",
        PlatformAction::Increment => "inc",
        PlatformAction::Decrement => "dec",
        PlatformAction::ScrollUp => "scroll_up",
        PlatformAction::ScrollDown => "scroll_down",
        _ => return None,
    })
}

fn live_name(live: Live) -> &'static str {
    match live {
        Live::Off => "off",
        Live::Polite => "polite",
        Live::Assertive => "assertive",
    }
}

#[derive(Serialize)]
struct JsonCustomAction {
    id: i32,
    label: String,
}

#[derive(Serialize)]
struct JsonNode {
    /// 十进制字符串：64 位 `NodeId` 走 JSON 数字会被 `org.json` 当 double 读，
    /// 精度一丢节点身份就废了。
    id: String,
    role: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    label: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    value: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    desc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    lang: Option<&'static str>,
    live: &'static str,
    modal: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    selected: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    toggled: Option<bool>,
    disabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pos: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bounds: Option<[i64; 4]>,
    children: Vec<String>,
    actions: Vec<&'static str>,
    custom: Vec<JsonCustomAction>,
}

#[derive(Serialize)]
struct JsonSnapshot {
    root: String,
    focus: String,
    modal: bool,
    view: u8,
    title: String,
    nodes: Vec<JsonNode>,
}

fn json_node(node: &SemanticNode, geometry: Geometry) -> JsonNode {
    JsonNode {
        id: node.id.raw().to_string(),
        role: role_name(node.role),
        label: node.label.clone(),
        value: node.value.clone(),
        desc: node.description.clone(),
        lang: node.language,
        live: live_name(node.live),
        modal: node.modal,
        selected: node.selected,
        toggled: node.toggled,
        disabled: node.disabled,
        pos: node.position_in_set,
        size: node.size_of_set,
        // 逻辑坐标 → 窗口物理像素，四舍五入成整数交给 `setBoundsInScreen`。
        bounds: node.bounds.map(|bounds| {
            physical_bounds(bounds, geometry.scale, geometry.origin)
                .map(|value| value.round() as i64)
        }),
        children: node.children.iter().map(|id| id.raw().to_string()).collect(),
        actions: node
            .actions
            .iter()
            .filter_map(|action| action_name(*action))
            .collect(),
        custom: node
            .custom_actions
            .iter()
            .map(|action| JsonCustomAction {
                id: action.id,
                label: action.description.clone(),
            })
            .collect(),
    }
}

/// 把一份快照编码成 JSON。
///
/// 失败时返回 `"{}``：Java 侧解析空对象等于「这一帧没有树」，
/// 宁可让读屏停在上一个可用的树上，也不能把游戏搞崩。
pub fn encode_snapshot(snapshot: &Snapshot, geometry: Geometry) -> String {
    let json = JsonSnapshot {
        root: snapshot.root.raw().to_string(),
        focus: snapshot.focus.raw().to_string(),
        modal: snapshot.modal,
        view: snapshot.view,
        title: snapshot.title.clone(),
        nodes: snapshot
            .nodes
            .iter()
            .map(|node| json_node(node, geometry))
            .collect(),
    };
    serde_json::to_string(&json).unwrap_or_else(|_| "{}".to_owned())
}

/// JNI 胶水层：事件队列与下发调用。只在 Android 上编译。
#[cfg(target_os = "android")]
pub(crate) mod bridge {
    use super::{AndroidEvent, SpeechRequest};
    use crate::a11y::MAX_PENDING_ACTIONS;
    use anyhow::{Context, Result};
    use jni::objects::JValue;
    use std::sync::Mutex;

    /// 状态与锁释放信号。
    ///
    /// **绝不能因为连点动作把队列塞满而被丢弃**：丢一条 `SpeechFinished` 就等于
    /// 永久泄漏 Rust 侧的朗读通道锁，BGM ducking 与 `Auto` 翻页会永远卡住。
    #[derive(Default)]
    struct Signals {
        screen_reader: Option<bool>,
        finished: Vec<u64>,
    }

    static SIGNALS: Mutex<Signals> = Mutex::new(Signals {
        screen_reader: None,
        finished: Vec::new(),
    });

    /// 节点动作：连点不该积压成一次翻十页，超出上限直接丢。
    static ACTIONS: Mutex<Vec<AndroidEvent>> = Mutex::new(Vec::new());

    /// JNI 回调只入队并唤醒事件循环，绝不在 Java 线程触碰 `Ui`。
    pub(crate) fn push(event: AndroidEvent) {
        match event {
            AndroidEvent::ScreenReaderChanged(active) => {
                if let Ok(mut signals) = SIGNALS.lock() {
                    signals.screen_reader = Some(active);
                }
            }
            AndroidEvent::SpeechFinished { generation } => {
                if let Ok(mut signals) = SIGNALS.lock() {
                    signals.finished.push(generation);
                }
            }
            AndroidEvent::NodeAction { .. } => {
                if let Ok(mut actions) = ACTIONS.lock()
                    && actions.len() < MAX_PENDING_ACTIONS
                {
                    actions.push(event);
                }
            }
        }
        crate::runtime::wake_android();
    }

    /// 取走全部事件：状态信号在前，节点动作在后。
    pub(crate) fn take() -> Vec<AndroidEvent> {
        let mut out = Vec::new();
        if let Ok(mut signals) = SIGNALS.lock() {
            if let Some(active) = signals.screen_reader.take() {
                out.push(AndroidEvent::ScreenReaderChanged(active));
            }
            for generation in std::mem::take(&mut signals.finished) {
                out.push(AndroidEvent::SpeechFinished { generation });
            }
        }
        if let Ok(mut actions) = ACTIONS.lock() {
            out.extend(std::mem::take(&mut *actions));
        }
        out
    }

    pub(crate) fn send_tree(json: &str) -> Result<()> {
        crate::android_bridge::with_env(|env, activity| {
            let value = env
                .new_string(json)
                .context("allocate accessibility tree payload")?;
            env.call_method(
                activity,
                "updateAccessibilityTree",
                "(Ljava/lang/String;)V",
                &[JValue::from(&value)],
            )
            .context("GameActivity.updateAccessibilityTree")?;
            Ok(())
        })
    }

    pub(crate) fn announce(text: &str, assertive: bool) -> Result<()> {
        crate::android_bridge::with_env(|env, activity| {
            let value = env
                .new_string(text)
                .context("allocate accessibility announcement")?;
            env.call_method(
                activity,
                "announceAccessibility",
                "(Ljava/lang/String;Z)V",
                &[JValue::from(&value), JValue::from(assertive)],
            )
            .context("GameActivity.announceAccessibility")?;
            Ok(())
        })
    }

    pub(crate) fn speak(request: &SpeechRequest) -> Result<()> {
        crate::android_bridge::with_env(|env, activity| {
            let text = env.new_string(&request.text).context("allocate speech text")?;
            let lang = env
                .new_string(&request.lang)
                .context("allocate speech language")?;
            env.call_method(
                activity,
                "speakAccessibility",
                "(JLjava/lang/String;Ljava/lang/String;FFZ)V",
                &[
                    JValue::Long(request.generation as i64),
                    JValue::from(&text),
                    JValue::from(&lang),
                    JValue::Float(request.rate),
                    JValue::Float(request.volume),
                    JValue::from(request.interrupt),
                ],
            )
            .context("GameActivity.speakAccessibility")?;
            Ok(())
        })
    }

    pub(crate) fn stop_speech() -> Result<()> {
        crate::android_bridge::with_env(|env, activity| {
            env.call_method(activity, "stopAccessibilitySpeech", "()V", &[])
                .context("GameActivity.stopAccessibilitySpeech")?;
            Ok(())
        })
    }

    /// 清掉 Java 侧残留的虚拟节点树。
    ///
    /// 只在 Rust 侧停用时调用：玩家在面板里把输出模式切到「关闭」而 TalkBack 还开着时，
    /// `AccessibilityHost` 自己不会重算激活状态，不清就会留下一棵点不动的幽灵面板树。
    pub(crate) fn clear_tree() -> Result<()> {
        crate::android_bridge::with_env(|env, activity| {
            env.call_method(activity, "clearAccessibilityTree", "()V", &[])
                .context("GameActivity.clearAccessibilityTree")?;
            Ok(())
        })
    }

    /// 主屏无障碍激活时抑制副屏朗读：主屏的虚拟树已经完整表达了同一段对白，
    /// 两块屏各念一遍等于玩家自己和自己抢话。
    pub(crate) fn set_subscreen_suppressed(suppressed: bool) -> Result<()> {
        crate::android_bridge::with_env(|env, activity| {
            env.call_method(
                activity,
                "setSubscreenAccessibilitySuppressed",
                "(Z)V",
                &[JValue::from(suppressed)],
            )
            .context("GameActivity.setSubscreenAccessibilitySuppressed")?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::a11y::ids::{key_from_index, key_from_str, kind, layer, view, Work, KEY_MASK};
    use crate::a11y::narration::{AnnouncementKind, Language};
    use accesskit::CustomAction;
    use serde_json::{json, Value};

    fn node_id(work: Work, view: u8, layer: u8, kind: u8, key: u64) -> NodeId {
        NodeId::new(work, view, layer, kind, key).expect("节点 id 位段必须合法")
    }

    /// 一份覆盖全部字段的快照：逻辑坐标、64 位身份、集合信息与自定义动作都有。
    fn sample() -> (Snapshot, NodeId) {
        let root = NodeId::root(Work::Main);
        let line = node_id(
            Work::Main,
            view::PLAY,
            layer::CONTENT,
            kind::DIALOGUE_STATIC,
            key_from_str("dialogue"),
        );
        let announcer = node_id(
            Work::Main,
            view::PLAY,
            layer::LIVE,
            kind::LIVE_ANNOUNCER,
            key_from_str("announcer"),
        );
        let list = node_id(
            Work::Main,
            view::PLAY,
            layer::STRUCTURE,
            kind::LIST,
            key_from_str("timeline"),
        );
        // 超出 2^53 的节点 id：走 JSON 数字会丢精度。
        let item = node_id(
            Work::Hikari,
            view::PLAY,
            layer::CONTENT,
            kind::LIST_ITEM,
            KEY_MASK,
        );
        let next = node_id(
            Work::Main,
            view::PLAY,
            layer::WINDOW,
            kind::WINDOW_MORE,
            key_from_str("window-next"),
        );

        let mut root_node = SemanticNode::new(root, Role::Window);
        root_node.label = "阅读".to_owned();
        root_node.children = vec![line, announcer, list];

        let mut line_node = SemanticNode::new(line, Role::Paragraph);
        line_node.value = "早上好。".to_owned();
        line_node.language = Some("zh-Hans");

        let mut announcer_node = SemanticNode::new(announcer, Role::Status);
        announcer_node.live = Live::Polite;
        announcer_node.value = "早上好。".to_owned();

        let mut list_node = SemanticNode::new(list, Role::List);
        list_node.label = "时间线".to_owned();
        list_node.children = vec![item, next];

        let mut item_node = SemanticNode::new(item, Role::ListItem);
        item_node.label = "第 25 项".to_owned();
        item_node.value = "去食堂".to_owned();
        item_node.description = "补充说明".to_owned();
        item_node.position_in_set = Some(24);
        item_node.size_of_set = Some(7010);
        item_node.selected = Some(true);
        item_node.toggled = Some(false);
        item_node.modal = true;
        item_node.disabled = true;
        item_node.bounds = Some([100., 100., 1280., 160.]);
        item_node.actions = vec![PlatformAction::Click, PlatformAction::Increment];
        item_node.custom_actions = vec![CustomAction {
            id: 10,
            description: "重听这一句的配音".to_owned(),
        }];

        let mut next_node = SemanticNode::new(next, Role::Button);
        next_node.label = "下一窗".to_owned();
        next_node.actions = vec![PlatformAction::ScrollDown];
        next_node.bounds = Some([0.4, 0.4, 1.6, 1.6]);

        let snapshot = Snapshot {
            root,
            focus: item,
            view: view::PLAY,
            title: "阅读".to_owned(),
            modal: true,
            nodes: vec![
                root_node,
                line_node,
                announcer_node,
                list_node,
                item_node,
                next_node,
            ],
        };
        (snapshot, item)
    }

    fn encoded(snapshot: &Snapshot, geometry: Geometry) -> Value {
        serde_json::from_str(&encode_snapshot(snapshot, geometry)).expect("快照必须是合法 JSON")
    }

    fn node_by_label<'a>(value: &'a Value, label: &str) -> &'a Value {
        value["nodes"]
            .as_array()
            .and_then(|nodes| {
                nodes
                    .iter()
                    .find(|node| node["label"] == Value::String(label.to_owned()))
            })
            .unwrap_or_else(|| panic!("快照里必须有「{label}」"))
    }

    #[test]
    fn the_encoded_snapshot_carries_physical_pixels_and_full_64_bit_ids() {
        let (snapshot, item) = sample();
        let value = encoded(&snapshot, Geometry::new(2.0, 40.0, 24.0));

        assert_eq!(value["root"], Value::String(snapshot.root.raw().to_string()));
        assert_eq!(value["focus"], Value::String(item.raw().to_string()));
        assert_eq!(value["modal"], Value::Bool(true));
        assert_eq!(value["view"], Value::from(view::PLAY));
        assert_eq!(value["title"], Value::String("阅读".to_owned()));
        assert_eq!(
            value["nodes"].as_array().map(Vec::len),
            Some(snapshot.nodes.len())
        );

        // 64 位身份必须走十进制字符串：JSON 数字会被读成 double，精度一丢节点身份就废了。
        assert_ne!(
            item.raw() as f64 as u64,
            item.raw(),
            "测试前提：这个 id 必须超出 double 精度"
        );
        let encoded_item = value["nodes"]
            .as_array()
            .and_then(|nodes| {
                nodes
                    .iter()
                    .find(|node| node["id"] == Value::String(item.raw().to_string()))
            })
            .expect("条目必须在快照里");
        assert!(
            encoded_item["id"].is_string(),
            "节点 id 必须是字符串，不能是 JSON 数字"
        );
        assert_eq!(
            encoded_item["id"].as_str().and_then(|text| text.parse::<u64>().ok()),
            Some(item.raw()),
            "64 位节点 id 不许丢精度"
        );

        // 逻辑坐标 → 窗口物理像素：与 src/runtime.rs 的 IME 换算完全同源。
        assert_eq!(encoded_item["bounds"], json!([240, 224, 2600, 344]));
        assert_eq!(encoded_item["role"], Value::String("list_item".to_owned()));
        assert_eq!(encoded_item["live"], Value::String("off".to_owned()));
        assert_eq!(encoded_item["label"], Value::String("第 25 项".to_owned()));
        assert_eq!(encoded_item["value"], Value::String("去食堂".to_owned()));
        assert_eq!(encoded_item["desc"], Value::String("补充说明".to_owned()));
        assert_eq!(encoded_item["modal"], Value::Bool(true));
        assert_eq!(encoded_item["disabled"], Value::Bool(true));
        assert_eq!(encoded_item["selected"], Value::Bool(true));
        assert_eq!(encoded_item["toggled"], Value::Bool(false));
        assert_eq!(encoded_item["pos"], Value::from(24usize));
        assert_eq!(encoded_item["size"], Value::from(7010usize));
        assert_eq!(encoded_item["actions"], json!(["click", "inc"]));
        assert_eq!(
            encoded_item["custom"],
            json!([{"id": 10, "label": "重听这一句的配音"}])
        );
        assert_eq!(encoded_item["children"], Value::Array(Vec::new()));
    }

    #[test]
    fn empty_optional_fields_never_reach_the_wire() {
        let (snapshot, _) = sample();
        let value = encoded(&snapshot, Geometry::new(1.0, 0.0, 0.0));
        let nodes = value["nodes"].as_array().expect("nodes 必须是数组");
        let root = nodes
            .iter()
            .find(|node| node["id"] == Value::String(snapshot.root.raw().to_string()))
            .expect("根节点必须在快照里");

        assert_eq!(root["label"], Value::String("阅读".to_owned()));
        for field in ["value", "desc", "lang", "selected", "toggled", "pos", "size", "bounds"] {
            assert!(
                root.get(field).is_none(),
                "空的 {field} 不许上线：Java 侧会把缺省当成另一种语义"
            );
        }
        assert_eq!(root["live"], Value::String("off".to_owned()));
        assert_eq!(root["modal"], Value::Bool(false));
        assert_eq!(root["disabled"], Value::Bool(false));
        assert_eq!(root["actions"], Value::Array(Vec::new()));
        assert_eq!(root["custom"], Value::Array(Vec::new()));
        assert_eq!(root["children"].as_array().map(Vec::len), Some(3));

        // 语言标注只在与父节点不同时才输出。
        assert_eq!(
            node_by_label(&value, "阅读")["children"].as_array().map(Vec::len),
            Some(3)
        );
        let line = value["nodes"]
            .as_array()
            .and_then(|nodes| {
                nodes
                    .iter()
                    .find(|node| node["value"] == Value::String("早上好。".to_owned()))
            })
            .expect("正文节点必须在快照里");
        assert_eq!(line["lang"], Value::String("zh-Hans".to_owned()));
        assert_eq!(line["role"], Value::String("label".to_owned()));
    }

    #[test]
    fn logical_bounds_round_to_whole_physical_pixels() {
        let (snapshot, _) = sample();
        // [0.4, 0.4, 1.6, 1.6] 四舍五入成整数交给 setBoundsInScreen。
        let plain = encoded(&snapshot, Geometry::new(1.0, 0.0, 0.0));
        assert_eq!(node_by_label(&plain, "下一窗")["bounds"], json!([0, 0, 2, 2]));

        // 换算口径与 IME 同源：scale 与 origin 一变，物理像素跟着变。
        let scaled = encoded(&snapshot, Geometry::new(3.0, -10.5, 7.25));
        assert_eq!(
            node_by_label(&scaled, "下一窗")["bounds"],
            json!([-9, 8, -6, 12])
        );
    }

    #[test]
    fn geometry_matches_the_shared_logical_to_physical_conversion() {
        let geometry = Geometry::new(2.5, -3.0, 11.0);
        assert_eq!(geometry.scale, 2.5);
        assert_eq!(geometry.origin, [-3.0, 11.0]);
        assert_eq!(
            physical_bounds([100., 200., 300., 400.], geometry.scale, geometry.origin),
            [247., 511., 747., 1011.],
            "换算口径必须与 a11y::diff::physical_bounds 完全一致"
        );
    }

    #[test]
    fn a_snapshot_with_no_nodes_still_encodes_a_usable_empty_tree() {
        let root = NodeId::root(Work::Main);
        let snapshot = Snapshot {
            root,
            focus: root,
            view: view::TITLE,
            title: String::new(),
            modal: false,
            nodes: Vec::new(),
        };
        let value = encoded(&snapshot, Geometry::new(1.0, 0.0, 0.0));
        assert_eq!(value["nodes"], Value::Array(Vec::new()));
        assert_eq!(value["title"], Value::String(String::new()));
        assert_eq!(value["root"], Value::String(root.raw().to_string()));
        assert_eq!(value["focus"], Value::String(root.raw().to_string()));
        assert_eq!(value["modal"], Value::Bool(false));
    }

    #[test]
    fn a_screen_reader_never_pulls_the_builtin_tts() {
        // 防双声道撞音：Auto + 读屏只走系统无障碍通道。
        assert_eq!(route(AccessibilityMode::Auto, true), Route::Host);
        assert_eq!(route(AccessibilityMode::ScreenReaderOnly, true), Route::Host);
        assert_eq!(route(AccessibilityMode::ScreenReaderOnly, false), Route::Host);
        // 只有玩家显式选 SelfVoicing 才驱动 AccessibilitySpeech。
        assert_eq!(route(AccessibilityMode::SelfVoicing, false), Route::Speech);
        assert_eq!(route(AccessibilityMode::SelfVoicing, true), Route::Speech);
        // Off 全屏蔽；Auto 没检测到读屏就没有无障碍运行时。
        assert_eq!(route(AccessibilityMode::Off, true), Route::Drop);
        assert_eq!(route(AccessibilityMode::Off, false), Route::Drop);
        assert_eq!(route(AccessibilityMode::Auto, false), Route::Drop);
        for mode in [
            AccessibilityMode::Auto,
            AccessibilityMode::ScreenReaderOnly,
            AccessibilityMode::Off,
        ] {
            for reader in [true, false] {
                assert_ne!(
                    route(mode, reader),
                    Route::Speech,
                    "{mode:?} + 读屏={reader} 绝不能拉起内置 TTS"
                );
            }
        }
    }

    #[test]
    fn only_the_secondary_language_is_queued_behind_the_primary() {
        assert!(
            !interrupts(AnnouncementKind::Secondary),
            "主/副语言是同一句的两段，必须排队"
        );
        for kind in [
            AnnouncementKind::Dialogue,
            AnnouncementKind::Status,
            AnnouncementKind::Cue,
            AnnouncementKind::Panel,
            AnnouncementKind::Guidance,
        ] {
            assert!(interrupts(kind), "{kind:?} 必须抢占");
        }
    }

    #[test]
    fn a_speech_request_carries_the_generation_language_rate_and_volume() {
        let settings = AccessibilitySettings {
            tts_rate: 1.7,
            tts_volume: 0.4,
            ..AccessibilitySettings::default()
        };
        let japanese = Announcement {
            generation: 42,
            kind: AnnouncementKind::Secondary,
            text: "おはよう。".to_owned(),
            language: Language::Japanese,
            live: Live::Polite,
        };
        let request = speech_request(&japanese, settings);
        assert_eq!(request.generation, 42, "代际必须原样下发：Java 侧靠它回收");
        assert_eq!(request.text, "おはよう。");
        assert_eq!(
            request.lang, "ja",
            "日文必须标 ja，否则系统 TTS 会用中文音读日文"
        );
        assert_eq!(request.rate, 1.7);
        assert_eq!(request.volume, 0.4);
        assert!(!request.interrupt, "副语言必须排队");

        let chinese = Announcement {
            generation: 43,
            kind: AnnouncementKind::Dialogue,
            text: "早上好。".to_owned(),
            language: Language::SimplifiedChinese,
            live: Live::Polite,
        };
        let request = speech_request(&chinese, settings);
        assert_eq!(request.lang, "zh-Hans");
        assert!(request.interrupt);
    }

    #[test]
    fn action_codes_round_trip_and_reject_unknown_values() {
        // 编号只增不改：Java 侧按这些数值回传，重新编号会让旧客户端认错动作。
        assert_eq!(
            [
                ACTION_CLICK,
                ACTION_INCREMENT,
                ACTION_DECREMENT,
                ACTION_SCROLL_UP,
                ACTION_SCROLL_DOWN
            ],
            [0, 1, 2, 3, 4]
        );
        assert_eq!(NO_CUSTOM_ACTION, -1);
        for (code, action) in [
            (ACTION_CLICK, PlatformAction::Click),
            (ACTION_INCREMENT, PlatformAction::Increment),
            (ACTION_DECREMENT, PlatformAction::Decrement),
            (ACTION_SCROLL_UP, PlatformAction::ScrollUp),
            (ACTION_SCROLL_DOWN, PlatformAction::ScrollDown),
        ] {
            assert_eq!(action_from_code(code), Some(action));
            assert_eq!(code_from_action(action), Some(code));
        }
        assert_eq!(action_from_code(-1), None, "未知编码一律拒绝，不猜");
        assert_eq!(action_from_code(5), None);
        assert_eq!(code_from_action(PlatformAction::Focus), None);
    }

    #[test]
    fn the_compact_role_action_and_live_names_never_drift() {
        let mut roles: Vec<&str> = [
            Role::Window,
            Role::Group,
            Role::Toolbar,
            Role::AlertDialog,
            Role::Status,
            Role::Button,
            Role::MenuItem,
            Role::Switch,
            Role::CheckBox,
            Role::RadioButton,
            Role::Tab,
            Role::Slider,
            Role::ProgressIndicator,
            Role::List,
            Role::ListItem,
            Role::ListBoxOption,
            Role::Paragraph,
            Role::Label,
            Role::TextInput,
            Role::MultilineTextInput,
            Role::SearchInput,
            Role::Unknown,
        ]
        .into_iter()
        .map(role_name)
        .collect();
        roles.sort_unstable();
        roles.dedup();
        assert_eq!(
            roles,
            [
                "button",
                "dialog",
                "group",
                "label",
                "list",
                "list_item",
                "slider",
                "status",
                "switch",
                "tab",
                "window"
            ],
            "紧凑角色集一旦扩列，Java 侧的 className 映射就会漏掉新角色"
        );

        assert_eq!(action_name(PlatformAction::Click), Some("click"));
        assert_eq!(action_name(PlatformAction::Increment), Some("inc"));
        assert_eq!(action_name(PlatformAction::Decrement), Some("dec"));
        assert_eq!(action_name(PlatformAction::ScrollUp), Some("scroll_up"));
        assert_eq!(action_name(PlatformAction::ScrollDown), Some("scroll_down"));
        assert_eq!(
            action_name(PlatformAction::Focus),
            None,
            "语义层不导出的动作不许写进 JSON"
        );

        assert_eq!(live_name(Live::Off), "off");
        assert_eq!(live_name(Live::Polite), "polite");
        assert_eq!(live_name(Live::Assertive), "assertive");
    }

    #[test]
    fn a_key_beyond_the_forty_bit_segment_is_never_silently_truncated() {
        assert_eq!(key_from_index(KEY_MASK), Some(KEY_MASK));
        assert_eq!(key_from_index(KEY_MASK + 1), None);
        assert_eq!(key_from_str("save-slot-3") & KEY_MASK, key_from_str("save-slot-3"));
    }
}
