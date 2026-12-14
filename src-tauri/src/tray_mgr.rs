use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tauri::{
    Emitter, Manager,
    image::Image,
    menu::{Menu, MenuItem, PredefinedMenuItem, Submenu},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

use crate::commands;
use crate::state::AppState;
use crate::storage::profiles::TrayDoubleClickAction;
use crate::system_win32::{TrayBadgeState, composite_tray_icon_rgba};
use crate::windows_mgr;

const TRAY_ID: &str = "panom-main-tray";
const TRAY_OPEN_MANAGER: &str = "tray_open_manager";
const TRAY_OPEN_SETTINGS: &str = "tray_open_settings";
const TRAY_OPEN_POPUP: &str = "tray_open_popup";
const TRAY_OPEN_HUD: &str = "tray_open_hud";
const TRAY_OCR_SNIP: &str = "tray_ocr_snip";
const TRAY_TOGGLE_QUEUE: &str = "tray_toggle_queue";
const TRAY_TOGGLE_VAULT: &str = "tray_toggle_vault";
const TRAY_TOGGLE_PRIVACY: &str = "tray_toggle_privacy";
const TRAY_TOGGLE_SHIELD: &str = "tray_toggle_shield";
const TRAY_TOGGLE_PAUSE: &str = "tray_toggle_pause";
const TRAY_INPUT_PAUSE_15M: &str = "tray_input_pause_15m";
const TRAY_INPUT_PAUSE_1H: &str = "tray_input_pause_1h";
const TRAY_INPUT_PAUSE_FOREVER: &str = "tray_input_pause_forever";
const TRAY_INPUT_RESUME: &str = "tray_input_resume";
const TRAY_PROFILE_PREFIX: &str = "tray_profile_";
const TRAY_RECENT_PREFIX: &str = "tray_recent_";
const TRAY_PANIC_LOCK: &str = "tray_panic_lock";
const TRAY_TOGGLE_AUTOSTART: &str = "tray_toggle_autostart";
const TRAY_QUIT: &str = "tray_quit";

fn now_epoch_ms() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis()),
    )
    .unwrap_or(0)
}

#[must_use]
pub fn is_input_temporarily_paused(st: &AppState) -> bool {
    let until = st.input_pause_until_ms.load(Ordering::Acquire);
    if until == 0 {
        return false;
    }
    if until == u64::MAX {
        return true;
    }
    let now = now_epoch_ms();
    if now < until {
        true
    } else {
        st.input_pause_until_ms.store(0, Ordering::Release);
        false
    }
}

pub fn set_input_pause_duration(app: &tauri::AppHandle, minutes: Option<u64>) {
    let Some(st) = app.try_state::<AppState>() else {
        return;
    };
    let until = match minutes {
        Some(0) => 0,
        Some(mins) => now_epoch_ms().saturating_add(mins.saturating_mul(60_000)),
        None => u64::MAX,
    };
    st.input_pause_until_ms.store(until, Ordering::Release);
    if let Some(mins) = minutes
        && mins > 0
    {
        let app_bg = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(mins.saturating_mul(60))).await;
            if let Some(st_inner) = app_bg.try_state::<AppState>() {
                let cur = st_inner.input_pause_until_ms.load(Ordering::Acquire);
                if cur != 0 && cur != u64::MAX && now_epoch_ms() >= cur {
                    st_inner.input_pause_until_ms.store(0, Ordering::Release);
                    refresh_tray(app_bg.clone());
                    if !app_bg.webview_windows().is_empty() {
                        let _ = app_bg.emit("panom://input-pause-updated", false);
                    }
                }
            }
        });
    }
    refresh_tray(app.clone());
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://input-pause-updated", until != 0);
    }
}

#[must_use]
fn compute_badge_state(st: &AppState) -> TrayBadgeState {
    let paused = st
        .clipboard_monitor_handle()
        .is_some_and(|m| m.telemetry().paused)
        || is_input_temporarily_paused(st);
    if paused {
        return TrayBadgeState::Paused;
    }
    if st.privacy_blur.is_active() {
        return TrayBadgeState::PrivacyBlur;
    }
    if st
        .storage_engine_handle()
        .is_some_and(|e| e.diagnostics().vault_unlocked)
    {
        return TrayBadgeState::VaultUnlocked;
    }
    if matches!(
        st.sync_manager
            .telemetry(st.storage_engine_handle().as_deref())
            .status,
        crate::sync::transport::TransportStatus::ConnectedLan
            | crate::sync::transport::TransportStatus::ConnectedCloud
    ) {
        return TrayBadgeState::SyncConnected;
    }
    TrayBadgeState::Active
}

const TRAY_LANGS: [&str; 13] = [
    "tr", "en", "de", "fr", "es", "it", "pt", "ru", "zh", "ar", "hi", "ja", "ko",
];

#[must_use]
pub fn normalize_tray_lang(raw: &str) -> &'static str {
    let cleaned = raw.trim().to_ascii_lowercase().replace('_', "-");
    let primary = cleaned.split('-').next().unwrap_or("");
    TRAY_LANGS
        .iter()
        .copied()
        .find(|code| *code == primary)
        .unwrap_or("en")
}

#[must_use]
fn tray_lang_index(raw: &str) -> usize {
    let norm = normalize_tray_lang(raw);
    TRAY_LANGS
        .iter()
        .position(|code| *code == norm)
        .unwrap_or(1)
}

