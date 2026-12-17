use std::time::{Duration, Instant};

use super::{InputConfig, InputPointerKind, LongPressButtonMode, TriggerSource};

/// Discrete input events pushed from the hook / Raw Input thread through the SPSC ring.
#[derive(Debug, Clone, Copy)]
pub struct HookInputEvent {
    pub kind: HookEventKind,
    pub x: i32,
    pub y: i32,
    pub dpi: u32,
    pub pointer: InputPointerKind,
    pub modifiers_blocked: bool,
    pub at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookEventKind {
    LeftDown,
    LeftUp,
    MoveAbsolute,
    RightDown { alt_held: bool },
    RightUp,
    MiddleDown,
    MiddleUp,
    XButtonDown { button: u16 },
    Wheel,
    PowerResume,
    HotkeyForced,
    OcrSnipHotkey,
    QuickActionsHotkey,
    PrivacyBlurHotkey,
    QueuePasteNextHotkey,
    QuickCaptureHotkey,
    RepeatLastHotkey,
    RepeatLastPlainHotkey,
    QuickSlotHotkey { slot: usize },
    ForegroundChanged { hwnd: isize },
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MachinePhase {
    Idle,
    Pressed,
    Dragging,
    TriggeredAwaitRelease,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MachineAction {
    Prefetch {
        x: i32,
        y: i32,
        dpi: u32,
        pointer: InputPointerKind,
    },
    Trigger {
        x: i32,
        y: i32,
        dpi: u32,
        source: TriggerSource,
        pointer: InputPointerKind,
        pre_heated: bool,
        force_everywhere: bool,
    },
    CancelledDragging,
    ClearedByPowerResume,
    ReleaseGuardConsumed,
}

/// Extension point #1 (`TriggerProvider`): pluggable trigger sources processed by the state engine.
pub trait TriggerProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn is_enabled(&self, cfg: &InputConfig) -> bool;
    fn on_event(&mut self, ev: &HookInputEvent, cfg: &InputConfig) -> Option<MachineAction>;

    fn tick(&mut self, _now: Instant, _cfg: &InputConfig) -> Option<MachineAction> {
        None
    }

    fn next_wait_ms(&self, _now: Instant, _cfg: &InputConfig) -> Option<u32> {
        None
    }
}

#[derive(Debug, Clone, Copy)]
enum InternalState {
    Idle,
    Pressed {
        origin_x: i32,
        origin_y: i32,
        last_x: i32,
        last_y: i32,
        dpi: u32,
        pointer: InputPointerKind,
        pressed_at: Instant,
        prefetched: bool,
    },
    Dragging,
    TriggeredAwaitRelease,
}

/// Deterministic zero-float long-press state machine (`LongPressProvider` core).
pub struct LongPressStateMachine {
    state: InternalState,
}

impl LongPressStateMachine {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state: InternalState::Idle,
        }
    }

    #[cfg(test)]
    #[must_use]
    pub const fn phase(&self) -> MachinePhase {
        match self.state {
            InternalState::Idle => MachinePhase::Idle,
            InternalState::Pressed { .. } => MachinePhase::Pressed,
            InternalState::Dragging => MachinePhase::Dragging,
            InternalState::TriggeredAwaitRelease => MachinePhase::TriggeredAwaitRelease,
        }
    }

    #[must_use]
    pub const fn tolerance_phys(tolerance_dip: u32, dpi: u32, pointer: InputPointerKind) -> i64 {
        let base_dip = match pointer {
            InputPointerKind::Touch => {
                if tolerance_dip < 12 {
                    12
                } else {
                    tolerance_dip
                }
            }
            InputPointerKind::Mouse | InputPointerKind::Pen => {
                if tolerance_dip < 2 {
                    2
                } else {
                    tolerance_dip
                }
            }
        };
        let safe_dpi = if dpi < 96 { 96 } else { dpi };
        let scaled = (base_dip as i64 * safe_dpi as i64) / 96;
        if scaled < 3 { 3 } else { scaled }
    }

