//! NativeActivity keeps its own input queue. The virtual view provider runs
//! on Android's UI thread; all game state stays on the winit thread.
use crate::{
    android_bridge,
    render::Frame,
    runtime::wake_android,
    ui::{Ui, accessibility::Tree},
};
use accesskit::{ActionHandler, ActionRequest, ActivationHandler, NodeId, TreeUpdate};
use accesskit_android::{
    Adapter, PlatformAction,
    jni::{
        EnvUnowned,
        errors::{LogErrorAndDefault, Result},
        objects::{JClass, JObject},
    },
};
use std::{
    cell::RefCell,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

thread_local! {
    static ADAPTER: RefCell<Adapter> = RefCell::default();
}

#[derive(Default)]
struct Mailbox {
    initial: bool,
    update: Option<TreeUpdate>,
    requests: Vec<ActionRequest>,
}

static MAIL: Mutex<Mailbox> = Mutex::new(Mailbox {
    initial: false,
    update: None,
    requests: Vec::new(),
});
static ACTIVE: AtomicBool = AtomicBool::new(false);
static EXPLORING: AtomicBool = AtomicBool::new(false);

struct Handler;
impl ActivationHandler for Handler {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        MAIL.lock().unwrap().initial = true;
        ACTIVE.store(true, Ordering::Release);
        wake_android();
        None
    }
}
impl ActionHandler for Handler {
    fn do_action(&mut self, request: ActionRequest) {
        MAIL.lock().unwrap().requests.push(request);
        wake_android();
    }
}

pub(crate) fn exploring() -> bool {
    EXPLORING.load(Ordering::Acquire)
}

pub(crate) fn take_requests() -> Vec<ActionRequest> {
    std::mem::take(&mut MAIL.lock().unwrap().requests)
}

#[derive(Default)]
pub(crate) struct Bridge {
    pub(crate) tree: Tree,
    focus: Option<NodeId>,
}

impl Bridge {
    pub(crate) fn present(&mut self, ui: &Ui, frame: &Frame, geometry: (f32, f32, f32)) {
        if !ACTIVE.load(Ordering::Acquire) {
            return;
        }
        {
            let mut mail = MAIL.lock().unwrap();
            // A stalled UI thread must not accumulate frames or drop deltas.
            if mail.update.is_some() || !ACTIVE.load(Ordering::Relaxed) {
                return;
            }
            if std::mem::take(&mut mail.initial) {
                *self = Self::default();
            }
            let update = self.tree.update(ui, frame, geometry);
            if update.nodes.is_empty() && self.focus == Some(update.focus) {
                return;
            }
            self.focus = Some(update.focus);
            mail.update = Some(update);
        }
        if !matches!(
            android_bridge::with_env(|env, activity| {
                Ok(env
                    .call_method(activity, "postAccessibilityUpdate", "()Z", &[])?
                    .z()?)
            }),
            Ok(true)
        ) {
            let mut mail = MAIL.lock().unwrap();
            mail.update = None;
            mail.initial = true;
        }
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameAccessibility_state(
    _: EnvUnowned,
    _: JClass,
    enabled: bool,
    exploring: bool,
) {
    EXPLORING.store(enabled && exploring, Ordering::Release);
    if !enabled {
        ACTIVE.store(false, Ordering::Release);
        *MAIL.lock().unwrap() = Mailbox::default();
        ADAPTER.with_borrow_mut(|adapter| *adapter = Adapter::default());
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameAccessibility_flush<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    host: JObject<'a>,
) {
    env.with_env(|env| -> Result<()> {
        let update = MAIL.lock().unwrap().update.take();
        if let Some(update) = update {
            let events = ADAPTER.with_borrow_mut(|a| a.update_if_active(|| update));
            if let Some(events) = events {
                events.raise(env, &host)?;
            }
        }
        Ok(())
    })
    .resolve::<LogErrorAndDefault>()
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameAccessibility_node<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    host: JObject<'a>,
    id: i32,
    focus: bool,
) -> JObject<'a> {
    env.with_env(|env| {
        ADAPTER.with_borrow_mut(|a| {
            if focus {
                a.find_focus(&mut Handler, env, &host, id)
            } else {
                a.create_accessibility_node_info(&mut Handler, env, &host, id)
            }
        })
    })
    .resolve::<LogErrorAndDefault>()
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameAccessibility_action<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    host: JObject<'a>,
    id: i32,
    action: i32,
    args: JObject<'a>,
) -> bool {
    env.with_env(|env| -> Result<bool> {
        let Some(action) = PlatformAction::from_java(env, action, &args)? else {
            return Ok(false);
        };
        let events = ADAPTER.with_borrow_mut(|a| a.perform_action(&mut Handler, id, &action));
        let Some(events) = events else {
            return Ok(false);
        };
        events.raise(env, &host)?;
        Ok(true)
    })
    .resolve::<LogErrorAndDefault>()
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameAccessibility_hover<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    host: JObject<'a>,
    action: i32,
    x: f32,
    y: f32,
) {
    env.with_env(|env| -> Result<()> {
        let events = ADAPTER.with_borrow_mut(|a| a.on_hover_event(&mut Handler, action, x, y));
        if let Some(events) = events {
            events.raise(env, &host)?;
        }
        Ok(())
    })
    .resolve::<LogErrorAndDefault>()
}