#[must_use]
pub fn tray_tr(locale: &str, key: &str) -> &'static str {
    // Column order: tr, en, de, fr, es, it, pt, ru, zh, ar, hi, ja, ko
    const TABLE: &[(&str, [&str; 13])] = &[
        ("profile_all", ["Tümü", "All", "Alle", "Tous", "Todos", "Tutti", "Todos", "Все", "全部", "الكل", "सभी", "すべて", "전체"]),
        ("profile_work", ["İş", "Work", "Arbeit", "Travail", "Trabajo", "Lavoro", "Trabalho", "Работа", "工作", "العمل", "कार्य", "仕事", "업무"]),
        ("profile_personal", ["Kişisel", "Personal", "Privat", "Personnel", "Personal", "Personale", "Pessoal", "Личное", "个人", "شخصي", "व्यक्तिगत", "個人", "개인"]),
        ("tooltip_profile", ["Profil", "Profile", "Profil", "Profil", "Perfil", "Profilo", "Perfil", "Профиль", "配置", "الملف", "प्रोफ़ाइल", "プロファイル", "프로필"]),
        ("status_active", ["Aktif", "Active", "Aktiv", "Actif", "Activo", "Attivo", "Ativo", "Активен", "活动", "نشط", "सक्रिय", "有効", "활성"]),
        ("status_vault_unlocked", ["Kasa Açık", "Vault Unlocked", "Tresor entsperrt", "Coffre déverrouillé", "Bóveda abierta", "Cassaforte aperta", "Cofre aberto", "Сейф открыт", "保险库已解锁", "الخزنة مفتوحة", "वॉल्ट खुला", "保管庫ロック解除", "금고 잠금 해제"]),
        ("status_privacy_blur", ["Gizli Mod (Alt+B)", "Privacy Blur (Alt+B)", "Privat-Unschärfe (Alt+B)", "Flou privé (Alt+B)", "Modo privado (Alt+B)", "Sfocatura privacy (Alt+B)", "Desfoque privado (Alt+B)", "Скрытый режим (Alt+B)", "隐私模糊 (Alt+B)", "تعتيم الخصوصية (Alt+B)", "गोपनीयता धुंधला (Alt+B)", "プライバシーぼかし (Alt+B)", "개인정보 흐림 (Alt+B)"]),
        ("status_paused", ["Duraklatıldı", "Paused", "Pausiert", "En pause", "Pausado", "In pausa", "Pausado", "На паузе", "已暂停", "متوقف مؤقتاً", "रोका गया", "一時停止中", "일시 중지됨"]),
        ("status_sync_connected", ["Telefon Köprüsü Bağlı", "Phone Bridge Connected", "Telefon-Bridge verbunden", "Pont téléphone connecté", "Puente móvil conectado", "Ponte telefono connesso", "Ponte celular conectada", "Телефон подключён", "手机桥接已连接", "جسر الهاتف متصل", "फ़ोन ब्रिज जुड़ा", "スマホ連携接続中", "휴대폰 브리지 연결됨"]),
        ("open_manager", ["Yöneticiyi Aç (Notlar & Kasa)", "Open Manager (Notes & Vault)", "Manager öffnen (Notizen & Tresor)", "Ouvrir le gestionnaire (Notes & Coffre)", "Abrir gestor (Notas y Bóveda)", "Apri gestore (Note e Cassaforte)", "Abrir gerenciador (Notas e Cofre)", "Открыть менеджер (Заметки и Сейф)", "打开管理器（笔记与保险库）", "فتح المدير (الملاحظات والخزنة)", "प्रबंधक खोलें (नोट्स और वॉल्ट)", "マネージャーを開く（ノートと保管庫）", "관리자 열기 (노트 및 금고)"]),
        ("open_popup", ["Hızlı Pano Penceresini Aç", "Open Quick Clipboard Popup", "Schnell-Zwischenablage öffnen", "Ouvrir le presse-papiers rapide", "Abrir portapapeles rápido", "Apri appunti rapidi", "Abrir área de transferência rápida", "Открыть быстрый буфер", "打开快速剪贴板弹窗", "فتح الحافظة السريعة", "त्वरित क्लिपबोर्ड खोलें", "クイッククリップボードを開く", "빠른 클립보드 팝업 열기"]),
        ("open_hud", ["Kuyruk HUD", "Queue HUD", "Warteschlangen-HUD", "HUD File d'attente", "HUD de cola", "HUD Coda", "HUD da Fila", "HUD очереди", "队列悬浮窗", "واجهة الطابور", "कतार HUD", "キュー HUD", "대기열 HUD"]),
        ("ocr_snip", ["Ekran OCR Snip (Alt+Shift+O)", "Screen OCR Snip (Alt+Shift+O)", "Bildschirm-OCR-Snip (Alt+Shift+O)", "Capture OCR écran (Alt+Shift+O)", "Captura OCR pantalla (Alt+Shift+O)", "Cattura OCR schermo (Alt+Shift+O)", "Captura OCR de tela (Alt+Shift+O)", "OCR экрана (Alt+Shift+O)", "屏幕 OCR 截图 (Alt+Shift+O)", "التقاط نص الشاشة (Alt+Shift+O)", "स्क्रीन OCR स्निप (Alt+Shift+O)", "画面 OCR キャプチャ (Alt+Shift+O)", "화면 OCR 캡처 (Alt+Shift+O)"]),
        ("recent_secret", ["•••••• (Gizli)", "•••••• (Secret)", "•••••• (Geheim)", "•••••• (Secret)", "•••••• (Secreto)", "•••••• (Segreto)", "•••••• (Secreto)", "•••••• (Секрет)", "•••••• (机密)", "•••••• (سري)", "•••••• (गोपनीय)", "•••••• (秘密)", "•••••• (비밀)"]),
        ("recent_empty", ["(Henüz oturum panosu yok)", "(No session clips yet)", "(Noch keine Sitzungs-Clips)", "(Aucun élément de session)", "(Aún no hay elementos)", "(Nessun elemento nella sessione)", "(Nenhum item na sessão)", "(Пока нет элементов сеанса)", "（暂无会话剪贴）", "(لا توجد عناصر بعد)", "(अभी कोई सत्र क्लिप नहीं)", "（セッション履歴なし）", "(세션 클립 없음)"]),
        ("recent_sub", ["Son 3 Pano Öğesi", "Last 3 Clipboard Items", "Letzte 3 Zwischenablage-Einträge", "3 derniers éléments du presse-papiers", "Últimos 3 elementos del portapapeles", "Ultimi 3 elementi negli appunti", "Últimos 3 itens da área de transferência", "Последние 3 записи буфера", "最近 3 条剪贴项", "آخر 3 عناصر بالحافظة", "अंतिम 3 क्लिपबोर्ड आइटम", "最近のクリップボード 3 件", "최근 클립보드 3개"]),
        ("queue_pause", ["Kuyruğu Duraklat", "Pause Queue", "Warteschlange pausieren", "Mettre la file en pause", "Pausar cola", "Metti in pausa coda", "Pausar fila", "Пауза очереди", "暂停队列", "إيقاف الطابور مؤقتاً", "कतार रोकें", "キューを一時停止", "대기열 일시 중지"]),
        ("queue_resume", ["Kuyruğu Başlat / Devam", "Start / Resume Queue", "Warteschlange starten / fortsetzen", "Démarrer / Reprendre la file", "Iniciar / Reanudar cola", "Avvia / Riprendi coda", "Iniciar / Retomar fila", "Запустить / Продолжить очередь", "启动 / 继续队列", "بدء / استئناف الطابور", "कतार शुरू / जारी रखें", "キューを開始 / 再開", "대기열 시작 / 재개"]),
        ("vault_lock", ["Kasayı Kilitle", "Lock Vault", "Tresor sperren", "Verrouiller le coffre", "Bloquear bóveda", "Blocca cassaforte", "Bloquear cofre", "Заблокировать сейф", "锁定保险库", "قفل الخزنة", "वॉल्ट लॉक करें", "保管庫をロック", "금고 잠금"]),
        ("vault_unlock", ["Kasayı Aç (Stüdyo)", "Unlock Vault (Studio)", "Tresor entsperren (Studio)", "Déverrouiller le coffre (Studio)", "Abrir bóveda (Estudio)", "Sblocca cassaforte (Studio)", "Desbloquear cofre (Estúdio)", "Открыть сейф (Студия)", "解锁保险库（工作室）", "فتح الخزنة (الاستوديو)", "वॉल्ट खोलें (स्टूडियो)", "保管庫を解除（スタジオ）", "금고 잠금 해제 (스튜디오)"]),
        ("privacy_on", ["Bulanık Gizlilik Modu (Açık)", "Privacy Blur (On)", "Privat-Unschärfe (Ein)", "Flou privé (Activé)", "Modo privado (Activo)", "Sfocatura privacy (Attiva)", "Desfoque privado (Ativo)", "Скрытый режим (Вкл.)", "隐私模糊 (已开启)", "تعتيم الخصوصية (مفعّل)", "गोपनीयता धुंधला (चालू)", "プライバシーぼかし (オン)", "개인정보 흐림 (켜짐)"]),
        ("privacy_off", ["Bulanık Gizlilik Modu (Alt+B)", "Privacy Blur (Alt+B)", "Privat-Unschärfe (Alt+B)", "Flou privé (Alt+B)", "Modo privado (Alt+B)", "Sfocatura privacy (Alt+B)", "Desfoque privado (Alt+B)", "Скрытый режим (Alt+B)", "隐私模糊 (Alt+B)", "تعتيم الخصوصية (Alt+B)", "गोपनीयता धुंधला (Alt+B)", "プライバシーぼかし (Alt+B)", "개인정보 흐림 (Alt+B)"]),
        ("shield_on", ["Ekran Paylaşımı Kalkanı: Açık", "Screen Share Shield: On", "Bildschirmfreigabe-Schutz: Ein", "Bouclier partage d'écran : Activé", "Escudo de pantalla: Activo", "Scudo condivisione schermo: Attivo", "Escudo de compartilhamento: Ativo", "Защита от захвата экрана: Вкл.", "屏幕共享防护：开启", "درع مشاركة الشاشة: مفعّل", "स्क्रीन शेयर शील्ड: चालू", "画面共有シールド：オン", "화면 공유 보호: 켜짐"]),
        ("shield_off", ["Ekran Paylaşımı Kalkanı: Kapalı", "Screen Share Shield: Off", "Bildschirmfreigabe-Schutz: Aus", "Bouclier partage d'écran : Désactivé", "Escudo de pantalla: Inactivo", "Scudo condivisione schermo: Disattivo", "Escudo de compartilhamento: Inativo", "Защита от захвата экрана: Выкл.", "屏幕共享防护：关闭", "درع مشاركة الشاشة: متوقف", "स्क्रीन शेयर शील्ड: बंद", "画面共有シールド：オフ", "화면 공유 보호: 꺼짐"]),
        ("clip_resume", ["Pano Kaydına Devam Et", "Resume Clipboard Capture", "Zwischenablage fortsetzen", "Reprendre la capture", "Reanudar captura del portapapeles", "Riprendi acquisizione appunti", "Retomar captura da área", "Возобновить запись буфера", "恢复剪贴板记录", "استئناف تسجيل الحافظة", "क्लिपबोर्ड कैप्चर फिर शुरू करें", "クリップボード記録を再開", "클립보드 기록 재개"]),
        ("clip_pause", ["Pano Kaydını Duraklat (5 dk)", "Pause Clipboard Capture (5m)", "Zwischenablage pausieren (5 Min.)", "Suspendre la capture (5 min)", "Pausar portapapeles (5 min)", "Sospendi appunti (5 min)", "Pausar captura (5 min)", "Приостановить буфер (5 мин)", "暂停剪贴板记录 (5分钟)", "إيقاف تسجيل الحافظة (5 د)", "क्लिपबोर्ड कैप्चर रोकें (5 मि)", "クリップボード記録を一時停止 (5分)", "클립보드 기록 일시 중지 (5분)"]),
        ("pause_15m", ["15 dakika duraklat", "Pause 15 minutes", "15 Minuten pausieren", "Pause 15 minutes", "Pausar 15 minutos", "Pausa 15 minuti", "Pausar 15 minutos", "Пауза на 15 минут", "暂停 15 分钟", "إيقاف 15 دقيقة", "15 मिनट रोकें", "15分間一時停止", "15분 일시 중지"]),
        ("pause_1h", ["1 saat duraklat", "Pause 1 hour", "1 Stunde pausieren", "Pause 1 heure", "Pausar 1 hora", "Pausa 1 ora", "Pausar 1 hora", "Пауза на 1 час", "暂停 1 小时", "إيقاف ساعة واحدة", "1 घंटा रोकें", "1時間一時停止", "1시간 일시 중지"]),
        ("pause_forever", ["Süresiz duraklat", "Pause indefinitely", "Unbegrenzt pausieren", "Suspendre indéfiniment", "Pausar indefinidamente", "Sospendi a tempo indeterminato", "Pausar indefinidamente", "Приостановить бессрочно", "无限期暂停", "إيقاف إلى أجل غير مسمى", "अनिश्चित काल के लिए रोकें", "無期限で一時停止", "무기한 일시 중지"]),
        ("input_resume", ["Uzun Basmayı Devam Ettir", "Resume Long Press", "Gedrückthalten fortsetzen", "Reprendre l'appui long", "Reanudar pulsación larga", "Riprendi pressione prolungata", "Retomar pressão longa", "Возобновить долгое нажатие", "恢复长按触发", "استئناف الضغط المطول", "लॉन्ग प्रेस फिर शुरू करें", "長押しを再開", "길게 누르기 재개"]),
        ("input_paused_sub", ["Uzun Basma (Duraklatıldı)", "Long Press (Paused)", "Gedrückthalten (Pausiert)", "Appui long (En pause)", "Pulsación larga (Pausada)", "Pressione prolungata (In pausa)", "Pressão longa (Pausada)", "Долгое нажатие (Пауза)", "长按触发（已暂停）", "الضغط المطول (متوقف)", "लॉन्ग प्रेस (रोका गया)", "長押し（一時停止中）", "길게 누르기 (일시 중지됨)"]),
        ("input_pause_sub", ["Uzun Basmayı Duraklat", "Pause Long Press", "Gedrückthalten pausieren", "Suspendre l'appui long", "Pausar pulsación larga", "Sospendi pressione prolungata", "Pausar pressão longa", "Приостановить долгое нажатие", "暂停长按触发", "إيقاف الضغط المطول", "लॉन्ग प्रेस रोकें", "長押しを一時停止", "길게 누르기 일시 중지"]),
        ("active_profile_sub", ["Aktif Profil", "Active Profile", "Aktives Profil", "Profil actif", "Perfil activo", "Profilo attivo", "Perfil ativo", "Активный профиль", "当前配置文件", "الملف النشط", "सक्रिय प्रोफ़ाइल", "アクティブプロファイル", "활성 프로필"]),
        ("panic_lock", ["Acil Panik Kilit (Alt+Shift+L)", "Emergency Panic Lock (Alt+Shift+L)", "Notfall-Paniksperre (Alt+Shift+L)", "Verrouillage d'urgence (Alt+Shift+L)", "Bloqueo de pánico (Alt+Shift+L)", "Blocco di emergenza (Alt+Shift+L)", "Bloqueio de pânico (Alt+Shift+L)", "Экстренная блокировка (Alt+Shift+L)", "紧急锁定 (Alt+Shift+L)", "قفل الطوارئ الفوري (Alt+Shift+L)", "आपातकालीन पैनिक लॉक (Alt+Shift+L)", "緊急パニックロック (Alt+Shift+L)", "긴급 패닉 잠금 (Alt+Shift+L)"]),
        ("settings", ["Ayarlar", "Settings", "Einstellungen", "Paramètres", "Configuración", "Impostazioni", "Configurações", "Настройки", "设置", "الإعدادات", "सेटिंग्स", "設定", "설정"]),
        ("autostart", ["Windows Açılışında Çalıştır", "Run at Windows Startup", "Bei Windows-Start ausführen", "Lancer au démarrage de Windows", "Ejecutar al iniciar Windows", "Avvia con Windows", "Executar ao iniciar o Windows", "Запускать при старте Windows", "随 Windows 启动", "التشغيل عند بدء ويندوز", "Windows स्टार्टअप पर चलाएँ", "Windows 起動時に実行", "Windows 시작 시 실행"]),
        ("quit", ["Çıkış", "Exit", "Beenden", "Quitter", "Salir", "Esci", "Sair", "Выход", "退出", "خروج", "बाहर निकलें", "終了", "종료"]),
    ];

    let idx = tray_lang_index(locale);
    for (k, row) in TABLE {
        if *k == key {
            return row[idx];
        }
    }
    ""
}