    #[must_use]
    pub fn process_event(
        &mut self,
        ev: &HookInputEvent,
        cfg: &InputConfig,
    ) -> Option<MachineAction> {
        match ev.kind {
            HookEventKind::LeftDown => {
                let allowed = matches!(
                    cfg.long_press_button,
                    LongPressButtonMode::Both | LongPressButtonMode::LeftOnly
                );
                if cfg.hold_ms == 0 || ev.modifiers_blocked || !allowed {
                    self.state = InternalState::Idle;
                    return None;
                }
                self.state = InternalState::Pressed {
                    origin_x: ev.x,
                    origin_y: ev.y,
                    last_x: ev.x,
                    last_y: ev.y,
                    dpi: ev.dpi,
                    pointer: ev.pointer,
                    pressed_at: ev.at,
                    prefetched: false,
                };
                None
            }
            HookEventKind::LeftUp | HookEventKind::RightUp => {
                let was_triggered = matches!(self.state, InternalState::TriggeredAwaitRelease);
                self.state = InternalState::Idle;
                was_triggered.then_some(MachineAction::ReleaseGuardConsumed)
            }
            HookEventKind::MoveAbsolute => self.handle_abs_move(ev.x, ev.y, cfg),
            HookEventKind::RightDown { alt_held } => {
                let allowed = matches!(
                    cfg.long_press_button,
                    LongPressButtonMode::Both | LongPressButtonMode::RightOnly
                );
                if matches!(
                    self.state,
                    InternalState::Pressed { .. } | InternalState::Dragging
                ) {
                    self.state = InternalState::Idle;
                } else if !alt_held && cfg.hold_ms > 0 && !ev.modifiers_blocked && allowed {
                    self.state = InternalState::Pressed {
                        origin_x: ev.x,
                        origin_y: ev.y,
                        last_x: ev.x,
                        last_y: ev.y,
                        dpi: ev.dpi,
                        pointer: ev.pointer,
                        pressed_at: ev.at,
                        prefetched: false,
                    };
                }
                None
            }
            HookEventKind::MiddleDown | HookEventKind::Wheel => {
                if matches!(
                    self.state,
                    InternalState::Pressed { .. } | InternalState::Dragging
                ) {
                    self.state = InternalState::Idle;
                }
                None
            }
            HookEventKind::PowerResume => {
                let had_pending = !matches!(self.state, InternalState::Idle);
                self.state = InternalState::Idle;
                had_pending.then_some(MachineAction::ClearedByPowerResume)
            }
            HookEventKind::MiddleUp
            | HookEventKind::XButtonDown { .. }
            | HookEventKind::HotkeyForced
            | HookEventKind::OcrSnipHotkey
            | HookEventKind::QuickActionsHotkey
            | HookEventKind::PrivacyBlurHotkey
            | HookEventKind::QueuePasteNextHotkey
            | HookEventKind::QuickCaptureHotkey
            | HookEventKind::RepeatLastHotkey
            | HookEventKind::RepeatLastPlainHotkey
            | HookEventKind::QuickSlotHotkey { .. }
            | HookEventKind::ForegroundChanged { .. } => None,
        }
    }

    fn handle_abs_move(&mut self, x: i32, y: i32, cfg: &InputConfig) -> Option<MachineAction> {
        let InternalState::Pressed {
            origin_x,
            origin_y,
            last_x,
            last_y,
            dpi,
            pointer,
            ..
        } = &mut self.state
        else {
            return None;
        };

        *last_x = x;
        *last_y = y;

        let delta_x = i64::from(x) - i64::from(*origin_x);
        let delta_y = i64::from(y) - i64::from(*origin_y);
        let threshold_px = Self::tolerance_phys(cfg.tolerance_dip, *dpi, *pointer);

        if delta_x * delta_x + delta_y * delta_y > threshold_px * threshold_px {
            self.state = InternalState::Dragging;
            return Some(MachineAction::CancelledDragging);
        }
        None
    }

    #[must_use]
    pub fn tick_with_config(&mut self, now: Instant, cfg: &InputConfig) -> Option<MachineAction> {
        if cfg.hold_ms == 0 {
            self.state = InternalState::Idle;
            return None;
        }
        let InternalState::Pressed {
            last_x,
            last_y,
            dpi,
            pointer,
            pressed_at,
            prefetched,
            ..
        } = &mut self.state
        else {
            return None;
        };

        let elapsed = now.saturating_duration_since(*pressed_at);
        let hold_dur = Duration::from_millis(u64::from(cfg.hold_ms.max(150)));
        if elapsed >= hold_dur {
            let x = *last_x;
            let y = *last_y;
            let dpi_val = *dpi;
            let ptr = *pointer;
            let was_pre = *prefetched;
            self.state = InternalState::TriggeredAwaitRelease;
            return Some(MachineAction::Trigger {
                x,
                y,
                dpi: dpi_val,
                source: TriggerSource::LongPress,
                pointer: ptr,
                pre_heated: was_pre,
                force_everywhere: false,
            });
        }

        let prefetch_ms = cfg.prefetch_ms.min(cfg.hold_ms.saturating_sub(20));
        if !*prefetched
            && prefetch_ms > 0
            && elapsed >= Duration::from_millis(u64::from(prefetch_ms))
        {
            *prefetched = true;
            return Some(MachineAction::Prefetch {
                x: *last_x,
                y: *last_y,
                dpi: *dpi,
                pointer: *pointer,
            });
        }

        None
    }

    #[must_use]
    pub fn wait_ms(&self, now: Instant, cfg: &InputConfig) -> Option<u32> {
        if cfg.hold_ms == 0 {
            return None;
        }
        let InternalState::Pressed {
            pressed_at,
            prefetched,
            ..
        } = self.state
        else {
            return None;
        };

        let elapsed = now.saturating_duration_since(pressed_at);
        let hold_dur = Duration::from_millis(u64::from(cfg.hold_ms.max(150)));
        let prefetch_ms = cfg.prefetch_ms.min(cfg.hold_ms.saturating_sub(20));

        let target = if !prefetched && prefetch_ms > 0 {
            Duration::from_millis(u64::from(prefetch_ms))
        } else {
            hold_dur
        };

        let rem = target.saturating_sub(elapsed);
        let ms = u32::try_from(rem.as_millis().max(1)).unwrap_or(u32::MAX);
        Some(ms)
    }
}

