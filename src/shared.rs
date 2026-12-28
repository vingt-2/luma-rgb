use crate::config::{AppConfig, DayNightOverride};
use crate::engine::EngineCommand;
use crate::platform;
use crate::tray::TrayAction;
use eframe::egui;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::Sender,
    Mutex, MutexGuard, PoisonError,
};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// State that outlives the window. Tray actions are applied here directly, so they work
/// whether or not a window is open.
pub struct Shared {
    cfg: Mutex<AppConfig>,
    engine_tx: Sender<EngineCommand>,
    /// Set when the tray changed `cfg` and the open window must pick it up.
    cfg_changed: AtomicBool,
    show: AtomicBool,
    quit: AtomicBool,
    /// Present only while a window is open.
    ctx: Mutex<Option<egui::Context>>,
    main_thread: u32,
}

impl Shared {
    /// Must be called on the main thread, which is the one `wake` notifies.
    pub fn new(cfg: AppConfig, engine_tx: Sender<EngineCommand>) -> Self {
        Self {
            cfg: Mutex::new(cfg),
            engine_tx,
            cfg_changed: AtomicBool::new(false),
            show: AtomicBool::new(false),
            quit: AtomicBool::new(false),
            ctx: Mutex::new(None),
            main_thread: platform::current_thread_id(),
        }
    }

    pub fn config(&self) -> AppConfig {
        lock(&self.cfg).clone()
    }

    /// Stores an edit made in the window and forwards it to the engine.
    pub fn set_config(&self, cfg: &AppConfig) {
        *lock(&self.cfg) = cfg.clone();
        self.send(EngineCommand::UpdateConfig(cfg.clone()));
    }

    pub fn take_tray_config(&self) -> Option<AppConfig> {
        self.cfg_changed
            .swap(false, Ordering::SeqCst)
            .then(|| self.config())
    }

    pub fn send(&self, cmd: EngineCommand) {
        let _ = self.engine_tx.send(cmd);
    }

    pub fn set_window(&self, ctx: Option<egui::Context>) {
        *lock(&self.ctx) = ctx;
    }

    pub fn request_show(&self) {
        self.show.store(true, Ordering::SeqCst);
        self.wake();
    }

    pub fn take_show_request(&self) -> bool {
        self.show.swap(false, Ordering::SeqCst)
    }

    pub fn show_requested(&self) -> bool {
        self.show.load(Ordering::SeqCst)
    }

    pub fn quit_requested(&self) -> bool {
        self.quit.load(Ordering::SeqCst)
    }

    pub fn request_quit(&self) {
        self.quit.store(true, Ordering::SeqCst);
        self.wake();
    }

    pub fn apply_tray_action(&self, action: TrayAction) {
        match action {
            TrayAction::ShowWindow => return self.request_show(),
            TrayAction::Quit => self.quit.store(true, Ordering::SeqCst),
            _ => {
                let cfg = {
                    let mut cfg = lock(&self.cfg);
                    match action {
                        TrayAction::Brightness100 => cfg.master_brightness = 1.0,
                        TrayAction::Brightness50 => cfg.master_brightness = 0.5,
                        TrayAction::BrightnessNight => cfg.master_brightness = 0.15,
                        TrayAction::BrightnessOff => cfg.master_brightness = 0.0,
                        TrayAction::ModeAuto => {
                            cfg.day_night.override_mode = DayNightOverride::Auto
                        }
                        TrayAction::ModeForceDay => {
                            cfg.day_night.override_mode = DayNightOverride::ForceDay
                        }
                        TrayAction::ModeForceNight => {
                            cfg.day_night.override_mode = DayNightOverride::ForceNight
                        }
                        TrayAction::ShowWindow | TrayAction::Quit => {}
                    }
                    cfg.clone()
                };
                cfg.save();
                self.cfg_changed.store(true, Ordering::SeqCst);
                self.send(EngineCommand::UpdateConfig(cfg));
            }
        }
        self.wake();
    }

    fn wake(&self) {
        let ctx = lock(&self.ctx).clone();
        match ctx {
            Some(ctx) => ctx.request_repaint(),
            None => platform::wake_thread(self.main_thread),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn show_and_quit_requests_are_kept_until_handled() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let s = Shared::new(AppConfig::default(), tx);
        s.apply_tray_action(TrayAction::ShowWindow);
        assert!(s.show_requested() && !s.quit_requested());
        assert!(s.take_show_request());
        assert!(!s.show_requested());
        s.apply_tray_action(TrayAction::Quit);
        assert!(s.quit_requested());
    }
}