fn build_tray_tooltip(st: &AppState, badge: TrayBadgeState) -> String {
    let locale = st.ui_locale();
    let profile_label = match st.system_runtime.active_profile_id().as_str() {
        "work" => tray_tr(&locale, "profile_work"),
        "personal" => tray_tr(&locale, "profile_personal"),
        _ => tray_tr(&locale, "profile_all"),
    };
    let status_label = match badge {
        TrayBadgeState::Active => tray_tr(&locale, "status_active"),
        TrayBadgeState::VaultUnlocked => tray_tr(&locale, "status_vault_unlocked"),
        TrayBadgeState::PrivacyBlur => tray_tr(&locale, "status_privacy_blur"),
        TrayBadgeState::Paused => tray_tr(&locale, "status_paused"),
        TrayBadgeState::SyncConnected => tray_tr(&locale, "status_sync_connected"),
    };
    let prof_word = tray_tr(&locale, "tooltip_profile");
    format!("Panom Windows • {status_label} • {prof_word}: {profile_label}")
}

#[allow(clippy::too_many_lines)]
fn build_tray_menu(app: &tauri::AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let st = app.try_state::<AppState>();
    let locale = st
        .as_ref()
        .map_or_else(|| "en".to_owned(), |s| s.ui_locale());
    let paused_clip = st
        .as_ref()
        .and_then(|s| s.clipboard_monitor_handle())
        .is_some_and(|m| m.telemetry().paused);
    let paused_input = st.as_ref().is_some_and(|s| is_input_temporarily_paused(s));
    let vault_unlocked = st
        .as_ref()
        .and_then(|s| s.storage_engine_handle())
        .is_some_and(|e| e.diagnostics().vault_unlocked);
    let blur_active = st.as_ref().is_some_and(|s| s.privacy_blur.is_active());
    let shield_active = st
        .as_ref()
        .is_some_and(|s| s.shield_effective_active.load(Ordering::Acquire));
    let queue_active = st
        .as_ref()
        .is_some_and(|s| s.queue_manager.is_active_unpaused());
    let active_profile = st
        .as_ref()
        .map_or_else(|| "all".to_owned(), |s| s.system_runtime.active_profile_id());

    let open_mgr = MenuItem::with_id(
        app,
        TRAY_OPEN_MANAGER,
        tray_tr(&locale, "open_manager"),
        true,
        None::<&str>,
    )?;
    let open_pop = MenuItem::with_id(
        app,
        TRAY_OPEN_POPUP,
        tray_tr(&locale, "open_popup"),
        true,
        None::<&str>,
    )?;
    let open_hud = MenuItem::with_id(
        app,
        TRAY_OPEN_HUD,
        tray_tr(&locale, "open_hud"),
        true,
        None::<&str>,
    )?;
    let ocr_snip = MenuItem::with_id(
        app,
        TRAY_OCR_SNIP,
        tray_tr(&locale, "ocr_snip"),
        true,
        None::<&str>,
    )?;

    let mut recent_items: Vec<MenuItem<tauri::Wry>> = Vec::new();
    if let Some(ref s) = st
        && let Some(pe) = s.paste_engine_handle()
    {
        for (idx, clip) in pe.telemetry().session_items.into_iter().take(3).enumerate() {
            let label = if clip.is_sensitive || blur_active {
                format!("{}. {}", idx + 1, tray_tr(&locale, "recent_secret"))
            } else {
                format!("{}. {}", idx + 1, clip.preview)
            };
            recent_items.push(MenuItem::with_id(
                app,
                format!("{TRAY_RECENT_PREFIX}{}", clip.id),
                label,
                true,
                None::<&str>,
            )?);
        }
    }
    if recent_items.is_empty() {
        recent_items.push(MenuItem::with_id(
            app,
            "tray_recent_empty",
            tray_tr(&locale, "recent_empty"),
            false,
            None::<&str>,
        )?);
    }
    let recent_refs: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> = recent_items
        .iter()
        .map(|i| i as &dyn tauri::menu::IsMenuItem<tauri::Wry>)
        .collect();
    let recent_sub = Submenu::with_items(app, tray_tr(&locale, "recent_sub"), true, &recent_refs)?;

    let toggle_queue = MenuItem::with_id(
        app,
        TRAY_TOGGLE_QUEUE,
        if queue_active {
            tray_tr(&locale, "queue_pause")
        } else {
            tray_tr(&locale, "queue_resume")
        },
        true,
        None::<&str>,
    )?;
    let toggle_vault = MenuItem::with_id(
        app,
        TRAY_TOGGLE_VAULT,
        if vault_unlocked {
            tray_tr(&locale, "vault_lock")
        } else {
            tray_tr(&locale, "vault_unlock")
        },
        true,
        None::<&str>,
    )?;
    let toggle_privacy = MenuItem::with_id(
        app,
        TRAY_TOGGLE_PRIVACY,
        if blur_active {
            tray_tr(&locale, "privacy_on")
        } else {
            tray_tr(&locale, "privacy_off")
        },
        true,
        None::<&str>,
    )?;
    let toggle_shield = MenuItem::with_id(
        app,
        TRAY_TOGGLE_SHIELD,
        if shield_active {
            tray_tr(&locale, "shield_on")
        } else {
            tray_tr(&locale, "shield_off")
        },
        true,
        None::<&str>,
    )?;

    let toggle_pause = MenuItem::with_id(
        app,
        TRAY_TOGGLE_PAUSE,
        if paused_clip {
            tray_tr(&locale, "clip_resume")
        } else {
            tray_tr(&locale, "clip_pause")
        },
        true,
        None::<&str>,
    )?;
    if let Some(ref s) = st {
        s.set_tray_pause_item(toggle_pause.clone());
    }

    let pause_15 = MenuItem::with_id(
        app,
        TRAY_INPUT_PAUSE_15M,
        tray_tr(&locale, "pause_15m"),
        true,
        None::<&str>,
    )?;
    let pause_60 = MenuItem::with_id(
        app,
        TRAY_INPUT_PAUSE_1H,
        tray_tr(&locale, "pause_1h"),
        true,
        None::<&str>,
    )?;
    let pause_inf = MenuItem::with_id(
        app,
        TRAY_INPUT_PAUSE_FOREVER,
        tray_tr(&locale, "pause_forever"),
        true,
        None::<&str>,
    )?;
    let pause_res = MenuItem::with_id(
        app,
        TRAY_INPUT_RESUME,
        tray_tr(&locale, "input_resume"),
        paused_input,
        None::<&str>,
    )?;
    let pause_sub = Submenu::with_items(
        app,
        if paused_input {
            tray_tr(&locale, "input_paused_sub")
        } else {
            tray_tr(&locale, "input_pause_sub")
        },
        true,
        &[&pause_15, &pause_60, &pause_inf, &pause_res],
    )?;

    let mut profile_items: Vec<MenuItem<tauri::Wry>> = Vec::new();
    let profiles = st
        .as_ref()
        .and_then(|s| s.storage_engine_handle())
        .and_then(|e| e.list_work_profiles().ok())
        .unwrap_or_default();
    if profiles.is_empty() {
        for (pid, pname) in [
            ("all", tray_tr(&locale, "profile_all")),
            ("work", tray_tr(&locale, "profile_work")),
            ("personal", tray_tr(&locale, "profile_personal")),
        ] {
            let label = if active_profile == pid {
                format!("✓ {pname}")
            } else {
                pname.to_owned()
            };
            profile_items.push(MenuItem::with_id(
                app,
                format!("{TRAY_PROFILE_PREFIX}{pid}"),
                label,
                true,
                None::<&str>,
            )?);
        }
    } else {
        for p in profiles {
            let display_name = match p.id.as_str() {
                "all" => tray_tr(&locale, "profile_all").to_owned(),
                "work" if p.is_builtin => tray_tr(&locale, "profile_work").to_owned(),
                "personal" if p.is_builtin => tray_tr(&locale, "profile_personal").to_owned(),
                _ => p.name,
            };
            let label = if active_profile.eq_ignore_ascii_case(&p.id) {
                format!("✓ {display_name}")
            } else {
                display_name
            };
            profile_items.push(MenuItem::with_id(
                app,
                format!("{TRAY_PROFILE_PREFIX}{}", p.id),
                label,
                true,
                None::<&str>,
            )?);
        }
    }
    let profile_refs: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> = profile_items
        .iter()
        .map(|i| i as &dyn tauri::menu::IsMenuItem<tauri::Wry>)
        .collect();
    let profile_sub = Submenu::with_items(
        app,
        tray_tr(&locale, "active_profile_sub"),
        true,
        &profile_refs,
    )?;

    let panic_lock = MenuItem::with_id(
        app,
        TRAY_PANIC_LOCK,
        tray_tr(&locale, "panic_lock"),
        true,
        None::<&str>,
    )?;
    let open_settings = MenuItem::with_id(
        app,
        TRAY_OPEN_SETTINGS,
        tray_tr(&locale, "settings"),
        true,
        None::<&str>,
    )?;
    let autostart_enabled = crate::system_win32::is_windows_autostart_enabled();
    let autostart_label = tray_tr(&locale, "autostart");
    let toggle_autostart = MenuItem::with_id(
        app,
        TRAY_TOGGLE_AUTOSTART,
        if autostart_enabled {
            format!("✓ {autostart_label}")
        } else {
            autostart_label.to_owned()
        },
        true,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(app, TRAY_QUIT, tray_tr(&locale, "quit"), true, None::<&str>)?;

    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let sep3 = PredefinedMenuItem::separator(app)?;

    Menu::with_items(
        app,
        &[
            &open_mgr,
            &open_pop,
            &open_hud,
            &ocr_snip,
            &recent_sub,
            &sep1,
            &toggle_queue,
            &toggle_vault,
            &toggle_privacy,
            &toggle_shield,
            &sep2,
            &toggle_pause,
            &pause_sub,
            &profile_sub,
            &panic_lock,
            &sep3,
            &toggle_autostart,
            &open_settings,
            &quit,
        ],
    )
}

#[allow(clippy::too_many_lines)]
fn handle_tray_menu_event(app: &tauri::AppHandle, id: &str) {
    if let Some(raw_clip_id) = id.strip_prefix(TRAY_RECENT_PREFIX)
        && let Ok(clip_id) = raw_clip_id.parse::<u64>()
        && let Some(st) = app.try_state::<AppState>()
        && let Some(pe) = st.paste_engine_handle()
        && let Some((text, is_sensitive)) = pe.find_session_clip(clip_id)
    {
        if !is_sensitive {
            let _ = crate::paste::clipboard_ops::write_clipboard_text(&text, false);
        }
        return;
    }

    if let Some(pid) = id.strip_prefix(TRAY_PROFILE_PREFIX) {
        switch_active_profile(app, pid);
        return;
    }

    match id {
        TRAY_OPEN_MANAGER => {
            let _ = windows_mgr::open_manager(app);
        }
        TRAY_OPEN_SETTINGS => {
            if let Some(st) = app.try_state::<AppState>() {
                st.set_pending_studio_tab("settings");
            }
            let _ = windows_mgr::open_manager(app);
            let _ = app.emit("panom://studio-select-tab", "settings");
        }
        TRAY_OPEN_POPUP => {
            let _ = windows_mgr::show_popup(app);
        }
        TRAY_OPEN_HUD => {
            let _ = windows_mgr::open_queue_hud(app);
        }
        TRAY_OCR_SNIP => {
            let handle = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let _ = commands::run_ocr_snip_blocking(&handle);
            });
        }
        TRAY_TOGGLE_QUEUE => {
            if let Some(st) = app.try_state::<AppState>() {
                let snap = st.queue_manager.toggle_pause();
                let _ = app.emit("panom://queue-updated", &snap);
                refresh_tray(app.clone());
            }
        }
        TRAY_TOGGLE_VAULT => {
            if let Some(st) = app.try_state::<AppState>()
                && let Some(engine) = st.storage_engine_handle()
            {
                if engine.diagnostics().vault_unlocked {
                    engine.lock_vault();
                    crate::clear_sensitive_clipboard_and_session(app);
                    commands::sync_snippets_from_app(app);
                    let _ = windows_mgr::sync_all_windows_capture_shield_cached(app);
                    if !app.webview_windows().is_empty() {
                        let _ = app.emit("panom://vault-locked", ());
                        let _ = app.emit("panom://security-updated", ());
                    }
                    refresh_tray(app.clone());
                } else {
                    st.set_pending_studio_tab("security");
                    let _ = windows_mgr::open_manager(app);
                    let _ = app.emit("panom://studio-select-tab", "security");
                }
            }
        }
        TRAY_TOGGLE_PRIVACY => {
            if let Some(st) = app.try_state::<AppState>() {
                let next = st.privacy_blur.toggle();
                if !app.webview_windows().is_empty() {
                    let _ = app.emit("panom://privacy-blur-changed", next);
                    let _ = app.emit("panom://security-updated", ());
                }
                refresh_tray(app.clone());
            }
        }
        TRAY_TOGGLE_SHIELD => {
            if let Some(st) = app.try_state::<AppState>() {
                let mut cfg = st.security_config();
                cfg.shield_mode = match cfg.shield_mode {
                    crate::security_win32::ShieldMode::Off => crate::security_win32::ShieldMode::Always,
                    _ => crate::security_win32::ShieldMode::Off,
                };
                let _ = st.update_security_config(cfg);
                let _ = windows_mgr::sync_all_windows_capture_shield_cached(app);
                if !app.webview_windows().is_empty() {
                    let _ = app.emit("panom://security-updated", ());
                }
                refresh_tray(app.clone());
            }
        }
        TRAY_TOGGLE_PAUSE => {
            if let Some(st) = app.try_state::<AppState>()
                && let Some(mon) = st.clipboard_monitor_handle()
            {
                let snap = if mon.telemetry().paused {
                    mon.resume()
                } else {
                    mon.pause(5)
                };
                st.sync_tray_pause_label(snap.paused);
                let _ = app.emit("panom://clipboard-monitor-status", &snap);
                refresh_tray(app.clone());
            }
        }
        TRAY_INPUT_PAUSE_15M => set_input_pause_duration(app, Some(15)),
        TRAY_INPUT_PAUSE_1H => set_input_pause_duration(app, Some(60)),
        TRAY_INPUT_PAUSE_FOREVER => set_input_pause_duration(app, None),
        TRAY_INPUT_RESUME => set_input_pause_duration(app, Some(0)),
        TRAY_PANIC_LOCK => {
            crate::perform_emergency_panic_lock(app);
            refresh_tray(app.clone());
        }
        TRAY_TOGGLE_AUTOSTART => {
            if let Some(st) = app.try_state::<AppState>() {
                let next_enabled = !crate::system_win32::is_windows_autostart_enabled();
                if let Err(err) = crate::system_win32::set_windows_autostart(next_enabled) {
                    tracing::warn!(error = %err, "Tray autostart toggle failed");
                }
                let mut cfg = st.system_runtime.appearance();
                cfg.autostart_minimized = crate::system_win32::is_windows_autostart_enabled();
                if let Some(engine) = st.storage_engine_handle()
                    && let Ok(saved) = engine.save_appearance_settings(cfg.clone())
                {
                    cfg = saved;
                }
                st.system_runtime.set_appearance(cfg.clone());
                if !app.webview_windows().is_empty() {
                    let _ = app.emit("panom://appearance-updated", &cfg);
                }
                refresh_tray(app.clone());
            }
        }
        TRAY_QUIT => {
            tracing::info!("User requested exit from tray");
            app.exit(0);
        }
        _ => {}
    }
}