impl Default for LongPressStateMachine {
    fn default() -> Self {
        Self::new()
    }
}

pub struct LongPressProvider {
    machine: LongPressStateMachine,
}

impl LongPressProvider {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            machine: LongPressStateMachine::new(),
        }
    }
}

impl TriggerProvider for LongPressProvider {
    fn id(&self) -> &'static str {
        "long_press"
    }

    fn is_enabled(&self, cfg: &InputConfig) -> bool {
        !cfg.hotkey_only_popup
            && cfg.hold_ms > 0
            && cfg.long_press_button != LongPressButtonMode::Disabled
    }

    fn on_event(&mut self, ev: &HookInputEvent, cfg: &InputConfig) -> Option<MachineAction> {
        if cfg.hotkey_only_popup {
            return None;
        }
        self.machine.process_event(ev, cfg)
    }

    fn tick(&mut self, now: Instant, cfg: &InputConfig) -> Option<MachineAction> {
        if cfg.hotkey_only_popup {
            return None;
        }
        self.machine.tick_with_config(now, cfg)
    }

    fn next_wait_ms(&self, now: Instant, cfg: &InputConfig) -> Option<u32> {
        if cfg.hotkey_only_popup {
            return None;
        }
        self.machine.wait_ms(now, cfg)
    }
}

pub struct XButtonProvider;

impl TriggerProvider for XButtonProvider {
    fn id(&self) -> &'static str {
        "xbutton_instant_0ms"
    }

    fn is_enabled(&self, cfg: &InputConfig) -> bool {
        !cfg.hotkey_only_popup && cfg.xbutton_instant.is_some()
    }

    fn on_event(&mut self, ev: &HookInputEvent, cfg: &InputConfig) -> Option<MachineAction> {
        if cfg.hotkey_only_popup {
            return None;
        }
        if let HookEventKind::XButtonDown { button } = ev.kind
            && let Some(target_btn) = cfg.xbutton_instant
            && button == target_btn
        {
            let source = if button == 1 {
                TriggerSource::XButton1
            } else {
                TriggerSource::XButton2
            };
            return Some(MachineAction::Trigger {
                x: ev.x,
                y: ev.y,
                dpi: ev.dpi,
                source,
                pointer: ev.pointer,
                pre_heated: false,
                force_everywhere: false,
            });
        }
        None
    }
}

pub struct AltRightClickProvider;

impl TriggerProvider for AltRightClickProvider {
    fn id(&self) -> &'static str {
        "alt_right_click"
    }

    fn is_enabled(&self, cfg: &InputConfig) -> bool {
        !cfg.hotkey_only_popup && cfg.alt_right_click
    }

    fn on_event(&mut self, ev: &HookInputEvent, cfg: &InputConfig) -> Option<MachineAction> {
        if cfg.hotkey_only_popup {
            return None;
        }
        if let HookEventKind::RightDown { alt_held } = ev.kind
            && alt_held
            && cfg.alt_right_click
        {
            return Some(MachineAction::Trigger {
                x: ev.x,
                y: ev.y,
                dpi: ev.dpi,
                source: TriggerSource::AltRightClick,
                pointer: ev.pointer,
                pre_heated: false,
                force_everywhere: false,
            });
        }
        None
    }
}

#[derive(Debug, Clone, Copy)]
struct MiddlePressState {
    x: i32,
    y: i32,
    dpi: u32,
    pointer: InputPointerKind,
    pressed_at: Instant,
}

pub struct MiddleClickProvider {
    pressed: Option<MiddlePressState>,
}

impl MiddleClickProvider {
    #[must_use]
    pub const fn new() -> Self {
        Self { pressed: None }
    }
}