pub fn switch_active_profile(app: &tauri::AppHandle, profile_id: &str) {
    if let Some(st) = app.try_state::<AppState>() {
        let next = if let Some(engine) = st.storage_engine_handle() {
            engine
                .set_active_profile_id(profile_id)
                .unwrap_or_else(|_| profile_id.to_owned())
        } else {
            profile_id.to_owned()
        };
        st.system_runtime.set_active_profile_id(&next);
        commands::sync_snippets_from_app(app);
        if !app.webview_windows().is_empty() {
            let _ = app.emit("panom://profile-changed", &next);
        }
        refresh_tray(app.clone());
    }
}

pub fn setup_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    if let Some(old) = app.remove_tray_by_id(TRAY_ID) {
        drop(old);
    }
    let menu = build_tray_menu(app)?;
    let st = app.try_state::<AppState>();
    let badge = st
        .as_ref()
        .map_or(TrayBadgeState::Active, |s| compute_badge_state(s));
    let tooltip = st
        .as_ref()
        .map_or_else(|| "Panom Windows".to_owned(), |s| build_tray_tooltip(s, badge));

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip(tooltip)
        .show_menu_on_left_click(false)
        .on_menu_event(|app_h, event| {
            handle_tray_menu_event(app_h, event.id.as_ref());
        })
        .on_tray_icon_event(|tray, event| {
            let app_h = tray.app_handle();
            match event {
                TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } => {
                    let action = app_h
                        .try_state::<AppState>()
                        .map_or(TrayDoubleClickAction::Popup, |s| {
                            s.system_runtime.appearance().tray_double_click
                        });
                    match action {
                        TrayDoubleClickAction::Popup => {
                            let _ = windows_mgr::show_popup(app_h);
                        }
                        TrayDoubleClickAction::Manager => {
                            let _ = windows_mgr::open_manager(app_h);
                        }
                        TrayDoubleClickAction::Hud => {
                            let _ = windows_mgr::open_queue_hud(app_h);
                        }
                    }
                }
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } => {
                    let _ = windows_mgr::open_manager(app_h);
                }
                _ => {}
            }
        });

    if let Some(base) = app.default_window_icon() {
        let rgba = composite_tray_icon_rgba(base.rgba(), base.width(), base.height(), badge);
        let w = if base.width() > 0 { base.width() } else { 32 };
        let h = if base.height() > 0 { base.height() } else { 32 };
        builder = builder.icon(Image::new_owned(rgba, w, h));
    }

    let tray = builder.build(app)?;
    if let Some(ref s) = st {
        s.set_tray_handle(tray);
    }
    Ok(())
}

#[allow(clippy::needless_pass_by_value)]
pub fn refresh_tray(app: tauri::AppHandle) {
    let Some(st) = app.try_state::<AppState>() else {
        return;
    };
    let Some(tray) = st.tray_handle() else {
        return;
    };
    let badge = compute_badge_state(&st);
    let tooltip = build_tray_tooltip(&st, badge);
    let _ = tray.set_tooltip(Some(tooltip));
    if let Ok(menu) = build_tray_menu(&app) {
        let _ = tray.set_menu(Some(menu));
    }
    if let Some(base) = app.default_window_icon() {
        let rgba = composite_tray_icon_rgba(base.rgba(), base.width(), base.height(), badge);
        let w = if base.width() > 0 { base.width() } else { 32 };
        let h = if base.height() > 0 { base.height() } else { 32 };
        let _ = tray.set_icon(Some(Image::new_owned(rgba, w, h)));
    }
}

pub fn recreate_tray_on_taskbar_reset(app: &tauri::AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let _ = setup_tray(&handle);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_i18n_covers_all_13_languages() {
        let keys = [
            "profile_all",
            "profile_work",
            "profile_personal",
            "open_manager",
            "open_popup",
            "open_hud",
            "ocr_snip",
            "recent_sub",
            "vault_lock",
            "vault_unlock",
            "settings",
            "quit",
        ];
        for lang in TRAY_LANGS {
            for key in keys {
                let text = tray_tr(lang, key);
                assert!(!text.is_empty(), "empty tray translation for {lang}.{key}");
                if lang != "tr" {
                    assert_ne!(
                        text,
                        tray_tr("tr", key),
                        "untranslated Turkish fallback for {lang}.{key}"
                    );
                }
            }
        }
        assert_eq!(normalize_tray_lang("tr-TR"), "tr");
        assert_eq!(normalize_tray_lang("en_US"), "en");
        assert_eq!(normalize_tray_lang("ar-SA"), "ar");
        assert_eq!(normalize_tray_lang("sv-SE"), "en");
    }
}