impl Default for MiddleClickProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl TriggerProvider for MiddleClickProvider {
    fn id(&self) -> &'static str {
        "middle_click"
    }

    fn is_enabled(&self, cfg: &InputConfig) -> bool {
        !cfg.hotkey_only_popup && cfg.middle_click
    }

    fn on_event(&mut self, ev: &HookInputEvent, cfg: &InputConfig) -> Option<MachineAction> {
        if cfg.hotkey_only_popup {
            self.pressed = None;
            return None;
        }
        match ev.kind {
            HookEventKind::MiddleDown => {
                if !cfg.middle_click {
                    self.pressed = None;
                    return None;
                }
                if cfg.middle_click_hold_ms == 0 {
                    self.pressed = None;
                    return Some(MachineAction::Trigger {
                        x: ev.x,
                        y: ev.y,
                        dpi: ev.dpi,
                        source: TriggerSource::MiddleClick,
                        pointer: ev.pointer,
                        pre_heated: false,
                        force_everywhere: false,
                    });
                }
                self.pressed = Some(MiddlePressState {
                    x: ev.x,
                    y: ev.y,
                    dpi: ev.dpi,
                    pointer: ev.pointer,
                    pressed_at: ev.at,
                });
                None
            }
            HookEventKind::MiddleUp | HookEventKind::Wheel | HookEventKind::PowerResume => {
                self.pressed = None;
                None
            }
            _ => None,
        }
    }

    fn tick(&mut self, now: Instant, cfg: &InputConfig) -> Option<MachineAction> {
        let p = self.pressed?;
        if cfg.hotkey_only_popup || !cfg.middle_click || cfg.middle_click_hold_ms == 0 {
            self.pressed = None;
            return None;
        }
        let hold_dur = Duration::from_millis(u64::from(cfg.middle_click_hold_ms.max(150)));
        if now.saturating_duration_since(p.pressed_at) >= hold_dur {
            self.pressed = None;
            return Some(MachineAction::Trigger {
                x: p.x,
                y: p.y,
                dpi: p.dpi,
                source: TriggerSource::MiddleClick,
                pointer: p.pointer,
                pre_heated: false,
                force_everywhere: false,
            });
        }
        None
    }

    fn next_wait_ms(&self, now: Instant, cfg: &InputConfig) -> Option<u32> {
        let p = self.pressed?;
        if cfg.hotkey_only_popup || !cfg.middle_click || cfg.middle_click_hold_ms == 0 {
            return None;
        }
        let hold_dur = Duration::from_millis(u64::from(cfg.middle_click_hold_ms.max(150)));
        let rem = hold_dur.saturating_sub(now.saturating_duration_since(p.pressed_at));
        Some(u32::try_from(rem.as_millis().max(1)).unwrap_or(u32::MAX))
    }
}

pub struct GlobalHotkeyProvider;

impl TriggerProvider for GlobalHotkeyProvider {
    fn id(&self) -> &'static str {
        "global_hotkey_alt_v"
    }

    fn is_enabled(&self, _cfg: &InputConfig) -> bool {
        true
    }

    fn on_event(&mut self, ev: &HookInputEvent, cfg: &InputConfig) -> Option<MachineAction> {
        if matches!(ev.kind, HookEventKind::HotkeyForced) {
            return Some(MachineAction::Trigger {
                x: ev.x,
                y: ev.y,
                dpi: ev.dpi,
                source: TriggerSource::GlobalHotkey,
                pointer: InputPointerKind::Mouse,
                pre_heated: false,
                force_everywhere: cfg.force_hotkey_everywhere,
            });
        }
        None
    }
}

/// Composable trigger pipeline executing all registered [`TriggerProvider`] implementations.
pub struct TriggerPipeline {
    providers: Vec<Box<dyn TriggerProvider>>,
}

impl TriggerPipeline {
    #[must_use]
    pub fn default_providers() -> Self {
        Self {
            providers: vec![
                Box::new(LongPressProvider::new()),
                Box::new(XButtonProvider),
                Box::new(AltRightClickProvider),
                Box::new(MiddleClickProvider::new()),
                Box::new(GlobalHotkeyProvider),
            ],
        }
    }

    #[must_use]
    pub fn active_ids(&self, cfg: &InputConfig) -> Vec<&'static str> {
        self.providers
            .iter()
            .filter(|p| p.is_enabled(cfg))
            .map(|p| p.id())
            .collect()
    }

    pub fn process_event(&mut self, ev: &HookInputEvent, cfg: &InputConfig) -> Vec<MachineAction> {
        let mut actions = Vec::new();
        for provider in &mut self.providers {
            if let Some(action) = provider.on_event(ev, cfg) {
                actions.push(action);
            }
        }
        actions
    }

    pub fn tick(&mut self, now: Instant, cfg: &InputConfig) -> Vec<MachineAction> {
        let mut actions = Vec::new();
        for provider in &mut self.providers {
            if let Some(action) = provider.tick(now, cfg) {
                actions.push(action);
            }
        }
        actions
    }

    #[must_use]
    pub fn next_wait_ms(&self, now: Instant, cfg: &InputConfig) -> Option<u32> {
        self.providers
            .iter()
            .filter_map(|p| p.next_wait_ms(now, cfg))
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_event(kind: HookEventKind, x: i32, y: i32, dpi: u32, at: Instant) -> HookInputEvent {
        HookInputEvent {
            kind,
            x,
            y,
            dpi,
            pointer: InputPointerKind::Mouse,
            modifiers_blocked: false,
            at,
        }
    }

    fn mouse_long_press_cfg() -> InputConfig {
        InputConfig {
            hotkey_only_popup: false,
            hold_ms: 450,
            prefetch_ms: 140,
            tolerance_dip: 5,
            long_press_button: LongPressButtonMode::Both,
            ..InputConfig::default()
        }
    }

    #[test]
    fn hotkey_only_popup_blocks_all_mouse_triggers_leaving_only_global_hotkey() {
        let cfg = InputConfig {
            hotkey_only_popup: true,
            hold_ms: 300,
            middle_click: true,
            middle_click_hold_ms: 0,
            alt_right_click: true,
            xbutton_instant: Some(1),
            long_press_button: LongPressButtonMode::Both,
            ..InputConfig::default()
        };
        let mut pipe = TriggerPipeline::default_providers();
        assert_eq!(pipe.active_ids(&cfg), vec!["global_hotkey_alt_v"]);
        let t0 = Instant::now();

        assert_eq!(
            pipe.process_event(&base_event(HookEventKind::LeftDown, 50, 50, 96, t0), &cfg),
            []
        );
        assert_eq!(
            pipe.tick(t0 + Duration::from_millis(600), &cfg),
            []
        );
        assert_eq!(
            pipe.process_event(&base_event(HookEventKind::MiddleDown, 50, 50, 96, t0), &cfg),
            []
        );
        assert_eq!(
            pipe.process_event(
                &base_event(HookEventKind::RightDown { alt_held: true }, 50, 50, 96, t0),
                &cfg
            ),
            []
        );
        assert_eq!(
            pipe.process_event(
                &base_event(HookEventKind::XButtonDown { button: 1 }, 50, 50, 96, t0),
                &cfg
            ),
            []
        );

        let hk = pipe.process_event(
            &base_event(HookEventKind::HotkeyForced, 50, 50, 96, t0),
            &cfg,
        );
        assert!(matches!(
            hk.as_slice(),
            [MachineAction::Trigger {
                source: TriggerSource::GlobalHotkey,
                ..
            }]
        ));
    }

    #[test]
    fn short_click_449ms_cancels_and_450ms_with_small_jitter_triggers() {
        let cfg = mouse_long_press_cfg();
        let mut sm = LongPressStateMachine::new();
        let t0 = Instant::now();

        assert_eq!(
            sm.process_event(&base_event(HookEventKind::LeftDown, 100, 100, 96, t0), &cfg),
            None
        );
        assert_eq!(
            sm.tick_with_config(t0 + Duration::from_millis(140), &cfg),
            Some(MachineAction::Prefetch {
                x: 100,
                y: 100,
                dpi: 96,
                pointer: InputPointerKind::Mouse,
            })
        );
        assert_eq!(
            sm.tick_with_config(t0 + Duration::from_millis(449), &cfg),
            None
        );

        assert_eq!(
            sm.process_event(
                &base_event(
                    HookEventKind::LeftUp,
                    100,
                    100,
                    96,
                    t0 + Duration::from_millis(449)
                ),
                &cfg
            ),
            None
        );
        assert_eq!(sm.phase(), MachinePhase::Idle);

        let t1 = t0 + Duration::from_millis(500);
        let _ = sm.process_event(&base_event(HookEventKind::LeftDown, 200, 200, 96, t1), &cfg);
        assert_eq!(
            sm.process_event(
                &base_event(
                    HookEventKind::MoveAbsolute,
                    203,
                    202,
                    96,
                    t1 + Duration::from_millis(50)
                ),
                &cfg
            ),
            None
        );
        assert_eq!(
            sm.tick_with_config(t1 + Duration::from_millis(140), &cfg),
            Some(MachineAction::Prefetch {
                x: 203,
                y: 202,
                dpi: 96,
                pointer: InputPointerKind::Mouse,
            })
        );
        assert_eq!(
            sm.tick_with_config(t1 + Duration::from_millis(450), &cfg),
            Some(MachineAction::Trigger {
                x: 203,
                y: 202,
                dpi: 96,
                source: TriggerSource::LongPress,
                pointer: InputPointerKind::Mouse,
                pre_heated: true,
                force_everywhere: false,
            })
        );
        assert_eq!(sm.phase(), MachinePhase::TriggeredAwaitRelease);
        assert_eq!(
            sm.process_event(
                &base_event(
                    HookEventKind::LeftUp,
                    203,
                    202,
                    96,
                    t1 + Duration::from_millis(470)
                ),
                &cfg
            ),
            Some(MachineAction::ReleaseGuardConsumed)
        );
        assert_eq!(sm.phase(), MachinePhase::Idle);
    }

    #[test]
    fn negative_multimonitor_coords_and_200pct_dpi_scale_accurately() {
        let cfg = mouse_long_press_cfg();
        let mut sm = LongPressStateMachine::new();
        let t0 = Instant::now();

        // Secondary monitor left of primary at negative physical coords (-1920, -400), 192 DPI -> 10 px tolerance
        let _ = sm.process_event(
            &base_event(HookEventKind::LeftDown, -1920, -400, 192, t0),
            &cfg,
        );
        assert_eq!(
            sm.process_event(
                &base_event(
                    HookEventKind::MoveAbsolute,
                    -1912,
                    -400,
                    192,
                    t0 + Duration::from_millis(40)
                ),
                &cfg
            ),
            None
        );
        assert!(matches!(
            sm.tick_with_config(t0 + Duration::from_millis(450), &cfg),
            Some(MachineAction::Trigger {
                x: -1912,
                y: -400,
                dpi: 192,
                source: TriggerSource::LongPress,
                ..
            })
        ));

        // 96 DPI (5 px threshold): 6 px fails into Dragging
        let t1 = t0 + Duration::from_secs(1);
        let _ = sm.process_event(&base_event(HookEventKind::LeftDown, 100, 100, 96, t1), &cfg);
        assert_eq!(
            sm.process_event(
                &base_event(
                    HookEventKind::MoveAbsolute,
                    106,
                    100,
                    96,
                    t1 + Duration::from_millis(20)
                ),
                &cfg
            ),
            Some(MachineAction::CancelledDragging)
        );
        assert_eq!(
            sm.tick_with_config(t1 + Duration::from_millis(500), &cfg),
            None
        );
    }

    #[test]
    fn hold_ms_zero_disables_long_press_and_ctrl_shift_modifiers_block() {
        let disabled_cfg = InputConfig {
            hold_ms: 0,
            ..InputConfig::default()
        };
        let mut sm = LongPressStateMachine::new();
        let t0 = Instant::now();
        let _ = sm.process_event(
            &base_event(HookEventKind::LeftDown, 10, 10, 96, t0),
            &disabled_cfg,
        );
        assert_eq!(sm.phase(), MachinePhase::Idle);
        assert_eq!(
            sm.tick_with_config(t0 + Duration::from_millis(500), &disabled_cfg),
            None
        );

        let default_cfg = InputConfig::default();
        let mut blocked_ev = base_event(HookEventKind::LeftDown, 10, 10, 96, t0);
        blocked_ev.modifiers_blocked = true;
        let _ = sm.process_event(&blocked_ev, &default_cfg);
        assert_eq!(sm.phase(), MachinePhase::Idle);
    }

    #[test]
    fn trigger_pipeline_routes_providers_cleanly() {
        let cfg = InputConfig {
            hotkey_only_popup: false,
            xbutton_instant: Some(1),
            alt_right_click: true,
            ..InputConfig::default()
        };
        let mut pipe = TriggerPipeline::default_providers();
        let t0 = Instant::now();

        let actions = pipe.process_event(
            &base_event(HookEventKind::XButtonDown { button: 1 }, 50, 60, 96, t0),
            &cfg,
        );
        assert!(matches!(
            actions.as_slice(),
            [MachineAction::Trigger {
                source: TriggerSource::XButton1,
                ..
            }]
        ));

        let alt_actions = pipe.process_event(
            &base_event(HookEventKind::RightDown { alt_held: true }, 12, 34, 96, t0),
            &cfg,
        );
        assert!(matches!(
            alt_actions.as_slice(),
            [MachineAction::Trigger {
                source: TriggerSource::AltRightClick,
                ..
            }]
        ));
    }

    #[test]
    fn wheel_right_click_and_power_resume_cancel_pending_long_press() {
        let cfg = mouse_long_press_cfg();
        let mut sm = LongPressStateMachine::new();
        let t0 = Instant::now();

        let _ = sm.process_event(&base_event(HookEventKind::LeftDown, 100, 100, 96, t0), &cfg);
        assert_eq!(
            sm.process_event(
                &base_event(
                    HookEventKind::Wheel,
                    100,
                    100,
                    96,
                    t0 + Duration::from_millis(120)
                ),
                &cfg
            ),
            None
        );
        assert_eq!(sm.phase(), MachinePhase::Idle);
        assert_eq!(
            sm.tick_with_config(t0 + Duration::from_millis(500), &cfg),
            None
        );

        let t1 = t0 + Duration::from_secs(1);
        let _ = sm.process_event(&base_event(HookEventKind::LeftDown, 200, 200, 96, t1), &cfg);
        assert_eq!(
            sm.process_event(
                &base_event(
                    HookEventKind::RightDown { alt_held: false },
                    200,
                    200,
                    96,
                    t1 + Duration::from_millis(150)
                ),
                &cfg
            ),
            None
        );
        assert_eq!(sm.phase(), MachinePhase::Idle);
        assert_eq!(
            sm.tick_with_config(t1 + Duration::from_millis(500), &cfg),
            None
        );

        let t2 = t0 + Duration::from_secs(2);
        let _ = sm.process_event(&base_event(HookEventKind::LeftDown, 300, 300, 96, t2), &cfg);
        assert_eq!(
            sm.process_event(
                &base_event(
                    HookEventKind::PowerResume,
                    0,
                    0,
                    96,
                    t2 + Duration::from_millis(100)
                ),
                &cfg
            ),
            Some(MachineAction::ClearedByPowerResume)
        );
        assert_eq!(sm.phase(), MachinePhase::Idle);

        let t3 = t0 + Duration::from_secs(3);
        let _ = sm.process_event(&base_event(HookEventKind::LeftDown, 400, 400, 96, t3), &cfg);
        assert!(matches!(
            sm.tick_with_config(t3 + Duration::from_millis(450), &cfg),
            Some(MachineAction::Trigger {
                source: TriggerSource::LongPress,
                ..
            })
        ));
        assert_eq!(sm.phase(), MachinePhase::TriggeredAwaitRelease);
        assert_eq!(
            sm.process_event(
                &base_event(
                    HookEventKind::PowerResume,
                    0,
                    0,
                    96,
                    t3 + Duration::from_millis(480)
                ),
                &cfg
            ),
            Some(MachineAction::ClearedByPowerResume)
        );
        assert_eq!(sm.phase(), MachinePhase::Idle);
    }

    #[test]
    fn release_guard_ignores_stray_moves_and_consumes_single_left_up() {
        let cfg = mouse_long_press_cfg();
        let mut sm = LongPressStateMachine::new();
        let t0 = Instant::now();

        let _ = sm.process_event(&base_event(HookEventKind::LeftDown, 50, 50, 96, t0), &cfg);
        assert!(matches!(
            sm.tick_with_config(t0 + Duration::from_millis(450), &cfg),
            Some(MachineAction::Trigger { .. })
        ));
        assert_eq!(sm.phase(), MachinePhase::TriggeredAwaitRelease);

        // Stray mouse movement after trigger must not emit CancelledDragging
        assert_eq!(
            sm.process_event(
                &base_event(
                    HookEventKind::MoveAbsolute,
                    200,
                    200,
                    96,
                    t0 + Duration::from_millis(470)
                ),
                &cfg
            ),
            None
        );
        assert_eq!(sm.phase(), MachinePhase::TriggeredAwaitRelease);

        assert_eq!(
            sm.process_event(
                &base_event(
                    HookEventKind::LeftUp,
                    200,
                    200,
                    96,
                    t0 + Duration::from_millis(490)
                ),
                &cfg
            ),
            Some(MachineAction::ReleaseGuardConsumed)
        );
        assert_eq!(sm.phase(), MachinePhase::Idle);

        // Second LeftUp does not re-emit ReleaseGuardConsumed
        assert_eq!(
            sm.process_event(
                &base_event(
                    HookEventKind::LeftUp,
                    200,
                    200,
                    96,
                    t0 + Duration::from_millis(520)
                ),
                &cfg
            ),
            None
        );
    }

    #[test]
    fn touch_pointer_enforces_12dip_minimum_and_scales_with_dpi() {
        let cfg = InputConfig {
            tolerance_dip: 5,
            ..mouse_long_press_cfg()
        };
        let mut sm = LongPressStateMachine::new();
        let t0 = Instant::now();

        let mut down_96 = base_event(HookEventKind::LeftDown, 100, 100, 96, t0);
        down_96.pointer = InputPointerKind::Touch;
        let _ = sm.process_event(&down_96, &cfg);

        // 12 px allowed at 96 DPI (min 12 dip)
        let mut mv_12 = base_event(
            HookEventKind::MoveAbsolute,
            112,
            100,
            96,
            t0 + Duration::from_millis(40),
        );
        mv_12.pointer = InputPointerKind::Touch;
        assert_eq!(sm.process_event(&mv_12, &cfg), None);

        // 13 px cancels
        let mut mv_13 = base_event(
            HookEventKind::MoveAbsolute,
            113,
            100,
            96,
            t0 + Duration::from_millis(60),
        );
        mv_13.pointer = InputPointerKind::Touch;
        assert_eq!(
            sm.process_event(&mv_13, &cfg),
            Some(MachineAction::CancelledDragging)
        );

        // At 192 DPI (200%), 12 dip scales to 24 px
        let t1 = t0 + Duration::from_secs(1);
        let mut down_192 = base_event(HookEventKind::LeftDown, 100, 100, 192, t1);
        down_192.pointer = InputPointerKind::Touch;
        let _ = sm.process_event(&down_192, &cfg);
        let mut mv_24 = base_event(
            HookEventKind::MoveAbsolute,
            124,
            100,
            192,
            t1 + Duration::from_millis(40),
        );
        mv_24.pointer = InputPointerKind::Touch;
        assert_eq!(sm.process_event(&mv_24, &cfg), None);
        assert!(matches!(
            sm.tick_with_config(t1 + Duration::from_millis(450), &cfg),
            Some(MachineAction::Trigger {
                pointer: InputPointerKind::Touch,
                ..
            })
        ));
    }

    #[test]
    fn middle_click_supports_short_and_long_press_modes() {
        let t0 = Instant::now();
        let short_cfg = InputConfig {
            hotkey_only_popup: false,
            middle_click: true,
            middle_click_hold_ms: 0,
            ..InputConfig::default()
        };
        let mut pipe = TriggerPipeline::default_providers();
        let instant_actions = pipe.process_event(
            &base_event(HookEventKind::MiddleDown, 300, 400, 96, t0),
            &short_cfg,
        );
        assert!(matches!(
            instant_actions.as_slice(),
            [MachineAction::Trigger {
                source: TriggerSource::MiddleClick,
                ..
            }]
        ));

        let hold_cfg = InputConfig {
            hotkey_only_popup: false,
            middle_click: true,
            middle_click_hold_ms: 300,
            ..InputConfig::default()
        };
        assert_eq!(
            pipe.process_event(
                &base_event(
                    HookEventKind::MiddleDown,
                    310,
                    410,
                    96,
                    t0 + Duration::from_secs(1)
                ),
                &hold_cfg,
            ),
            []
        );
        assert_eq!(pipe.tick(t0 + Duration::from_millis(1_299), &hold_cfg), []);
        // Released at 299 ms -> cancels hold
        assert_eq!(
            pipe.process_event(
                &base_event(
                    HookEventKind::MiddleUp,
                    310,
                    410,
                    96,
                    t0 + Duration::from_millis(1_299)
                ),
                &hold_cfg,
            ),
            []
        );
        assert_eq!(pipe.tick(t0 + Duration::from_millis(1_400), &hold_cfg), []);

        // Held full 300 ms -> triggers
        let t2 = t0 + Duration::from_secs(2);
        assert_eq!(
            pipe.process_event(
                &base_event(HookEventKind::MiddleDown, 320, 420, 96, t2),
                &hold_cfg
            ),
            []
        );
        assert_eq!(
            pipe.next_wait_ms(t2 + Duration::from_millis(100), &hold_cfg),
            Some(200)
        );
        let held_actions = pipe.tick(t2 + Duration::from_millis(300), &hold_cfg);
        assert!(matches!(
            held_actions.as_slice(),
            [MachineAction::Trigger {
                x: 320,
                y: 420,
                source: TriggerSource::MiddleClick,
                ..
            }]
        ));
    }

    #[test]
    fn right_click_long_press_triggers_and_consumes_right_up_while_short_click_cancels() {
        let cfg = mouse_long_press_cfg();
        let mut sm = LongPressStateMachine::new();
        let t0 = Instant::now();

        // Short right-click (200 ms) cancels cleanly on RightUp so normal context menu works
        assert_eq!(
            sm.process_event(
                &base_event(HookEventKind::RightDown { alt_held: false }, 150, 220, 96, t0),
                &cfg
            ),
            None
        );
        assert_eq!(sm.phase(), MachinePhase::Pressed);
        assert_eq!(
            sm.process_event(
                &base_event(
                    HookEventKind::RightUp,
                    150,
                    220,
                    96,
                    t0 + Duration::from_millis(200)
                ),
                &cfg
            ),
            None
        );
        assert_eq!(sm.phase(), MachinePhase::Idle);

        // Long right-press (450 ms) triggers LongPress and consumes matching RightUp
        let t1 = t0 + Duration::from_secs(1);
        let _ = sm.process_event(
            &base_event(HookEventKind::RightDown { alt_held: false }, 300, 400, 96, t1),
            &cfg,
        );
        assert!(matches!(
            sm.tick_with_config(t1 + Duration::from_millis(450), &cfg),
            Some(MachineAction::Trigger {
                x: 300,
                y: 400,
                source: TriggerSource::LongPress,
                ..
            })
        ));
        assert_eq!(sm.phase(), MachinePhase::TriggeredAwaitRelease);
        assert_eq!(
            sm.process_event(
                &base_event(
                    HookEventKind::RightUp,
                    300,
                    400,
                    96,
                    t1 + Duration::from_millis(480)
                ),
                &cfg
            ),
            Some(MachineAction::ReleaseGuardConsumed)
        );
        assert_eq!(sm.phase(), MachinePhase::Idle);
    }

    #[test]
    fn long_press_button_mode_filters_left_right_and_disabled() {
        let t0 = Instant::now();

        // RightOnly ignores LeftDown, triggers on RightDown
        let right_only = InputConfig {
            hotkey_only_popup: false,
            hold_ms: 250,
            long_press_button: LongPressButtonMode::RightOnly,
            ..InputConfig::default()
        };
        let mut sm = LongPressStateMachine::new();
        let _ = sm.process_event(&base_event(HookEventKind::LeftDown, 50, 50, 96, t0), &right_only);
        assert_eq!(sm.phase(), MachinePhase::Idle);
        let _ = sm.process_event(
            &base_event(HookEventKind::RightDown { alt_held: false }, 50, 50, 96, t0),
            &right_only,
        );
        assert_eq!(sm.phase(), MachinePhase::Pressed);
        assert!(matches!(
            sm.tick_with_config(t0 + Duration::from_millis(260), &right_only),
            Some(MachineAction::Trigger { source: TriggerSource::LongPress, .. })
        ));

        // LeftOnly ignores RightDown, triggers on LeftDown
        let left_only = InputConfig {
            hotkey_only_popup: false,
            hold_ms: 250,
            long_press_button: LongPressButtonMode::LeftOnly,
            ..InputConfig::default()
        };
        let mut sm2 = LongPressStateMachine::new();
        let _ = sm2.process_event(
            &base_event(HookEventKind::RightDown { alt_held: false }, 50, 50, 96, t0),
            &left_only,
        );
        assert_eq!(sm2.phase(), MachinePhase::Idle);
        let _ = sm2.process_event(&base_event(HookEventKind::LeftDown, 50, 50, 96, t0), &left_only);
        assert_eq!(sm2.phase(), MachinePhase::Pressed);

        // Disabled disables provider and ignores both
        let disabled = InputConfig {
            hotkey_only_popup: false,
            hold_ms: 250,
            long_press_button: LongPressButtonMode::Disabled,
            ..InputConfig::default()
        };
        assert!(!LongPressProvider::new().is_enabled(&disabled));
    }
}
